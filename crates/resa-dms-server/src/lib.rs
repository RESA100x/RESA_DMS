//! RESA_DMS core API server — library part.
//!
//! The binary in `main.rs` only wires this router to a TCP listener; all
//! routes, state, and behavior live here so tests can drive the exact same
//! app in-process.
//!
//! Implemented so far:
//! - Document records with lifecycle status and transition history
//!   (ACCESS-10), `POST /documents`, `GET /documents`, `GET /documents/{id}`,
//!   `POST /documents/{id}/status`.
//! - Status-based permissions, configurable at runtime (ACCESS-10 ×
//!   ACCESS-09): `GET`/`PUT /policy/status`.
//! - Status-change event feed for workflow triggers (WORKFLOW-08):
//!   `GET /events/status?after=<seq>`.
//! - Dossiers ("E-Akte") that group documents by reference, with own
//!   metadata, external references, per-dossier ACLs, and per-entry access
//!   lists (STORE-09, STORE-10, ACCESS-09): `POST`/`GET /dossiers`,
//!   `GET`/`PATCH /dossiers/{id}`, `PUT /dossiers/{id}/acl`,
//!   `POST /dossiers/{id}/entries`,
//!   `DELETE /dossiers/{id}/entries/{entry_id}`,
//!   `PUT /dossiers/{id}/entries/{entry_id}/access`.
//! - Retention and deletion engine (PRESERVE-06/07/08): deletion deadlines
//!   with a per-type/per-team retention plan, deadline-blocked deletion with
//!   certificates and a deletion history, and an expiry sweep that deletes or
//!   notifies per document class: `PUT /documents/{id}/retention`,
//!   `DELETE /documents/{id}`, `GET`/`PUT /retention/plan`,
//!   `POST /retention/sweep`, `GET /retention/deletions`,
//!   `GET /retention/notifications`.
//! - Classification-driven storage placement and encryption (STORE-04 ×
//!   CAPTURE-10): every document carries a confidentiality tier; content
//!   upload derives backend and at-rest encryption from it, and
//!   reclassification re-places non-compliant blobs:
//!   `PUT`/`GET /documents/{id}/content`,
//!   `PUT /documents/{id}/classification`, `GET`/`PUT /policy/placement`.
//! - Search facade (SEARCH-01…05): documents carry keywords, free metadata,
//!   and a filing-structure folder (`PATCH /documents/{id}`), plus extracted
//!   full text supplied by the capture pipeline (CAPTURE-07,
//!   `PUT`/`GET /documents/{id}/text`). One permission-filtered query core
//!   powers full-text + boolean-filter + folder + time-range search
//!   (`GET /search`), folder-tree navigation (`GET /search/folders`),
//!   timeline histograms (`GET /search/timeline`), and stable
//!   `resa-dms:doc:<uuid>` reference resolution (`GET /refs/{reference}`).

mod crypto;
mod documents;
mod dossiers;
mod error;
mod events;
mod everything;
mod identity;
mod index;
mod library;
mod maintenance;
mod maps;
mod persist;
mod placement;
mod policy;
mod projects;
mod proposal;
mod retention;
mod scope;
mod search;
mod thumbs;

pub use crypto::OperatorKey;
pub use error::ApiError;
pub use index::ScanJob;
pub use maintenance::spawn_daily_backup;
pub use persist::{PersistOp, Persister};
pub use placement::StorageBackend;

use std::collections::HashMap;
use std::sync::RwLock;

use axum::{
    Json, Router,
    routing::{delete, get, post, put},
};
use resa_dms_common::BackendLocation;
use resa_dms_common::{
    DeletionCertificate, DocumentId, DossierId, Health, HealthStatus, PlacementPolicy,
    RetentionNotification, RetentionPlan, StatusChangedEvent, StatusPolicy,
};
use resa_dms_storage::LocalFsProvider;
use tower_http::cors::{Any, CorsLayer};

use documents::{DocumentRecord, ExtractedText};
use dossiers::DossierRecord;

pub const SERVICE: &str = "resa-dms-server";

