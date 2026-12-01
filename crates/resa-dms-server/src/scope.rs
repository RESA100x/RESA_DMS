//! Scan scope: which drives are indexed and which folders are left out.
//!
//! The default is "every local drive except `C:`". The user can drop whole
//! drives and exclude individual folders — `D:\soft` holds installers, not
//! documents — from the settings page. Both lists live in the `settings`
//! table, so they survive a restart, and both are applied to every scan and to
//! the index itself when they change.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::error::ApiError;
use crate::identity::Principal;
use crate::persist::Database;

/// Where the scope is stored in the `settings` table.
pub const SCAN_SCOPE_KEY: &str = "scan_scope";

/// The drives and folders a scan is allowed to touch.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScanScope {
    /// Drives to index, e.g. `["D:\\", "G:\\"]`. Empty means "every fixed
    /// drive except `C:`", which is the default.
    #[serde(default)]
    pub include_drives: Vec<String>,
    /// Folders that must never be indexed, e.g. `["D:\\soft"]`.
    #[serde(default)]
    pub exclude_paths: Vec<String>,
}

impl ScanScope {
    pub async fn load(db: &Database) -> Self {
        db.read_json_setting(SCAN_SCOPE_KEY)
            .await
            .unwrap_or_default()
    }

    pub async fn save(&self, db: &Database) -> anyhow::Result<()> {
        db.write_json_setting(SCAN_SCOPE_KEY, self).await
    }

    /// The drives a scan should walk. An empty include-list means every local
    /// fixed drive except `C:`.
    pub fn roots(&self) -> Vec<String> {
        let chosen: Vec<String> = self
            .include_drives
            .iter()
            .filter_map(|drive| normalize_drive(drive))
            .collect();
        if chosen.is_empty() {
            return crate::user_drives();
        }
        chosen
    }

    /// Excluded folders in the form the matcher wants: lower-case, no trailing
    /// separator.
    pub fn excludes(&self) -> Vec<String> {
        self.exclude_paths
            .iter()
            .filter_map(|path| normalize_exclude(path))
            .collect()
    }

    /// Whether `drive` is inside the chosen set. `C:` is never scanned.
    pub fn includes_drive(&self, drive: &str) -> bool {
        let Some(drive) = normalize_drive(drive) else {
            return false;
        };
        if self.include_drives.is_empty() {
            return true;
        }
        self.roots()
            .iter()
            .any(|root| root.eq_ignore_ascii_case(&drive))
    }
}

/// Canonical form of a drive root: `d:` and `D:\` both become `D:\`.
///
/// `C:` is rejected: the system drive holds Windows and program files, never
/// the user's documents.
pub fn normalize_drive(drive: &str) -> Option<String> {
    let trimmed = drive.trim().trim_end_matches(['\\', '/']);
    let mut chars = trimmed.chars();
    let letter = chars.next()?.to_ascii_uppercase();
    if !letter.is_ascii_alphabetic() || chars.next() != Some(':') || chars.next().is_some() {
        return None;
    }
    if letter == 'C' {
        return None;
    }
    Some(format!("{letter}:\\"))
}

/// Canonical form of an excluded folder: trimmed, no trailing separator, and
/// lower-case so the comparison against index rows is case-insensitive.
pub fn normalize_exclude(path: &str) -> Option<String> {
    let trimmed = path.trim().trim_end_matches(['\\', '/']);
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.to_ascii_lowercase())
}

/// Whether `path` is `prefix` itself or sits under it.
///
/// A plain `starts_with` would make `D:\software` a child of `D:\soft`, so the
/// next character must be a separator.
fn under(path: &str, prefix: &str) -> bool {
    if path == prefix {
        return true;
    }
    match path.strip_prefix(prefix) {
        Some(rest) => rest.starts_with('\\') || rest.starts_with('/'),
        None => false,
    }
}

/// Whether a discovered path falls inside any excluded folder. `excludes` is
/// the output of [`ScanScope::excludes`].
pub fn is_excluded(excludes: &[String], path: &str) -> bool {
    if excludes.is_empty() {
        return false;
    }
    let lowered = path.to_ascii_lowercase();
    excludes.iter().any(|prefix| under(&lowered, prefix))
}

/// `GET /index/scope` — the drives on this machine, which of them are scanned,
/// and the excluded folders.
pub async fn show(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
) -> Result<Json<serde_json::Value>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;
    let scope = ScanScope::load(&db).await;
    Ok(Json(scope_view(&db, &scope).await))
}

