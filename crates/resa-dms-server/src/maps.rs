//! "File map" views over the discovery index.
//!
//! The heavy aggregation happens once, when `persist::rebuild_folder_rollup`
//! folds the index into one row per folder (`fs_folders`) and captures the
//! totals, type and month buckets alongside it. These endpoints then serve
//! that rollup, so the UI can explore a million-file index interactively
//! instead of waiting on a group-by per click.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Query, State};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::AppState;
use crate::error::ApiError;
use crate::identity::Principal;
const MAX_CHILDREN: i64 = 500;

/// Aggregating a million rows is not something to redo on every dashboard
/// refresh, so the summary is cached for a minute.
const SUMMARY_TTL: std::time::Duration = std::time::Duration::from_secs(60);

static SUMMARY_CACHE: std::sync::Mutex<Option<(std::time::Instant, FileMap)>> =
    std::sync::Mutex::new(None);

/// Drop the cached map summary after the index changed behind its back.
pub(crate) fn invalidate_summary() {
    if let Ok(mut cache) = SUMMARY_CACHE.lock() {
        *cache = None;
    }
}

#[derive(Debug, Deserialize)]
pub struct ChildrenQuery {
    #[serde(default)]
    pub prefix: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MapBucket {
    pub name: String,
    pub files: i64,
    pub bytes: i64,
}

/// The non-folder half of the file map (types and months) plus the totals.
/// Captured during the rollup pass and stored as JSON, so the summary endpoint
/// never re-aggregates a million rows.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MapStats {
    pub total_files: i64,
    pub total_bytes: i64,
    pub hashed_files: i64,
    pub types: Vec<MapBucket>,
    pub months: Vec<MapBucket>,
}

/// One folder from the rollup table: subtree totals plus what sits right there.
#[derive(Debug, Clone, Serialize)]
pub struct FolderNode {
    pub path: String,
    pub parent: String,
    pub name: String,
    /// Files in this folder and everything below it.
    pub files: i64,
    pub bytes: i64,
    /// Immediate subfolders.
    pub dirs: i64,
    /// Files directly in this folder, not in a subfolder.
    pub direct_files: i64,
    pub direct_bytes: i64,
}

/// Whether the rollup matches the current index.
#[derive(Debug, Clone, Serialize)]
pub struct RollupStatus {
    pub built: bool,
    pub stale: bool,
    pub folders: i64,
    pub indexed_entries: i64,
    pub rolled_entries: i64,
    pub built_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RollupReport {
    pub folders: i64,
    pub entries: i64,
    pub elapsed_ms: u64,
}

/// Whether the trigram search index covers the current `fs_entries`.
#[derive(Debug, Clone, Serialize)]
pub struct SearchIndex {
    pub indexed_rows: i64,
    pub entries: i64,
    pub stale: bool,
    pub built_at: Option<String>,
}

/// One filtered page of `fs_entries`, plus the folders whose names match.
#[derive(Debug, Clone, Serialize)]
pub struct FileSearch {
    pub total: i64,
    pub total_bytes: i64,
    pub items: Vec<crate::persist::FsEntry>,
    pub folders: Vec<FolderNode>,
    pub took_ms: u64,
    pub index: SearchIndex,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileMap {
    pub total_files: i64,
    pub total_bytes: i64,
    pub hashed_files: i64,
    pub drives: Vec<MapBucket>,
    pub types: Vec<MapBucket>,
    pub months: Vec<MapBucket>,
    /// `true` when the drive breakdown came from the rollup.
    pub from_rollup: bool,
    pub rollup: RollupStatus,
}

/// One level of the folder tree, for the map's drill-down.
#[derive(Debug, Clone, Serialize)]
pub struct Children {
    pub prefix: String,
    pub from_rollup: bool,
    pub folders: Vec<FolderNode>,
}

/// `GET /index/map/summary` — counters plus drive / type / time breakdowns.
pub async fn summary(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
) -> Result<Json<FileMap>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;

    if let Ok(cache) = SUMMARY_CACHE.lock()
        && let Some((stamp, cached)) = cache.as_ref()
        && stamp.elapsed() < SUMMARY_TTL
    {
        return Ok(Json(cached.clone()));
    }

    let map = db
        .file_map()
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;

    if let Ok(mut cache) = SUMMARY_CACHE.lock() {
        *cache = Some((std::time::Instant::now(), map.clone()));
    }
    Ok(Json(map))
}

/// `GET /index/map/children?prefix=D:\` — one level of the folder tree, served
/// from the rollup when it is up to date so the map stays interactive.
pub async fn children(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
    Query(query): Query<ChildrenQuery>,
) -> Result<Json<Children>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;
    let prefix = normalize_prefix(&query.prefix.unwrap_or_default());

    let rollup = db
        .rollup_status()
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;

    let (from_rollup, folders) = if !rollup.stale {
        (true, db.rollup_children(&prefix, MAX_CHILDREN).await)
    } else {
        // No rollup yet (a fresh install or a scan in flight): fall back to the
        // live aggregation, which is correct but slower.
        let buckets = db.folder_children(&prefix, MAX_CHILDREN).await;
        (
            false,
            buckets.map(|buckets| {
                buckets
                    .into_iter()
                    .map(|bucket| FolderNode {
                        path: join_prefix(&prefix, &bucket.name),
                        parent: prefix.clone(),
                        name: bucket.name,
                        files: bucket.files,
                        bytes: bucket.bytes,
                        dirs: 0,
                        direct_files: 0,
                        direct_bytes: 0,
                    })
                    .collect()
            }),
        )
    };

    let folders = folders.map_err(|error| ApiError::Internal(error.to_string()))?;
    Ok(Json(Children {
        prefix,
        from_rollup,
        folders,
    }))
}

/// `POST /index/map/rebuild` — refresh the folder rollup from the index. The
/// scan job does this automatically; the button in the UI covers the case
/// where the index changed while the app was closed.
pub async fn rebuild(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
) -> Result<Json<RollupReport>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;
    let report = db
        .rebuild_folder_rollup()
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;

    if let Ok(mut cache) = SUMMARY_CACHE.lock() {
        *cache = None;
    }
    Ok(Json(report))
}

/// `D:\کار` + `اسناد` → `D:\کار\اسناد`.
fn join_prefix(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{prefix}\\{name}")
    }
}

/// Drive letters are stored uppercase by the scanner; a lowercase input would
/// otherwise be compared case-sensitively and match nothing.
fn normalize_prefix(prefix: &str) -> String {
    let trimmed = prefix.trim().trim_end_matches(['\\', '/']);
    let mut chars: Vec<char> = trimmed.chars().collect();
    if chars.len() >= 2 && chars[1] == ':' && chars[0].is_ascii_lowercase() {
        chars[0] = chars[0].to_ascii_uppercase();
    }
    chars.into_iter().collect()
}

pub(crate) fn row_to_bucket(row: &sqlx::sqlite::SqliteRow) -> anyhow::Result<MapBucket> {
    Ok(MapBucket {
        name: row.try_get("bucket")?,
        files: row.try_get("files")?,
        bytes: row.try_get::<Option<i64>, _>("bytes")?.unwrap_or(0),
    })
}