/// Shared mutable server state.
///
/// Documents and events are held in memory for now — durable metadata
/// storage is a separate concern and will replace these maps behind the same
/// handlers. The status policy starts from [`StatusPolicy::baseline`] and is
/// administered via `PUT /policy/status`.
pub struct AppState {
    documents: RwLock<HashMap<DocumentId, DocumentRecord>>,
    /// Extracted full text per document (CAPTURE-07) — the corpus behind
    /// full-text search (SEARCH-01). Kept beside the records so document
    /// responses stay small.
    texts: RwLock<HashMap<DocumentId, ExtractedText>>,
    dossiers: RwLock<HashMap<DossierId, DossierRecord>>,
    policy: RwLock<StatusPolicy>,
    events: RwLock<Vec<StatusChangedEvent>>,
    /// Standard deletion deadlines per document type/team (PRESERVE-06).
    /// Starts empty: standard deadlines are a deployment's legal decision,
    /// not something to ship defaults for.
    retention_plan: RwLock<RetentionPlan>,
    /// Deletion history: one certificate per performed deletion, in order
    /// (PRESERVE-08).
    deletions: RwLock<Vec<DeletionCertificate>>,
    /// Expiry notifications issued to responsible persons (PRESERVE-07).
    notifications: RwLock<Vec<RetentionNotification>>,
    /// Placement requirements per confidentiality tier (STORE-04),
    /// administered via `PUT /policy/placement`.
    placement: RwLock<PlacementPolicy>,
    /// Attached storage media, in placement-preference order. Fixed at
    /// startup — attaching backends at runtime is a later concern.
    backends: Vec<StorageBackend>,
    /// Key for all at-rest encryption (STORE-04); owned by the operating
    /// organization, configured at startup.
    operator_key: OperatorKey,
    /// Durable write-through target. Absent in tests and in memory-only runs.
    persister: std::sync::OnceLock<Persister>,
    /// The SQLite database, when one is attached.
    db: std::sync::OnceLock<std::sync::Arc<persist::Database>>,
    /// Running and finished scan jobs.
    jobs: std::sync::Arc<RwLock<HashMap<String, index::ScanJob>>>,
    /// Id of the most recently started scan, so the UI can follow it without
    /// polling the whole sources endpoint.
    last_scan: RwLock<Option<String>>,
    /// Root of the PARA library tree on disk.
    library_root: std::sync::OnceLock<std::path::PathBuf>,
    /// Where the SQLite file lives, so backups land beside it.
    database_path: std::sync::OnceLock<std::path::PathBuf>,
}

impl AppState {
    /// State without any storage backend: metadata operations all work,
    /// content upload reports that no backend can take the blob.
    pub fn new() -> Self {
        Self::with_storage(Vec::new(), OperatorKey::generate())
    }

    pub fn with_storage(backends: Vec<StorageBackend>, operator_key: OperatorKey) -> Self {
        Self {
            documents: RwLock::new(HashMap::new()),
            texts: RwLock::new(HashMap::new()),
            dossiers: RwLock::new(HashMap::new()),
            policy: RwLock::new(StatusPolicy::baseline()),
            events: RwLock::new(Vec::new()),
            retention_plan: RwLock::new(RetentionPlan::default()),
            deletions: RwLock::new(Vec::new()),
            notifications: RwLock::new(Vec::new()),
            placement: RwLock::new(PlacementPolicy::baseline()),
            backends,
            operator_key,
            persister: std::sync::OnceLock::new(),
            db: std::sync::OnceLock::new(),
            jobs: std::sync::Arc::new(RwLock::new(HashMap::new())),
            last_scan: RwLock::new(None),
            library_root: std::sync::OnceLock::new(),
            database_path: std::sync::OnceLock::new(),
        }
    }

    pub(crate) fn attach_db(&self, db: std::sync::Arc<persist::Database>) {
        if self.db.set(db).is_err() {
            tracing::warn!("database already attached");
        }
    }

    pub(crate) fn db_handle(&self) -> Option<std::sync::Arc<persist::Database>> {
        self.db.get().cloned()
    }

