//! Index source backed by voidtools **Everything**.
//!
//! Everything keeps a live index of the local NTFS volumes by reading the
//! master file table, so it answers "what files exist?" in milliseconds instead
//! of walking directories. `Everything64.dll` is only the *client* half of that:
//! the index itself is built by `Everything.exe`.
//!
//! Both halves ship in `resources/everything/` (see `scripts/fetch-everything.ps1`),
//! so an install works on a machine that has never had Everything: when nothing
//! answers over IPC at startup, [`ensure_engine`] starts the bundled copy in the
//! background with its own settings and database under the app data folder,
//! seeded to index every local fixed volume **except `C:`**. The engine inherits
//! RESA_DMS' elevation — the app itself asks Windows for administrator rights in
//! its manifest — and those rights are what make the index live instead of a
//! stale snapshot. Our own walker still covers everything when no engine is
//! available at all.
//!
//! The DLL is looked up in this order:
//!   1. `RESA_DMS_EVERYTHING_DLL`
//!   2. `Everything64.dll` next to the running executable, or in `everything/`
//!      or `resources/everything/`
//!   3. `%ProgramFiles%\Everything\Everything64.dll`
//!   4. `%ProgramFiles(x86)%\Everything\Everything64.dll`

/// Availability of the optional Everything source, for the API and the UI.
#[derive(Debug, Clone, serde::Serialize)]
pub struct EverythingStatus {
    pub available: bool,
    pub dll: Option<String>,
    /// The engine executable found on this machine, bundled or installed.
    pub engine: Option<String>,
    pub detail: String,
    /// The Everything instance is privileged, so its index tracks disk changes.
    pub live: bool,
    pub admin: Option<bool>,
    pub db_loaded: Option<bool>,
    pub total_items: Option<u64>,
    pub version: Option<String>,
}

/// Outcome of [`ensure_engine`].
#[derive(Debug, Clone)]
pub struct EngineReport {
    /// RESA_DMS had to start the engine itself.
    pub started: bool,
    /// An engine is answering and its database is loaded.
    pub ready: bool,
    /// Short human-readable summary, for the log.
    pub detail: String,
}

/// What one Everything pass managed to cover.
pub struct Enumeration {
    /// Results Everything listed but that could not be read back.
    pub skipped: u64,
    /// Roots Everything cannot see (it does not index that volume); the caller
    /// walks them directly instead.
    pub uncovered: Vec<String>,
}

/// The seeded first-run settings file: `(volume GUID, drive letter, indexed)`.
///
/// Everything stores the volume list as parallel quoted lists, so every list
/// gets exactly one entry per row and backslashes are escaped the way
/// Everything writes them itself (a GUID is stored as
/// `"\\\\?\\Volume{…}"`). Written once, on first use: after that Everything
/// owns the file and rewrites it on every exit.
#[cfg(any(windows, test))]
fn seed_text(rows: &[(String, String, bool)]) -> String {
    let quote = |value: String| format!("\"{}\"", value.replace('\\', "\\\\"));
    let quoted = |pick: fn(&(String, String, bool)) -> String| {
        rows.iter()
            .map(|row| quote(pick(row)))
            .collect::<Vec<_>>()
            .join(",")
    };
    let flags = |pick: fn(&(String, String, bool)) -> bool| {
        rows.iter()
            .map(|row| if pick(row) { "1" } else { "0" })
            .collect::<Vec<_>>()
            .join(",")
    };

    let guids = quoted(|row| row.0.clone());
    let paths = quoted(|row| row.1.clone());
    let drivers = quoted(|_| String::new());
    let includes = flags(|row| row.2);
    let recent_changes = flags(|_| false);

    format!(
        "[Everything]\r\n\
         run_as_admin=1\r\n\
         show_tray_icon=0\r\n\
         minimize_to_tray=0\r\n\
         auto_include_fixed_volumes=1\r\n\
         ntfs_volume_guids={guids}\r\n\
         ntfs_volume_paths={paths}\r\n\
         ntfs_volume_roots={drivers}\r\n\
         ntfs_volume_includes={includes}\r\n\
         ntfs_volume_load_recent_changes={recent_changes}\r\n\
         ntfs_volume_include_onlys={drivers}\r\n\
         ntfs_volume_monitors={includes}\r\n"
    )
}

#[cfg(windows)]
pub use imp::{ensure_engine, enumerate, status};

#[cfg(not(windows))]
pub use stub::{ensure_engine, enumerate, status};

#[cfg(not(windows))]
mod stub {
    use super::{EngineReport, Enumeration, EverythingStatus};
    use crate::persist::FsEntry;

