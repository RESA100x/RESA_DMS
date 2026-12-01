//! Housekeeping the desktop app offers: sending duplicate files to the Windows
//! Recycle Bin, and keeping a rolling backup of the catalogue.
//!
//! Deletion is deliberately narrow. Only paths the index already knows are
//! touched, the batch is capped, and on Windows the file goes to the Recycle
//! Bin (`FOF_ALLOWUNDO`) rather than being unlinked — a mistaken click has to
//! be undoable in Explorer.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::{Json, extract::State};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::error::ApiError;
use crate::identity::Principal;

/// One request may touch at most this many files: a mis-click in the UI must
/// not turn into a thousand shell calls.
const MAX_DELETE_BATCH: usize = 500;

/// How many backup files are kept. One per day, so two weeks of history.
const BACKUPS_TO_KEEP: usize = 14;

/// A backup older than this triggers a fresh one at startup.
const BACKUP_INTERVAL_SECS: i64 = 24 * 60 * 60;

#[derive(Debug, Deserialize)]
pub struct DeleteRequest {
    pub paths: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct DeleteFailure {
    pub path: String,
    pub error: String,
}

#[derive(Debug, Serialize)]
pub struct DeleteReport {
    /// Files that reached the Recycle Bin and left the index.
    pub deleted: Vec<String>,
    /// Files that were asked for but could not be removed, with the reason.
    pub failed: Vec<DeleteFailure>,
    /// Bytes the deleted files occupied.
    pub freed: i64,
}

/// `POST /index/files/delete` — move files to the Recycle Bin and forget them.
pub async fn delete_files(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
    Json(request): Json<DeleteRequest>,
) -> Result<Json<DeleteReport>, ApiError> {
    Ok(Json(delete_paths(&state, request.paths).await?))
}

/// The body of [`delete_files`], separated so tests can drive it without an
/// HTTP layer.
pub(crate) async fn delete_paths(
    state: &Arc<AppState>,
    paths: Vec<String>,
) -> Result<DeleteReport, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;

    let mut wanted: Vec<String> = paths
        .into_iter()
        .map(|path| path.trim().to_string())
        .filter(|path| !path.is_empty())
        .collect();
    wanted.sort();
    wanted.dedup();

    if wanted.is_empty() {
        return Err(ApiError::BadRequest("no paths given".into()));
    }
    if wanted.len() > MAX_DELETE_BATCH {
        return Err(ApiError::BadRequest(format!(
            "at most {MAX_DELETE_BATCH} files can be deleted at once"
        )));
    }
    if let Some(bad) = wanted.iter().find(|path| !is_absolute(path)) {
        return Err(ApiError::BadRequest(format!("not an absolute path: {bad}")));
    }

    let known = db
        .paths_in_index(&wanted)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    let known: std::collections::HashMap<String, i64> = known.into_iter().collect();

    let mut deleted = Vec::new();
    let mut failed = Vec::new();
    let mut freed = 0i64;

    for path in wanted {
        let Some(size) = known.get(&path).copied() else {
            failed.push(DeleteFailure {
                path,
                error: "این فایل در ایندکس نیست".into(),
            });
            continue;
        };
        if !Path::new(&path).exists() {
            // The file is already gone; just stop listing it.
            failed.push(DeleteFailure {
                path,
                error: "فایل روی دیسک پیدا نشد".into(),
            });
            continue;
        }
        match recycle(&path) {
            Ok(()) => {
                freed += size.max(0);
                deleted.push(path);
            }
            Err(error) => failed.push(DeleteFailure { path, error }),
        }
    }

    if !deleted.is_empty() {
        db.forget_paths(&deleted)
            .await
            .map_err(|error| ApiError::Internal(error.to_string()))?;
        // The file map reads a per-folder rollup. Rebuilding it over a
        // million rows takes seconds, so it runs behind the response: the
        // catalogue is already correct, only the map's sizes lag briefly.
        let db = db.clone();
        tokio::spawn(async move {
            if let Err(error) = db.rebuild_folder_rollup().await {
                tracing::warn!(%error, "folder rollup rebuild after delete failed");
            }
            crate::maps::invalidate_summary();
        });
    }

    tracing::info!(
        deleted = deleted.len(),
        failed = failed.len(),
        freed,
        "files moved to the recycle bin"
    );

