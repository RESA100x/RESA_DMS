//! In-app update check and install.
//!
//! The app is a single-machine Windows program that is installed once and then
//! updated from inside itself: the «به‌روزرسانی» page asks this module what
//! version is published, downloads the signed installer and runs it.
//!
//! The manifest URL and an optional access token are kept in
//! `<data>/update.json` rather than baked into the binary, so the same build
//! works whether the releases live on a public host, a private GitHub
//! repository (which needs a token) or a shared folder. The token is never
//! returned to the UI — only whether one is set.

use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::UpdaterExt;

/// Where the last check left off, so the page can say what it found.
static LAST_CHECK: Mutex<Option<CheckReport>> = Mutex::new(None);

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UpdateConfig {
    /// URL of the `latest.json` manifest.
    #[serde(default)]
    pub endpoint: Option<String>,
    /// Bearer token for a private host (GitHub private releases, …).
    #[serde(default)]
    pub token: Option<String>,
}

/// What the page needs to know about the machine's update setup.
#[derive(Debug, Clone, Serialize)]
pub struct ConfigView {
    pub current_version: String,
    pub endpoint: Option<String>,
    /// The token itself is never sent to the UI.
    pub has_token: bool,
    pub default_endpoint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckReport {
    pub current_version: String,
    pub available: bool,
    pub version: Option<String>,
    pub notes: Option<String>,
    pub date: Option<String>,
    /// Persian one-liner for the page.
    pub status: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    pub downloaded: u64,
    pub total: Option<u64>,
}

fn manifest_path(app: &AppHandle) -> Option<PathBuf> {
    let dir = app.path().app_data_dir().ok()?;
    Some(dir.join("update.json"))
}

fn read_config(app: &AppHandle) -> UpdateConfig {
    let Some(path) = manifest_path(app) else {
        return UpdateConfig::default();
    };
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write_config(app: &AppHandle, config: &UpdateConfig) -> Result<(), String> {
    let path = manifest_path(app).ok_or_else(|| "پوشهٔ دادهٔ برنامه پیدا نشد".to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let text = serde_json::to_string_pretty(config).map_err(|error| error.to_string())?;
    std::fs::write(&path, text).map_err(|error| error.to_string())
}

/// The endpoint shipped as the default: the release manifest of this project.
pub fn default_endpoint() -> String {
    std::env::var("RESA_DMS_UPDATE_ENDPOINT").unwrap_or_else(|_| {
        "https://github.com/RESA100x/RESA_DMS/releases/latest/download/latest.json".to_string()
    })
}

fn resolve(app: &AppHandle) -> (String, Option<String>) {
    let config = read_config(app);
    let endpoint = config
        .endpoint
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| std::env::var("RESA_DMS_UPDATE_ENDPOINT").ok())
        .unwrap_or_else(default_endpoint);
    let token = config
        .token
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| std::env::var("RESA_DMS_UPDATE_TOKEN").ok());
    (endpoint, token)
}

fn current_version(app: &AppHandle) -> String {
    app.package_info().version.to_string()
}

/// `GET /update/config` — what the page shows before anything is checked.
#[tauri::command]
pub fn update_config_get(app: AppHandle) -> ConfigView {
    let config = read_config(&app);
    ConfigView {
        current_version: current_version(&app),
        endpoint: config.endpoint.filter(|value| !value.trim().is_empty()),
        has_token: config
            .token
            .map(|value| !value.trim().is_empty())
            .unwrap_or(false),
        default_endpoint: default_endpoint(),
    }
}

/// `PUT /update/config` — remember the manifest URL and token.
#[tauri::command]
pub fn update_config_set(
    app: AppHandle,
    endpoint: Option<String>,
    token: Option<String>,
    clear_token: Option<bool>,
) -> Result<ConfigView, String> {
    let mut config = read_config(&app);
    if let Some(endpoint) = endpoint {
        let trimmed = endpoint.trim().to_string();
        config.endpoint = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
    }
    if clear_token.unwrap_or(false) {
        config.token = None;
    } else if let Some(token) = token {
        let trimmed = token.trim().to_string();
        config.token = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
    }
    write_config(&app, &config)?;
    Ok(update_config_get(app))
}

/// Build a configured updater, or explain in Persian why it could not be.
fn build_updater(
    app: &AppHandle,
) -> Result<tauri_plugin_updater::Updater, String> {
    let (endpoint, token) = resolve(app);
    let url = tauri::Url::parse(&endpoint)
        .map_err(|error| format!("مسیر به‌روزرسانی معتبر نیست: {error}"))?;
    let mut builder = app
        .updater_builder()
        .endpoints(vec![url])
        .map_err(|error| format!("مسیر به‌روزرسانی پذیرفته نشد: {error}"))?;
    if let Some(token) = token {
        builder = builder
            .header("Authorization", format!("Bearer {token}"))
            .map_err(|error| format!("توکن به‌روزرسانی پذیرفته نشد: {error}"))?;
    }
    builder
        .build()
        .map_err(|error| format!("ساخت بررسی‌کنندهٔ به‌روزرسانی ناموفق بود: {error}"))
}

/// `POST /update/check` — ask the manifest what version is published.
#[tauri::command]
pub async fn update_check(app: AppHandle) -> Result<CheckReport, String> {
    let current = current_version(&app);
    let updater = build_updater(&app)?;
    let found = updater
        .check()
        .await
        .map_err(|error| format!("بررسی به‌روزرسانی ناموفق بود: {error}"))?;

    let report = match found {
        Some(update) => CheckReport {
            current_version: current.clone(),
            available: true,
            version: Some(update.version.clone()),
            notes: update.body.clone(),
            date: update.date.map(|date| date.to_string()),
            status: format!("نسخهٔ {current} نصب است؛ نسخهٔ {} آمادهٔ نصب است.", update.version),
        },
        None => CheckReport {
            current_version: current.clone(),
            available: false,
            version: None,
            notes: None,
            date: None,
            status: format!("نسخهٔ {current} آخرین نسخه است."),
        },
    };
    if let Ok(mut slot) = LAST_CHECK.lock() {
        *slot = Some(report.clone());
    }
    Ok(report)
}

/// `POST /update/install` — download, verify and install, then restart.
///
/// Progress is emitted as `update://progress` so the page can draw a bar. The
/// app restarts itself when the installer finishes; if it does not, the
/// installer has already replaced the files and the next launch is the new
/// version.
#[tauri::command]
pub async fn update_install(app: AppHandle) -> Result<(), String> {
    let updater = build_updater(&app)?;
    let found = updater
        .check()
        .await
        .map_err(|error| format!("بررسی به‌روزرسانی ناموفق بود: {error}"))?;
    let Some(update) = found else {
        return Err("نسخهٔ تازه‌ای برای نصب وجود ندارد.".to_string());
    };

    let handle = app.clone();
    let mut downloaded: u64 = 0;
    update
        .download_and_install(
            move |chunk, total| {
                downloaded += chunk as u64;
                let _ = handle.emit(
                    "update://progress",
                    Progress {
                        downloaded,
                        total,
                    },
                );
            },
            || {},
        )
        .await
        .map_err(|error| format!("نصب به‌روزرسانی ناموفق بود: {error}"))?;

    let _ = app.emit("update://installed", ());
    // Give the installer a moment to release the files, then restart.
    std::thread::sleep(std::time::Duration::from_millis(400));
    app.restart();
}

/// `GET /update/last` — the report of the most recent check, if any.
#[tauri::command]
pub fn update_last() -> Option<CheckReport> {
    LAST_CHECK.lock().ok().and_then(|slot| slot.clone())
}

