//! Bringing discovered files into the library.
//!
//! The user picks entries from the discovery index and a project; each file
//! is **copied** into the PARA folder for that project and registered as a
//! document. Originals are never moved or deleted — consolidation must stay
//! reversible until the user says otherwise.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use jiff::Timestamp;
use resa_dms_common::{Confidentiality, DocumentId, DocumentStatus};
use serde::Deserialize;

use crate::AppState;
use crate::PersistOp;
use crate::documents::DocumentRecord;
use crate::error::ApiError;
use crate::identity::Principal;

#[derive(Debug, Deserialize)]
pub struct ImportRequest {
    pub entry_ids: Vec<String>,
    pub project: String,
    /// PARA bucket: `projects`, `areas`, `resources`, or `archive`.
    #[serde(default)]
    pub bucket: Option<String>,
}

#[derive(Debug, serde::Serialize)]
pub struct ImportOutcome {
    pub imported: Vec<DocumentRecord>,
    pub failed: Vec<String>,
}

/// `POST /library/import` — copy selected index entries into a project folder.
pub async fn import(
    State(state): State<Arc<AppState>>,
    Principal(actor): Principal,
    Json(body): Json<ImportRequest>,
) -> Result<Json<ImportOutcome>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;

    let project = body.project.trim().to_string();
    if project.is_empty() {
        return Err(ApiError::Internal("project name is required".into()));
    }

    let bucket = match body.bucket.as_deref().unwrap_or("projects") {
        "areas" => "Areas",
        "resources" => "Resources",
        "archive" => "Archive",
        _ => "Projects",
    };

    let folder = format!("/{bucket}/{}", sanitize_segment(&project));
    let target_dir = state
        .library_root()
        .join(bucket)
        .join(sanitize_segment(&project));
    std::fs::create_dir_all(&target_dir)
        .map_err(|error| ApiError::Internal(format!("cannot create {target_dir:?}: {error}")))?;

    let entries = db
        .entries_by_ids(&body.entry_ids)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;

    let mut imported = Vec::new();
    let mut failed = Vec::new();
    let mut imported_ids = Vec::new();

    for entry in entries {
        let source = PathBuf::from(&entry.path);
        let library_path = unique_target(&target_dir, &entry.name);

        if let Err(error) = tokio::fs::copy(&source, &library_path).await {
            failed.push(format!("{}: {error}", entry.name));
            continue;
        }

        let mut metadata = std::collections::BTreeMap::new();
        metadata.insert("source_path".to_string(), entry.path.clone());
        metadata.insert(
            "library_path".to_string(),
            library_path.to_string_lossy().to_string(),
        );
        metadata.insert("size".to_string(), entry.size.to_string());
        metadata.insert("modified_at".to_string(), entry.modified_at.to_string());
        if let Some(hash) = &entry.hash {
            metadata.insert("blake3".to_string(), hash.clone());
        }

        let now = Timestamp::now();
        let record = DocumentRecord {
            id: DocumentId::new(),
            title: entry.name.clone(),
            owner: actor.user.clone(),
            doc_type: if entry.ext.is_empty() {
                None
            } else {
                Some(entry.ext.clone())
            },
            team: None,
            keywords: vec![project.clone()],
            metadata,
            folder: Some(folder.clone()),
            status: DocumentStatus::Draft,
            classification: Confidentiality::Internal,
            content: None,
            retention: None,
            created_at: now,
            updated_at: now,
            history: Vec::new(),
            classification_history: Vec::new(),
        };

        state
            .documents
            .write()
            .expect("documents lock poisoned")
            .insert(record.id, record.clone());
        state.persist(PersistOp::Document(record.clone()));

        let _ = db
            .record_library_file(
                &record.id.0.to_string(),
                &entry.id,
                &library_path.to_string_lossy(),
                &entry.path,
            )
            .await;

        imported_ids.push(entry.id);
        imported.push(record);
    }

    if !imported_ids.is_empty() {
        let _ = db.mark_imported(&imported_ids).await;
    }

    Ok(Json(ImportOutcome { imported, failed }))
}

pub(crate) fn sanitize_segment(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .map(|ch| {
            if ch.is_alphanumeric() || ch == ' ' || ch == '-' || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "بدون-نام".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Never overwrite: `report.pdf` → `report (2).pdf` → `report (3).pdf`.
pub(crate) fn unique_target(dir: &Path, name: &str) -> PathBuf {
    let candidate = dir.join(name);
    if !candidate.exists() {
        return candidate;
    }

    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) => (stem.to_string(), format!(".{ext}")),
        None => (name.to_string(), String::new()),
    };

    for index in 2..10_000 {
        let candidate = dir.join(format!("{stem} ({index}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(name)
}