/// `PUT /index/scope` — save the scope and bring the index in line with it.
///
/// Rows outside the included drives and rows under an excluded folder are
/// deleted now, not on the next scan: the totals, the file map and the search
/// box must agree with what the settings page says.
pub async fn replace(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
    Json(body): Json<ScopeRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;

    let scope = ScanScope {
        include_drives: body
            .include_drives
            .iter()
            .filter_map(|drive| normalize_drive(drive))
            .collect(),
        exclude_paths: body
            .exclude_paths
            .iter()
            .filter_map(|path| {
                let trimmed = path.trim().trim_end_matches(['\\', '/']);
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            })
            .collect(),
    };
    scope
        .save(&db)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;

    let roots = scope.roots();
    let excludes = scope.excludes();

    // The trigram index must not be maintained row by row during a bulk
    // delete; it is rebuilt in the background once the rows are gone.
    let _ = db.drop_search_triggers().await;
    let mut removed = db
        .prune_outside(&roots)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    removed += db
        .purge_excluded(&excludes)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    let _ = db.create_search_triggers().await;

    // Totals and the folder rollup are what the dashboard and the map read, so
    // they are refreshed before the answer goes back.
    if let Err(error) = db.rebuild_folder_rollup().await {
        tracing::warn!(%error, "folder rollup rebuild after a scope change failed");
    }
    crate::projects::warm_cache(db.clone());
    let search_db = db.clone();
    tokio::spawn(async move {
        if let Err(error) = search_db.rebuild_search_index().await {
            tracing::warn!(%error, "search index rebuild after a scope change failed");
        }
    });

    let mut view = scope_view(&db, &scope).await;
    if let Some(object) = view.as_object_mut() {
        object.insert("removed".into(), serde_json::json!(removed));
        object.insert("roots".into(), serde_json::json!(roots));
    }
    Ok(Json(view))
}

#[derive(Debug, Deserialize)]
pub struct ScopeRequest {
    #[serde(default)]
    pub include_drives: Vec<String>,
    #[serde(default)]
    pub exclude_paths: Vec<String>,
}

/// The scope plus a per-drive summary, for the settings page.
async fn scope_view(db: &Database, scope: &ScanScope) -> serde_json::Value {
    let totals = db.drive_totals().await.unwrap_or_default();

    let mut drives: Vec<(String, i64, i64)> = Vec::new();
    let mut push = |root: String, files: i64, bytes: i64| {
        if let Some(row) = drives.iter_mut().find(|(known, _, _)| *known == root) {
            row.1 = row.1.max(files);
            row.2 = row.2.max(bytes);
        } else {
            drives.push((root, files, bytes));
        }
    };

    for root in crate::user_drives() {
        push(root, 0, 0);
    }
    for root in &scope.include_drives {
        if let Some(root) = normalize_drive(root) {
            push(root, 0, 0);
        }
    }
    for (root, files, bytes) in totals {
        push(root, files, bytes);
    }
    drives.sort_by(|left, right| left.0.cmp(&right.0));

    let rows: Vec<serde_json::Value> = drives
        .into_iter()
        .map(|(root, files, bytes)| {
            serde_json::json!({
                "root": root,
                "included": scope.includes_drive(&root),
                "files": files,
                "bytes": bytes,
            })
        })
        .collect();

    serde_json::json!({
        "include_drives": scope.include_drives,
        "exclude_paths": scope.exclude_paths,
        "default_all": scope.include_drives.is_empty(),
        "drives": rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drives_are_canonicalised_and_c_is_refused() {
        assert_eq!(normalize_drive("d:"), Some("D:\\".into()));
        assert_eq!(normalize_drive("D:\\"), Some("D:\\".into()));
        assert_eq!(normalize_drive("c:\\"), None);
        assert_eq!(normalize_drive("nonsense"), None);
    }

    #[test]
    fn exclusion_respects_folder_boundaries() {
        let excludes = vec!["d:\\soft".to_string()];
        assert!(is_excluded(&excludes, "D:\\soft"));
        assert!(is_excluded(&excludes, "D:\\Soft\\app\\setup.exe"));
        assert!(!is_excluded(&excludes, "D:\\software\\a.docx"));
        assert!(!is_excluded(&excludes, "D:\\soft copy\\a.docx"));
    }

    #[test]
    fn empty_include_list_means_every_drive() {
        let scope = ScanScope::default();
        assert!(scope.includes_drive("D:\\"));
        assert!(scope.includes_drive("G:\\"));
        assert!(!scope.includes_drive("C:\\"));
    }
}
