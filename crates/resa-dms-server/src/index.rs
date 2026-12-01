//! Discovery index: scan the machine, catalogue files, find duplicates and
//! probable versions.
//!
//! Scanning is read-only. Nothing is moved, copied, or deleted here — the
//! index is a staging area the user reviews before anything enters the
//! library.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path as AxumPath, Query, State};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::error::ApiError;
use crate::identity::Principal;
use crate::persist::{EntryQuery, FsEntry};

const SKIP_DIRS: &[&str] = &[
    "node_modules",
    ".git",
    ".svn",
    ".hg",
    "target",
    ".svelte-kit",
    "dist",
    "build",
    ".next",
    ".nuxt",
    ".turbo",
    ".parcel-cache",
    ".pnpm-store",
    ".yarn",
    ".cargo",
    ".rustup",
    ".gradle",
    ".m2",
    ".nuget",
    ".npm",
    ".cache",
    ".venv",
    "venv",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".tox",
    ".idea",
    ".vscode",
    "devcache",
    "dockerdata",
    "wsl",
    "hyper-v",
    "packages",
    "onedrivetemp",
    "temp",
    "tmp",
    "$recycle.bin",
    "$sysreset",
    "$windows.~bt",
    "$windows.~ws",
    "config.msi",
    "msocache",
    "system volume information",
    "windows",
    "program files",
    "program files (x86)",
    "programdata",
    "appdata",
    "windowsapps",
    "recovery",
    "perflogs",
    // macOS resource-fork folder that travels with zipped projects.
    "__macosx",
];

/// Files with these names are OS litter, not documents.
const SKIP_FILES: &[&str] = &[
    ".ds_store",
    "thumbs.db",
    "desktop.ini",
    "ehthumbs.db",
    "iconcache.db",
];

/// Name prefixes that mark litter: Office lock files (`~$`) and the macOS
/// AppleDouble companions (`._`) that come with zipped projects.
const LITTER_PREFIXES: &[&str] = &["~$", "._"];

/// How many entries are buffered before they are hashed and written to the
/// database. Keeps memory flat and makes the UI fill up while a long scan runs.
const BATCH_SIZE: usize = 4096;

#[derive(Debug, Clone, Serialize)]
pub struct ScanJob {
    pub id: String,
    pub state: String,
    /// `walk` → `hash` → `done`.
    pub phase: String,
    pub scanned: u64,
    pub indexed: u64,
    pub hashed: u64,
    pub pending: u64,
    pub errors: u64,
    pub current: String,
    pub message: String,
}

#[derive(Debug, Deserialize)]
pub struct ScanRequest {
    pub roots: Vec<String>,
    /// `auto` (default), `walk`, or `everything`.
    #[serde(default)]
    pub source: Option<String>,
    /// Drop index rows outside `roots` first, so the index matches exactly the
    /// folders that were asked for ("everything except `C:`").
    #[serde(default)]
    pub prune: bool,
}

#[derive(Debug, Deserialize)]
pub struct EntryListQuery {
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub ext: Option<String>,
    #[serde(default)]
    pub root: Option<String>,
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub offset: Option<i64>,
}