    Ok(DeleteReport {
        deleted,
        failed,
        freed,
    })
}

fn is_absolute(path: &str) -> bool {
    Path::new(path).is_absolute()
}

/// Send one file to the Recycle Bin.
#[cfg(windows)]
fn recycle(path: &str) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt as _;

    /// `FO_DELETE`
    const FO_DELETE: u32 = 3;
    /// `FOF_SILENT | FOF_NOCONFIRMATION | FOF_ALLOWUNDO | FOF_NOERRORUI |
    /// FOF_WANTNUKEWARNING`
    ///
    /// `FOF_ALLOWUNDO` is what makes this a Recycle Bin move instead of a
    /// delete. `FOF_WANTNUKEWARNING` keeps the one dangerous case safe: when an
    /// item is too large for the bin and would be destroyed outright, Windows
    /// asks first instead of obeying `FOF_NOCONFIRMATION`.
    const FLAGS: u16 = 0x4 | 0x10 | 0x40 | 0x400 | 0x4000;

    #[repr(C)]
    struct ShFileOpStructW {
        hwnd: *mut core::ffi::c_void,
        w_func: u32,
        p_from: *const u16,
        p_to: *const u16,
        f_flags: u16,
        f_any_operations_aborted: i32,
        h_name_mappings: *mut core::ffi::c_void,
        lpsz_progress_title: *const u16,
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHFileOperationW(operation: *mut ShFileOpStructW) -> i32;
    }

    // `pFrom` is a double-null-terminated list of full paths.
    let mut from: Vec<u16> = OsStr::new(path).encode_wide().collect();
    from.push(0);
    from.push(0);

    let mut operation = ShFileOpStructW {
        hwnd: std::ptr::null_mut(),
        w_func: FO_DELETE,
        p_from: from.as_ptr(),
        p_to: std::ptr::null(),
        f_flags: FLAGS,
        f_any_operations_aborted: 0,
        h_name_mappings: std::ptr::null_mut(),
        lpsz_progress_title: std::ptr::null(),
    };

    // SAFETY: the struct points at `from`, which outlives the call, and every
    // other field is a null pointer or a constant, exactly as the API expects.
    let code = unsafe { SHFileOperationW(&mut operation) };

    if code == 0 && operation.f_any_operations_aborted == 0 {
        return Ok(());
    }
    Err(match code {
        0x7C => "دسترسی به فایل رد شد".to_string(),
        0x20 => "فایل توسط برنامه دیگری در حال استفاده است".to_string(),
        0x78 => "مسیر فایل پیدا نشد".to_string(),
        0x10000..=0x1007F => "این فایل قابل انتقال به سبد بازیافت نیست".to_string(),
        _ => format!("ویندوز فایل را حذف نکرد (کد {code})"),
    })
}

#[cfg(not(windows))]
fn recycle(_path: &str) -> Result<(), String> {
    Err("حذف به سبد بازیافت فقط در ویندوز پشتیبانی می‌شود".into())
}

#[derive(Debug, Serialize)]
pub struct BackupFile {
    pub name: String,
    pub path: String,
    pub size: i64,
    /// Seconds since the Unix epoch.
    pub modified_at: i64,
}

#[derive(Debug, Serialize)]
pub struct BackupReport {
    /// Folder that holds the backups, so the UI can reveal it in Explorer.
    pub folder: String,
    pub files: Vec<BackupFile>,
    /// Whether a backup is due at the next launch.
    pub due: bool,
}

/// `GET /backup` — what backups exist right now.
pub async fn backups(State(state): State<Arc<AppState>>) -> Result<Json<BackupReport>, ApiError> {
    let folder = backup_folder(&state)?;
    Ok(Json(BackupReport {
        folder: folder.to_string_lossy().to_string(),
        files: list_backups(&folder),
        due: backup_due(&folder),
    }))
}

/// `POST /backup` — take a backup now.
pub async fn create_backup(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
) -> Result<Json<BackupReport>, ApiError> {
    let folder = backup_folder(&state)?;
    write_backup(&state, &folder).await?;
    Ok(Json(BackupReport {
        folder: folder.to_string_lossy().to_string(),
        files: list_backups(&folder),
        due: backup_due(&folder),
    }))
}