    pub fn status() -> EverythingStatus {
        EverythingStatus {
            available: false,
            dll: None,
            engine: None,
            detail: "Everything is Windows-only".to_string(),
            live: false,
            admin: None,
            db_loaded: None,
            total_items: None,
            version: None,
        }
    }

    pub fn ensure_engine() -> EngineReport {
        EngineReport {
            started: false,
            ready: false,
            detail: "Everything is Windows-only".to_string(),
        }
    }

    pub fn enumerate(
        roots: &[String],
        _on_batch: impl FnMut(Vec<FsEntry>) -> bool,
    ) -> Result<Enumeration, String> {
        let _ = roots;
        Err("Everything is Windows-only".to_string())
    }
}

#[cfg(windows)]
mod imp {
    use std::ffi::{OsStr, c_int};
    use std::os::windows::ffi::OsStrExt as _;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    use super::{EngineReport, Enumeration, EverythingStatus, seed_text};
    use crate::persist::FsEntry;

    /// `EVERYTHING_REQUEST_*` bit flags from `Everything.h`.
    const REQUEST_FULL_PATH_AND_FILE_NAME: u32 = 0x0000_0004;
    const REQUEST_SIZE: u32 = 0x0000_0010;
    const REQUEST_DATE_MODIFIED: u32 = 0x0000_0040;

    /// Results asked for per round trip.
    const PAGE_SIZE: u32 = 200_000;

    /// How long to wait for a freshly started engine. The first start has to
    /// read every NTFS master file table before it can answer at all; after
    /// that the saved database loads in well under a second.
    const ENGINE_START_TIMEOUT: Duration = Duration::from_secs(90);
    const ENGINE_POLL: Duration = Duration::from_millis(500);
    /// Grace before a started engine that has already exited counts as failed,
    /// which also covers Everything re-launching itself elevated.
    const ENGINE_GONE_GRACE: Duration = Duration::from_secs(15);

    /// Everything's errors: 2 is `EVERYTHING_ERROR_IPC`.
    const ERROR_IPC: u32 = 2;

    struct EverythingApi {
        _library: libloading::Library,
        set_search_w: unsafe extern "C" fn(*const u16),
        set_match_path: unsafe extern "C" fn(c_int),
        set_match_case: unsafe extern "C" fn(c_int),
        set_request_flags: unsafe extern "C" fn(u32),
        set_max: unsafe extern "C" fn(u32),
        set_offset: unsafe extern "C" fn(u32),
        query_w: unsafe extern "C" fn(c_int) -> c_int,
        get_num_results: unsafe extern "C" fn() -> u32,
        is_file_result: unsafe extern "C" fn(u32) -> c_int,
        get_result_full_path_name_w: unsafe extern "C" fn(u32, *mut u16, u32) -> u32,
        get_result_size: unsafe extern "C" fn(u32, *mut i64) -> c_int,
        get_result_date_modified: unsafe extern "C" fn(u32, *mut u64) -> c_int,
        get_last_error: unsafe extern "C" fn() -> u32,
        reset: unsafe extern "C" fn(),
        // Optional: present in the current SDK, absent from very old DLLs.
        is_admin: Option<unsafe extern "C" fn() -> c_int>,
        is_db_loaded: Option<unsafe extern "C" fn() -> c_int>,
        get_tot_results: Option<unsafe extern "C" fn() -> u32>,
        get_major_version: Option<unsafe extern "C" fn() -> u32>,
        get_minor_version: Option<unsafe extern "C" fn() -> u32>,
        get_build_number: Option<unsafe extern "C" fn() -> u32>,
    }

    // The SDK talks to a single global Everything instance over IPC, so calls
    // are serialized by `IPC_LOCK` below; the handle itself is just a DLL.
    unsafe impl Send for EverythingApi {}
    unsafe impl Sync for EverythingApi {}

    static API: OnceLock<Result<EverythingApi, String>> = OnceLock::new();
    static IPC_LOCK: Mutex<()> = Mutex::new(());
    /// Last known engine state, with the moment it was read.
    static SNAPSHOT: Mutex<Option<(Instant, EverythingStatus)>> = Mutex::new(None);
    static REFRESH_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
    /// How long a snapshot counts as current.
    const SNAPSHOT_FRESH: Duration = Duration::from_secs(2);