    pub(crate) fn jobs(&self) -> &std::sync::Arc<RwLock<HashMap<String, index::ScanJob>>> {
        &self.jobs
    }

    pub(crate) fn jobs_handle(&self) -> std::sync::Arc<RwLock<HashMap<String, index::ScanJob>>> {
        self.jobs.clone()
    }

    pub(crate) fn set_last_scan(&self, id: String) {
        *self.last_scan.write().expect("last-scan lock") = Some(id);
    }

    pub(crate) fn last_scan(&self) -> Option<String> {
        self.last_scan.read().expect("last-scan lock").clone()
    }

    pub(crate) fn library_root(&self) -> &std::path::Path {
        self.library_root
            .get()
            .map(|path| path.as_path())
            .unwrap_or_else(|| std::path::Path::new("./library"))
    }

    pub(crate) fn set_library_root(&self, path: std::path::PathBuf) {
        let _ = self.library_root.set(path);
    }

    pub(crate) fn database_path(&self) -> Option<&std::path::Path> {
        self.database_path.get().map(|path| path.as_path())
    }

    pub(crate) fn set_database_path(&self, path: std::path::PathBuf) {
        let _ = self.database_path.set(path);
    }

    /// Route every mutation to durable storage from now on.
    pub fn attach_persister(&self, persister: Persister) {
        if self.persister.set(persister).is_err() {
            tracing::warn!("persister already attached");
        }
    }

    /// Queue one durable write. A no-op when running without a database.
    pub(crate) fn persist(&self, op: PersistOp) {
        if let Some(persister) = self.persister.get() {
            persister.send(op);
        }
    }