/// Take a backup at startup when the newest one is more than a day old.
///
/// Runs in the background: a 1 GB catalogue takes a few seconds to copy and
/// the window must not wait for it.
///
/// Async on purpose. The desktop shell calls this through
/// `runtime.block_on(...)`, and `tokio::spawn` panics when it is reached
/// outside a runtime — which is exactly how the window failed to open in
/// 1.1.0. Awaiting it inside the runtime keeps that impossible.
pub async fn spawn_daily_backup(state: &Arc<AppState>) {
    let Ok(folder) = backup_folder(state) else {
        return;
    };
    if !backup_due(&folder) {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        if let Err(error) = write_backup(&state, &folder).await {
            tracing::warn!(%error, "daily backup failed");
        }
    });
}

async fn write_backup(state: &Arc<AppState>, folder: &Path) -> Result<(), ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;
    std::fs::create_dir_all(folder)
        .map_err(|error| ApiError::Internal(format!("cannot create {folder:?}: {error}")))?;

    let target = folder.join(format!("resa-dms-{}.db", timestamp()));
    db.backup_to(&target)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    tracing::info!(file = %target.display(), "catalogue backed up");
    prune(folder);
    Ok(())
}

fn backup_folder(state: &Arc<AppState>) -> Result<PathBuf, ApiError> {
    let database = state
        .database_path()
        .ok_or_else(|| ApiError::Internal("database path unknown".into()))?;
    let parent = database
        .parent()
        .ok_or_else(|| ApiError::Internal("database has no parent folder".into()))?;
    Ok(parent.join("backups"))
}

fn list_backups(folder: &Path) -> Vec<BackupFile> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files: Vec<BackupFile> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("db") {
                return None;
            }
            let metadata = entry.metadata().ok()?;
            Some(BackupFile {
                name: entry.file_name().to_string_lossy().to_string(),
                path: path.to_string_lossy().to_string(),
                size: metadata.len() as i64,
                modified_at: modified_secs(&metadata),
            })
        })
        .collect();
    files.sort_by_key(|file| std::cmp::Reverse(file.modified_at));
    files
}

fn modified_secs(metadata: &std::fs::Metadata) -> i64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

fn backup_due(folder: &Path) -> bool {
    let newest = list_backups(folder).first().map(|file| file.modified_at);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0);
    match newest {
        Some(stamp) => now - stamp >= BACKUP_INTERVAL_SECS,
        None => true,
    }
}

/// Keep the newest [`BACKUPS_TO_KEEP`] files and delete the rest.
fn prune(folder: &Path) {
    for old in list_backups(folder).into_iter().skip(BACKUPS_TO_KEEP) {
        if let Err(error) = std::fs::remove_file(&old.path) {
            tracing::warn!(file = %old.path, %error, "could not prune an old backup");
        }
    }
}

/// `YYYYMMDD-HHMMSS` in local time, so the file name sorts chronologically.
fn timestamp() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    format_utc(now)
}

/// Formats a Unix timestamp as `YYYYMMDD-HHMMSS` (UTC).
///
/// A few lines of civil-calendar arithmetic beat pulling in a date crate just
/// for a file name.
fn format_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (hour, minute, second) = (rem / 3600, (rem % 3600) / 60, rem % 60);

    // Howard Hinnant's `civil_from_days`.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };

    format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}")
}

#[cfg(test)]
mod tests {
    use super::{delete_paths, format_utc};
    use crate::AppState;
    use crate::persist::{Database, FsEntry};
    use std::sync::Arc;

    #[test]
    fn formats_known_timestamps() {
        assert_eq!(format_utc(0), "19700101-000000");
        assert_eq!(format_utc(1_700_000_000), "20231114-221320");
        assert_eq!(format_utc(1_735_689_599), "20241231-235959");
    }

    #[test]
    fn rejects_relative_paths() {
        assert!(!super::is_absolute("notes.txt"));
        #[cfg(windows)]
        assert!(super::is_absolute(r"D:\notes.txt"));
    }

