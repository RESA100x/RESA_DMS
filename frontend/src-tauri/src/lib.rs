//! RESA_DMS desktop shell.
//!
//! Runs the core API server in-process and shows the React UI in a native
//! window, so the whole DMS works without a browser and without a separate
//! server process.

use std::sync::Arc;

use resa_dms_server::{AppState, serve, spawn_daily_backup, state_from_env};

mod updater;

const API_ADDR: &str = "127.0.0.1:8080";

pub fn run() {
    let data_dir = pin_data_paths();
    init_logging(data_dir.as_deref());
    // A panic during startup used to close the app with no trace at all. Send
    // it to the log so the next failure is diagnosable from the file alone.
    std::panic::set_hook(Box::new(|info| {
        tracing::error!("RESA_DMS panicked: {info}");
    }));

    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            tracing::error!("RESA_DMS failed to create the API runtime: {error}");
            std::process::exit(1);
        }
    };

    let state = match runtime.block_on(state_from_env()) {
        Ok(state) => state,
        Err(error) => {
            tracing::error!("RESA_DMS failed to start the API server: {error:#}");
            std::process::exit(1);
        }
    };

    // Fill the catalogue on first launch: every drive except `C:`. Safe to
    // call on every start — it is a no-op once the marker is set.
    runtime.block_on(resa_dms_server::spawn_startup_scan(&state));
    runtime.block_on(spawn_daily_backup(&state));

    start_api_server(runtime, state);

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            open_path,
            reveal_path,
            open_url,
            updater::update_config_get,
            updater::update_config_set,
            updater::update_check,
            updater::update_install,
            updater::update_last,
        ])
        .run(tauri::generate_context!())
        .expect("error while running RESA_DMS");
}

/// Decide where the database, library and blobs live before the server reads
/// the environment, and report the data folder so the log can live there too.
///
/// The server defaults to paths relative to the working directory, which is
/// whatever folder the shortcut happened to start the app in — and silently
/// creating a second, empty index next to the executable is much worse than
/// failing. A development build (a workspace manifest above the executable)
/// uses `<workspace>/data`; an installed build uses `%LOCALAPPDATA%\RESA_DMS`.
/// Anything the caller set explicitly always wins.
fn pin_data_paths() -> Option<std::path::PathBuf> {
    if std::env::var_os("RESA_DMS_DATABASE_URL").is_some() {
        return None;
    }

    let Ok(exe) = std::env::current_exe() else {
        return None;
    };
    let base = match workspace_root(exe.parent()) {
        Some(root) => root,
        None => std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("RESA_DMS"),
    };

    let data = base.join("data");
    if std::fs::create_dir_all(&data).is_err() {
        return None;
    }

    // SAFETY: this runs before the API runtime and the window are created, so
    // no other thread is reading the environment yet.
    unsafe {
        std::env::set_var("RESA_DMS_DATABASE_URL", data.join("resa-dms.db"));
        std::env::set_var("RESA_DMS_LIBRARY_ROOT", base.join("library"));
        std::env::set_var("RESA_DMS_STORAGE_ROOT", data.join("blobs"));
    }

    Some(data)
}

/// Send the process log to `<data>/logs/resa-dms.log`.
///
/// The window is a GUI process with no console, so a log file is the only
/// record of what the engine did. It is rotated at [`MAX_LOG_BYTES`] so a
/// long-running installation cannot fill the disk; `RUST_LOG` still selects
/// the level. When no data folder is known (an explicit `RESA_DMS_DATABASE_URL`)
/// the log falls back to stderr, which is what a developer running the binary
/// from a terminal wants anyway.
fn init_logging(data: Option<&std::path::Path>) {
    use std::sync::Mutex;

    let filter = || {
        tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into())
    };

    let Some(data) = data else {
        tracing_subscriber::fmt().with_env_filter(filter()).init();
        return;
    };

    let folder = data.join("logs");
    if std::fs::create_dir_all(&folder).is_err() {
        tracing_subscriber::fmt().with_env_filter(filter()).init();
        return;
    }

    let path = folder.join("resa-dms.log");
    rotate_log(&path);
    match std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        Ok(file) => {
            tracing_subscriber::fmt()
                .with_env_filter(filter())
                .with_ansi(false)
                .with_writer(Mutex::new(file))
                .init()
        }
        Err(_) => tracing_subscriber::fmt().with_env_filter(filter()).init(),
    }
}

/// Keep the log file bounded: once it passes [`MAX_LOG_BYTES`] the previous
/// run is moved to `resa-dms.log.1` and a fresh file starts.
const MAX_LOG_BYTES: u64 = 4 * 1024 * 1024;

fn rotate_log(path: &std::path::Path) {
    let oversized = std::fs::metadata(path)
        .map(|meta| meta.len() > MAX_LOG_BYTES)
        .unwrap_or(false);
    if oversized {
        let _ = std::fs::rename(path, path.with_extension("log.1"));
    }
}

/// Walk up from the executable looking for the workspace root. `src-tauri`
/// declares its own single-crate `[workspace]`, so the manifest alone is not
/// enough — the folder also has to look like this project's checkout.
fn workspace_root(start: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    let mut current = start;
    for _ in 0..6 {
        let folder = current?;
        let manifest = folder.join("Cargo.toml");
        if let Ok(text) = std::fs::read_to_string(&manifest) {
            let looks_like_checkout = folder.join("crates").join("resa-dms-server").is_dir()
                && folder.join("frontend").is_dir();
            if text.contains("[workspace]") && looks_like_checkout {
                return Some(folder.to_path_buf());
            }
        }
        current = folder.parent();
    }
    None
}

/// Open a file with the user's default application.
#[tauri::command]
fn open_path(path: String) -> Result<(), String> {
    open_with_shell(&path, false)
}

/// Show a file or folder in File Explorer, selected.
#[tauri::command]
fn reveal_path(path: String) -> Result<(), String> {
    open_with_shell(&path, true)
}

/// Open an `https://` link in the user's default browser.
#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err("فقط نشانی‌های http و https باز می‌شوند".to_string());
    }
    std::process::Command::new("explorer.exe")
        .arg(&url)
        .spawn()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn open_with_shell(path: &str, reveal: bool) -> Result<(), String> {
    if !std::path::Path::new(path).exists() {
        return Err(format!("مسیر پیدا نشد: {path}"));
    }
    let mut command = std::process::Command::new("explorer.exe");
    if reveal {
        // `arg` would let Rust quote the whole switch (`"/select,D:\My Dir\x"`),
        // and Explorer then splits on the space, ignores the path and opens
        // Documents. `raw_arg` passes `/select,"D:\My Dir\x"` verbatim, which is
        // the form Explorer documents.
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            command.raw_arg(format!("/select,\"{path}\""));
        }
        #[cfg(not(windows))]
        command.arg(format!("/select,{path}"));
    } else {
        command.arg(path);
    }
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// The API server owns its own tokio runtime so the Tauri event loop stays
/// free; it lives as long as the window.
fn start_api_server(runtime: tokio::runtime::Runtime, state: Arc<AppState>) {
    std::thread::Builder::new()
        .name("resa-dms-api".into())
        .spawn(move || {
            if let Err(error) = runtime.block_on(serve(API_ADDR, state)) {
                tracing::error!("RESA_DMS API server stopped: {error:#}");
            }
        })
        .expect("failed to spawn the API server thread");
}