    /// Rebuild the in-memory working set from a database snapshot.
    pub fn restore(&self, snapshot: persist::Snapshot) {
        {
            let mut documents = self.documents.write().expect("documents lock poisoned");
            for record in snapshot.documents {
                documents.insert(record.id, record);
            }
        }
        {
            let mut texts = self.texts.write().expect("texts lock poisoned");
            for (id, text) in snapshot.texts {
                texts.insert(id, text);
            }
        }
        {
            let mut dossiers = self.dossiers.write().expect("dossiers lock poisoned");
            for record in snapshot.dossiers {
                dossiers.insert(record.id, record);
            }
        }
        if let Some(policy) = snapshot.status_policy {
            *self.policy.write().expect("policy lock poisoned") = policy;
        }
        if let Some(policy) = snapshot.placement_policy {
            *self.placement.write().expect("placement lock poisoned") = policy;
        }
        if let Some(plan) = snapshot.retention_plan {
            *self
                .retention_plan
                .write()
                .expect("retention plan lock poisoned") = plan;
        }
        {
            let mut events = self.events.write().expect("events lock poisoned");
            events.extend(snapshot.events);
            events.sort_by_key(|event| event.seq);
        }
        {
            let mut deletions = self.deletions.write().expect("deletions lock poisoned");
            deletions.extend(snapshot.deletions);
        }
        {
            let mut notifications = self
                .notifications
                .write()
                .expect("notifications lock poisoned");
            notifications.extend(snapshot.notifications);
        }
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

/// Build the full API router.
pub fn app(state: std::sync::Arc<AppState>) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/documents", post(documents::create).get(documents::list))
        .route(
            "/documents/{id}",
            get(documents::show)
                .patch(documents::update)
                .delete(retention::delete_document),
        )
        .route(
            "/documents/{id}/text",
            put(documents::set_text).get(documents::get_text),
        )
        .route("/documents/{id}/status", post(documents::change_status))
        .route(
            "/documents/{id}/content",
            put(placement::upload).get(placement::download),
        )
        .route("/documents/{id}/classification", put(placement::reclassify))
        .route("/documents/{id}/retention", put(retention::set_deadline))
        .route("/dossiers", post(dossiers::create).get(dossiers::list))
        .route(
            "/dossiers/{id}",
            get(dossiers::show).patch(dossiers::update),
        )
        .route("/dossiers/{id}/acl", put(dossiers::replace_acl))
        .route("/dossiers/{id}/entries", post(dossiers::add_entry))
        .route(
            "/dossiers/{id}/entries/{entry_id}",
            delete(dossiers::remove_entry),
        )
        .route(
            "/dossiers/{id}/entries/{entry_id}/access",
            put(dossiers::set_entry_access),
        )
        .route("/policy/status", get(policy::show).put(policy::replace))
        .route(
            "/policy/placement",
            get(placement::policy_show).put(placement::policy_replace),
        )
        .route(
            "/retention/plan",
            get(retention::plan_show).put(retention::plan_replace),
        )
        .route("/retention/sweep", post(retention::sweep))
        .route("/retention/deletions", get(retention::deletions_list))
        .route(
            "/retention/notifications",
            get(retention::notifications_list),
        )
        .route("/events/status", get(events::list))
        .route("/search", get(search::search))
        .route("/search/folders", get(search::folders))
        .route("/search/timeline", get(search::timeline))
        .route("/refs/{reference}", get(search::resolve))
        .route("/index/scan", post(index::scan))
        .route("/index/scan/current", get(index::current))
        .route("/index/jobs/{id}", get(index::job))
        .route("/index/entries", get(index::entries))
        .route("/index/files", get(index::files))
        .route("/index/files/reindex", post(index::reindex))
        // Move duplicates to the Windows Recycle Bin; the index follows.
        .route("/index/files/delete", post(maintenance::delete_files))
        // A small cached preview for the picture grid; see `thumbs.rs`.
        .route("/index/thumb", get(thumbs::thumb))
        // Rolling catalogue backups, written beside the database.
        .route(
            "/backup",
            get(maintenance::backups).post(maintenance::create_backup),
        )
        .route("/index/stats", get(index::stats))
        .route("/index/sources", get(index::sources))
        .route("/index/scope", get(scope::show).put(scope::replace))
        .route("/index/map/summary", get(maps::summary))
        .route("/index/map/children", get(maps::children))
        .route("/index/map/rebuild", post(maps::rebuild))
        .route("/index/groups", get(index::groups))
        .route("/library/import", post(library::import))
        // Project detection ("همانندیابی"): find one project's folders across
        // spellings and languages, register the confirmed ones, and gather
        // their files into a library folder.
        .route("/projects/candidates", get(projects::candidates))
        // «وضعیت پیشنهادی»: a reviewable draft of the folder structure and
        // the projects the index seems to describe. The user corrects it and
        // only then are real projects created from it.
        .route(
            "/projects/proposal",
            get(proposal::show)
                .patch(proposal::patch)
                .delete(proposal::discard),
        )
        .route("/projects/proposal/build", post(proposal::build))
        .route("/projects/proposal/commit", post(proposal::commit))
        .route("/projects", get(projects::list).post(projects::create))
        .route(
            "/projects/{id}",
            get(projects::show)
                .patch(projects::update)
                .delete(projects::remove),
        )
        .route("/projects/{id}/gather", post(projects::gather))
        .route("/projects/{id}/folders", post(projects::folders))
        .route(
            "/projects/{id}/files",
            get(projects::files_list).post(projects::files_action),
        )
        // The desktop shell and the Vite dev server call this API from a
        // different origin. Authentication still happens per request via the
        // identity headers, so a permissive CORS policy does not widen access.
        .layer(
            CorsLayer::new()
                .allow_origin(Any)
                .allow_methods(Any)
                .allow_headers(Any),
        )
        .with_state(state)
}

/// Bind `addr` and serve the API until the process stops.
///
/// Shared by the standalone binary and the desktop shell, which runs the
/// server in-process behind a native window.
pub async fn serve(addr: &str, state: std::sync::Arc<AppState>) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(%addr, "{SERVICE} listening");
    axum::serve(listener, app(state)).await?;
    Ok(())
}

