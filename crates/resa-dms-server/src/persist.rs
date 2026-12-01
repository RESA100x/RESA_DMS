//! Local SQLite storage.
//!
//! RESA_DMS runs as a single-user desktop app, so the database is one file on
//! the machine — no server to install. The working set stays in memory so
//! request handlers stay synchronous and fast; every mutation is also written
//! through on a background task, and startup rehydrates memory from the file.
//!
//! Records are stored whole as JSON text, which keeps the schema stable while
//! the domain types evolve and keeps query logic in Rust where it is tested.

use std::collections::HashMap;
use std::path::Path;
use std::str::FromStr;

use futures_util::TryStreamExt as _;
use serde::Serialize;
use serde::de::DeserializeOwned;
use sqlx::Row;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

use resa_dms_common::{
    DeletionCertificate, DocumentId, PlacementPolicy, RetentionNotification, RetentionPlan,
    StatusChangedEvent, StatusPolicy,
};

use crate::documents::{DocumentRecord, ExtractedText};
use crate::dossiers::DossierRecord;

/// Files larger than this are indexed but never hashed: reading multi-gigabyte
/// media on every scan is not worth the wait.
pub const MAX_HASH_BYTES: i64 = 64 * 1024 * 1024;

/// Inclusive lower / exclusive upper bound for "everything under `prefix`".
///
/// `LIKE 'x%'` cannot use the `path` index unless case-sensitive LIKE is on,
/// so a range comparison against the same B-tree is used instead — the
/// difference is seconds versus milliseconds on a million-row index.
pub fn prefix_bounds(prefix: &str) -> (String, String) {
    let mut chars: Vec<char> = prefix.chars().collect();
    while let Some(last) = chars.pop() {
        if let Some(next) = char::from_u32(last as u32 + 1) {
            chars.push(next);
            break;
        }
    }
    (prefix.to_string(), chars.into_iter().collect())
}

/// One durable write, queued from a request handler.
pub enum PersistOp {
    Document(DocumentRecord),
    DocumentDeleted(DocumentId),
    Text(DocumentId, ExtractedText),
    Dossier(DossierRecord),
    StatusPolicy(StatusPolicy),
    PlacementPolicy(PlacementPolicy),
    RetentionPlan(RetentionPlan),
    Event(StatusChangedEvent),
    Deletion(DeletionCertificate),
    Notification(RetentionNotification),
}

/// Handle used by request handlers to enqueue durable writes.
#[derive(Clone)]
pub struct Persister {
    tx: UnboundedSender<PersistOp>,
}

impl Persister {
    pub fn send(&self, op: PersistOp) {
        if self.tx.send(op).is_err() {
            tracing::error!("persistence queue closed; write dropped");
        }
    }
}

/// Everything the server needs to rebuild its in-memory state.
#[derive(Default)]
pub struct Snapshot {
    pub documents: Vec<DocumentRecord>,
    pub texts: Vec<(DocumentId, ExtractedText)>,
    pub dossiers: Vec<DossierRecord>,
    pub status_policy: Option<StatusPolicy>,
    pub placement_policy: Option<PlacementPolicy>,
    pub retention_plan: Option<RetentionPlan>,
    pub events: Vec<StatusChangedEvent>,
    pub deletions: Vec<DeletionCertificate>,
    pub notifications: Vec<RetentionNotification>,
}

/// A file discovered on disk but not yet part of the library.
#[derive(Debug, Clone, Serialize)]
pub struct FsEntry {
    pub id: String,
    pub path: String,
    pub name: String,
    pub ext: String,
    pub size: i64,
    pub modified_at: i64,
    pub hash: Option<String>,
    pub state: String,
}

/// Filter for the index listing.
#[derive(Debug, Default, Clone)]
pub struct EntryQuery {
    pub text: Option<String>,
    pub ext: Option<String>,
    pub root: Option<String>,
    pub limit: i64,
    pub offset: i64,
}

/// A file-search request: free text plus the filters the UI exposes.
#[derive(Debug, Default, Clone)]
pub struct FileQuery {
    /// Matched against the file name through the trigram index.
    pub text: Option<String>,
    pub exts: Vec<String>,
    /// Folder to search under (`D:\کار`), as a path range.
    pub prefix: Option<String>,
    pub min_bytes: Option<i64>,
    pub max_bytes: Option<i64>,
    pub after: Option<i64>,
    pub before: Option<i64>,
    /// `hashed`, `unhashed`, `error` or `oversize`.
    pub only: Option<String>,
    /// `name`, `size`, `date`, `ext` or `path`.
    pub sort: Option<String>,
    pub descending: bool,
    pub limit: i64,
    pub offset: i64,
}

/// A page of search results plus what the caller needs to render it.
pub struct FilePage {
    pub total: i64,
    pub total_bytes: i64,
    pub items: Vec<FsEntry>,
    pub folders: Vec<crate::maps::FolderNode>,
    pub took_ms: u64,
}

/// One bound parameter; the search builder collects these in SQL order.
#[derive(Debug, Clone)]
enum Bind {
    Text(String),
    Int(i64),
}

fn args_of(binds: &[Bind]) -> anyhow::Result<sqlx::sqlite::SqliteArguments<'static>> {
    let mut args = sqlx::sqlite::SqliteArguments::default();
    for bind in binds {
        match bind {
            Bind::Text(value) => sqlx::Arguments::add(&mut args, value.clone())
                .map_err(|error| anyhow::anyhow!(error.to_string()))?,
            Bind::Int(value) => sqlx::Arguments::add(&mut args, *value)
                .map_err(|error| anyhow::anyhow!(error.to_string()))?,
        }
    }
    Ok(args)
}

/// Shortest term the trigram tokenizer can serve.
const TRIGRAM_MIN: usize = 3;

/// How many folder-name matches are folded into a file search. Each match
/// becomes one `path` range, so this is also the ceiling on the query's size.
const FOLDER_MATCH_LIMIT: usize = 200;