/// `GET /index/files` — the search module's query string.
#[derive(Debug, Deserialize)]
pub struct FileSearchQuery {
    #[serde(default)]
    pub q: Option<String>,
    /// Comma-separated extensions.
    #[serde(default)]
    pub ext: Option<String>,
    /// Folder to search under.
    #[serde(default)]
    pub prefix: Option<String>,
    #[serde(default)]
    pub min_bytes: Option<i64>,
    #[serde(default)]
    pub max_bytes: Option<i64>,
    #[serde(default)]
    pub after: Option<i64>,
    #[serde(default)]
    pub before: Option<i64>,
    #[serde(default)]
    pub only: Option<String>,
    #[serde(default)]
    pub sort: Option<String>,
    /// `desc` unless the caller says otherwise.
    #[serde(default)]
    pub order: Option<String>,
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub offset: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct GroupQuery {
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct FileGroup {
    pub id: String,
    pub kind: String,
    pub label: String,
    /// Bytes that could be reclaimed by keeping a single copy.
    pub wasted: i64,
    /// How many files the group really holds. `entries` may be shorter when a
    /// family is huge, so the UI can say "showing 60 of 300".
    pub total_entries: usize,
    /// Size of every file in the group, listed or not.
    pub total_bytes: i64,
    pub entries: Vec<FsEntry>,
}

/// `POST /index/scan` — start a background scan of the given roots.
pub async fn scan(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
    Json(body): Json<ScanRequest>,
) -> Result<Json<ScanJob>, ApiError> {
    let roots: Vec<String> = body
        .roots
        .into_iter()
        .map(|root| root.trim().to_string())
        .filter(|root| !root.is_empty())
        .collect();
    if roots.is_empty() {
        return Err(ApiError::Internal("no scan roots given".into()));
    }

    let job = start_scan(&state, roots, body.source, body.prune).await?;
    Ok(Json(job))
}

/// Start a background scan and return the freshly created job. Shared by the
/// HTTP handler and the automatic first-run scan the desktop app triggers.
pub(crate) async fn start_scan(
    state: &Arc<AppState>,
    roots: Vec<String>,
    source: Option<String>,
    prune: bool,
) -> Result<ScanJob, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;

    // Folders the user excluded in the settings are never walked, and a root
    // that sits inside one of them is dropped outright.
    let scope = crate::scope::ScanScope::load(&db).await;
    let excludes = scope.excludes();
    let roots: Vec<String> = roots
        .into_iter()
        .filter(|root| !crate::scope::is_excluded(&excludes, root))
        .collect();
    if roots.is_empty() {
        return Err(ApiError::Internal(
            "همهٔ مسیرهای انتخاب‌شده در تنظیمات محدودهٔ اسکن حذف شده‌اند".into(),
        ));
    }

    // `auto` prefers Everything when it is installed *and* running; the walker
    // is always available and is what the desktop app falls back to.
    let everything_status = crate::everything::status();
    let use_everything = match source.as_deref().unwrap_or("auto") {
        "walk" => false,
        "everything" => true,
        _ => everything_status.available,
    };
    if use_everything && !everything_status.available {
        return Err(ApiError::Internal(format!(
            "منبع Everything در دسترس نیست: {}",
            everything_status.detail
        )));
    }

    let job = ScanJob {
        id: uuid::Uuid::new_v4().to_string(),
        state: "running".into(),
        phase: "walk".into(),
        scanned: 0,
        indexed: 0,
        hashed: 0,
        pending: 0,
        errors: 0,
        current: String::new(),
        message: if use_everything {
            "منبع: Everything".into()
        } else {
            String::new()
        },
    };

    state
        .jobs()
        .write()
        .expect("jobs lock")
        .insert(job.id.clone(), job.clone());
    state.set_last_scan(job.id.clone());
    let jobs = state.jobs_handle();
    let job_id = job.id.clone();

    if prune {
        // The scan defines the whole index, so the recorded roots are replaced
        // rather than added to.
        let _ = db.replace_roots(&roots).await;
    } else {
        for root in &roots {
            let _ = db.add_root(root).await;
        }
    }

    tokio::spawn(async move {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Vec<FsEntry>>();

        // Trigram maintenance costs far more than the insert itself, so it is
        // suspended for the bulk load and rebuilt in one pass at the end.
        if let Err(error) = db.drop_search_triggers().await {
            tracing::warn!(%error, "could not suspend the search index triggers");
        }

        // Fingerprints of everything already indexed; unchanged files reuse
        // their previous hash instead of being re-read from disk.
        let known = db.fingerprints().await.unwrap_or_default();
        let writer_jobs = jobs.clone();
        let writer_id = job_id.clone();
        let writer_db = db.clone();
        let writer = tokio::spawn(async move {
            let mut total = 0u64;
            while let Some(batch) = rx.recv().await {
                if let Err(error) = writer_db.upsert_entries(&batch).await {
                    update_job(&writer_jobs, &writer_id, |job| {
                        job.state = "error".into();
                        job.message = error.to_string();
                    });
                    return total;
                }
                total += batch.len() as u64;
                update_job(&writer_jobs, &writer_id, |job| job.indexed = total);
            }
            total
        });

        let progress = jobs.clone();
        let progress_id = job_id.clone();
        let walk_roots = roots.clone();
        let walk_excludes = excludes.clone();

        let walked = tokio::task::spawn_blocking(move || {
            if use_everything {
                enumerate_with_everything(
                    &walk_roots,
                    &walk_excludes,
                    &progress,
                    &progress_id,
                    tx,
                    known,
                )
            } else {
                walk(
                    &walk_roots,
                    &walk_excludes,
                    &progress,
                    &progress_id,
                    tx,
                    known,
                )
            }
        })
        .await;

        match walked {
            Ok(Ok(errors)) => {
                let total = writer.await.unwrap_or(0);
                update_job(&jobs, &job_id, |job| {
                    job.indexed = total;
                    job.errors = errors;
                    job.current.clear();
                    job.phase = "hash".into();
                    job.message = "در حال محاسبه اثر انگشت فایل‌ها…".into();
                });

                // "Everything except C:" means C: rows from an earlier scan
                // must go, so the index matches the requested roots exactly.
                if prune {
                    match db.prune_outside(&roots).await {
                        Ok(removed) if removed > 0 => {
                            tracing::info!(removed, "pruned index rows outside the scan roots");
                        }
                        Ok(_) => {}
                        Err(error) => tracing::warn!(%error, "index prune failed"),
                    }
                    match db
                        .purge_skipped(SKIP_DIRS, SKIP_FILES, LITTER_PREFIXES)
                        .await
                    {
                        Ok(removed) if removed > 0 => {
                            tracing::info!(
                                removed,
                                "removed tooling and litter files from the index"
                            );
                        }
                        Ok(_) => {}
                        Err(error) => tracing::warn!(%error, "skipped-file purge failed"),
                    }
                    match db.purge_excluded(&excludes).await {
                        Ok(removed) if removed > 0 => {
                            tracing::info!(removed, "removed excluded folders from the index");
                        }
                        Ok(_) => {}
                        Err(error) => tracing::warn!(%error, "excluded-folder purge failed"),
                    }
                }

                if let Err(error) = hash_pass(&db, &jobs, &job_id).await {
                    let _ = db.create_search_triggers().await;
                    update_job(&jobs, &job_id, |job| {
                        job.state = "error".into();
                        job.message = error.to_string();
                    });
                    return;
                }
                // The file map is served from a folder rollup; refresh it while
                // the scan is still "running" so the UI can show the phase.
                update_job(&jobs, &job_id, |job| {
                    job.phase = "map".into();
                    job.message = "در حال ساخت نقشه فایل‌ها…".into();
                });
                if let Err(error) = db.rebuild_folder_rollup().await {
                    tracing::warn!(%error, "folder rollup rebuild failed");
                }
                // The detector matches on the rollup rows, so rebuild its
                // snapshot right away rather than on the next user search.
                crate::projects::warm_cache(db.clone());
                // Search rides a trigram index over file names; rebuild it so
                // the search box answers from the files just discovered.
                update_job(&jobs, &job_id, |job| {
                    job.phase = "search".into();
                    job.message = "در حال ساخت ایندکس جست‌وجو…".into();
                });
                if let Err(error) = db.create_search_triggers().await {
                    tracing::warn!(%error, "could not restore the search index triggers");
                }
                if let Err(error) = db.rebuild_search_index().await {
                    tracing::warn!(%error, "search index rebuild failed");
                }
                update_job(&jobs, &job_id, |job| {
                    job.state = "done".into();
                    job.phase = "done".into();
                    job.pending = 0;
                    job.current.clear();
                    job.message = format!("{total} فایل ایندکس شد");
                });
            }
            Ok(Err(error)) => {
                let _ = writer.await;
                let _ = db.create_search_triggers().await;
                update_job(&jobs, &job_id, |job| {
                    job.state = "error".into();
                    job.message = error.to_string();
                });
            }
            Err(error) => {
                let _ = writer.await;
                let _ = db.create_search_triggers().await;
                update_job(&jobs, &job_id, |job| {
                    job.state = "error".into();
                    job.message = error.to_string();
                });
            }
        }
    });

    Ok(job)
}

/// `GET /index/jobs/{id}` — progress of one scan.
pub async fn job(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<ScanJob>, ApiError> {
    let jobs = state.jobs().read().expect("jobs lock");
    jobs.get(&id)
        .cloned()
        .map(Json)
        .ok_or_else(|| ApiError::Internal(format!("unknown job {id}")))
}

/// `GET /index/scan/current` — the newest scan, running or finished. Served
/// from memory only, so the UI can poll it while a scan runs.
pub async fn current(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
) -> Result<Json<Option<ScanJob>>, ApiError> {
    let jobs = state.jobs().read().expect("jobs lock");
    let job = state.last_scan().and_then(|id| jobs.get(&id).cloned());
    Ok(Json(job))
}

/// `GET /index/entries` — the discovery index, filtered.
pub async fn entries(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
    Query(query): Query<EntryListQuery>,
) -> Result<Json<Vec<FsEntry>>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;

    let entries = db
        .list_entries(&EntryQuery {
            text: query.text,
            ext: query.ext,
            root: query.root,
            limit: query.limit.unwrap_or(200).clamp(1, 2000),
            offset: query.offset.unwrap_or(0).max(0),
        })
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;

    Ok(Json(entries))
}

/// `GET /index/files` — the Search module: name text plus filters, paged.
pub async fn files(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
    Query(query): Query<FileSearchQuery>,
) -> Result<Json<crate::maps::FileSearch>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;