    /// A state backed by a throwaway database holding `entries`.
    async fn seeded_state(entries: &[FsEntry]) -> (Arc<AppState>, std::path::PathBuf) {
        // One folder per test: backups land beside the database, so a shared
        // folder would let parallel tests see each other's files.
        let folder = std::env::temp_dir().join(format!("resa-dms-maint-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).expect("create the scratch folder");
        let path = folder.join("index.db");
        let db = Database::connect(&path.to_string_lossy())
            .await
            .expect("open the test database");
        db.upsert_entries(entries).await.expect("seed the index");
        let state = Arc::new(AppState::new());
        state.attach_db(Arc::new(db));
        state.set_database_path(path.clone());
        (state, path)
    }

    fn entry(path: &str, size: i64) -> FsEntry {
        let name = path.rsplit(['\\', '/']).next().unwrap_or(path).to_string();
        FsEntry {
            id: uuid::Uuid::new_v4().to_string(),
            path: path.to_string(),
            ext: name
                .rsplit_once('.')
                .map(|(_, ext)| ext.to_string())
                .unwrap_or_default(),
            name,
            size,
            modified_at: 1,
            hash: None,
            state: "discovered".into(),
        }
    }

    #[tokio::test]
    async fn refuses_paths_the_index_does_not_know() {
        let (state, _db) = seeded_state(&[]).await;
        // Absolute on every platform: the API rejects relative paths before it
        // ever looks at the index.
        let unknown = std::env::temp_dir()
            .join("resa-dms-unknown.txt")
            .to_string_lossy()
            .to_string();
        let report = delete_paths(&state, vec![unknown])
            .await
            .expect("the request itself is valid");
        assert!(report.deleted.is_empty());
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.freed, 0);
    }

    #[tokio::test]
    async fn rejects_empty_and_relative_batches() {
        let (state, _db) = seeded_state(&[]).await;
        assert!(delete_paths(&state, Vec::new()).await.is_err());
        assert!(
            delete_paths(&state, vec!["relative.txt".into()])
                .await
                .is_err()
        );
    }

    /// Regression: 1.1.0 called the backup spawner from outside a runtime,
    /// `tokio::spawn` panicked, and the desktop window never opened. Awaiting
    /// the spawner inside a runtime must schedule the backup.
    #[tokio::test]
    async fn daily_backup_is_scheduled_inside_a_runtime() {
        let (state, _db) = seeded_state(&[entry(r"D:\notes\a.txt", 5)]).await;
        super::spawn_daily_backup(&state).await;

        let folder = super::backup_folder(&state).expect("backup folder");
        let mut files = Vec::new();
        for _ in 0..40 {
            files = super::list_backups(&folder);
            if !files.is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(files.len(), 1, "the scheduled backup should have run");

        let _ = std::fs::remove_dir_all(&folder);
    }

    #[tokio::test]
    async fn backup_copies_the_catalogue_next_to_the_database() {
        let (state, _db) = seeded_state(&[entry(r"D:\notes\a.txt", 5)]).await;
        let folder = super::backup_folder(&state).expect("backup folder");
        super::write_backup(&state, &folder)
            .await
            .expect("take a backup");

        let files = super::list_backups(&folder);
        assert_eq!(files.len(), 1, "one backup file");
        assert!(files[0].size > 0);

        let copy = Database::connect(&files[0].path)
            .await
            .expect("the backup opens as a database");
        assert_eq!(copy.entry_count().await.expect("count rows"), 1);

        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The real thing: a file on disk goes to the Recycle Bin and leaves the
    /// index. Windows only — other platforms have no Recycle Bin.
    #[cfg(windows)]
    #[tokio::test]
    async fn moves_a_known_file_to_the_recycle_bin() {
        let folder = std::env::temp_dir().join(format!("resa-dms-del-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).expect("create the scratch folder");
        let file = folder.join("duplicate.txt");
        std::fs::write(&file, b"same bytes").expect("write the scratch file");
        let path = file.to_string_lossy().to_string();

        let (state, _db) = seeded_state(&[entry(&path, 10)]).await;
        let report = delete_paths(&state, vec![path.clone()])
            .await
            .expect("delete runs");

        assert_eq!(
            report.deleted,
            vec![path.clone()],
            "failed: {:?}",
            report.failed
        );
        assert_eq!(report.freed, 10);
        assert!(!file.exists(), "the file should have left the folder");

        let db = state.db_handle().expect("database attached");
        let left = db.paths_in_index(&[path]).await.expect("query the index");
        assert!(left.is_empty(), "the index should have forgotten the file");
        let _ = std::fs::remove_dir_all(&folder);
    }
}