/// FTS5 wants a quoted phrase; quotes inside the term are doubled.
fn fts_phrase(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

/// Neutralise LIKE wildcards in user input.
fn escape_like(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        if matches!(character, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(character);
    }
    out
}

/// Whitelisted sort columns — never interpolate user input into SQL.
fn order_clause(sort: Option<&str>, descending: bool) -> String {
    let column = match sort.unwrap_or("date") {
        "name" => "name",
        "size" => "size",
        "ext" => "ext",
        "path" => "path",
        _ => "modified_at",
    };
    let direction = if descending { "DESC" } else { "ASC" };
    format!("{column} {direction}, path ASC")
}

/// The single SQLite database: durable records plus the discovery index.
pub struct Database {
    pool: SqlitePool,
}

impl Database {
    pub async fn connect(target: &str) -> anyhow::Result<Self> {
        let options = if target.starts_with("sqlite:") {
            SqliteConnectOptions::from_str(target)?.create_if_missing(true)
        } else {
            SqliteConnectOptions::new()
                .filename(Path::new(target))
                .create_if_missing(true)
        };

        // Indexing writes millions of rows; the duct-tape settings matter.
        // WAL + `synchronous = NORMAL` keeps the last commit recoverable across
        // a crash while dropping the per-commit fsync that dominates a bulk
        // load, and a large page cache stops the upsert from re-reading the
        // same B-tree pages for every file.
        let options = options
            .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
            .synchronous(sqlx::sqlite::SqliteSynchronous::Normal)
            .busy_timeout(std::time::Duration::from_secs(30))
            .pragma("cache_size", "-131072")
            .pragma("temp_store", "memory")
            .pragma("mmap_size", "1073741824");

        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await?;

        let db = Self { pool };
        db.migrate().await?;
        Ok(db)
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    async fn migrate(&self) -> anyhow::Result<()> {
        sqlx::raw_sql(
            r#"
            PRAGMA journal_mode = WAL;
            CREATE TABLE IF NOT EXISTS documents (
                id TEXT PRIMARY KEY, payload TEXT NOT NULL,
                updated_at TEXT NOT NULL DEFAULT (datetime('now')));
            CREATE TABLE IF NOT EXISTS document_texts (
                document_id TEXT PRIMARY KEY, payload TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS dossiers (
                id TEXT PRIMARY KEY, payload TEXT NOT NULL,
                updated_at TEXT NOT NULL DEFAULT (datetime('now')));
            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY, payload TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS status_events (
                seq INTEGER PRIMARY KEY, payload TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS deletion_certificates (
                seq INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT UNIQUE NOT NULL,
                payload TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS retention_notifications (
                seq INTEGER PRIMARY KEY AUTOINCREMENT, payload TEXT NOT NULL);

            CREATE TABLE IF NOT EXISTS scan_roots (
                path TEXT PRIMARY KEY, added_at TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS fs_entries (
                id TEXT PRIMARY KEY, path TEXT UNIQUE NOT NULL, name TEXT NOT NULL,
                ext TEXT NOT NULL, size INTEGER NOT NULL, modified_at INTEGER NOT NULL,
                hash TEXT, state TEXT NOT NULL DEFAULT 'discovered',
                root TEXT NOT NULL DEFAULT '', scanned_at TEXT NOT NULL);
            -- Covering index: grouping by hash needs `size` too, and without
            -- it SQLite does a random row lookup per entry (12s on 1.2M rows).
            DROP INDEX IF EXISTS fs_entries_hash;
            CREATE INDEX IF NOT EXISTS fs_entries_hash_size ON fs_entries(hash, size);
            CREATE INDEX IF NOT EXISTS fs_entries_ext ON fs_entries(ext);
            CREATE INDEX IF NOT EXISTS fs_entries_name ON fs_entries(name);
            CREATE INDEX IF NOT EXISTS fs_entries_state ON fs_entries(state);

            -- Folder rollup for the file map. One row per directory means the
            -- map is two indexed lookups instead of a full aggregation over a
            -- million-row table. Derived data: rebuilt from fs_entries by
            -- `rebuild_folder_rollup`, never written by request handlers.
            CREATE TABLE IF NOT EXISTS fs_folders (
                path TEXT PRIMARY KEY,
                parent TEXT NOT NULL,
                name TEXT NOT NULL,
                files INTEGER NOT NULL,
                bytes INTEGER NOT NULL,
                dirs INTEGER NOT NULL,
                direct_files INTEGER NOT NULL,
                direct_bytes INTEGER NOT NULL);
            CREATE INDEX IF NOT EXISTS fs_folders_parent ON fs_folders(parent);

            -- File-name search. Trigram tokenising makes `LIKE '%term%'` an
            -- index lookup instead of a scan over a million rows, which is what
            -- keeps the search box responsive.
            CREATE VIRTUAL TABLE IF NOT EXISTS fs_entries_fts USING fts5(
                name, content='fs_entries', content_rowid='rowid', tokenize='trigram');
            CREATE TRIGGER IF NOT EXISTS fs_entries_fts_ai AFTER INSERT ON fs_entries BEGIN
                INSERT INTO fs_entries_fts(rowid, name) VALUES (new.rowid, new.name);
            END;
            CREATE TRIGGER IF NOT EXISTS fs_entries_fts_ad AFTER DELETE ON fs_entries BEGIN
                INSERT INTO fs_entries_fts(fs_entries_fts, rowid, name)
                VALUES ('delete', old.rowid, old.name);
            END;
            -- Only the name is indexed, so a hash write must not touch the
            -- search index: `UPDATE OF name` keeps rescans cheap.
            CREATE TRIGGER IF NOT EXISTS fs_entries_fts_au AFTER UPDATE OF name ON fs_entries BEGIN
                INSERT INTO fs_entries_fts(fs_entries_fts, rowid, name)
                VALUES ('delete', old.rowid, old.name);
                INSERT INTO fs_entries_fts(rowid, name) VALUES (new.rowid, new.name);
            END;

            CREATE TABLE IF NOT EXISTS document_files (
                document_id TEXT NOT NULL, entry_id TEXT, library_path TEXT NOT NULL,
                source_path TEXT NOT NULL, added_at TEXT NOT NULL,
                PRIMARY KEY (document_id, library_path));

            -- Confirmed projects ("همانندیابی"): the name variants and the
            -- folders the user ticked, plus the last gather report.
            CREATE TABLE IF NOT EXISTS projects (
                id TEXT PRIMARY KEY, payload TEXT NOT NULL,
                updated_at TEXT NOT NULL DEFAULT (datetime('now')));
            -- One row per file a gather run copied, so a re-run skips whatever
            -- already reached the library folder.
            CREATE TABLE IF NOT EXISTS project_files (
                project_id TEXT NOT NULL, entry_id TEXT, library_path TEXT NOT NULL,
                source_path TEXT NOT NULL, added_at TEXT NOT NULL,
                name TEXT, ext TEXT, hash TEXT,
                size INTEGER NOT NULL DEFAULT 0,
                modified_at INTEGER NOT NULL DEFAULT 0,
                version INTEGER, state TEXT,
                PRIMARY KEY (project_id, source_path));
            CREATE INDEX IF NOT EXISTS project_files_project ON project_files(project_id);
            "#,
        )
        .execute(&self.pool)
        .await?;

        // Added after the first release; SQLite has no ADD COLUMN IF NOT
        // EXISTS, so a duplicate-column error on an up-to-date database is
        // expected and ignored.
        let _ = sqlx::raw_sql(
            "ALTER TABLE fs_entries ADD COLUMN hash_error INTEGER NOT NULL DEFAULT 0",
        )
        .execute(&self.pool)
        .await;

        // `project_files` grew the file facts a version check needs: what the
        // file is, how big it is, whether it changed, and which version of its
        // name group it is.
        for statement in [
            "ALTER TABLE project_files ADD COLUMN name TEXT",
            "ALTER TABLE project_files ADD COLUMN ext TEXT",
            "ALTER TABLE project_files ADD COLUMN hash TEXT",
            "ALTER TABLE project_files ADD COLUMN size INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE project_files ADD COLUMN modified_at INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE project_files ADD COLUMN version INTEGER",
            "ALTER TABLE project_files ADD COLUMN state TEXT",
        ] {
            let _ = sqlx::raw_sql(statement).execute(&self.pool).await;
        }

        Ok(())
    }

    pub async fn load(&self) -> anyhow::Result<Snapshot> {
        let mut snapshot = Snapshot::default();

        for row in sqlx::query("SELECT payload FROM documents")
            .fetch_all(&self.pool)
            .await?
        {
            snapshot
                .documents
                .push(decode_text(row.try_get("payload")?)?);
        }
        for row in sqlx::query("SELECT document_id, payload FROM document_texts")
            .fetch_all(&self.pool)
            .await?
        {
            let id: String = row.try_get("document_id")?;
            let text: ExtractedText = decode_text(row.try_get("payload")?)?;
            if let Ok(id) = id.parse::<uuid::Uuid>() {
                snapshot.texts.push((DocumentId(id), text));
            }
        }
        for row in sqlx::query("SELECT payload FROM dossiers")
            .fetch_all(&self.pool)
            .await?
        {
            snapshot
                .dossiers
                .push(decode_text(row.try_get("payload")?)?);
        }
        for row in sqlx::query("SELECT key, payload FROM settings")
            .fetch_all(&self.pool)
            .await?
        {
            let key: String = row.try_get("key")?;
            let payload = row.try_get("payload")?;
            match key.as_str() {
                "status_policy" => snapshot.status_policy = Some(decode_text(payload)?),
                "placement_policy" => snapshot.placement_policy = Some(decode_text(payload)?),
                "retention_plan" => snapshot.retention_plan = Some(decode_text(payload)?),
                // Derived index metadata: owned by the file-map rollup.
                "fs_folders_entries" | "fs_folders_built_at" | "fs_folders_summary"
                | "fs_folders_count"
                | "fs_entries_fts_rows" | "fs_entries_fts_built_at"
                | "index_initial_scan_done"
                // The suggested-organisation draft: a JSON document the
                // proposal module owns, restored on demand rather than held
                // in the in-memory snapshot.
                | "project_proposal" => {}
                other => tracing::warn!(key = other, "ignoring unknown settings row"),
            }
        }
        for row in sqlx::query("SELECT payload FROM status_events ORDER BY seq")
            .fetch_all(&self.pool)
            .await?
        {
            snapshot.events.push(decode_text(row.try_get("payload")?)?);
        }
        for row in sqlx::query("SELECT payload FROM deletion_certificates ORDER BY seq")
            .fetch_all(&self.pool)
            .await?
        {
            snapshot
                .deletions
                .push(decode_text(row.try_get("payload")?)?);
        }
        for row in sqlx::query("SELECT payload FROM retention_notifications ORDER BY seq")
            .fetch_all(&self.pool)
            .await?
        {
            snapshot
                .notifications
                .push(decode_text(row.try_get("payload")?)?);
        }

        Ok(snapshot)
    }

    // --- discovery index ---------------------------------------------------

    pub async fn add_root(&self, path: &str) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT OR IGNORE INTO scan_roots (path, added_at) VALUES (?, datetime('now'))",
        )
        .bind(path)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// A boolean marker in the settings table (`true`/`false` as JSON).
    pub async fn flag(&self, key: &str) -> bool {
        self.setting_value(key).await.as_deref() == Some("true")
    }

    /// Write a boolean marker. Used to remember that the first-run scan has
    /// already been kicked off so a restart does not re-index the machine.
    pub async fn set_flag(&self, key: &str, value: bool) -> anyhow::Result<()> {
        write_setting(&self.pool, key, &value).await
    }

    pub async fn roots(&self) -> anyhow::Result<Vec<String>> {
        let rows = sqlx::query("SELECT path FROM scan_roots ORDER BY added_at")
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(|row| Ok(row.try_get("path")?)).collect()
    }

    /// Replace the recorded root set, for a scan that is meant to define the
    /// whole index ("everything except `C:`") rather than add to it.
    pub async fn replace_roots(&self, roots: &[String]) -> anyhow::Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM scan_roots")
            .execute(&mut *tx)
            .await?;
        for root in roots {
            sqlx::query(
                "INSERT OR IGNORE INTO scan_roots (path, added_at) VALUES (?, datetime('now'))",
            )
            .bind(root)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn upsert_entries(&self, entries: &[FsEntry]) -> anyhow::Result<()> {
        let mut tx = self.pool.begin().await?;
        for entry in entries {
            sqlx::query(
                "INSERT INTO fs_entries
                    (id, path, name, ext, size, modified_at, hash, state, root, scanned_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, datetime('now'))
                 ON CONFLICT(path) DO UPDATE SET
                    name = excluded.name, ext = excluded.ext, size = excluded.size,
                    modified_at = excluded.modified_at,
                    hash = COALESCE(excluded.hash, fs_entries.hash),
                    hash_error = CASE
                        WHEN fs_entries.size <> excluded.size
                          OR fs_entries.modified_at <> excluded.modified_at
                        THEN 0 ELSE fs_entries.hash_error END,
                    scanned_at = datetime('now')
                 -- An unchanged file is already indexed; rewriting its row
                 -- would churn every index page for no gain, and re-scanning a
                 -- settled drive is the common case.
                 WHERE fs_entries.size <> excluded.size
                    OR fs_entries.modified_at <> excluded.modified_at",
            )
            .bind(&entry.id)
            .bind(&entry.path)
            .bind(&entry.name)
            .bind(&entry.ext)
            .bind(entry.size)
            .bind(entry.modified_at)
            .bind(&entry.hash)
            .bind(&entry.state)
            .bind("")
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn list_entries(&self, query: &EntryQuery) -> anyhow::Result<Vec<FsEntry>> {
        let mut sql = String::from(
            "SELECT id, path, name, ext, size, modified_at, hash, state FROM fs_entries WHERE 1=1",
        );
        if query.text.as_deref().is_some_and(|t| !t.is_empty()) {
            sql.push_str(" AND (name LIKE ? OR path LIKE ?)");
        }
        if query.ext.as_deref().is_some_and(|e| !e.is_empty()) {
            sql.push_str(" AND ext = ?");
        }
        if query.root.as_deref().is_some_and(|r| !r.is_empty()) {
            sql.push_str(" AND path LIKE ?");
        }
        sql.push_str(" ORDER BY modified_at DESC LIMIT ? OFFSET ?");

        let mut q = sqlx::query(&sql);
        if let Some(text) = query.text.as_deref().filter(|t| !t.is_empty()) {
            let like = format!("%{text}%");
            q = q.bind(like.clone()).bind(like);
        }
        if let Some(ext) = query.ext.as_deref().filter(|e| !e.is_empty()) {
            q = q.bind(ext.to_string());
        }
        if let Some(root) = query.root.as_deref().filter(|r| !r.is_empty()) {
            q = q.bind(format!("{root}%"));
        }
        q = q.bind(query.limit).bind(query.offset);

        let rows = q.fetch_all(&self.pool).await?;
        rows.iter().map(row_to_entry).collect()
    }

    pub async fn entries_by_ids(&self, ids: &[String]) -> anyhow::Result<Vec<FsEntry>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = vec!["?"; ids.len()].join(",");
        let sql = format!(
            "SELECT id, path, name, ext, size, modified_at, hash, state \
             FROM fs_entries WHERE id IN ({placeholders})"
        );
        let mut q = sqlx::query(&sql);
        for id in ids {
            q = q.bind(id);
        }
        let rows = q.fetch_all(&self.pool).await?;
        rows.iter().map(row_to_entry).collect()
    }

    /// `path -> (size, modified_at, hash)` for every indexed file. A rescan
    /// uses this to skip hashing files that have not changed since last time.
    pub async fn fingerprints(
        &self,
    ) -> anyhow::Result<HashMap<String, (i64, i64, Option<String>)>> {
        let rows = sqlx::query("SELECT path, size, modified_at, hash FROM fs_entries")
            .fetch_all(&self.pool)
            .await?;
        let mut map = HashMap::with_capacity(rows.len());
        for row in &rows {
            map.insert(
                row.try_get("path")?,
                (
                    row.try_get("size")?,
                    row.try_get("modified_at")?,
                    row.try_get("hash")?,
                ),
            );
        }
        Ok(map)
    }

    /// The subset of `paths` the catalogue actually holds, with their sizes.
    ///
    /// Deletion goes through this first: the API must never remove a path that
    /// the index does not know, so a bug in the UI cannot delete arbitrary
    /// files.
    pub async fn paths_in_index(&self, paths: &[String]) -> anyhow::Result<Vec<(String, i64)>> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = vec!["?"; paths.len()].join(",");
        let sql = format!("SELECT path, size FROM fs_entries WHERE path IN ({placeholders})");
        let mut query = sqlx::query(&sql);
        for path in paths {
            query = query.bind(path);
        }
        let rows = query.fetch_all(&self.pool).await?;
        rows.iter()
            .map(|row| Ok((row.try_get("path")?, row.try_get("size")?)))
            .collect()
    }

    /// Drop entries whose files no longer exist on disk.
    ///
    /// The search index follows through the `fs_entries_fts_ad` trigger, so a
    /// deleted file stops appearing in results immediately.
    pub async fn forget_paths(&self, paths: &[String]) -> anyhow::Result<i64> {
        if paths.is_empty() {
            return Ok(0);
        }
        let placeholders = vec!["?"; paths.len()].join(",");
        let sql = format!("DELETE FROM fs_entries WHERE path IN ({placeholders})");
        let mut query = sqlx::query(&sql);
        for path in paths {
            query = query.bind(path);
        }
        let result = query.execute(&self.pool).await?;
        Ok(result.rows_affected() as i64)
    }

    /// Write a consistent snapshot of the whole catalogue to `target`.
    ///
    /// `VACUUM INTO` is SQLite's own answer to "copy this database while it is
    /// open": it takes a read lock, writes a compacted copy, and never leaves a
    /// half-written file behind. The target must not exist yet.
    pub async fn backup_to(&self, target: &std::path::Path) -> anyhow::Result<()> {
        let target = target.to_string_lossy().to_string();
        sqlx::query("VACUUM INTO ?1")
            .bind(target)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Hashes shared by more than one file, biggest reclaimable win first.
    /// Doing this in SQLite keeps a million-row index out of the process.
    pub async fn duplicate_hashes(&self, limit: i64) -> anyhow::Result<Vec<String>> {
        let rows = sqlx::query(
            "SELECT hash, COALESCE(SUM(size), 0) - COALESCE(MAX(size), 0) AS wasted \
             FROM fs_entries \
             WHERE hash IS NOT NULL \
             GROUP BY hash HAVING COUNT(*) > 1 AND COUNT(*) <= 200 \
             ORDER BY wasted DESC LIMIT ?",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(|row| Ok(row.try_get("hash")?)).collect()
    }

    /// Names (case-insensitive) that repeat with at least two different
    /// hashes — the candidate set for probable-version detection.
    ///
    /// `MIN(hash) <> MAX(hash)` says "more than one distinct hash" without the
    /// per-group temp set `COUNT(DISTINCT …)` builds, which is what made this
    /// query take minutes on a million rows.
    pub async fn version_name_candidates(&self, limit: i64) -> anyhow::Result<Vec<String>> {
        let rows = sqlx::query(
            "SELECT lower(name) AS lname, COUNT(*) AS c \
             FROM fs_entries \
             WHERE hash IS NOT NULL \
             GROUP BY lname \
             HAVING c > 1 AND c <= 50 AND MIN(hash) <> MAX(hash) \
             ORDER BY c DESC LIMIT ?",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(|row| Ok(row.try_get("lname")?)).collect()
    }

    pub async fn entries_by_hashes(&self, hashes: &[String]) -> anyhow::Result<Vec<FsEntry>> {
        if hashes.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = vec!["?"; hashes.len()].join(",");
        let sql = format!(
            "SELECT id, path, name, ext, size, modified_at, hash, state \
             FROM fs_entries WHERE hash IN ({placeholders}) ORDER BY path"
        );
        let mut query = sqlx::query(&sql);
        for hash in hashes {
            query = query.bind(hash);
        }
        let rows = query.fetch_all(&self.pool).await?;
        rows.iter().map(row_to_entry).collect()
    }

    pub async fn entries_by_names(&self, names: &[String]) -> anyhow::Result<Vec<FsEntry>> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = vec!["?"; names.len()].join(",");
        let sql = format!(
            "SELECT id, path, name, ext, size, modified_at, hash, state \
             FROM fs_entries WHERE lower(name) IN ({placeholders}) ORDER BY name, path"
        );
        let mut query = sqlx::query(&sql);
        for name in names {
            query = query.bind(name);
        }
        let rows = query.fetch_all(&self.pool).await?;
        rows.iter().map(row_to_entry).collect()
    }

    /// Files still waiting for a content hash, oldest scan first.
    pub async fn entries_needing_hash(&self, limit: i64) -> anyhow::Result<Vec<FsEntry>> {
        let rows = sqlx::query(
            "SELECT id, path, name, ext, size, modified_at, hash, state \
             FROM fs_entries \
             WHERE hash IS NULL AND hash_error = 0 AND size > 0 AND size <= ? \
             ORDER BY scanned_at LIMIT ?",
        )
        .bind(MAX_HASH_BYTES)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(row_to_entry).collect()
    }

    pub async fn pending_hash_count(&self) -> anyhow::Result<i64> {
        let row = sqlx::query(
            "SELECT COUNT(*) AS n FROM fs_entries \
             WHERE hash IS NULL AND hash_error = 0 AND size > 0 AND size <= ?",
        )
        .bind(MAX_HASH_BYTES)
        .fetch_one(&self.pool)
        .await?;
        Ok(row.try_get("n")?)
    }

    pub async fn set_hashes(&self, hashes: &[(String, String)]) -> anyhow::Result<()> {
        if hashes.is_empty() {
            return Ok(());
        }
        let mut tx = self.pool.begin().await?;
        for (id, hash) in hashes {
            sqlx::query("UPDATE fs_entries SET hash = ? WHERE id = ?")
                .bind(hash)
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Files that could not be read: never retry them in the same pass, or a
    /// locked or deleted file would spin the hashing loop forever.
    pub async fn mark_hash_errors(&self, ids: &[String]) -> anyhow::Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut tx = self.pool.begin().await?;
        for id in ids {
            sqlx::query("UPDATE fs_entries SET hash_error = 1 WHERE id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn entry_count(&self) -> anyhow::Result<i64> {
        let row = sqlx::query("SELECT COUNT(*) AS n FROM fs_entries")
            .fetch_one(&self.pool)
            .await?;
        Ok(row.try_get("n")?)
    }

    /// Build the index the version-candidate query needs, if it is missing.
    ///
    /// `GROUP BY lower(name)` over a million hashed rows needs the rows in
    /// name order or SQLite builds a temp b-tree first — minutes instead of
    /// seconds. The index is created in the background so a first run after
    /// an upgrade never stalls startup.
    pub async fn ensure_name_index(&self) -> anyhow::Result<bool> {
        let exists: Option<String> = sqlx::query(
            "SELECT name FROM sqlite_master WHERE type = 'index' AND name = 'fs_entries_lname_hash'",
        )
        .fetch_optional(&self.pool)
        .await?
        .and_then(|row| row.try_get("name").ok());
        if exists.is_some() {
            return Ok(false);
        }
        let started = std::time::Instant::now();
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS fs_entries_lname_hash \
             ON fs_entries(lower(name), hash) WHERE hash IS NOT NULL",
        )
        .execute(&self.pool)
        .await?;
        // Building an index over a million rows writes ~100 MB into the WAL.
        // Folding it back into the database keeps every later read from
        // walking a huge log.
        let _ = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(&self.pool)
            .await;
        tracing::info!(
            elapsed_ms = started.elapsed().as_millis() as u64,
            "version-candidate index built"
        );
        Ok(true)
    }

    /// Drive / type / time breakdowns plus totals.
    ///
    /// When the rollup is current everything except the drive list comes from
    /// the summary captured during the rollup pass, and the drive list is one
    /// indexed lookup — the whole map is then a few milliseconds instead of
    /// four aggregations over a million rows.
    pub async fn file_map(&self) -> anyhow::Result<crate::maps::FileMap> {
        let rollup = self.rollup_status().await?;
        if !rollup.stale
            && let Some(stats) = self
                .setting_json::<crate::maps::MapStats>(ROLLUP_SUMMARY_KEY)
                .await
        {
            let drives = self
                .rollup_children("", 64)
                .await?
                .into_iter()
                .map(|node| crate::maps::MapBucket {
                    name: node.name,
                    files: node.files,
                    bytes: node.bytes,
                })
                .collect();
            return Ok(crate::maps::FileMap {
                total_files: stats.total_files,
                total_bytes: stats.total_bytes,
                hashed_files: stats.hashed_files,
                drives,
                types: stats.types,
                months: stats.months,
                from_rollup: true,
                rollup,
            });
        }

        // The alias must not collide with a real column: `fs_entries` has a
        // `name` column, and SQLite prefers the column over the alias, which
        // silently grouped by file name instead of by drive/type/month.
        let totals = sqlx::query(
            "SELECT COUNT(*) AS files, COALESCE(SUM(size), 0) AS bytes, \
                    COUNT(hash) AS hashed \
             FROM fs_entries",
        )
        .fetch_one(&self.pool)
        .await?;

        let drives = sqlx::query(
            "SELECT substr(path, 1, 2) AS bucket, COUNT(*) AS files, \
                    COALESCE(SUM(size), 0) AS bytes \
             FROM fs_entries GROUP BY bucket ORDER BY bytes DESC",
        )
        .fetch_all(&self.pool)
        .await?;

        let types = sqlx::query(
            "SELECT CASE WHEN ext = '' THEN '(بدون پسوند)' ELSE ext END AS bucket, \
                    COUNT(*) AS files, COALESCE(SUM(size), 0) AS bytes \
             FROM fs_entries GROUP BY ext ORDER BY bytes DESC LIMIT 30",
        )
        .fetch_all(&self.pool)
        .await?;

        let months = sqlx::query(
            "SELECT strftime('%Y-%m', modified_at, 'unixepoch') AS bucket, \
                    COUNT(*) AS files, COALESCE(SUM(size), 0) AS bytes \
             FROM fs_entries WHERE modified_at > 0 \
                    AND modified_at BETWEEN 631152000 \
                        AND strftime('%s', 'now') + 31536000 \
             GROUP BY bucket ORDER BY bucket DESC LIMIT 30",
        )
        .fetch_all(&self.pool)
        .await?;

        Ok(crate::maps::FileMap {
            total_files: totals.try_get("files")?,
            total_bytes: totals.try_get("bytes")?,
            hashed_files: totals.try_get("hashed")?,
            drives: collect(&drives)?,
            types: collect(&types)?,
            months: collect(&months)?,
            from_rollup: false,
            rollup,
        })
    }

    /// Immediate children of `prefix`, with the file count and bytes below
    /// each one. Character-based `length`/`substr` keeps multi-byte Persian
    /// folder names intact.
    pub async fn folder_children(
        &self,
        prefix: &str,
        limit: i64,
    ) -> anyhow::Result<Vec<crate::maps::MapBucket>> {
        let (lower, upper) = prefix_bounds(prefix);
        let rows = sqlx::query(
            "SELECT \
               CASE WHEN instr(substr(path, length(?) + 2), '\\') > 0 \
                    THEN substr(substr(path, length(?) + 2), 1, \
                                instr(substr(path, length(?) + 2), '\\') - 1) \
                    ELSE substr(path, length(?) + 2) END AS bucket, \
               COUNT(*) AS files, COALESCE(SUM(size), 0) AS bytes \
             FROM fs_entries \
             WHERE path >= ? AND path < ? AND length(path) > length(?) \
             GROUP BY bucket ORDER BY bytes DESC LIMIT ?",
        )
        .bind(prefix)
        .bind(prefix)
        .bind(prefix)
        .bind(prefix)
        .bind(lower)
        .bind(upper)
        .bind(prefix)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        collect(&rows)
    }

    /// How the file-map rollup compares with the live index.
    pub async fn rollup_status(&self) -> anyhow::Result<crate::maps::RollupStatus> {
        // The folder count is captured when the rollup is rebuilt; counting
        // the table instead is a scan that queues behind every other query.
        let folders = match self
            .setting_value(ROLLUP_FOLDERS_KEY)
            .await
            .and_then(|value| value.parse::<i64>().ok())
        {
            Some(count) => count,
            None => sqlx::query("SELECT COUNT(*) AS n FROM fs_folders")
                .fetch_one(&self.pool)
                .await?
                .try_get("n")?,
        };
        let indexed: i64 = sqlx::query("SELECT COUNT(*) AS n FROM fs_entries")
            .fetch_one(&self.pool)
            .await?
            .try_get("n")?;
        let rolled = self
            .setting_value(ROLLUP_ENTRIES_KEY)
            .await
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or(-1);

        Ok(crate::maps::RollupStatus {
            built: folders > 0,
            stale: folders == 0 || rolled != indexed,
            folders,
            indexed_entries: indexed,
            rolled_entries: rolled.max(0),
            built_at: self.setting_value(ROLLUP_BUILT_AT_KEY).await,
        })
    }

    async fn setting_value(&self, key: &str) -> Option<String> {
        self.setting_raw(key)
            .await
            .map(|value| value.trim_matches('"').to_string())
    }

    async fn setting_raw(&self, key: &str) -> Option<String> {
        sqlx::query("SELECT payload FROM settings WHERE key = ?")
            .bind(key)
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten()
            .and_then(|row| row.try_get::<String, _>("payload").ok())
    }

    /// When the folder rollup was last rebuilt. Used as a cache revision: the
    /// project detector can reuse its snapshot until the index changes.
    pub async fn rollup_built_at(&self) -> Option<String> {
        self.setting_raw(ROLLUP_BUILT_AT_KEY).await
    }

    /// Read a JSON document out of the `settings` table. The suggested
    /// organisation draft lives here, so it survives a restart.
    pub async fn read_json_setting<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        self.setting_json(key).await
    }

    /// Write a JSON document into the `settings` table.
    pub async fn write_json_setting<T: Serialize>(
        &self,
        key: &str,
        value: &T,
    ) -> anyhow::Result<()> {
        write_setting(&self.pool, key, value).await
    }

    /// Drop a setting entirely, so a cleared draft leaves no trace.
    pub async fn clear_setting(&self, key: &str) -> anyhow::Result<()> {
        sqlx::query("DELETE FROM settings WHERE key = ?")
            .bind(key)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn setting_json<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        serde_json::from_str(&self.setting_raw(key).await?).ok()
    }

    /// Fold `fs_entries` into one row per folder: subtree file/byte totals plus
    /// what sits directly in each folder. Paths are read in sorted order and
    /// aggregated with a stack, so this is one sequential pass over the index
    /// instead of a per-folder query. This is what makes the file map instant.
    pub async fn rebuild_folder_rollup(&self) -> anyhow::Result<crate::maps::RollupReport> {
        let started = std::time::Instant::now();
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM fs_folders")
            .execute(&mut *tx)
            .await?;

        let mut stack: Vec<RollupFrame> = Vec::new();
        let mut rows: Vec<crate::maps::FolderNode> = Vec::with_capacity(4096);
        let mut entries = 0i64;
        let mut folders = 0i64;
        let mut total_bytes = 0i64;
        let mut types: HashMap<String, (i64, i64)> = HashMap::new();
        let mut months: HashMap<String, (i64, i64)> = HashMap::new();
        // Clocks on external drives are often wrong; a month far in the future
        // is noise, so the timeline stops a year past today.
        let month_ceiling = jiff::Timestamp::now().as_second() + 31_536_000;

        // One pass feeds both halves of the file map: the folder tree and the
        // type / month breakdowns.
        let mut stream =
            sqlx::query("SELECT path, size, ext, modified_at FROM fs_entries ORDER BY path")
                .fetch(&self.pool);
        while let Some(row) = stream.try_next().await? {
            let path: String = row.try_get("path")?;
            let size: i64 = row.try_get("size").unwrap_or(0);
            let ext: String = row.try_get("ext").unwrap_or_default();
            let modified_at: i64 = row.try_get("modified_at").unwrap_or(0);
            entries += 1;
            total_bytes += size;
            folders += rollup_push(&mut stack, &mut rows, &path, size);

            let kind = if ext.is_empty() {
                "(بدون پسوند)".to_string()
            } else {
                ext
            };
            let bucket = types.entry(kind).or_insert((0, 0));
            bucket.0 += 1;
            bucket.1 += size;

            if let Some(month) = year_month(modified_at, month_ceiling) {
                let bucket = months.entry(month).or_insert((0, 0));
                bucket.0 += 1;
                bucket.1 += size;
            }

            if rows.len() >= 4096 {
                flush_folders(&mut tx, &mut rows).await?;
            }
        }
        drop(stream);
        while !stack.is_empty() {
            rollup_pop(&mut stack, &mut rows);
        }
        flush_folders(&mut tx, &mut rows).await?;
        tx.commit().await?;

        let hashed: i64 = sqlx::query("SELECT COUNT(hash) AS n FROM fs_entries")
            .fetch_one(&self.pool)
            .await?
            .try_get("n")?;

        let stats = crate::maps::MapStats {
            total_files: entries,
            total_bytes,
            hashed_files: hashed,
            types: top_buckets(types, 30),
            months: newest_months(months, 30),
        };
        write_setting(&self.pool, ROLLUP_SUMMARY_KEY, &stats).await?;

        let built_at = jiff::Timestamp::now().to_string();
        write_setting(&self.pool, ROLLUP_ENTRIES_KEY, &entries).await?;
        write_setting(&self.pool, ROLLUP_FOLDERS_KEY, &folders).await?;
        write_setting(&self.pool, ROLLUP_BUILT_AT_KEY, &built_at).await?;

        Ok(crate::maps::RollupReport {
            folders,
            entries,
            elapsed_ms: started.elapsed().as_millis() as u64,
        })
    }

    /// Immediate subfolders of `prefix` from the rollup — one indexed lookup,
    /// no aggregation. `prefix` is a folder path (`D:`, `D:\کار`).
    pub async fn rollup_children(
        &self,
        prefix: &str,
        limit: i64,
    ) -> anyhow::Result<Vec<crate::maps::FolderNode>> {
        let rows = sqlx::query(
            "SELECT path, parent, name, files, bytes, dirs, direct_files, direct_bytes \
             FROM fs_folders WHERE parent = ? ORDER BY bytes DESC, name LIMIT ?",
        )
        .bind(prefix)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(row_to_folder).collect()
    }

    /// The trigram search index (`fs_entries_fts`) against the live index.
    ///
    /// Counting the FTS table itself is a full scan of the trigram index —
    /// minutes on a million rows — so the row count is taken from the marker
    /// written at rebuild time. The triggers keep the FTS in step with
    /// `fs_entries`, so a missing marker simply means "built by the triggers"
    /// and the entry count is the truth.
    pub async fn search_index_status(&self) -> anyhow::Result<crate::maps::SearchIndex> {
        let entries: i64 = sqlx::query("SELECT COUNT(*) AS n FROM fs_entries")
            .fetch_one(&self.pool)
            .await?
            .try_get("n")?;
        let marked = self
            .setting_value(SEARCH_ROWS_KEY)
            .await
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or(-1);
        let indexed = if marked >= 0 { marked } else { entries };

        Ok(crate::maps::SearchIndex {
            indexed_rows: indexed,
            entries,
            // A missing marker means the index was built by the triggers while
            // rows were written, not by an explicit rebuild — the row counts
            // are still the truth, so only a mismatch counts as stale.
            stale: marked >= 0 && marked != entries,
            built_at: self.setting_value(SEARCH_BUILT_AT_KEY).await,
        })
    }

    /// Rebuild the trigram index from `fs_entries` (about 18 s on 1.2M rows).
    pub async fn rebuild_search_index(&self) -> anyhow::Result<i64> {
        sqlx::query("INSERT INTO fs_entries_fts(fs_entries_fts) VALUES('rebuild')")
            .execute(&self.pool)
            .await?;
        let rows: i64 = sqlx::query("SELECT COUNT(*) AS n FROM fs_entries_fts")
            .fetch_one(&self.pool)
            .await?
            .try_get("n")?;

        write_setting(&self.pool, SEARCH_ROWS_KEY, &rows).await?;
        let built_at = jiff::Timestamp::now().to_string();
        write_setting(&self.pool, SEARCH_BUILT_AT_KEY, &built_at).await?;
        Ok(rows)
    }

    /// Turn the search-index triggers off for a bulk load.
    ///
    /// A trigram index writes one row per three-character token of every file
    /// name; keeping it current during a scan costs more than the scan itself
    /// (about 500 rows/s versus several thousand). The scan rebuilds the whole
    /// index once at the end instead, which is far cheaper.
    pub async fn drop_search_triggers(&self) -> anyhow::Result<()> {
        sqlx::raw_sql(
            "DROP TRIGGER IF EXISTS fs_entries_fts_ai;
             DROP TRIGGER IF EXISTS fs_entries_fts_ad;
             DROP TRIGGER IF EXISTS fs_entries_fts_au;",
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Put the search-index triggers back after a bulk load.
    pub async fn create_search_triggers(&self) -> anyhow::Result<()> {
        sqlx::raw_sql(
            "CREATE TRIGGER IF NOT EXISTS fs_entries_fts_ai AFTER INSERT ON fs_entries BEGIN
                 INSERT INTO fs_entries_fts(rowid, name) VALUES (new.rowid, new.name);
             END;
             CREATE TRIGGER IF NOT EXISTS fs_entries_fts_ad AFTER DELETE ON fs_entries BEGIN
                 INSERT INTO fs_entries_fts(fs_entries_fts, rowid, name)
                 VALUES ('delete', old.rowid, old.name);
             END;
             CREATE TRIGGER IF NOT EXISTS fs_entries_fts_au AFTER UPDATE OF name ON fs_entries BEGIN
                 INSERT INTO fs_entries_fts(fs_entries_fts, rowid, name)
                 VALUES ('delete', old.rowid, old.name);
                 INSERT INTO fs_entries_fts(rowid, name) VALUES (new.rowid, new.name);
             END;",
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Drop index rows outside every root, for when the scan roots change —
    /// "everything except `C:`" should not leave `C:` rows in the index.
    pub async fn prune_outside(&self, roots: &[String]) -> anyhow::Result<i64> {
        let mut sql = String::from("DELETE FROM fs_entries WHERE 1 = 1");
        let mut binds: Vec<Bind> = Vec::new();
        let mut scoped = 0;

        for root in roots {
            let trimmed = root.trim().trim_end_matches(['\\', '/']);
            if trimmed.is_empty() {
                continue;
            }
            let (lower, upper) = prefix_bounds(trimmed);
            sql.push_str(" AND NOT (path >= ? AND path < ?)");
            binds.push(Bind::Text(lower));
            binds.push(Bind::Text(upper));
            scoped += 1;
        }

        // Without a usable root this would delete the whole index.
        if scoped == 0 {
            return Ok(0);
        }

        let result = sqlx::query_with(&sql, args_of(&binds)?)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() as i64)
    }

    /// Drop every row inside one of `paths` — the folders the user excluded on
    /// the settings page. Matching is case-insensitive: the user types
    /// `d:\soft`, the index may hold `D:\Soft`.
    pub async fn purge_excluded(&self, paths: &[String]) -> anyhow::Result<i64> {
        let mut removed = 0i64;
        for path in paths {
            let trimmed = path.trim().trim_end_matches(['\\', '/']);
            if trimmed.is_empty() {
                continue;
            }
            let lower = trimmed.to_ascii_lowercase();
            let (_, upper) = prefix_bounds(&lower);
            let result =
                sqlx::query("DELETE FROM fs_entries WHERE lower(path) >= ? AND lower(path) < ?")
                    .bind(&lower)
                    .bind(&upper)
                    .execute(&self.pool)
                    .await?;
            removed += result.rows_affected() as i64;
        }
        Ok(removed)
    }

    /// Files and bytes per drive, read from the folder rollup: one indexed
    /// lookup on the drive-root rows instead of an aggregation over a million
    /// entries.
    pub async fn drive_totals(&self) -> anyhow::Result<Vec<(String, i64, i64)>> {
        let rows = sqlx::query(
            "SELECT path, files, bytes FROM fs_folders WHERE parent = '' ORDER BY path",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut totals = Vec::new();
        for row in rows {
            let path: String = row.try_get("path")?;
            let Some(root) = crate::scope::normalize_drive(&path) else {
                continue;
            };
            let files: i64 = row.try_get("files").unwrap_or(0);
            let bytes: i64 = row.try_get("bytes").unwrap_or(0);
            totals.push((root, files, bytes));
        }
        if totals.is_empty() {
            // The rollup has not been built yet (a fresh install, or a scan
            // still running); count straight from the index instead.
            let rows = sqlx::query(
                "SELECT upper(substr(path, 1, 2)) AS drive, COUNT(*) AS files, \
                 COALESCE(SUM(size), 0) AS bytes FROM fs_entries GROUP BY drive",
            )
            .fetch_all(&self.pool)
            .await?;
            for row in rows {
                let drive: String = row.try_get("drive").unwrap_or_default();
                let Some(root) = crate::scope::normalize_drive(&drive) else {
                    continue;
                };
                totals.push((
                    root,
                    row.try_get("files").unwrap_or(0),
                    row.try_get("bytes").unwrap_or(0),
                ));
            }
        }
        Ok(totals)
    }

    /// Drop rows that sit in a skipped folder or carry a litter file name.
    ///
    /// The walker never indexes them, but the Everything source sees the whole
    /// volume, so an index built from it can hold `node_modules` and `Temp`
    /// files; this makes the catalogue match the documented skip rule.
    pub async fn purge_skipped(
        &self,
        dirs: &[&str],
        files: &[&str],
        name_prefixes: &[&str],
    ) -> anyhow::Result<i64> {
        let mut filters: Vec<String> = Vec::new();
        let mut binds: Vec<Bind> = Vec::new();

        for dir in dirs {
            // The skipped folder must be a whole path component. Building the
            // pattern as `%\name%` looks equivalent but is not: under
            // `ESCAPE '\'` a single separator disappears into an escape
            // sequence, and the pattern then matches `template` for `temp`,
            // `buildings` for `build`, and so on — deleting real documents.
            let raw = format!("\\{dir}\\").to_ascii_lowercase();
            filters.push("lower(path) LIKE ? ESCAPE '\\'".to_string());
            binds.push(Bind::Text(format!("%{}%", escape_like(&raw))));
        }
        for file in files {
            // A litter file is litter because of its exact name, not because
            // its name happens to contain the text.
            filters.push("lower(name) = ?".to_string());
            binds.push(Bind::Text(file.to_ascii_lowercase()));
        }
        for prefix in name_prefixes {
            filters.push("name LIKE ? ESCAPE '\\'".to_string());
            binds.push(Bind::Text(format!("{}%", escape_like(prefix))));
        }

        if filters.is_empty() {
            return Ok(0);
        }

        let sql = format!("DELETE FROM fs_entries WHERE {}", filters.join(" OR "));
        let result = sqlx::query_with(&sql, args_of(&binds)?)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() as i64)
    }

    /// One page of the index, filtered. Every filter rides an index: the
    /// name through FTS5 trigrams, the folder and drive through the `path`
    /// range, the type through `ext`.
    pub async fn search_files(&self, query: &FileQuery) -> anyhow::Result<FilePage> {
        let started = std::time::Instant::now();
        let mut filters: Vec<String> = Vec::new();
        let mut binds: Vec<Bind> = Vec::new();

        let text = query
            .text
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty());
        if let Some(text) = text {
            let mut matched = String::new();
            if text.chars().count() >= TRIGRAM_MIN {
                matched.push_str(
                    "rowid IN (SELECT rowid FROM fs_entries_fts WHERE fs_entries_fts MATCH ?)",
                );
                binds.push(Bind::Text(fts_phrase(text)));
            } else {
                // Trigram cannot help below three characters.
                matched.push_str("name LIKE ? ESCAPE '\\'");
                binds.push(Bind::Text(format!("%{}%", escape_like(text))));
            }

            // Windows-search behaviour: a phrase that names a *folder* returns
            // the files inside it, not only the files whose own name carries
            // it. `سرویس خواب` is a folder holding hundreds of photos with
            // camera-ish names; without this the search finds the handful of
            // files that spell the phrase themselves.
            for folder in self.folders_named_like(text, FOLDER_MATCH_LIMIT).await? {
                let trimmed = folder.trim_end_matches(['\\', '/']);
                if trimmed.is_empty() {
                    continue;
                }
                let (lower, upper) = prefix_bounds(trimmed);
                matched.push_str(" OR (path >= ? AND path < ?)");
                binds.push(Bind::Text(lower));
                binds.push(Bind::Text(upper));
            }

            filters.push(format!("({matched})"));
        }

        if !query.exts.is_empty() {
            let placeholders = vec!["?"; query.exts.len()].join(", ");
            filters.push(format!("ext IN ({placeholders})"));
            for ext in &query.exts {
                binds.push(Bind::Text(ext.trim_start_matches('.').to_lowercase()));
            }
        }

        if let Some(prefix) = query
            .prefix
            .as_deref()
            .map(str::trim)
            .filter(|prefix| !prefix.is_empty())
        {
            let (lower, upper) = prefix_bounds(prefix.trim_end_matches(['\\', '/']));
            filters.push("(path >= ? AND path < ?)".to_string());
            binds.push(Bind::Text(lower));
            binds.push(Bind::Text(upper));
        }

        if let Some(min) = query.min_bytes {
            filters.push("size >= ?".to_string());
            binds.push(Bind::Int(min));
        }
        if let Some(max) = query.max_bytes {
            filters.push("size <= ?".to_string());
            binds.push(Bind::Int(max));
        }
        if let Some(after) = query.after {
            filters.push("modified_at >= ?".to_string());
            binds.push(Bind::Int(after));
        }
        if let Some(before) = query.before {
            filters.push("modified_at <= ?".to_string());
            binds.push(Bind::Int(before));
        }
        match query.only.as_deref() {
            Some("hashed") => filters.push("hash IS NOT NULL".to_string()),
            Some("unhashed") => filters.push("hash IS NULL AND hash_error = 0".to_string()),
            Some("error") => filters.push("hash_error <> 0".to_string()),
            Some("oversize") => {
                filters.push("size > ?".to_string());
                binds.push(Bind::Int(MAX_HASH_BYTES));
            }
            _ => {}
        }

        let where_sql = if filters.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", filters.join(" AND "))
        };

        let totals_sql = format!(
            "SELECT COUNT(*) AS n, COALESCE(SUM(size), 0) AS bytes FROM fs_entries{where_sql}"
        );
        let totals = sqlx::query_with(&totals_sql, args_of(&binds)?)
            .fetch_one(&self.pool)
            .await?;

        let order = order_clause(query.sort.as_deref(), query.descending);
        let page_sql = format!(
            "SELECT id, path, name, ext, size, modified_at, hash, state FROM fs_entries\
             {where_sql} ORDER BY {order} LIMIT ? OFFSET ?"
        );
        let mut page_binds = binds.clone();
        page_binds.push(Bind::Int(query.limit));
        page_binds.push(Bind::Int(query.offset));
        let rows = sqlx::query_with(&page_sql, args_of(&page_binds)?)
            .fetch_all(&self.pool)
            .await?;

        Ok(FilePage {
            total: totals.try_get("n")?,
            total_bytes: totals.try_get("bytes")?,
            items: rows
                .iter()
                .map(row_to_entry)
                .collect::<anyhow::Result<_>>()?,
            folders: self.matching_folders(text).await?,
            took_ms: started.elapsed().as_millis() as u64,
        })
    }

    /// Folders whose name matches — the rollup is only ~135k rows, so scanning
    /// it beats maintaining a second full-text index over paths.
    /// Folder paths whose *name* contains `term`, biggest first. The file
    /// search turns each of these into one `path` range, so it is index work
    /// and not a scan over the million-row table.
    async fn folders_named_like(&self, term: &str, limit: usize) -> anyhow::Result<Vec<String>> {
        let needle = format!("%{}%", escape_like(term));
        let rows = sqlx::query(
            "SELECT path FROM fs_folders WHERE name LIKE ? ESCAPE '\\' \
             ORDER BY files DESC LIMIT ?",
        )
        .bind(needle)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(|row| Ok(row.try_get("path")?)).collect()
    }

    async fn matching_folders(
        &self,
        term: Option<&str>,
    ) -> anyhow::Result<Vec<crate::maps::FolderNode>> {
        let Some(term) = term.filter(|term| term.chars().count() >= 2) else {
            return Ok(Vec::new());
        };
        let needle = format!("%{}%", escape_like(term));
        let rows = sqlx::query(
            "SELECT path, parent, name, files, bytes, dirs, direct_files, direct_bytes \
             FROM fs_folders WHERE name LIKE ? ESCAPE '\\' ORDER BY files DESC LIMIT 12",
        )
        .bind(needle)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(row_to_folder).collect()
    }

    pub async fn mark_imported(&self, ids: &[String]) -> anyhow::Result<()> {
        let mut tx = self.pool.begin().await?;
        for id in ids {
            sqlx::query("UPDATE fs_entries SET state = 'imported' WHERE id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn record_library_file(
        &self,
        document_id: &str,
        entry_id: &str,
        library_path: &str,
        source_path: &str,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT OR REPLACE INTO document_files
                (document_id, entry_id, library_path, source_path, added_at)
             VALUES (?, ?, ?, ?, datetime('now'))",
        )
        .bind(document_id)
        .bind(entry_id)
        .bind(library_path)
        .bind(source_path)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// `GET /projects` — newest first.
    pub async fn list_projects(&self) -> anyhow::Result<Vec<crate::projects::ProjectRecord>> {
        let rows = sqlx::query("SELECT payload FROM projects ORDER BY updated_at DESC")
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|row| decode_text(row.try_get("payload")?))
            .collect()
    }

    pub async fn load_project(
        &self,
        id: &str,
    ) -> anyhow::Result<Option<crate::projects::ProjectRecord>> {
        let row = sqlx::query("SELECT payload FROM projects WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|row| decode_text(row.try_get("payload")?))
            .transpose()
    }

    pub async fn save_project(
        &self,
        project: &crate::projects::ProjectRecord,
    ) -> anyhow::Result<()> {
        let payload = serde_json::to_string(project)?;
        sqlx::query(
            "INSERT INTO projects (id, payload, updated_at) VALUES (?, ?, datetime('now'))
             ON CONFLICT(id) DO UPDATE SET payload = excluded.payload,
                 updated_at = datetime('now')",
        )
        .bind(&project.id)
        .bind(payload)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn delete_project(&self, id: &str) -> anyhow::Result<u64> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM project_files WHERE project_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        let result = sqlx::query("DELETE FROM projects WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(result.rows_affected())
    }

    /// `path -> (files, bytes)` from the folder rollup, for the folders a user
    /// picked. Paths the rollup does not know come back missing.
    pub async fn folder_sizes(
        &self,
        paths: &[String],
    ) -> anyhow::Result<HashMap<String, (i64, i64)>> {
        if paths.is_empty() {
            return Ok(HashMap::new());
        }
        let placeholders = vec!["?"; paths.len()].join(", ");
        let sql =
            format!("SELECT path, files, bytes FROM fs_folders WHERE path IN ({placeholders})");
        let mut query = sqlx::query(&sql);
        for path in paths {
            query = query.bind(path);
        }
        let rows = query.fetch_all(&self.pool).await?;
        let mut map = HashMap::with_capacity(rows.len());
        for row in &rows {
            map.insert(
                row.try_get("path")?,
                (row.try_get("files")?, row.try_get("bytes")?),
            );
        }
        Ok(map)
    }

    /// Files and bytes under any of `prefixes` (a folder and its subtree).
    pub async fn count_under(&self, prefixes: &[String]) -> anyhow::Result<(i64, i64)> {
        if prefixes.is_empty() {
            return Ok((0, 0));
        }
        let clauses = vec!["(path >= ? AND path < ?)"; prefixes.len()].join(" OR ");
        let sql = format!(
            "SELECT COUNT(*) AS n, COALESCE(SUM(size), 0) AS bytes FROM fs_entries WHERE {clauses}"
        );
        let mut query = sqlx::query(&sql);
        for prefix in prefixes {
            let (lower, upper) = prefix_bounds(prefix.trim_end_matches(['\\', '/']));
            query = query.bind(lower).bind(upper);
        }
        let row = query.fetch_one(&self.pool).await?;
        Ok((row.try_get("n")?, row.try_get("bytes")?))
    }

    /// A bounded page of files under any of `prefixes`, for a gather run.
    pub async fn entries_under(
        &self,
        prefixes: &[String],
        limit: i64,
    ) -> anyhow::Result<Vec<FsEntry>> {
        if prefixes.is_empty() {
            return Ok(Vec::new());
        }
        let clauses = vec!["(path >= ? AND path < ?)"; prefixes.len()].join(" OR ");
        let sql = format!(
            "SELECT id, path, name, ext, size, modified_at, hash, state \
             FROM fs_entries WHERE {clauses} ORDER BY path LIMIT ?"
        );
        let mut query = sqlx::query(&sql);
        for prefix in prefixes {
            let (lower, upper) = prefix_bounds(prefix.trim_end_matches(['\\', '/']));
            query = query.bind(lower).bind(upper);
        }
        let rows = query.bind(limit).fetch_all(&self.pool).await?;
        rows.iter().map(row_to_entry).collect()
    }

    /// Source paths already gathered for a project.
    pub async fn project_file_sources(
        &self,
        project_id: &str,
    ) -> anyhow::Result<std::collections::HashSet<String>> {
        let rows = sqlx::query("SELECT source_path FROM project_files WHERE project_id = ?")
            .bind(project_id)
            .fetch_all(&self.pool)
            .await?;
        let mut set = std::collections::HashSet::with_capacity(rows.len());
        for row in &rows {
            set.insert(row.try_get("source_path")?);
        }
        Ok(set)
    }

    /// Every file a project already knows about, with the facts the version
    /// check compares against.
    pub async fn project_files(
        &self,
        project_id: &str,
    ) -> anyhow::Result<Vec<crate::projects::ProjectFileRow>> {
        let rows = sqlx::query(
            "SELECT entry_id, source_path, library_path, name, ext, hash, size, modified_at, \
                    version, state, added_at \
             FROM project_files WHERE project_id = ? ORDER BY source_path",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(crate::projects::ProjectFileRow {
                    entry_id: row.try_get("entry_id")?,
                    source_path: row.try_get("source_path")?,
                    library_path: row.try_get("library_path").unwrap_or_default(),
                    name: row.try_get("name").unwrap_or_default(),
                    ext: row.try_get("ext").unwrap_or_default(),
                    hash: row.try_get("hash").ok().flatten(),
                    size: row.try_get("size").unwrap_or_default(),
                    modified_at: row.try_get("modified_at").unwrap_or_default(),
                    version: row.try_get("version").ok().flatten(),
                    state: row.try_get("state").ok().flatten(),
                    added_at: row.try_get("added_at").unwrap_or_default(),
                })
            })
            .collect()
    }

    /// Remember one project file together with its size, hash and version.
    pub async fn record_project_file_row(
        &self,
        project_id: &str,
        file: &crate::projects::ProjectFileRow,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT OR REPLACE INTO project_files
                (project_id, entry_id, library_path, source_path, name, ext, hash, size,
                 modified_at, version, state, added_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, datetime('now'))",
        )
        .bind(project_id)
        .bind(&file.entry_id)
        .bind(&file.library_path)
        .bind(&file.source_path)
        .bind(&file.name)
        .bind(&file.ext)
        .bind(&file.hash)
        .bind(file.size)
        .bind(file.modified_at)
        .bind(file.version)
        .bind(&file.state)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Forget the tracked files under a folder the project no longer owns.
    pub async fn forget_project_files_under(
        &self,
        project_id: &str,
        folder: &str,
    ) -> anyhow::Result<u64> {
        let (lower, upper) = prefix_bounds(folder.trim_end_matches(['\\', '/']));
        let result = sqlx::query(
            "DELETE FROM project_files WHERE project_id = ? AND source_path >= ? AND source_path < ?",
        )
        .bind(project_id)
        .bind(lower)
        .bind(upper)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected())
    }

    /// Stop tracking one file (by its source path) inside a project.
    pub async fn forget_project_file(
        &self,
        project_id: &str,
        source_path: &str,
    ) -> anyhow::Result<u64> {
        let result =
            sqlx::query("DELETE FROM project_files WHERE project_id = ? AND source_path = ?")
                .bind(project_id)
                .bind(source_path)
                .execute(&self.pool)
                .await?;
        Ok(result.rows_affected())
    }

    /// Indexed entries for an explicit list of paths, in batches so a long
    /// selection never exceeds SQLite's bound-variable limit.
    pub async fn entries_by_paths(&self, paths: &[String]) -> anyhow::Result<Vec<FsEntry>> {
        let mut out = Vec::new();
        for chunk in paths.chunks(400) {
            let placeholders = vec!["?"; chunk.len()].join(",");
            let sql = format!(
                "SELECT id, path, name, ext, size, modified_at, hash, state \
                 FROM fs_entries WHERE path IN ({placeholders})"
            );
            let mut query = sqlx::query(&sql);
            for path in chunk {
                query = query.bind(path);
            }
            let rows = query.fetch_all(&self.pool).await?;
            for row in &rows {
                out.push(row_to_entry(row)?);
            }
        }
        Ok(out)
    }
}

fn row_to_entry(row: &sqlx::sqlite::SqliteRow) -> anyhow::Result<FsEntry> {
    Ok(FsEntry {
        id: row.try_get("id")?,
        path: row.try_get("path")?,
        name: row.try_get("name")?,
        ext: row.try_get("ext")?,
        size: row.try_get("size")?,
        modified_at: row.try_get("modified_at")?,
        hash: row.try_get("hash")?,
        state: row.try_get("state")?,
    })
}

/// Connect, migrate, load the current state, and start the writer task.
pub async fn connect(
    target: &str,
) -> anyhow::Result<(std::sync::Arc<Database>, Persister, Snapshot)> {
    let db = std::sync::Arc::new(Database::connect(target).await?);
    let snapshot = db.load().await?;

    let (tx, rx) = mpsc::unbounded_channel();
    let writer_pool = db.pool().clone();
    tokio::spawn(writer(writer_pool, rx));

    Ok((db, Persister { tx }, snapshot))
}

async fn writer(pool: SqlitePool, mut rx: UnboundedReceiver<PersistOp>) {
    while let Some(op) = rx.recv().await {
        if let Err(error) = apply(&pool, &op).await {
            tracing::error!(%error, "sqlite write failed");
        }
    }
}

async fn apply(pool: &SqlitePool, op: &PersistOp) -> anyhow::Result<()> {
    match op {
        PersistOp::Document(record) => {
            sqlx::query(
                "INSERT INTO documents (id, payload) VALUES (?, ?)
                 ON CONFLICT (id) DO UPDATE SET payload = excluded.payload, updated_at = datetime('now')",
            )
            .bind(record.id.0.to_string())
            .bind(to_text(record)?)
            .execute(pool)
            .await?;
        }
        PersistOp::DocumentDeleted(id) => {
            sqlx::query("DELETE FROM documents WHERE id = ?")
                .bind(id.0.to_string())
                .execute(pool)
                .await?;
            sqlx::query("DELETE FROM document_texts WHERE document_id = ?")
                .bind(id.0.to_string())
                .execute(pool)
                .await?;
        }
        PersistOp::Text(id, text) => {
            sqlx::query(
                "INSERT INTO document_texts (document_id, payload) VALUES (?, ?)
                 ON CONFLICT (document_id) DO UPDATE SET payload = excluded.payload",
            )
            .bind(id.0.to_string())
            .bind(to_text(text)?)
            .execute(pool)
            .await?;
        }
        PersistOp::Dossier(record) => {
            sqlx::query(
                "INSERT INTO dossiers (id, payload) VALUES (?, ?)
                 ON CONFLICT (id) DO UPDATE SET payload = excluded.payload, updated_at = datetime('now')",
            )
            .bind(record.id.0.to_string())
            .bind(to_text(record)?)
            .execute(pool)
            .await?;
        }
        PersistOp::StatusPolicy(policy) => write_setting(pool, "status_policy", policy).await?,
        PersistOp::PlacementPolicy(policy) => {
            write_setting(pool, "placement_policy", policy).await?
        }
        PersistOp::RetentionPlan(plan) => write_setting(pool, "retention_plan", plan).await?,
        PersistOp::Event(event) => {
            sqlx::query(
                "INSERT INTO status_events (seq, payload) VALUES (?, ?)
                 ON CONFLICT (seq) DO UPDATE SET payload = excluded.payload",
            )
            .bind(event.seq as i64)
            .bind(to_text(event)?)
            .execute(pool)
            .await?;
        }
        PersistOp::Deletion(certificate) => {
            sqlx::query("INSERT OR IGNORE INTO deletion_certificates (id, payload) VALUES (?, ?)")
                .bind(certificate.id.0.to_string())
                .bind(to_text(certificate)?)
                .execute(pool)
                .await?;
        }
        PersistOp::Notification(notification) => {
            sqlx::query("INSERT INTO retention_notifications (payload) VALUES (?)")
                .bind(to_text(notification)?)
                .execute(pool)
                .await?;
        }
    }

    Ok(())
}

async fn write_setting<T: Serialize>(
    pool: &SqlitePool,
    key: &str,
    value: &T,
) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO settings (key, payload) VALUES (?, ?)
         ON CONFLICT (key) DO UPDATE SET payload = excluded.payload",
    )
    .bind(key)
    .bind(to_text(value)?)
    .execute(pool)
    .await?;
    Ok(())
}

fn to_text<T: Serialize>(value: &T) -> anyhow::Result<String> {
    Ok(serde_json::to_string(value)?)
}

fn decode_text<T: DeserializeOwned>(value: String) -> anyhow::Result<T> {
    Ok(serde_json::from_str(&value)?)
}

fn collect(rows: &[sqlx::sqlite::SqliteRow]) -> anyhow::Result<Vec<crate::maps::MapBucket>> {
    rows.iter().map(crate::maps::row_to_bucket).collect()
}

/// Which index generation the file-map rollup was built from.
const ROLLUP_ENTRIES_KEY: &str = "fs_folders_entries";
const ROLLUP_FOLDERS_KEY: &str = "fs_folders_count";
pub const ROLLUP_BUILT_AT_KEY: &str = "fs_folders_built_at";
const ROLLUP_SUMMARY_KEY: &str = "fs_folders_summary";
const SEARCH_ROWS_KEY: &str = "fs_entries_fts_rows";
const SEARCH_BUILT_AT_KEY: &str = "fs_entries_fts_built_at";

/// Set once the first-run scan has been started, so the app does not re-index
/// every drive on every launch.
pub const INITIAL_SCAN_KEY: &str = "index_initial_scan_done";

/// Unix seconds to `YYYY-MM` in UTC, or `None` for timestamps outside a
/// plausible range (0 and other placeholders would otherwise fill the timeline
/// with 1970).
fn year_month(seconds: i64, ceiling: i64) -> Option<String> {
    const YEAR_1990: i64 = 631_152_000;
    if !(YEAR_1990..ceiling).contains(&seconds) {
        return None;
    }

    // Howard Hinnant's civil-from-days.
    let z = seconds.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 {
        yoe + era * 400 + 1
    } else {
        yoe + era * 400
    };
    Some(format!("{year:04}-{month:02}"))
}

/// Biggest buckets by bytes — the shape the charts want.
fn top_buckets(counts: HashMap<String, (i64, i64)>, limit: usize) -> Vec<crate::maps::MapBucket> {
    let mut buckets: Vec<crate::maps::MapBucket> = counts
        .into_iter()
        .map(|(name, (files, bytes))| crate::maps::MapBucket { name, files, bytes })
        .collect();
    buckets.sort_by(|left, right| {
        right
            .bytes
            .cmp(&left.bytes)
            .then(left.name.cmp(&right.name))
    });
    buckets.truncate(limit);
    buckets
}

/// Most recent months first.
fn newest_months(counts: HashMap<String, (i64, i64)>, limit: usize) -> Vec<crate::maps::MapBucket> {
    let mut buckets: Vec<crate::maps::MapBucket> = counts
        .into_iter()
        .map(|(name, (files, bytes))| crate::maps::MapBucket { name, files, bytes })
        .collect();
    buckets.sort_by(|left, right| right.name.cmp(&left.name));
    buckets.truncate(limit);
    buckets
}

/// One folder while the rollup is being folded.
struct RollupFrame {
    path: String,
    parent: String,
    name: String,
    files: i64,
    bytes: i64,
    dirs: i64,
    direct_files: i64,
    direct_bytes: i64,
}

/// `D:\a\b` to `D:\a`, `D:\a` to `D:`, `D:` to nothing. Trailing separators
/// are ignored, so `D:\` and `D:` describe the same folder.
fn rollup_parent(path: &str) -> Option<&str> {
    let trimmed = path.trim_end_matches(['\\', '/']);
    let index = trimmed.rfind(['\\', '/'])?;
    let head = &trimmed[..index];
    if head.is_empty() { None } else { Some(head) }
}

/// Last component of a folder path: `D:\a\b` to `b`, `D:` to `D:`.
fn rollup_name(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['\\', '/']);
    match trimmed.rfind(['\\', '/']) {
        Some(index) if index + 1 < trimmed.len() => &trimmed[index + 1..],
        _ => trimmed,
    }
}

/// Add one file to the fold: open the frame stack up to the file's folder and
/// count the file in every ancestor. Returns how many folders the file opened.
fn rollup_push(
    stack: &mut Vec<RollupFrame>,
    rows: &mut Vec<crate::maps::FolderNode>,
    path: &str,
    size: i64,
) -> i64 {
    let trimmed = path.trim_end_matches(['\\', '/']);
    let Some(index) = trimmed.rfind(['\\', '/']) else {
        return 0;
    };

    // Ancestors of the file's folder, outermost first, as slices of `path`.
    let mut chain: Vec<&str> = Vec::with_capacity(8);
    let mut cursor = &trimmed[..index];
    loop {
        chain.push(cursor);
        match rollup_parent(cursor) {
            Some(parent) => cursor = parent,
            None => break,
        }
    }
    chain.reverse();

    let mut shared = 0;
    while shared < stack.len() && shared < chain.len() && stack[shared].path == chain[shared] {
        shared += 1;
    }
    while stack.len() > shared {
        rollup_pop(stack, rows);
    }

    let mut opened = 0;
    while stack.len() < chain.len() {
        let folder = chain[stack.len()].to_string();
        if let Some(parent) = stack.last_mut() {
            parent.dirs += 1;
        }
        opened += 1;
        let parent = rollup_parent(&folder)
            .map(str::to_string)
            .unwrap_or_default();
        let name = rollup_name(&folder).to_string();
        stack.push(RollupFrame {
            path: folder,
            parent,
            name,
            files: 0,
            bytes: 0,
            dirs: 0,
            direct_files: 0,
            direct_bytes: 0,
        });
    }

    for frame in stack.iter_mut() {
        frame.files += 1;
        frame.bytes += size;
    }
    if let Some(leaf) = stack.last_mut() {
        leaf.direct_files += 1;
        leaf.direct_bytes += size;
    }
    opened
}

fn rollup_pop(stack: &mut Vec<RollupFrame>, rows: &mut Vec<crate::maps::FolderNode>) {
    if let Some(frame) = stack.pop() {
        rows.push(crate::maps::FolderNode {
            path: frame.path,
            parent: frame.parent,
            name: frame.name,
            files: frame.files,
            bytes: frame.bytes,
            dirs: frame.dirs,
            direct_files: frame.direct_files,
            direct_bytes: frame.direct_bytes,
        });
    }
}

async fn flush_folders(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    rows: &mut Vec<crate::maps::FolderNode>,
) -> anyhow::Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    for row in rows.drain(..) {
        // One statement text, executed per row: sqlx caches the prepared
        // statement on the connection, so this is one round trip per folder.
        sqlx::query(
            "INSERT OR REPLACE INTO fs_folders \
             (path, parent, name, files, bytes, dirs, direct_files, direct_bytes) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(row.path)
        .bind(row.parent)
        .bind(row.name)
        .bind(row.files)
        .bind(row.bytes)
        .bind(row.dirs)
        .bind(row.direct_files)
        .bind(row.direct_bytes)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

fn row_to_folder(row: &sqlx::sqlite::SqliteRow) -> anyhow::Result<crate::maps::FolderNode> {
    Ok(crate::maps::FolderNode {
        path: row.try_get("path")?,
        parent: row.try_get("parent")?,
        name: row.try_get("name")?,
        files: row.try_get("files")?,
        bytes: row.try_get("bytes")?,
        dirs: row.try_get("dirs")?,
        direct_files: row.try_get("direct_files")?,
        direct_bytes: row.try_get("direct_bytes")?,
    })
}

#[cfg(test)]
mod rollup_tests {
    use super::*;

    /// Fold sorted `(path, size)` pairs exactly like the rebuild does.
    fn fold(entries: &[(&str, i64)]) -> HashMap<String, crate::maps::FolderNode> {
        let mut stack: Vec<RollupFrame> = Vec::new();
        let mut rows: Vec<crate::maps::FolderNode> = Vec::new();
        for (path, size) in entries {
            rollup_push(&mut stack, &mut rows, path, *size);
        }
        while !stack.is_empty() {
            rollup_pop(&mut stack, &mut rows);
        }
        rows.into_iter()
            .map(|row| (row.path.clone(), row))
            .collect()
    }

    #[test]
    fn folder_rollup_totals_each_subtree_once() {
        let rows = fold(&[
            ("D:\\a\\one.txt", 10),
            ("D:\\a\\b\\three.txt", 30),
            ("D:\\a\\b\\two.txt", 20),
            ("D:\\c\\four.txt", 40),
        ]);

        let drive = &rows["D:"];
        assert_eq!(drive.parent, "");
        assert_eq!(drive.name, "D:");
        assert_eq!(drive.files, 4);
        assert_eq!(drive.bytes, 100);
        assert_eq!(drive.dirs, 2, "a and c");
        assert_eq!(drive.direct_files, 0);

        let a = &rows["D:\\a"];
        assert_eq!(a.parent, "D:");
        assert_eq!(a.files, 3);
        assert_eq!(a.bytes, 60);
        assert_eq!(a.dirs, 1);
        assert_eq!(a.direct_files, 1);
        assert_eq!(a.direct_bytes, 10);

        let b = &rows["D:\\a\\b"];
        assert_eq!(b.name, "b");
        assert_eq!(b.files, 2);
        assert_eq!(b.bytes, 50);
        assert_eq!(b.direct_files, 2);

        assert_eq!(rows["D:\\c"].files, 1);
    }

    /// A file deep in the tree must not be counted twice in an ancestor that
    /// the fold visits again through a later sibling.
    #[test]
    fn folder_rollup_handles_deep_then_shallow_paths() {
        let rows = fold(&[
            ("D:\\p\\q\\r\\deep.txt", 7),
            ("D:\\p\\shallow.txt", 3),
            ("D:\\z\\last.txt", 5),
        ]);

        assert_eq!(rows["D:"].files, 3);
        assert_eq!(rows["D:"].bytes, 15);
        assert_eq!(rows["D:\\p"].files, 2);
        assert_eq!(rows["D:\\p"].bytes, 10);
        assert_eq!(rows["D:\\p\\q"].files, 1);
        assert_eq!(rows["D:\\p\\q\\r"].bytes, 7);
    }

    #[test]
    fn folder_paths_split_on_separators() {
        assert_eq!(rollup_parent("D:\\a\\b"), Some("D:\\a"));
        assert_eq!(rollup_parent("D:\\a"), Some("D:"));
        assert_eq!(rollup_parent("D:"), None);
        // A drive root is where the walk stops: `D:\` is just `D:` written with
        // a separator.
        assert_eq!(rollup_parent("D:\\"), None);

        assert_eq!(rollup_name("D:\\a\\b"), "b");
        assert_eq!(rollup_name("D:\\a"), "a");
        assert_eq!(rollup_name("D:"), "D:");
        assert_eq!(rollup_name("D:\\کار\\اسناد"), "اسناد");
    }

    #[test]
    fn months_are_bucketed_in_utc() {
        // 1990-01-01T00:00:00Z is the oldest month the timeline accepts.
        assert_eq!(
            year_month(631_152_000, i64::MAX).as_deref(),
            Some("1990-01")
        );
        // 2025-12-01T00:00:00Z.
        assert_eq!(
            year_month(1_764_547_200, i64::MAX).as_deref(),
            Some("2025-12")
        );
        // 1970 placeholders and clocks set in the future are dropped.
        assert_eq!(year_month(0, i64::MAX), None);
        assert_eq!(year_month(1_764_547_200, 1_764_547_200), None);
    }

    /// The purge rule is about whole folder names: `template` is not `temp` and
    /// `buildings` is not `build`. Getting this wrong silently drops real
    /// documents from the index, which is exactly what happened once — the
    /// pattern `%\temp%` loses its separator to `ESCAPE '\'` and matches the
    /// substring instead.
    #[tokio::test]
    async fn purge_skipped_matches_whole_folder_names_only() {
        let path = std::env::temp_dir().join(format!("resa-dms-purge-{}.db", uuid::Uuid::new_v4()));
        let db = Database::connect(&path.to_string_lossy())
            .await
            .expect("open the test database");

        let entry = |path: &str| {
            let name = path.rsplit(['\\', '/']).next().unwrap_or(path).to_string();
            FsEntry {
                id: uuid::Uuid::new_v4().to_string(),
                path: path.to_string(),
                ext: name
                    .rsplit_once('.')
                    .map(|(_, ext)| ext.to_string())
                    .unwrap_or_default(),
                name,
                size: 1,
                modified_at: 1,
                hash: None,
                state: "discovered".into(),
            }
        };
        let entries: Vec<FsEntry> = [
            "D:\\projects\\template\\spec.docx",
            "D:\\projects\\buildings\\plan.pdf",
            "D:\\projects\\distributions\\list.xlsx",
            "D:\\projects\\Temp\\scratch.tmp",
            "D:\\projects\\node_modules\\left-pad\\index.js",
            "D:\\notes\\thumbs.db",
        ]
        .iter()
        .map(|path| entry(path))
        .collect();
        db.upsert_entries(&entries).await.expect("seed the index");

        let removed = db
            .purge_skipped(
                &["temp", "build", "dist", "node_modules"],
                &["thumbs.db"],
                &["~$"],
            )
            .await
            .expect("purge");

        assert_eq!(removed, 3, "Temp, node_modules and thumbs.db only");
        assert_eq!(db.entry_count().await.unwrap(), 3);
        drop(db);
        let _ = std::fs::remove_file(&path);
    }
}