    let exts: Vec<String> = query
        .ext
        .as_deref()
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|ext| !ext.is_empty())
        .map(|ext| ext.trim_start_matches('.').to_lowercase())
        .collect();

    let page = db
        .search_files(&crate::persist::FileQuery {
            text: query.q,
            exts,
            prefix: query.prefix,
            min_bytes: query.min_bytes,
            max_bytes: query.max_bytes,
            after: query.after,
            before: query.before,
            only: query.only,
            sort: query.sort,
            descending: query.order.as_deref() != Some("asc"),
            limit: query.limit.unwrap_or(100).clamp(1, 1000),
            offset: query.offset.unwrap_or(0).max(0),
        })
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;

    let index = db
        .search_index_status()
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;

    Ok(Json(crate::maps::FileSearch {
        total: page.total,
        total_bytes: page.total_bytes,
        items: page.items,
        folders: page.folders,
        took_ms: page.took_ms,
        index,
    }))
}

/// `POST /index/files/reindex` — rebuild the trigram search index.
pub async fn reindex(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
) -> Result<Json<crate::maps::SearchIndex>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;
    db.rebuild_search_index()
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    let index = db
        .search_index_status()
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    Ok(Json(index))
}

/// `GET /index/stats` — how much has been discovered so far.
pub async fn sources(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
) -> Result<Json<serde_json::Value>, ApiError> {
    let everything = crate::everything::status();
    let search = match state.db_handle() {
        Some(db) => db.search_index_status().await.ok(),
        None => None,
    };
    let running = state
        .jobs()
        .read()
        .expect("jobs lock")
        .values()
        .find(|job| job.state == "running")
        .cloned();
    // Whether the very first full scan ever finished. A scan that was
    // interrupted (the app closed mid-index) leaves this false, and the shell
    // retries it on the next launch.
    let initial_scan_done = match state.db_handle() {
        Some(db) => db.flag(crate::persist::INITIAL_SCAN_KEY).await,
        None => false,
    };
    Ok(Json(serde_json::json!({
        "everything": everything,
        "default": if everything.available { "everything" } else { "walk" },
        "search_index": search,
        "scan": running,
        "initial_scan_done": initial_scan_done,
    })))
}