    /// The last known state of the engine, refreshed off the caller's thread.
    ///
    /// The SDK talks to Everything with a synchronous window message, and a
    /// freshly started engine that is still reading master file tables can leave
    /// that message waiting for a minute. An HTTP handler must not wait with it,
    /// so this returns the snapshot and at most *schedules* a refresh; the one
    /// blocking call lives on its own thread.
    pub fn status() -> EverythingStatus {
        let cached = SNAPSHOT.lock().ok().and_then(|guard| guard.clone());
        match cached {
            Some((at, snapshot)) if at.elapsed() < SNAPSHOT_FRESH => snapshot,
            Some((_, snapshot)) => {
                schedule_refresh();
                snapshot
            }
            None => {
                schedule_refresh();
                EverythingStatus {
                    available: false,
                    dll: None,
                    engine: engine_path_string(),
                    detail: "وضعیت ایندکس Everything هنوز خوانده نشده است".to_string(),
                    live: false,
                    admin: None,
                    db_loaded: None,
                    total_items: None,
                    version: None,
                }
            }
        }
    }

    /// Read the engine state now, on this thread, and publish it. Only the
    /// startup handshake — which has to wait for the engine anyway — calls this
    /// directly.
    fn refresh_now() -> EverythingStatus {
        let snapshot = probe();
        publish(snapshot.clone());
        snapshot
    }

    fn publish(snapshot: EverythingStatus) {
        if let Ok(mut guard) = SNAPSHOT.lock() {
            *guard = Some((Instant::now(), snapshot));
        }
    }

    /// Refresh the snapshot on a thread of its own, unless one is already busy.
    fn schedule_refresh() {
        if REFRESH_IN_FLIGHT.swap(true, Ordering::SeqCst) {
            return;
        }
        std::thread::spawn(|| {
            publish(probe());
            REFRESH_IN_FLIGHT.store(false, Ordering::SeqCst);
        });
    }

    /// The blocking read of the engine state.
    fn probe() -> EverythingStatus {
        match load_api() {
            Err(detail) => EverythingStatus {
                available: false,
                dll: None,
                engine: engine_path_string(),
                detail: detail.clone(),
                live: false,
                admin: None,
                db_loaded: None,
                total_items: None,
                version: None,
            },
            Ok(api) => {
                let _guard = IPC_LOCK.lock().expect("everything lock");
                let (reachable, total, db_loaded, last_error) = unsafe {
                    (api.set_search_w)(wide("").as_ptr());
                    (api.set_match_path)(0);
                    (api.set_request_flags)(REQUEST_FULL_PATH_AND_FILE_NAME);
                    (api.set_max)(1);
                    (api.set_offset)(0);
                    let ok = (api.query_w)(1) != 0;
                    let last_error = if ok { 0 } else { (api.get_last_error)() };
                    let total = api.get_tot_results.map(|total| total() as u64);
                    let db_loaded = api.is_db_loaded.map(|loaded| loaded() != 0);
                    (api.reset)();
                    (ok, total, db_loaded, last_error)
                };
                let admin = api.is_admin.map(|is_admin| unsafe { is_admin() } != 0);
                let version = match (
                    api.get_major_version,
                    api.get_minor_version,
                    api.get_build_number,
                ) {
                    (Some(major), Some(minor), Some(build)) => Some(format!(
                        "{}.{}.{}",
                        unsafe { major() },
                        unsafe { minor() },
                        unsafe { build() }
                    )),
                    _ => None,
                };

                // A live index follows the NTFS change journal, which needs
                // administrative rights: either the client itself runs elevated
                // or its background service reads the volumes for it. A
                // standard-user client without the service still answers over
                // IPC, but with a database that holds nothing.
                let live = match (admin, db_loaded, total) {
                    (Some(true), _, _) => true,
                    (_, Some(true), Some(count)) => count > 0,
                    _ => true,
                };
                EverythingStatus {
                    available: reachable,
                    dll: Some(dll_path_string(api)),
                    engine: engine_path_string(),
                    detail: if !reachable {
                        if last_error == ERROR_IPC {
                            "کتابخانه را داریم، ولی هیچ موتور Everything پاسخ نمی‌دهد".to_string()
                        } else {
                            format!("Everything پاسخ نداد (کد {last_error})")
                        }
                    } else if live {
                        format!(
                            "Everything{} در دسترس است (ایندکس زنده)",
                            version
                                .as_ref()
                                .map(|version| format!(" نسخه {version}"))
                                .unwrap_or_default()
                        )
                    } else {
                        "Everything بدون دسترسی مدیر اجرا شده است؛ ایندکس زنده نیست و \
                         فایل‌های تازه ممکن است دیده نشوند"
                            .to_string()
                    },
                    live,
                    admin,
                    db_loaded,
                    total_items: total,
                    version,
                }
            }
        }
    }