/// Build the production state from environment variables.
///
/// Shared by the standalone binary and the desktop shell so both attach the
/// same storage backend and operator key.
pub async fn state_from_env() -> anyhow::Result<std::sync::Arc<AppState>> {
    use anyhow::Context;

    // The operator-owned encryption key (STORE-04). Without one configured,
    // a fresh key is generated: fine while document metadata is in-memory
    // anyway, but blobs encrypted with it are unreadable after a restart.
    let operator_key = match std::env::var("RESA_DMS_OPERATOR_KEY") {
        Ok(hex) => OperatorKey::from_hex(&hex)
            .context("RESA_DMS_OPERATOR_KEY must be 64 hex characters (32 bytes)")?,
        Err(_) => {
            tracing::warn!(
                "RESA_DMS_OPERATOR_KEY not set; using an ephemeral key — \
                 encrypted blobs will be unreadable after a restart"
            );
            OperatorKey::generate()
        }
    };

    let storage_root =
        std::env::var("RESA_DMS_STORAGE_ROOT").unwrap_or_else(|_| "./data/blobs".into());
    tracing::info!(root = %storage_root, "attaching local-fs storage backend");
    let backends = vec![StorageBackend {
        name: "local".into(),
        location: BackendLocation::Internal,
        provider: std::sync::Arc::new(LocalFsProvider::new(storage_root)),
    }];

    let database_target =
        std::env::var("RESA_DMS_DATABASE_URL").unwrap_or_else(|_| "./data/resa-dms.db".to_string());
    if let Some(parent) = std::path::Path::new(&database_target).parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("cannot create database directory {parent:?}"))?;
    }

    let (db, persister, snapshot) = persist::connect(&database_target)
        .await
        .map_err(|error| error.context("failed to open the SQLite database"))?;
    let (documents, dossiers) = (snapshot.documents.len(), snapshot.dossiers.len());
    let indexed = db.entry_count().await.unwrap_or(0);

    let library_root =
        std::env::var("RESA_DMS_LIBRARY_ROOT").unwrap_or_else(|_| "./library".to_string());
    std::fs::create_dir_all(&library_root)
        .with_context(|| format!("cannot create library root {library_root:?}"))?;

    let state = std::sync::Arc::new(AppState::with_storage(backends, operator_key));
    state.attach_db(db);
    state.attach_persister(persister);
    state.restore(snapshot);
    state.set_library_root(std::path::PathBuf::from(&library_root));
    state.set_database_path(std::path::PathBuf::from(&database_target));

    tracing::info!(
        database = %database_target,
        library = %library_root,
        documents,
        dossiers,
        indexed,
        "storage attached and state restored"
    );

    Ok(state)
}

async fn healthz() -> Json<Health> {
    Json(Health {
        service: SERVICE,
        version: env!("CARGO_PKG_VERSION"),
        status: HealthStatus::Ok,
    })
}