/// `GET /index/stats` — how much has been discovered so far.
pub async fn stats(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
) -> Result<Json<serde_json::Value>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;
    let count = db
        .entry_count()
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    let roots = db
        .roots()
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;

    Ok(Json(
        serde_json::json!({ "entries": count, "roots": roots }),
    ))
}

/// `GET /index/groups` — duplicate and probable-version clusters.
pub async fn groups(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
    Query(query): Query<GroupQuery>,
) -> Result<Json<Vec<FileGroup>>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;
    let mut groups = Vec::new();

    if query.kind.as_deref() != Some("versions") {
        // Hashes that repeat, judged and ordered by SQLite; only those rows are
        // then loaded, so a million-file index never lands in memory at once.
        let hashes = db
            .duplicate_hashes(600)
            .await
            .map_err(|error| ApiError::Internal(error.to_string()))?;
        let entries = db
            .entries_by_hashes(&hashes)
            .await
            .map_err(|error| ApiError::Internal(error.to_string()))?;

        let mut by_hash: HashMap<String, Vec<FsEntry>> = HashMap::new();
        for entry in &entries {
            if let Some(hash) = &entry.hash {
                by_hash.entry(hash.clone()).or_default().push(entry.clone());
            }
        }
        for (hash, members) in by_hash {
            if members.len() > 1 {
                let total_bytes: i64 = members.iter().map(|entry| entry.size.max(0)).sum();
                groups.push(FileGroup {
                    id: format!("dup-{}", &hash[..12.min(hash.len())]),
                    kind: "duplicate".into(),
                    label: format!("{} نسخه یکسان", members.len()),
                    wasted: reclaimable(&members),
                    total_entries: members.len(),
                    total_bytes,
                    entries: members,
                });
            }
        }
    }

    if query.kind.as_deref() != Some("duplicate") {
        let names = db
            .version_name_candidates(800)
            .await
            .map_err(|error| ApiError::Internal(error.to_string()))?;
        let entries = db
            .entries_by_names(&names)
            .await
            .map_err(|error| ApiError::Internal(error.to_string()))?;

        let mut by_name: HashMap<String, Vec<FsEntry>> = HashMap::new();
        for entry in &entries {
            if is_litter_name(&entry.name) {
                continue;
            }
            by_name
                .entry(normalize_name(&entry.name))
                .or_default()
                .push(entry.clone());
        }
        for (key, members) in by_name {
            // A two-letter stem ("a", "1") matches half the disk and tells the
            // user nothing; real version families have a word-like stem.
            if members.len() < 2 || key.chars().count() < 4 {
                continue;
            }
            let distinct: std::collections::HashSet<&Option<String>> =
                members.iter().map(|entry| &entry.hash).collect();
            if distinct.len() < 2 {
                continue;
            }
            let mut members = members;
            members.sort_by(|a, b| b.modified_at.cmp(&a.modified_at).then(a.path.cmp(&b.path)));
            let total_entries = members.len();
            let total_bytes: i64 = members.iter().map(|entry| entry.size.max(0)).sum();
            members.truncate(VERSION_GROUP_MAX);
            groups.push(FileGroup {
                id: format!("ver-{}", sanitize_id(&key)),
                kind: "versions".into(),
                label: members[0].name.clone(),
                // Keeping an older revision is a choice, not wasted space, so
                // version groups never claim reclaimable bytes.
                wasted: 0,
                total_entries,
                total_bytes,
                entries: members,
            });
        }
    }

    // Biggest win first: a group's value is the space it would free, not how
    // many files it happens to contain (thousands of identical 1-byte files
    // are noise).
    groups.sort_by(|a, b| {
        b.wasted
            .cmp(&a.wasted)
            .then(b.total_entries.cmp(&a.total_entries))
            .then(a.label.cmp(&b.label))
    });
    if let Some(limit) = query.limit {
        groups.truncate(limit.clamp(1, 5000));
    }
    Ok(Json(groups))
}