    fn dll_path_string(_api: &EverythingApi) -> String {
        dll_candidates()
            .into_iter()
            .find(|path| path.exists())
            .map(|path| path.to_string_lossy().to_string())
            .unwrap_or_default()
    }

    fn dll_candidates() -> Vec<PathBuf> {
        let mut candidates = Vec::new();

        if let Some(explicit) = std::env::var_os("RESA_DMS_EVERYTHING_DLL") {
            candidates.push(PathBuf::from(explicit));
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            candidates.push(dir.join("Everything64.dll"));
            candidates.push(dir.join("everything").join("Everything64.dll"));
            candidates.push(dir.join("resources").join("Everything64.dll"));
            candidates.push(
                dir.join("resources")
                    .join("everything")
                    .join("Everything64.dll"),
            );
            // Development and portable layouts keep the SDK in the project's
            // `resources/` folder, a few levels above `target/debug`.
            let mut ancestor = dir.parent();
            for _ in 0..5 {
                let Some(current) = ancestor else { break };
                candidates.push(current.join("resources").join("Everything64.dll"));
                candidates.push(
                    current
                        .join("resources")
                        .join("everything")
                        .join("Everything64.dll"),
                );
                ancestor = current.parent();
            }
        }
        if let Ok(cwd) = std::env::current_dir() {
            candidates.push(cwd.join("resources").join("Everything64.dll"));
            candidates.push(
                cwd.join("resources")
                    .join("everything")
                    .join("Everything64.dll"),
            );
        }
        for key in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
            if let Some(root) = std::env::var_os(key) {
                candidates.push(
                    PathBuf::from(root)
                        .join("Everything")
                        .join("Everything64.dll"),
                );
            }
        }
        candidates
    }

    /// `Everything.exe` paired with a flag that says whether it is the copy
    /// RESA_DMS shipped, because only our own copy gets our settings, our
    /// database and our volume list. A copy the user installed keeps whatever
    /// it was configured with.
    fn engine_exe() -> Option<(PathBuf, bool)> {
        let mut bundled = Vec::new();

        if let Some(explicit) = std::env::var_os("RESA_DMS_EVERYTHING_EXE") {
            bundled.push(PathBuf::from(explicit));
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            bundled.push(dir.join("everything").join("Everything.exe"));
            bundled.push(
                dir.join("resources")
                    .join("everything")
                    .join("Everything.exe"),
            );
            let mut ancestor = dir.parent();
            for _ in 0..5 {
                let Some(current) = ancestor else { break };
                bundled.push(
                    current
                        .join("resources")
                        .join("everything")
                        .join("Everything.exe"),
                );
                ancestor = current.parent();
            }
        }
        if let Ok(cwd) = std::env::current_dir() {
            bundled.push(
                cwd.join("resources")
                    .join("everything")
                    .join("Everything.exe"),
            );
        }
        if let Some(path) = bundled.into_iter().find(|path| path.exists()) {
            return Some((path, true));
        }

        // Nothing bundled: fall back to an Everything the user installed, so a
        // developer checkout without the fetched binaries still gets an index.
        for key in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
            if let Some(root) = std::env::var_os(key) {
                let path = PathBuf::from(root)
                    .join("Everything")
                    .join("Everything.exe");
                if path.exists() {
                    return Some((path, false));
                }
            }
        }
        None
    }

    fn engine_path_string() -> Option<String> {
        engine_exe()
            .map(|(path, bundled)| {
                // Report the copy that actually runs, without staging anything
                // on the status path.
                if bundled {
                    let staged = engine_settings().join("Everything.exe");
                    if staged.exists() { staged } else { path }
                } else {
                    path
                }
            })
            .map(|path| path.to_string_lossy().to_string())
    }

    /// Where the bundled engine keeps `Everything.ini` and `Everything.db`:
    /// beside the catalogue, so the whole installation stays in one folder that
    /// an uninstall can remove (`data/everything` in development,
    /// `%LOCALAPPDATA%\RESA_DMS\data\everything` when installed).
    fn engine_settings() -> PathBuf {
        std::env::var_os("RESA_DMS_DATABASE_URL")
            .map(PathBuf::from)
            .and_then(|path| path.parent().map(|folder| folder.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("./data"))
            .join("everything")
    }

    /// Run our own engine from a copy inside the data folder.
    ///
    /// The files we ship stay read-only: an installed app under
    /// `Program Files` may not be writable, and on a development machine the
    /// running engine would otherwise lock `resources/everything/Everything.exe`
    /// against the next `cargo build`.
    fn stage_engine(exe: &Path) -> PathBuf {
        let folder = engine_settings();
        let staged = folder.join("Everything.exe");
        if exe.starts_with(&folder) {
            return exe.to_path_buf();
        }
        if let Err(error) = std::fs::create_dir_all(&folder) {
            tracing::warn!(%error, "cannot create the Everything engine folder");
            return exe.to_path_buf();
        }

        for name in ["Everything.exe", "Everything.lng"] {
            let from = exe.with_file_name(name);
            if !from.exists() {
                continue;
            }
            let to = folder.join(name);
            let outdated = match (std::fs::metadata(&from), std::fs::metadata(&to)) {
                (Ok(next), Ok(current)) => next.len() != current.len(),
                (Ok(_), Err(_)) => true,
                _ => false,
            };
            if !outdated {
                continue;
            }
            if let Err(error) = std::fs::copy(&from, &to) {
                // A previous copy may still be running: that one works fine.
                tracing::warn!(%error, ?from, ?to, "cannot refresh the staged Everything engine");
            }
        }

        if staged.exists() {
            staged
        } else {
            exe.to_path_buf()
        }
    }

    /// Make sure an Everything engine is answering.
    ///
    /// Called once at startup, off the UI path. When an instance already
    /// answers — the user's own, or one we started earlier — nothing changes.
    /// Otherwise the bundled engine is started in the background and this waits
    /// for its database to load, because the first start has to read every
    /// master file table before it can answer a query.
    pub fn ensure_engine() -> EngineReport {
        let current = refresh_now();
        if current.available {
            return EngineReport {
                started: false,
                ready: current.db_loaded.unwrap_or(true),
                detail: current.detail,
            };
        }

        let Some((exe, bundled)) = engine_exe() else {
            return EngineReport {
                started: false,
                ready: false,
                detail: "هیچ نسخه‌ای از Everything روی این سیستم پیدا نشد".to_string(),
            };
        };
        // Only our own copy is staged; an engine the user installed runs where
        // it lives, because it was configured there.
        let exe = if bundled { stage_engine(&exe) } else { exe };

        // `-startup` runs Everything in the background, with no search window.
        let mut command = Command::new(&exe);
        command.arg("-startup");
        if let Some(folder) = exe.parent() {
            command.current_dir(folder);
        }
        if bundled {
            let settings = engine_settings();
            if let Err(error) = std::fs::create_dir_all(&settings) {
                tracing::warn!(%error, "cannot create the Everything settings folder");
            }
            let ini = settings.join("Everything.ini");
            if let Err(error) = seed_config(&ini) {
                tracing::warn!(%error, "cannot seed the Everything settings");
            }
            command
                .arg("-config")
                .arg(&ini)
                .arg("-db")
                .arg(settings.join("Everything.db"));
        }
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // Everything is a GUI app: never give it a console window.
        {
            use std::os::windows::process::CommandExt as _;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = match command.spawn() {
            Ok(child) => {
                tracing::info!(
                    engine = %exe.display(),
                    bundled,
                    pid = child.id(),
                    "started the Everything index engine"
                );
                child
            }
            Err(error) => {
                return EngineReport {
                    started: false,
                    ready: false,
                    detail: format!("اجرای Everything ناموفق بود: {error}"),
                };
            }
        };

        let started = Instant::now();
        let deadline = started + ENGINE_START_TIMEOUT;
        loop {
            let now = refresh_now();
            if now.available && now.db_loaded.unwrap_or(false) {
                tracing::info!(detail = %now.detail, "Everything index is ready");
                return EngineReport {
                    started: true,
                    ready: true,
                    detail: now.detail,
                };
            }
            // A process that has gone away without anything answering is not
            // coming back: do not make a walker scan wait a minute for it.
            // Everything also exits by itself when it re-launches elevated
            // (`run_as_admin`), so only give up after a grace period.
            if started.elapsed() > ENGINE_GONE_GRACE
                && !now.available
                && matches!(child.try_wait(), Ok(Some(_)))
            {
                return EngineReport {
                    started: true,
                    ready: false,
                    detail: "Everything بلافاصله بسته شد و ایندکسی هم بالا نیامد".to_string(),
                };
            }
            if Instant::now() >= deadline {
                return EngineReport {
                    started: true,
                    ready: false,
                    detail: "Everything اجرا شد ولی ایندکسش در زمان انتظار آماده نشد".to_string(),
                };
            }
            std::thread::sleep(ENGINE_POLL);
        }
    }

    /// First-run settings for the bundled engine, written only when the file is
    /// missing — after that Everything owns it and rewrites it on every exit.
    ///
    /// The volume rows are what keep `C:` out of the index: the system drive
    /// would only cost a master-file-table read and a few million rows that
    /// RESA_DMS never imports (its own roots are `D:`–`Z:`).
    fn seed_config(ini: &Path) -> Result<(), String> {
        if ini.exists() {
            return Ok(());
        }

        let mut rows: Vec<(String, String, bool)> = Vec::new();
        if let Some(guid) = volume_guid("C:\\") {
            rows.push((guid, "C:".to_string(), false));
        }
        for root in crate::user_drives() {
            let Some(guid) = volume_guid(&root) else {
                continue;
            };
            rows.push((guid, root.trim_end_matches(['\\', '/']).to_string(), true));
        }
        if rows.is_empty() {
            return Err("no local volume could be resolved".to_string());
        }

        std::fs::write(ini, seed_text(&rows)).map_err(|error| error.to_string())
    }

    /// `\\?\Volume{…}` for a `D:\` style mount point, as Everything records it.
    fn volume_guid(root: &str) -> Option<String> {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetVolumeNameForVolumeMountPointW(
                mount_point: *const u16,
                volume_name: *mut u16,
                buffer_length: u32,
            ) -> i32;
        }

        let mut buffer = [0u16; 64];
        let mount = wide(root);
        let found = unsafe {
            GetVolumeNameForVolumeMountPointW(
                mount.as_ptr(),
                buffer.as_mut_ptr(),
                buffer.len() as u32,
            )
        };
        if found == 0 {
            return None;
        }
        let end = buffer
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(buffer.len());
        let name = String::from_utf16(&buffer[..end]).ok()?;
        Some(name.trim_end_matches('\\').to_string())
    }

    fn load_api() -> Result<&'static EverythingApi, String> {
        API.get_or_init(|| {
            let Some(path) = dll_candidates().into_iter().find(|path| path.exists()) else {
                return Err("Everything64.dll روی این سیستم پیدا نشد".to_string());
            };
            unsafe { load_library(&path) }.map_err(|error| format!("{error}"))
        })
        .as_ref()
        .map_err(|error| error.clone())
    }

    unsafe fn load_library(path: &Path) -> Result<EverythingApi, libloading::Error> {
        unsafe {
            let library = libloading::Library::new(path)?;

            macro_rules! symbol {
                ($name:literal, $ty:ty) => {
                    *library.get::<$ty>(concat!($name, "\0").as_bytes())?
                };
            }

            let api = EverythingApi {
                set_search_w: symbol!("Everything_SetSearchW", unsafe extern "C" fn(*const u16)),
                set_match_path: symbol!("Everything_SetMatchPath", unsafe extern "C" fn(c_int)),
                set_match_case: symbol!("Everything_SetMatchCase", unsafe extern "C" fn(c_int)),
                set_request_flags: symbol!("Everything_SetRequestFlags", unsafe extern "C" fn(u32)),
                set_max: symbol!("Everything_SetMax", unsafe extern "C" fn(u32)),
                set_offset: symbol!("Everything_SetOffset", unsafe extern "C" fn(u32)),
                query_w: symbol!("Everything_QueryW", unsafe extern "C" fn(c_int) -> c_int),
                get_num_results: symbol!("Everything_GetNumResults", unsafe extern "C" fn() -> u32),
                is_file_result: symbol!(
                    "Everything_IsFileResult",
                    unsafe extern "C" fn(u32) -> c_int
                ),
                get_result_full_path_name_w: symbol!(
                    "Everything_GetResultFullPathNameW",
                    unsafe extern "C" fn(u32, *mut u16, u32) -> u32
                ),
                get_result_size: symbol!(
                    "Everything_GetResultSize",
                    unsafe extern "C" fn(u32, *mut i64) -> c_int
                ),
                get_result_date_modified: symbol!(
                    "Everything_GetResultDateModified",
                    unsafe extern "C" fn(u32, *mut u64) -> c_int
                ),
                get_last_error: symbol!("Everything_GetLastError", unsafe extern "C" fn() -> u32),
                reset: symbol!("Everything_Reset", unsafe extern "C" fn()),
                // Optional so an older DLL still loads: these are only used for
                // the status readout, never for enumeration.
                is_admin: library
                    .get::<unsafe extern "C" fn() -> c_int>(b"Everything_IsAdmin\0")
                    .ok()
                    .map(|symbol| *symbol),
                is_db_loaded: library
                    .get::<unsafe extern "C" fn() -> c_int>(b"Everything_IsDBLoaded\0")
                    .ok()
                    .map(|symbol| *symbol),
                get_tot_results: library
                    .get::<unsafe extern "C" fn() -> u32>(b"Everything_GetTotResults\0")
                    .ok()
                    .map(|symbol| *symbol),
                get_major_version: library
                    .get::<unsafe extern "C" fn() -> u32>(b"Everything_GetMajorVersion\0")
                    .ok()
                    .map(|symbol| *symbol),
                get_minor_version: library
                    .get::<unsafe extern "C" fn() -> u32>(b"Everything_GetMinorVersion\0")
                    .ok()
                    .map(|symbol| *symbol),
                get_build_number: library
                    .get::<unsafe extern "C" fn() -> u32>(b"Everything_GetBuildNumber\0")
                    .ok()
                    .map(|symbol| *symbol),
                _library: library,
            };
            Ok(api)
        }
    }

    /// Enumerate every file Everything knows about whose path starts with one
    /// of `roots`. Filtering happens here in Rust on top of a per-root query,
    /// so no query-syntax subtlety can silently drop files.
    pub fn enumerate(
        roots: &[String],
        mut on_batch: impl FnMut(Vec<FsEntry>) -> bool,
    ) -> Result<Enumeration, String> {
        let api = load_api()?;
        let _guard = IPC_LOCK.lock().expect("everything lock");

        let prefixes: Vec<String> = roots.iter().map(|root| normalize_root(root)).collect();
        let mut skipped: u64 = 0;
        let mut uncovered: Vec<String> = Vec::new();

        for root in roots {
            // Asking Everything for one subtree keeps the client-side cost
            // proportional to the folder being scanned. Reading the whole index
            // instead costs four IPC round trips per result, which dominates
            // everything else on a multi-million file index.
            let matched = page(
                api,
                &quoted_search_term(root),
                &prefixes,
                &mut on_batch,
                &mut skipped,
            )?;

            if matched == 0 && Path::new(root).exists() {
                // A root Everything cannot see — a volume it does not index
                // (removable or network media), a stale index, or a search
                // string it interprets differently than we expect. Paging the
                // whole index here would mean four IPC round trips per result
                // across millions of files, so the root is handed back to the
                // caller to walk directly instead.
                uncovered.push(root.clone());
            }
        }

        Ok(Enumeration { skipped, uncovered })
    }

    /// Page one Everything query, streaming matches for `prefixes` in batches.
    /// Returns how many matching files were yielded.
    fn page(
        api: &EverythingApi,
        search: &str,
        prefixes: &[String],
        on_batch: &mut impl FnMut(Vec<FsEntry>) -> bool,
        skipped: &mut u64,
    ) -> Result<u64, String> {
        let term = wide(search);
        let mut offset: u32 = 0;
        let mut matched: u64 = 0;
        let mut batch: Vec<FsEntry> = Vec::with_capacity(1024);
        let mut stopped = false;

        while !stopped {
            let count = unsafe {
                (api.set_search_w)(term.as_ptr());
                (api.set_match_path)(!search.is_empty() as c_int);
                (api.set_match_case)(0);
                (api.set_request_flags)(
                    REQUEST_FULL_PATH_AND_FILE_NAME | REQUEST_SIZE | REQUEST_DATE_MODIFIED,
                );
                (api.set_max)(PAGE_SIZE);
                (api.set_offset)(offset);
                if (api.query_w)(1) == 0 {
                    let code = (api.get_last_error)();
                    (api.reset)();
                    return Err(if code == ERROR_IPC {
                        "برنامه Everything در حال اجرا نیست".to_string()
                    } else {
                        format!("Everything پرس‌وجو را رد کرد (کد {code})")
                    });
                }
                (api.get_num_results)()
            };

            if count == 0 {
                break;
            }

            for index in 0..count {
                if unsafe { (api.is_file_result)(index) } == 0 {
                    continue;
                }
                let Some(path) = result_path(api, index) else {
                    *skipped += 1;
                    continue;
                };
                if !prefixes
                    .iter()
                    .any(|prefix| starts_with_ignore_case(&path, prefix))
                {
                    continue;
                }

                let size = unsafe {
                    let mut value: i64 = 0;
                    if (api.get_result_size)(index, &mut value) != 0 {
                        value.max(0)
                    } else {
                        0
                    }
                };
                let modified_at = unsafe {
                    let mut filetime: u64 = 0;
                    if (api.get_result_date_modified)(index, &mut filetime) != 0 {
                        filetime_to_unix(filetime)
                    } else {
                        0
                    }
                };

                matched += 1;
                batch.push(entry_from_path(&path, size, modified_at));
                if batch.len() >= 1024 {
                    if !on_batch(std::mem::take(&mut batch)) {
                        stopped = true;
                        break;
                    }
                    batch.reserve(1024);
                }
            }

            if !stopped {
                offset += count;
                if count < PAGE_SIZE {
                    stopped = true;
                }
            }
        }

        unsafe { (api.reset)() };
        if !batch.is_empty() {
            on_batch(batch);
        }
        Ok(matched)
    }

    fn result_path(api: &EverythingApi, index: u32) -> Option<String> {
        let mut buffer = vec![0u16; 32_768];
        let written = unsafe {
            (api.get_result_full_path_name_w)(index, buffer.as_mut_ptr(), buffer.len() as u32)
        };
        if written == 0 {
            return None;
        }
        let end = buffer
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(buffer.len());
        String::from_utf16(&buffer[..end])
            .ok()
            .filter(|path| !path.is_empty())
    }

    fn entry_from_path(path: &str, size: i64, modified_at: i64) -> FsEntry {
        let file_path = Path::new(path);
        let name = file_path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string());
        let ext = file_path
            .extension()
            .map(|ext| ext.to_string_lossy().to_lowercase())
            .unwrap_or_default();

        FsEntry {
            id: uuid::Uuid::new_v4().to_string(),
            path: path.to_string(),
            name,
            ext,
            size,
            modified_at,
            hash: None,
            state: "discovered".into(),
        }
    }

    /// `D:\` keeps its backslash so `D:\Foo` matches but `D:\FooBar` does not
    /// accidentally match a sibling `D:\FooBar` when the root is `D:\Foo`.
    fn normalize_root(root: &str) -> String {
        let trimmed = root.trim();
        let without_separator = trimmed.trim_end_matches(['\\', '/']);
        if without_separator.len() == 2 && without_separator.ends_with(':') {
            return format!("{without_separator}\\");
        }
        without_separator.to_string()
    }

    /// Everything treats a term containing a backslash as a path search, and
    /// quotes turn it into a literal phrase — so folder names that happen to
    /// contain `!`, `|` or `(` cannot change what is asked for. The trailing
    /// separator is dropped: `D:\` would otherwise have to escape the quote.
    fn quoted_search_term(root: &str) -> String {
        let trimmed = root.trim().trim_end_matches(['\\', '/']);
        format!("\"{trimmed}\"")
    }

    fn starts_with_ignore_case(haystack: &str, needle: &str) -> bool {
        haystack
            .get(..needle.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(needle))
    }

    fn wide(value: &str) -> Vec<u16> {
        OsStr::new(value)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<u16>>()
    }

    /// Windows FILETIME (100 ns ticks since 1601) → Unix seconds.
    fn filetime_to_unix(filetime: u64) -> i64 {
        const WINDOWS_TO_UNIX_SECONDS: i64 = 11_644_473_600;
        (filetime / 10_000_000) as i64 - WINDOWS_TO_UNIX_SECONDS
    }
}