/// Logical drives that hold user files: every mounted drive except the system
/// drive `C:`.
///
/// `C:` is the operating system; indexing it fills the catalogue with Windows
/// and program files. Only local fixed volumes are taken: networked and
/// removable drives are usually a re-share of a local disk (double counting)
/// or too slow to crawl, and Everything does not index them anyway.
pub fn user_drives() -> Vec<String> {
    #[cfg(windows)]
    {
        local_drives()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// `D:\` … `Z:\` whose volume type is `DRIVE_FIXED`.
#[cfg(windows)]
fn local_drives() -> Vec<String> {
    use std::os::windows::ffi::OsStrExt as _;

    /// `GetDriveTypeW` values.
    const DRIVE_FIXED: u32 = 3;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDriveTypeW(root_path_name: *const u16) -> u32;
    }

    (b'D'..=b'Z')
        .map(|letter| format!("{}:\\", letter as char))
        .filter(|root| {
            let wide: Vec<u16> = std::ffi::OsStr::new(root)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
            kind == DRIVE_FIXED
        })
        .collect()
}

/// Bring the index engine up once the app starts, and catalogue the machine on
/// the first launch: every drive except `C:`.
///
/// The sweep runs at most once — a marker in the settings table remembers it —
/// so an already-indexed machine starts instantly on the next launch. It is
/// pruned to exactly those roots, so a `C:` that an earlier walk picked up is
/// dropped rather than left behind. The engine handshake is *not* one-shot: it
/// runs on every launch, so a rescan later in the session still has Everything's
/// index behind it.
///
/// Both the handshake and the sweep take time — the first Everything start has
/// to read every master file table — so the work continues on a background
/// task: the window must not wait for the catalogue.
pub async fn spawn_startup_scan(state: &std::sync::Arc<AppState>) {
    let Some(db) = state.db_handle() else {
        return;
    };
    // A development or test run must be able to open the API without walking
    // every drive: `RESA_DMS_SKIP_STARTUP_SCAN=1` keeps the catalogue as it is.
    if std::env::var("RESA_DMS_SKIP_STARTUP_SCAN").as_deref() == Ok("1") {
        tracing::info!("startup scan skipped by RESA_DMS_SKIP_STARTUP_SCAN");
        return;
    }
    // Build the project-detection snapshot in the background; the first
    // "همانندیابی" search then answers from memory instead of rebuilding keys
    // for 135k folders while the user waits.
    projects::warm_cache(db.clone());
    // The version-candidate index makes «نسخه‌ها و تکراری‌ها» a few seconds
    // instead of a few minutes. Built once, in the background, so the first
    // launch after an upgrade is not delayed by it.
    {
        let db = db.clone();
        tokio::spawn(async move {
            if let Err(error) = db.ensure_name_index().await {
                tracing::warn!(%error, "could not build the version-candidate index");
            }
        });
    }
    let scan_needed = if db.flag(persist::INITIAL_SCAN_KEY).await {
        false
    } else if state
        .jobs()
        .read()
        .expect("jobs lock")
        .values()
        .any(|job| job.state == "running")
    {
        // A scan the user already started by hand counts as the first run.
        let _ = db.set_flag(persist::INITIAL_SCAN_KEY, true).await;
        false
    } else {
        true
    };

    let state = state.clone();
    tokio::spawn(async move { startup_work(state, db, scan_needed).await });
}

/// Bring the Everything engine up, then (on a first launch) catalogue every
/// drive except `C:`.
async fn startup_work(
    state: std::sync::Arc<AppState>,
    db: std::sync::Arc<persist::Database>,
    scan_needed: bool,
) {
    // Everything is what makes the sweep fast. The handshake blocks until the
    // engine's database is loaded, so it stays off the async runtime.
    match tokio::task::spawn_blocking(everything::ensure_engine).await {
        Ok(report) if report.ready => {
            tracing::info!(started = report.started, detail = %report.detail, "index engine ready");
        }
        Ok(report) => {
            tracing::warn!(
                started = report.started,
                detail = %report.detail,
                "no live Everything index; walking instead"
            );
        }
        Err(error) => tracing::warn!(%error, "index engine handshake failed"),
    }

    if !scan_needed {
        return;
    }

    // The settings page can drop drives and exclude folders; the first-run
    // sweep obeys exactly that scope.
    let scope = scope::ScanScope::load(&db).await;
    let roots = scope.roots();
    if roots.is_empty() {
        tracing::warn!("no mounted drives to index");
        return;
    }

    tracing::info!(?roots, "starting the initial index scan");
    match index::start_scan(&state, roots, None, true).await {
        Ok(job) => {
            tracing::info!(job = %job.id, "initial index scan started");
            // Mark the first run complete only when the scan actually
            // finishes. Setting it here — at start — used to strand an
            // interrupted scan: the next launch saw the flag and never
            // resumed, leaving a permanently partial index.
            let watcher_state = state.clone();
            let watcher_db = db.clone();
            let job_id = job.id.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                    let status = watcher_state
                        .jobs()
                        .read()
                        .expect("jobs lock")
                        .get(&job_id)
                        .map(|job| job.state.clone());
                    match status.as_deref() {
                        Some("running") => continue,
                        Some("done") => {
                            let _ = watcher_db.set_flag(persist::INITIAL_SCAN_KEY, true).await;
                            tracing::info!("initial index scan finished; marked complete");
                            return;
                        }
                        _ => {
                            tracing::warn!(
                                "initial index scan stopped before finishing; it will retry on the next launch"
                            );
                            return;
                        }
                    }
                }
            });
        }
        Err(error) => tracing::warn!(%error, "initial index scan could not start"),
    }
}