/// Bytes freed by keeping only the largest member of a group.
fn reclaimable(members: &[FsEntry]) -> i64 {
    let total: i64 = members.iter().map(|entry| entry.size.max(0)).sum();
    let largest = members
        .iter()
        .map(|entry| entry.size.max(0))
        .max()
        .unwrap_or(0);
    (total - largest).max(0)
}

fn sanitize_id(value: &str) -> String {
    value
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(40)
        .collect()
}

/// Strip extension, case, digits and common version words so "Contract v2
/// final.pdf" and "contract (1).docx" land in the same bucket.
/// How many members one version group returns. The card shows the count; the
/// list itself stays short enough to render.
const VERSION_GROUP_MAX: usize = 60;

/// OS litter by name alone, so an index built before the scan filter existed
/// still produces clean groups.
fn is_litter_name(name: &str) -> bool {
    let lowered = name.to_ascii_lowercase();
    LITTER_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
        || SKIP_FILES.contains(&lowered.as_str())
}

fn normalize_name(name: &str) -> String {
    let stem = name.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(name);
    let mut cleaned = String::with_capacity(stem.len());
    for ch in stem.to_lowercase().chars() {
        if ch.is_alphanumeric() {
            cleaned.push(ch);
        } else {
            cleaned.push(' ');
        }
    }
    cleaned
        .split_whitespace()
        .filter(|token| {
            !matches!(
                *token,
                "v" | "ver" | "version" | "final" | "copy" | "draft" | "new" | "old" | "نسخه"
            ) && !token.chars().all(|c| c.is_numeric())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Second phase of a scan: hash every indexed file that does not have one yet.
/// Resumable — an interrupted pass simply picks up where it stopped.
async fn hash_pass(
    db: &Arc<crate::persist::Database>,
    jobs: &Arc<std::sync::RwLock<HashMap<String, ScanJob>>>,
    job_id: &str,
) -> anyhow::Result<()> {
    let mut hashed = 0u64;
    loop {
        let pending = db.pending_hash_count().await?;
        update_job(jobs, job_id, |job| job.pending = pending as u64);
        if pending == 0 {
            break;
        }

        let batch = db.entries_needing_hash(1024).await?;
        if batch.is_empty() {
            break;
        }

        let computed = tokio::task::spawn_blocking(move || {
            hashing_pool().install(|| {
                batch
                    .par_iter()
                    .map(|entry| (entry.id.clone(), hash_file(Path::new(&entry.path)).ok()))
                    .collect::<Vec<_>>()
            })
        })
        .await?;

        let mut pairs = Vec::with_capacity(computed.len());
        let mut failed = Vec::new();
        for (id, hash) in computed {
            match hash {
                Some(hash) => pairs.push((id, hash)),
                None => failed.push(id),
            }
        }

        hashed += pairs.len() as u64;
        db.set_hashes(&pairs).await?;
        db.mark_hash_errors(&failed).await?;
        update_job(jobs, job_id, |job| {
            job.hashed = hashed;
            job.current = pairs.last().map(|(id, _)| id.clone()).unwrap_or_default();
        });
    }
    Ok(())
}

fn update_job(
    jobs: &Arc<std::sync::RwLock<HashMap<String, ScanJob>>>,
    id: &str,
    change: impl FnOnce(&mut ScanJob),
) {
    if let Some(job) = jobs.write().expect("jobs lock").get_mut(id) {
        change(job);
    }
}

/// Whether a discovered path is tooling or OS litter rather than a document.
///
/// The walker applies this while descending; the Everything source has to
/// apply it after the fact, and the index is purged with the same rule so an
/// earlier scan cannot leave the two sources disagreeing.
pub(crate) fn is_skipped(path: &str, name: &str) -> bool {
    if is_litter_name(name) {
        return true;
    }
    path.split(['\\', '/'])
        .any(|part| SKIP_DIRS.contains(&part.to_ascii_lowercase().as_str()))
}

/// Stream the same `FsEntry` batches as `walk`, but sourced from Everything's
/// master-file-table index instead of a directory traversal.
fn enumerate_with_everything(
    roots: &[String],
    excludes: &[String],
    jobs: &Arc<std::sync::RwLock<HashMap<String, ScanJob>>>,
    job_id: &str,
    tx: tokio::sync::mpsc::UnboundedSender<Vec<FsEntry>>,
    known: HashMap<String, (i64, i64, Option<String>)>,
) -> anyhow::Result<u64> {
    let mut scanned = 0u64;
    let walk_tx = tx.clone();

    let result = crate::everything::enumerate(roots, |mut batch| {
        // Everything reports every file it knows about, including tooling
        // folders the walker prunes while descending. Filtering here keeps the
        // two sources producing the same catalogue.
        batch.retain(|entry| {
            !is_skipped(&entry.path, &entry.name)
                && !crate::scope::is_excluded(excludes, &entry.path)
        });
        for entry in &mut batch {
            entry.hash = known
                .get(&entry.path)
                .filter(|(size, modified, _)| *size == entry.size && *modified == entry.modified_at)
                .and_then(|(_, _, hash)| hash.clone());
        }

        scanned += batch.len() as u64;
        let current = batch
            .last()
            .map(|entry| entry.path.clone())
            .unwrap_or_default();
        update_job(jobs, job_id, |job| {
            job.scanned = scanned;
            job.current = current;
        });
        tx.send(batch).is_ok()
    });

    match result {
        Ok(outcome) => {
            let mut errors = outcome.skipped;
            if !outcome.uncovered.is_empty() {
                tracing::warn!(
                    roots = ?outcome.uncovered,
                    "Everything does not index these volumes; walking them directly"
                );
                errors += walk(&outcome.uncovered, excludes, jobs, job_id, walk_tx, known)?;
            }
            Ok(errors)
        }
        Err(error) => Err(anyhow::anyhow!(error)),
    }
}

/// Walk the roots, streaming indexable files to the writer in batches. Runs on
/// a blocking thread. Returns the number of unreadable entries.
fn walk(
    roots: &[String],
    excludes: &[String],
    jobs: &Arc<std::sync::RwLock<HashMap<String, ScanJob>>>,
    job_id: &str,
    tx: tokio::sync::mpsc::UnboundedSender<Vec<FsEntry>>,
    known: HashMap<String, (i64, i64, Option<String>)>,
) -> anyhow::Result<u64> {
    let mut batch: Vec<FsEntry> = Vec::with_capacity(BATCH_SIZE);
    let mut errors = 0u64;
    let mut scanned = 0u64;

    let flush = |batch: &mut Vec<FsEntry>| -> anyhow::Result<()> {
        if batch.is_empty() {
            return Ok(());
        }
        let ready = std::mem::replace(batch, Vec::with_capacity(BATCH_SIZE));
        tx.send(ready)
            .map_err(|_| anyhow::anyhow!("index writer stopped"))
    };

    for root in roots {
        let walker = walkdir::WalkDir::new(root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| {
                if !entry.file_type().is_dir() {
                    return true;
                }
                let name = entry.file_name().to_string_lossy().to_lowercase();
                if SKIP_DIRS.contains(&name.as_str()) {
                    return false;
                }
                // Excluded folders are pruned while descending, so their files
                // never reach the batch.
                !crate::scope::is_excluded(excludes, &entry.path().to_string_lossy())
            });

        for item in walker {
            let entry = match item {
                Ok(entry) => entry,
                Err(_) => {
                    errors += 1;
                    continue;
                }
            };
            if !entry.file_type().is_file() {
                continue;
            }

            let name = entry.file_name().to_string_lossy().to_string();
            let lowered = name.to_lowercase();
            if LITTER_PREFIXES
                .iter()
                .any(|prefix| name.starts_with(prefix))
                || SKIP_FILES.contains(&lowered.as_str())
            {
                continue;
            }

            let metadata = match entry.metadata() {
                Ok(metadata) => metadata,
                Err(_) => {
                    errors += 1;
                    continue;
                }
            };

            let path = entry.path().to_string_lossy().to_string();
            let ext = entry
                .path()
                .extension()
                .map(|ext| ext.to_string_lossy().to_lowercase())
                .unwrap_or_default();

            let size = metadata.len();
            let modified_at = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|duration| duration.as_secs() as i64)
                .unwrap_or(0);

            let known_hash = known
                .get(&path)
                .filter(|(known_size, known_modified, _)| {
                    *known_size == size as i64 && *known_modified == modified_at
                })
                .and_then(|(_, _, hash)| hash.clone());

            batch.push(FsEntry {
                id: uuid::Uuid::new_v4().to_string(),
                path,
                name,
                ext,
                size: size as i64,
                modified_at,
                hash: known_hash,
                state: "discovered".into(),
            });

            scanned += 1;
            if batch.len() >= BATCH_SIZE {
                let current = batch
                    .last()
                    .map(|entry| entry.path.clone())
                    .unwrap_or_default();
                flush(&mut batch)?;
                update_job(jobs, job_id, |job| {
                    job.scanned = scanned;
                    job.current = current;
                });
            }
        }
    }

    flush(&mut batch)?;
    update_job(jobs, job_id, |job| {
        job.scanned = scanned;
        job.current.clear();
    });
    Ok(errors)
}

/// Small dedicated pool: hashing is disk-bound, and a desktop app must not
/// saturate the machine while it indexes in the background.
fn hashing_pool() -> &'static rayon::ThreadPool {
    static POOL: std::sync::OnceLock<rayon::ThreadPool> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(3)
            .thread_name(|index| format!("resa-dms-hash-{index}"))
            .build()
            .expect("failed to build the hashing pool")
    })
}

fn hash_file(path: &Path) -> anyhow::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}