#[cfg(test)]
mod tests {
    use super::seed_text;

    /// The seeded settings have to line up exactly with what Everything writes
    /// itself: one entry per volume in every parallel list, GUIDs escaped as
    /// `"\\\\?\\Volume{…}"`, `C:` present but disabled, and the volumes we do
    /// want both indexed and monitored.
    #[test]
    fn seed_config_lists_volumes_the_way_everything_does() {
        let rows = vec![
            ("\\\\?\\Volume{aaa}".to_string(), "C:".to_string(), false),
            ("\\\\?\\Volume{bbb}".to_string(), "D:".to_string(), true),
        ];

        let text = seed_text(&rows);

        assert!(text.starts_with("[Everything]\r\n"), "{text}");
        assert!(text.contains("run_as_admin=1\r\n"), "{text}");
        assert!(text.contains("show_tray_icon=0\r\n"), "{text}");
        assert!(
            text.contains(
                "ntfs_volume_guids=\"\\\\\\\\?\\\\Volume{aaa}\",\"\\\\\\\\?\\\\Volume{bbb}\"\r\n"
            ),
            "{text}"
        );
        assert!(
            text.contains("ntfs_volume_paths=\"C:\",\"D:\"\r\n"),
            "{text}"
        );
        assert!(text.contains("ntfs_volume_includes=0,1\r\n"), "{text}");
        assert!(text.contains("ntfs_volume_monitors=0,1\r\n"), "{text}");
        assert!(text.contains("ntfs_volume_roots=\"\",\"\"\r\n"), "{text}");
        assert!(
            text.contains("ntfs_volume_include_onlys=\"\",\"\"\r\n"),
            "{text}"
        );
        assert!(
            text.contains("ntfs_volume_load_recent_changes=0,0\r\n"),
            "{text}"
        );
    }
}
