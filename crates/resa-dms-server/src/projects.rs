//! Project detection — "همانندیابی پروژه‌ها".
//!
//! The same project is filed under different spellings across the drives:
//! `هتل ثامن`, `موسسه ثامن`, `اداری ثامن`, `samen` — sometimes with a typo in
//! a folder name. This module finds those spellings, keeps them as
//! *candidates* for the user to confirm, and can gather a confirmed project's
//! files into one library folder.
//!
//! Matching is two-layered and never merges on its own:
//!
//! 1. [`normalize`] folds the Arabic/Persian letter shapes (`ي` → `ی`,
//!    `ك` → `ک`), drops diacritics and digits, and lowercases Latin, so two
//!    spellings of one word compare equal.
//! 2. [`skeleton`] reduces a name to its consonant skeleton in Latin letters
//!    (`ثامن` → `smn`, `samen` → `smn`). That is the only bridge between the
//!    Persian and the Latin spelling of a name, because Persian does not write
//!    its short vowels.
//!
//! A skeleton match makes a folder a *candidate*, never a fact: `سیمان`
//! ("cement") shares the `smn` skeleton with `ثامن`. Every hit therefore
//! carries a `relation` judged on the written form, and only `exact` /
//! `spelling` are pre-selected in the UI — the rest are there for the user to
//! tick. Grouping is per *phrase*, so `هتل ثامن` and `اداری ثامن` stay apart
//! as separate projects until a human decides to merge them.

use std::collections::{HashMap, HashSet};
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use axum::Json;
use axum::extract::{Path as AxumPath, Query, State};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::AppState;
use crate::error::ApiError;
use crate::identity::Principal;

/// Upper bound on folders returned by one detection request.
const MAX_FOLDERS: usize = 400;
/// Upper bound on sample paths listed under one name variant.
const MAX_SAMPLES: usize = 10;
/// Shortest skeleton allowed to drive a phonetic match. Two letters would pull
/// in half the index.
const MIN_SKELETON: usize = 3;
/// Default and maximum number of files a single gather run copies.
const DEFAULT_GATHER_LIMIT: i64 = 2_000;
const MAX_GATHER_LIMIT: i64 = 20_000;
/// Errors kept in a gather report.
const MAX_GATHER_ERRORS: usize = 20;

/// The matching snapshot, keyed by the rollup revision it was built from. The
/// rollup only changes when a scan rebuilds it, so the snapshot survives any
/// amount of idle time — a detection request never pays for the rebuild twice.
type FolderCache = Mutex<Option<(Option<String>, Arc<Vec<FolderRow>>)>>;
static FOLDER_CACHE: FolderCache = Mutex::new(None);

/// One row of the folder rollup plus the two pre-computed keys matching needs.
pub(crate) struct FolderRow {
    pub(crate) path: String,
    pub(crate) name: String,
    pub(crate) files: i64,
    pub(crate) bytes: i64,
    pub(crate) dirs: i64,
    /// `normalize` of the whole path.
    pub(crate) norm: String,
    /// Skeleton of every path segment, joined with `|` and wrapped in `|…|`,
    /// so a segment match is anchored and never crosses a segment border.
    pub(crate) key: String,
}

// ---------------------------------------------------------------------------
// Name normalisation
// ---------------------------------------------------------------------------

/// Fold a name down to one comparable form.
///
/// Arabic letter shapes become Persian, diacritics / tatweel / zero-width
/// joiners are dropped, Persian and Arabic-Indic digits become ASCII, Latin is
/// lower-cased, and every run of non-alphanumeric characters collapses to a
/// single space. `هتلِ ثامن` and `هتل ثامن` are the same string afterwards.
pub fn normalize(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if is_dropped(ch) {
            continue;
        }
        let ch = match ch {
            '\u{064A}' | '\u{0649}' | '\u{0626}' | '\u{06CC}' => 'ی',
            '\u{0643}' | '\u{06A9}' => 'ک',
            '\u{0629}' | '\u{06C0}' | '\u{06C2}' | '\u{06D5}' => 'ه',
            '\u{0622}' | '\u{0623}' | '\u{0625}' | '\u{0671}' | '\u{0621}' | '\u{06C1}' => 'ا',
            '\u{0624}' | '\u{06C6}' | '\u{06C7}' | '\u{06C8}' => 'و',
            '۰' | '٠' => '0',
            '۱' | '١' => '1',
            '۲' | '٢' => '2',
            '۳' | '٣' => '3',
            '۴' | '٤' => '4',
            '۵' | '٥' => '5',
            '۶' | '٦' => '6',
            '۷' | '٧' => '7',
            '۸' | '٨' => '8',
            '۹' | '٩' => '9',
            other => other,
        };
        if ch.is_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with(' ') && !out.is_empty() {
            out.push(' ');
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Harakat, Quranic marks, tatweel, and zero-width / bidi controls.
fn is_dropped(ch: char) -> bool {
    matches!(
        ch,
        '\u{064B}'..='\u{065F}'
            | '\u{0670}'
            | '\u{06D6}'..='\u{06ED}'
            | '\u{0640}'
            | '\u{200B}'..='\u{200F}'
            | '\u{2060}'
            | '\u{FEFF}'
    )
}

/// Consonant skeleton in Latin letters — the bridge between `ثامن` and `samen`.
///
/// Deliberately lossy: Persian short vowels are not written, so this is a
/// *candidate key*, never a proof of identity. Vowel-ish letters (`ا و ی`) and
/// digits vanish; identical neighbours collapse, so `sammen` and `samen` agree.
pub fn skeleton(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    push_skeleton(&mut out, input);
    out
}

/// Append the skeleton of `text` to `out`, collapsing repeats. Writing into a
/// caller-owned buffer keeps the 135k-folder snapshot build allocation-free.
fn push_skeleton(out: &mut String, text: &str) {
    let mut iter = text.chars().peekable();
    while let Some(ch) = iter.next() {
        let piece = if ch.is_ascii_alphabetic() {
            let lower = ch.to_ascii_lowercase();
            let next = iter.peek().map(|c| c.to_ascii_lowercase());
            let digraph = match lower {
                's' if next == Some('h') => Some("sh"),
                'c' if next == Some('h') => Some("ch"),
                'k' if next == Some('h') => Some("kh"),
                'g' if next == Some('h') => Some("gh"),
                'z' if next == Some('h') => Some("zh"),
                't' if next == Some('h') => Some("t"),
                'p' if next == Some('h') => Some("f"),
                _ => None,
            };
            if digraph.is_some() {
                iter.next();
            }
            digraph.unwrap_or_else(|| latin_consonant(lower))
        } else {
            persian_consonant(ch)
        };
        for piece_char in piece.chars() {
            if !out.ends_with(piece_char) {
                out.push(piece_char);
            }
        }
    }
}

/// Latin letters kept in the skeleton; vowels and semivowels are dropped.
fn latin_consonant(ch: char) -> &'static str {
    match ch {
        'b' => "b",
        'c' => "k",
        'd' => "d",
        'f' => "f",
        'g' => "g",
        'h' => "h",
        'j' => "j",
        'k' => "k",
        'l' => "l",
        'm' => "m",
        'n' => "n",
        'p' => "p",
        'q' => "gh",
        'r' => "r",
        's' => "s",
        't' => "t",
        'v' => "v",
        'x' => "ks",
        'z' => "z",
        _ => "",
    }
}

/// Persian/Arabic consonants; vowels, carriers, and semivowels are dropped.
fn persian_consonant(ch: char) -> &'static str {
    match ch {
        'ب' => "b",
        'پ' => "p",
        'ت' | 'ط' => "t",
        'ث' | 'س' | 'ص' => "s",
        'ج' => "j",
        'چ' => "ch",
        'ح' | 'ه' | 'ة' | 'ۀ' => "h",
        'خ' => "kh",
        'د' => "d",
        'ذ' | 'ز' | 'ض' | 'ظ' => "z",
        'ژ' => "zh",
        'ر' => "r",
        'غ' | 'ق' => "gh",
        'ف' => "f",
        'ک' | 'ك' => "k",
        'گ' => "g",
        'ل' => "l",
        'م' => "m",
        'ن' => "n",
        _ => "",
    }
}

/// Append one `|token-skeleton` group per word of `text` to `key`.
///
/// Matching happens per *word*, not per character run: `Samen Ofiicial
/// Building` matches on `samen`, while `Symantec Endpoint Protection` (whose
/// skeleton starts with `smn`) does not, because `symantec` is one word and its
/// skeleton is `smntk`. `scratch` is a caller-owned buffer so the snapshot
/// build allocates nothing per token.
fn push_token_skeletons(key: &mut String, scratch: &mut String, text: &str) {
    scratch.clear();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            scratch.push(ch);
            continue;
        }
        flush_token(key, scratch);
    }
    flush_token(key, scratch);
}

fn flush_token(key: &mut String, scratch: &mut String) {
    if scratch.is_empty() {
        return;
    }
    let before = key.len();
    key.push('|');
    push_skeleton(key, scratch);
    // A token that is all digits or punctuation has an empty skeleton; drop the
    // separator again so the key never grows a meaningless `|`.
    if key.len() == before + 1 {
        key.pop();
    }
    scratch.clear();
}

/// True when any word of `text` has exactly this skeleton.
fn has_token_skeleton(text: &str, query_skeleton: &str) -> bool {
    let mut scratch = String::with_capacity(16);
    let mut out = String::with_capacity(16);
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            scratch.push(ch);
            continue;
        }
        if !scratch.is_empty() {
            out.clear();
            push_skeleton(&mut out, &scratch);
            if out == query_skeleton {
                return true;
            }
            scratch.clear();
        }
    }
    if !scratch.is_empty() {
        out.clear();
        push_skeleton(&mut out, &scratch);
        if out == query_skeleton {
            return true;
        }
    }
    false
}

/// True when the text contains any Persian/Arabic letter.
fn has_persian(text: &str) -> bool {
    text.chars().any(|ch| {
        matches!(ch as u32,
            0x0600..=0x06FF | 0x0750..=0x077F | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)
    })
}

fn script_of(text: &str) -> &'static str {
    let persian = has_persian(text);
    let latin = text.chars().any(|ch| ch.is_ascii_alphabetic());
    match (persian, latin) {
        (true, true) => "mixed",
        (true, false) => "fa",
        (false, true) => "latin",
        _ => "other",
    }
}

/// Levenshtein distance, abandoned as soon as it exceeds `cap`.
fn distance(a: &str, b: &str, cap: usize) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > cap {
        return cap + 1;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        let mut row_min = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
            row_min = row_min.min(cur[j]);
        }
        if row_min > cap {
            return cap + 1;
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// How the candidate is written relative to the query — judged on the written
/// form only, never on the skeleton that made the match possible.
pub(crate) fn relation_of(query_norm: &str, name_norm: &str) -> (&'static str, &'static str) {
    if name_norm == query_norm {
        return ("exact", "high");
    }
    if has_persian(name_norm) != has_persian(query_norm) {
        return ("transliteration", "medium");
    }
    let longest = query_norm.chars().count().max(name_norm.chars().count());
    let cap = if longest <= 4 { 1 } else { 2 };
    if distance(name_norm, query_norm, cap) <= cap {
        ("spelling", "medium")
    } else {
        ("related", "low")
    }
}

/// Folder names that say nothing about the project.
const GENERIC_NAMES: &[&str] = &[
    "new folder",
    "folder",
    "folders",
    "file",
    "files",
    "image",
    "images",
    "document",
    "documents",
    "docs",
    "temp",
    "tmp",
    "test",
    "copy",
    "backup",
    "archive",
    "untitled",
    "misc",
    "other",
    "shared",
    "full run",
    "desktop",
    "downloads",
    "پوشه جدید",
    "پوشه",
    "پوشه ها",
    "جدید",
    "فایل",
    "فایل ها",
    "فایلها",
    "اسناد",
    "مدارک",
    "پرونده",
    "تصاویر",
    "عکس",
    "عکس ها",
    "آرشیو",
    "کپی",
    "موقت",
    "تست",
    "سایر",
    "متفرقه",
    "نسخه",
    "تکرار",
    "دسکتاپ",
    "دانلود",
];

pub(crate) fn is_generic(norm: &str) -> bool {
    let trimmed = norm.trim();
    GENERIC_NAMES.contains(&trimmed) || trimmed.starts_with("values ")
}

// ---------------------------------------------------------------------------
// Folder snapshot
// ---------------------------------------------------------------------------

/// The rollup rows plus their matching keys, cached briefly. Building the keys
/// for ~135k folders takes a moment, so it is done once and reused.
pub(crate) async fn folder_rows(
    db: &crate::persist::Database,
) -> anyhow::Result<Arc<Vec<FolderRow>>> {
    let revision = db.rollup_built_at().await;
    if let Ok(cache) = FOLDER_CACHE.lock()
        && let Some((cached, rows)) = cache.as_ref()
        && *cached == revision
    {
        return Ok(rows.clone());
    }

    let rows = sqlx::query("SELECT path, name, files, bytes, dirs FROM fs_folders")
        .fetch_all(db.pool())
        .await?;

    let mut mapped = Vec::with_capacity(rows.len());
    for row in &rows {
        let path: String = row.try_get("path")?;
        let mut key = String::with_capacity(path.len() + 8);
        let mut scratch = String::with_capacity(24);
        for segment in path.split(['\\', '/']) {
            if segment.is_empty() {
                continue;
            }
            push_token_skeletons(&mut key, &mut scratch, segment);
        }
        mapped.push(FolderRow {
            name: row.try_get("name")?,
            files: row.try_get("files")?,
            bytes: row.try_get("bytes")?,
            dirs: row.try_get("dirs")?,
            norm: normalize(&path),
            key,
            path,
        });
    }

    let arc = Arc::new(mapped);
    if let Ok(mut cache) = FOLDER_CACHE.lock() {
        *cache = Some((revision, arc.clone()));
    }
    Ok(arc)
}

/// Build the folder snapshot in the background so the first detection request
/// does not pay for it. Cheap to call again — the cache is shared.
pub fn warm_cache(db: Arc<crate::persist::Database>) {
    tokio::spawn(async move {
        match folder_rows(&db).await {
            Ok(rows) => tracing::info!(folders = rows.len(), "project detection snapshot warm"),
            Err(error) => tracing::warn!(%error, "could not warm the project detection snapshot"),
        }
    });
}

/// Which segment of the path matched, preferring the leaf, so a folder like
/// `…\هتل ثامن\samen` is filed under `samen` rather than its parent.
fn matched_segment(
    path: &str,
    query_norm: &str,
    query_skeleton: &str,
    phonetic: bool,
) -> Option<(String, &'static str)> {
    let segments: Vec<&str> = path.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
    for (index, segment) in segments.iter().enumerate().rev() {
        let norm = normalize(segment);
        let is_leaf = index + 1 == segments.len();
        let place = if is_leaf { "name" } else { "ancestor" };
        if !query_norm.is_empty() && norm.contains(query_norm) {
            return Some(((*segment).to_string(), place));
        }
        if phonetic && !query_skeleton.is_empty() && has_token_skeleton(&norm, query_skeleton) {
            return Some(((*segment).to_string(), place));
        }
    }
    None
}

/// Hits that sit inside another hit, flagged so totals do not double count.
fn mark_nested(hits: &mut [FolderHit]) {
    let paths: Vec<String> = hits.iter().map(|hit| hit.path.clone()).collect();
    for hit in hits.iter_mut() {
        hit.nested = paths.iter().any(|other| {
            other.len() < hit.path.len()
                && hit.path.starts_with(other.as_str())
                && hit.path[other.len()..].starts_with(['\\', '/'])
        });
    }
}

fn rank(relation: &str) -> u8 {
    match relation {
        "exact" => 0,
        "spelling" => 1,
        "transliteration" => 2,
        _ => 3,
    }
}

fn build_variants(hits: &[FolderHit], query_norm: &str) -> Vec<VariantRow> {
    struct Group {
        label: String,
        norm: String,
        folders: i64,
        files: i64,
        bytes: i64,
        samples: Vec<String>,
    }

    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, Group> = HashMap::new();
    for hit in hits {
        let norm = normalize(&hit.phrase);
        let group = groups.entry(norm.clone()).or_insert_with(|| {
            order.push(norm.clone());
            Group {
                label: hit.phrase.clone(),
                norm,
                folders: 0,
                files: 0,
                bytes: 0,
                samples: Vec::new(),
            }
        });
        group.folders += 1;
        group.files += hit.files;
        group.bytes += hit.bytes;
        if group.samples.len() < MAX_SAMPLES {
            group.samples.push(hit.path.clone());
        }
    }

    let mut variants: Vec<VariantRow> = order
        .into_iter()
        .filter_map(|norm| groups.remove(&norm))
        .map(|group| {
            let (relation, confidence) = relation_of(query_norm, &group.norm);
            let generic = is_generic(&group.norm);
            VariantRow {
                label: group.label,
                skeleton: skeleton(&group.norm),
                script: script_of(&group.norm).to_string(),
                norm: group.norm,
                relation: relation.to_string(),
                confidence: confidence.to_string(),
                preselected: matches!(relation, "exact" | "spelling"),
                generic,
                folders: group.folders,
                files: group.files,
                bytes: group.bytes,
                samples: group.samples,
            }
        })
        .collect();

    variants.sort_by(|a, b| {
        b.preselected
            .cmp(&a.preselected)
            .then_with(|| a.generic.cmp(&b.generic))
            .then_with(|| rank(&a.relation).cmp(&rank(&b.relation)))
            .then_with(|| b.files.cmp(&a.files))
    });
    variants
}

// ---------------------------------------------------------------------------
// Detection endpoint
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct CandidateQuery {
    pub q: String,
    #[serde(default)]
    pub min_files: Option<i64>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FolderHit {
    pub path: String,
    pub name: String,
    /// The folder-name phrase that matched (`هتل ثامن`, `samen`, …).
    pub phrase: String,
    /// `name` when the leaf matched, `ancestor` when a parent did.
    pub phrase_in: String,
    pub files: i64,
    pub bytes: i64,
    pub dirs: i64,
    pub relation: String,
    pub confidence: String,
    /// True when this folder sits inside another hit, so its files are already
    /// counted by the parent.
    pub nested: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct VariantRow {
    pub label: String,
    pub norm: String,
    pub skeleton: String,
    pub script: String,
    pub relation: String,
    pub confidence: String,
    pub preselected: bool,
    pub generic: bool,
    pub folders: i64,
    pub files: i64,
    pub bytes: i64,
    pub samples: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CandidateReport {
    pub query: String,
    pub query_norm: String,
    pub query_skeleton: String,
    pub suggested_name: String,
    pub variants: Vec<VariantRow>,
    pub folders: Vec<FolderHit>,
    pub variants_total: i64,
    pub folders_total: i64,
    /// File and byte totals over the outermost hits only, so a parent folder
    /// and its child are not counted twice.
    pub files_total: i64,
    pub bytes_total: i64,
    pub generic_skipped: i64,
    pub scanned: i64,
    pub took_ms: u64,
}

/// `GET /projects/candidates?q=ثامن` — every folder whose name looks like the
/// query, spelled in Persian or Latin, grouped into name variants.
pub async fn candidates(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
    Query(query): Query<CandidateQuery>,
) -> Result<Json<CandidateReport>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;
    let started = Instant::now();

    let query_norm = normalize(&query.q);
    if query_norm.is_empty() {
        return Err(ApiError::InvalidFilter("نام پروژه لازم است".into()));
    }
    let query_skeleton = skeleton(&query_norm);
    let phonetic = query_skeleton.chars().count() >= MIN_SKELETON;
    let min_files = query.min_files.unwrap_or(1).max(0);
    let limit = query.limit.unwrap_or(MAX_FOLDERS).clamp(1, MAX_FOLDERS);

    let rows = folder_rows(&db)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;

    let phonetic_needle = format!("|{query_skeleton}|");
    let mut hits: Vec<FolderHit> = Vec::new();
    let mut generic_skipped = 0i64;

    for row in rows.iter() {
        if row.files < min_files {
            continue;
        }
        let direct = row.norm.contains(&query_norm);
        let phonetic_hit = phonetic && row.key.contains(&phonetic_needle);
        if !direct && !phonetic_hit {
            continue;
        }
        let Some((phrase, phrase_in)) =
            matched_segment(&row.path, &query_norm, &query_skeleton, phonetic)
        else {
            continue;
        };
        // Only the leaf name defines a variant. A folder that matched through
        // an ancestor is a descendant of a folder already counted, and would
        // otherwise flood the list with every directory under the project.
        if phrase_in != "name" {
            continue;
        }
        let phrase_norm = normalize(&phrase);
        if is_generic(&phrase_norm) {
            generic_skipped += 1;
            continue;
        }
        let (relation, confidence) = relation_of(&query_norm, &phrase_norm);
        hits.push(FolderHit {
            path: row.path.clone(),
            name: row.name.clone(),
            phrase,
            phrase_in: phrase_in.to_string(),
            files: row.files,
            bytes: row.bytes,
            dirs: row.dirs,
            relation: relation.to_string(),
            confidence: confidence.to_string(),
            nested: false,
        });
    }

    mark_nested(&mut hits);
    hits.sort_by(|a, b| {
        rank(&a.relation)
            .cmp(&rank(&b.relation))
            .then_with(|| a.nested.cmp(&b.nested))
            .then_with(|| b.files.cmp(&a.files))
    });

    let files_total: i64 = hits
        .iter()
        .filter(|hit| !hit.nested)
        .map(|hit| hit.files)
        .sum();
    let bytes_total: i64 = hits
        .iter()
        .filter(|hit| !hit.nested)
        .map(|hit| hit.bytes)
        .sum();
    let folders_total = hits.len() as i64;

    let variants = build_variants(&hits, &query_norm);
    let suggested_name = variants
        .iter()
        .find(|variant| variant.relation == "exact")
        .or_else(|| variants.first())
        .map(|variant| variant.label.clone())
        .unwrap_or_else(|| query.q.trim().to_string());

    let folders: Vec<FolderHit> = hits.into_iter().take(limit).collect();
    Ok(Json(CandidateReport {
        query: query.q.trim().to_string(),
        query_norm,
        query_skeleton,
        suggested_name,
        variants_total: variants.len() as i64,
        variants,
        folders,
        folders_total,
        files_total,
        bytes_total,
        generic_skipped,
        scanned: rows.len() as i64,
        took_ms: started.elapsed().as_millis() as u64,
    }))
}

// ---------------------------------------------------------------------------
// The project registry
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderRef {
    pub path: String,
    pub files: i64,
    pub bytes: i64,
    /// What the user recorded about this folder (`قراردادها`, `نقشه‌ها`, …), so
    /// the spec sheet can be rebuilt from the registry at any time.
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectRecord {
    pub id: String,
    pub name: String,
    /// PARA bucket: `Projects`, `Areas`, `Resources` or `Archive`.
    pub bucket: String,
    /// The name variants the user confirmed (`هتل ثامن`, `samen`, …).
    #[serde(default)]
    pub variants: Vec<String>,
    #[serde(default)]
    pub folders: Vec<FolderRef>,
    #[serde(default)]
    pub note: Option<String>,
    /// The project document: what this project is, who owns it, what belongs.
    /// Free text, so a definition written by hand survives every migration.
    #[serde(default)]
    pub spec: Option<String>,
    /// Extensions the project accepts. Empty means "every type".
    #[serde(default)]
    pub accepted_exts: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub gathered: Option<GatherReport>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GatherReport {
    pub dry_run: bool,
    pub folders: i64,
    pub files: i64,
    pub bytes: i64,
    pub copied: i64,
    pub skipped: i64,
    pub failed: i64,
    pub target: String,
    pub ran_at: String,
    #[serde(default)]
    pub errors: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateProject {
    pub name: String,
    #[serde(default)]
    pub bucket: Option<String>,
    #[serde(default)]
    pub variants: Vec<String>,
    #[serde(default)]
    pub folders: Vec<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub spec: Option<String>,
    #[serde(default)]
    pub accepted_exts: Vec<String>,
    /// Optional per-folder role, keyed by the same path string as `folders`.
    #[serde(default)]
    pub folder_notes: HashMap<String, String>,
}

/// `PATCH /projects/{id}` — every field is optional; only what is sent changes.
#[derive(Debug, Deserialize)]
pub struct UpdateProject {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub bucket: Option<String>,
    #[serde(default)]
    pub variants: Option<Vec<String>>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub spec: Option<String>,
    #[serde(default)]
    pub accepted_exts: Option<Vec<String>>,
}

/// `POST /projects/{id}/folders` — extend or prune the folder set.
#[derive(Debug, Deserialize)]
pub struct ProjectFoldersRequest {
    #[serde(default)]
    pub folders: Vec<String>,
    #[serde(default)]
    pub notes: HashMap<String, String>,
    #[serde(default)]
    pub remove: Vec<String>,
}

/// `POST /projects/{id}/files` — review or accept candidate files.
#[derive(Debug, Deserialize)]
pub struct ProjectFilesRequest {
    /// `check` (report only), `accept` (copy in) or `forget` (stop tracking).
    #[serde(default)]
    pub action: Option<String>,
    /// File or folder paths. Empty means "use the project's own folders".
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub limit: Option<i64>,
}

/// One tracked file, exactly as it sits in the `project_files` table.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectFileRow {
    #[serde(default)]
    pub entry_id: Option<String>,
    pub source_path: String,
    #[serde(default)]
    pub library_path: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub ext: String,
    #[serde(default)]
    pub hash: Option<String>,
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub modified_at: i64,
    #[serde(default)]
    pub version: Option<i64>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub added_at: String,
}

/// A tracked file plus the identity the UI groups versions by.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectFileView {
    #[serde(flatten)]
    pub row: ProjectFileRow,
    /// The document name with every version marker stripped: `قرارداد ثامن`
    /// for `قرارداد ثامن - نسخه ۳.pdf`.
    pub base: String,
    /// The version marker that was stripped, if there was one.
    pub marker: Option<String>,
    /// Stored verdict when it was accepted, else recomputed against the index.
    pub verdict: String,
    /// The source file is no longer in the index (moved or deleted since).
    pub missing: bool,
}

/// How a candidate file relates to what the project already holds.
#[derive(Debug, Clone, Serialize)]
pub struct FileVerdict {
    pub path: String,
    pub name: String,
    pub ext: String,
    pub size: i64,
    pub modified_at: i64,
    pub hash: Option<String>,
    /// `new | unchanged | duplicate | modified | near-duplicate`.
    pub verdict: String,
    /// Persian one-liner for the review list.
    pub label: String,
    /// Document name with version markers stripped.
    pub base: String,
    /// The version it would get, or already has.
    pub version: Option<i64>,
    /// The version marker that was stripped from the name, if any.
    pub marker: Option<String>,
    /// The project accepts this file type (an empty accept-list says yes).
    pub allowed: bool,
    /// Tracked source paths it collides with.
    pub matches: Vec<String>,
}

/// The outcome of one check/accept/forget pass.
#[derive(Debug, Default, Serialize)]
pub struct ProjectFilesReport {
    pub action: String,
    pub checked: i64,
    pub accepted: i64,
    pub forgotten: i64,
    /// Files left alone because of their type, a duplicate, or a dry run.
    pub skipped: i64,
    pub target: String,
    pub verdicts: Vec<FileVerdict>,
    pub errors: Vec<String>,
}

// ---------------------------------------------------------------------------
// Version identity
// ---------------------------------------------------------------------------

/// Words that mark a version rather than name a document.
const VERSION_WORDS: &[&str] = &[
    "نسخه",
    "ورژن",
    "ویرایش",
    "بازنگری",
    "اصلاح",
    "تجدید",
    "نهایی",
    "آخرین",
    "اخرین",
    "کپی",
    "رونوشت",
    "جدید",
    "قدیم",
    "مقدماتی",
    "درفت",
    "پرونده",
    "v",
    "ver",
    "version",
    "rev",
    "revision",
    "copy",
    "final",
    "new",
    "old",
    "draft",
    "edit",
    "update",
    "latest",
    "last",
];

/// `v2`, `r3`, `ver2` — a Latin version marker glued to its number.
fn is_latin_version_token(token: &str) -> bool {
    let digits_at = token.find(|ch: char| ch.is_ascii_digit());
    let Some(at) = digits_at else { return false };
    let (prefix, digits) = token.split_at(at);
    !prefix.is_empty()
        && matches!(prefix, "v" | "r" | "n" | "ver" | "rev")
        && digits.chars().all(|ch| ch.is_ascii_digit())
}

/// Split a file name into the document it belongs to and its version marker.
///
/// `قرارداد ثامن - نسخه ۳.pdf` → `("قرارداد ثامن", Some("نسخه 3"))`
/// `samen plan v2.docx` → `("samen plan", Some("v2"))`
/// `گزارش.pdf` → `("گزارش", None)`
fn version_key(name: &str) -> (String, Option<String>) {
    let stem = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.trim().is_empty() && ext.len() <= 8 => stem,
        _ => name,
    };
    let norm = normalize(stem);
    let mut tokens: Vec<String> = norm
        .split(' ')
        .filter(|token| !token.is_empty())
        .map(|token| token.to_string())
        .collect();

    let mut marker: Vec<String> = Vec::new();
    while let Some(last) = tokens.last() {
        let is_digits = last.chars().all(|ch| ch.is_ascii_digit());
        let preceded_by_version_word = tokens.len() >= 2 && {
            let previous = tokens[tokens.len() - 2].as_str();
            VERSION_WORDS.contains(&previous) || is_latin_version_token(previous)
        };
        // A bare number only becomes a version when the word before it says
        // so, so `نسخه ۵` is a version while `بلوک ۵` stays a name.
        let strip = VERSION_WORDS.contains(&last.as_str())
            || is_latin_version_token(last)
            || (is_digits && preceded_by_version_word);
        if !strip {
            break;
        }
        marker.push(tokens.pop().expect("checked above"));
    }

    let base = tokens.join(" ");
    if base.is_empty() {
        // A name that is nothing but version markers keeps its original form,
        // so it still gets its own group instead of colliding with everything.
        let fallback = norm.clone();
        return (fallback, None);
    }
    marker.reverse();
    let marker = if marker.is_empty() {
        None
    } else {
        Some(marker.join(" "))
    };
    (base, marker)
}

#[derive(Debug, Deserialize)]
pub struct GatherRequest {
    /// Defaults to a dry run — a real copy must be asked for explicitly.
    #[serde(default)]
    pub dry_run: Option<bool>,
    #[serde(default)]
    pub limit: Option<i64>,
}

/// `GET /projects` — the projects the user has confirmed.
pub async fn list(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
) -> Result<Json<Vec<ProjectRecord>>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;
    let projects = db
        .list_projects()
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    Ok(Json(projects))
}

/// `POST /projects` — register the name variants and folders a user picked.
pub async fn create(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
    Json(body): Json<CreateProject>,
) -> Result<Json<ProjectRecord>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;

    let name = body.name.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::InvalidFilter("نام پروژه لازم است".into()));
    }
    let bucket = normalize_bucket(body.bucket.as_deref());

    let folder_paths = outermost(&body.folders);
    let folders = build_folder_refs(db.as_ref(), folder_paths, &body.folder_notes, &[]).await?;

    let now = jiff::Timestamp::now().to_string();
    let record = ProjectRecord {
        id: uuid::Uuid::new_v4().to_string(),
        name,
        bucket,
        variants: dedupe_strings(&body.variants),
        folders,
        note: clean_optional(&body.note),
        spec: clean_optional(&body.spec),
        accepted_exts: clean_exts(&body.accepted_exts),
        created_at: now.clone(),
        updated_at: now,
        gathered: None,
    };

    db.save_project(&record)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    Ok(Json(record))
}

/// `DELETE /projects/{id}`.
pub async fn remove(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;
    let removed = db
        .delete_project(&id)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    Ok(Json(serde_json::json!({ "removed": removed })))
}

/// `POST /projects/{id}/gather` — copy the project's files into one library
/// folder. With `dry_run` (the default) it only reports what it would copy;
/// originals are never moved or deleted.
pub async fn gather(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<GatherRequest>,
) -> Result<Json<GatherReport>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;
    let Some(mut project) = db
        .load_project(&id)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?
    else {
        return Err(ApiError::Internal(format!("project {id} not found")));
    };

    let dry_run = body.dry_run.unwrap_or(true);
    let limit = body
        .limit
        .unwrap_or(DEFAULT_GATHER_LIMIT)
        .clamp(1, MAX_GATHER_LIMIT);
    let selected: Vec<String> = project.folders.iter().map(|f| f.path.clone()).collect();
    let roots = outermost(&selected);
    let target_dir = state
        .library_root()
        .join(&project.bucket)
        .join(crate::library::sanitize_segment(&project.name));

    let (files, bytes) = db
        .count_under(&roots)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;

    let mut report = GatherReport {
        dry_run,
        folders: roots.len() as i64,
        files,
        bytes,
        target: target_dir.to_string_lossy().to_string(),
        ran_at: jiff::Timestamp::now().to_string(),
        ..GatherReport::default()
    };

    if !dry_run {
        std::fs::create_dir_all(&target_dir).map_err(|error| {
            ApiError::Internal(format!("cannot create {target_dir:?}: {error}"))
        })?;
        let known = db
            .project_file_sources(&id)
            .await
            .map_err(|error| ApiError::Internal(error.to_string()))?;
        let mut tracked = db
            .project_files(&id)
            .await
            .map_err(|error| ApiError::Internal(error.to_string()))?;
        let entries = db
            .entries_under(&roots, limit)
            .await
            .map_err(|error| ApiError::Internal(error.to_string()))?;

        for entry in entries {
            if known.contains(&entry.path)
                || FsPath::new(&entry.path).starts_with(state.library_root())
            {
                report.skipped += 1;
                continue;
            }
            // Same content already gathered under another spelling of the
            // name: keep the library free of the same file twice.
            let verdict = verdict_for(&entry, &tracked);
            if verdict.verdict == "duplicate"
                || verdict.verdict == "unchanged"
                || is_rejected_ext(&entry.ext, &project.accepted_exts)
            {
                report.skipped += 1;
                continue;
            }
            let source = PathBuf::from(&entry.path);
            let library_path = crate::library::unique_target(&target_dir, &entry.name);
            match tokio::fs::copy(&source, &library_path).await {
                Ok(_) => {
                    let row = ProjectFileRow {
                        entry_id: Some(entry.id.clone()),
                        source_path: entry.path.clone(),
                        library_path: library_path.to_string_lossy().to_string(),
                        name: entry.name.clone(),
                        ext: entry.ext.clone(),
                        hash: entry.hash.clone(),
                        size: entry.size,
                        modified_at: entry.modified_at,
                        version: Some(verdict.version.unwrap_or(1)),
                        state: Some(verdict.verdict.clone()),
                        added_at: String::new(),
                    };
                    let _ = db.record_project_file_row(&id, &row).await;
                    tracked.push(row);
                    report.copied += 1;
                }
                Err(error) => {
                    report.failed += 1;
                    if report.errors.len() < MAX_GATHER_ERRORS {
                        report.errors.push(format!("{}: {error}", entry.name));
                    }
                }
            }
        }

        project.gathered = Some(report.clone());
        project.updated_at = jiff::Timestamp::now().to_string();
        db.save_project(&project)
            .await
            .map_err(|error| ApiError::Internal(error.to_string()))?;
    }

    Ok(Json(report))
}

/// Drop any folder that already sits inside another selected folder, so a
/// parent and its child are not gathered (or counted) twice.
/// Trim a free-text field, dropping an empty string to `None`.
/// `GET /projects/{id}` — one project with its live totals.
pub async fn show(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<ProjectRecord>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;
    let project = db
        .load_project(&id)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?
        .ok_or_else(|| ApiError::NotFound(format!("project {id} not found")))?;
    Ok(Json(project))
}

/// `PATCH /projects/{id}` — edit the project's own spec sheet.
pub async fn update(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<UpdateProject>,
) -> Result<Json<ProjectRecord>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;
    let mut project = db
        .load_project(&id)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?
        .ok_or_else(|| ApiError::NotFound(format!("project {id} not found")))?;

    if let Some(name) = body
        .name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
    {
        project.name = name.to_string();
    }
    if let Some(bucket) = body.bucket.as_deref() {
        project.bucket = normalize_bucket(Some(bucket));
    }
    if let Some(variants) = body.variants {
        project.variants = dedupe_strings(&variants);
    }
    if body.note.is_some() {
        project.note = clean_optional(&body.note);
    }
    if body.spec.is_some() {
        project.spec = clean_optional(&body.spec);
    }
    if let Some(exts) = body.accepted_exts {
        project.accepted_exts = clean_exts(&exts);
    }
    project.updated_at = jiff::Timestamp::now().to_string();

    db.save_project(&project)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    Ok(Json(project))
}

/// `POST /projects/{id}/folders` — add and/or remove folders, then refresh the
/// totals. Notes recorded for a folder are kept until the folder is removed.
pub async fn folders(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<ProjectFoldersRequest>,
) -> Result<Json<ProjectRecord>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;
    let mut project = db
        .load_project(&id)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?
        .ok_or_else(|| ApiError::NotFound(format!("project {id} not found")))?;

    let removed = outermost(&body.remove);
    for path in &removed {
        db.forget_project_files_under(&id, path)
            .await
            .map_err(|error| ApiError::Internal(error.to_string()))?;
    }
    let removed_set: Vec<String> = removed.iter().map(|p| normalize(p)).collect();
    let mut paths: Vec<String> = project
        .folders
        .iter()
        .map(|folder| folder.path.clone())
        .filter(|path| !removed_set.contains(&normalize(path)))
        .collect();
    paths.extend(body.folders.iter().cloned());

    let paths = outermost(&paths);
    project.folders = build_folder_refs(db.as_ref(), paths, &body.notes, &project.folders).await?;
    project.updated_at = jiff::Timestamp::now().to_string();
    db.save_project(&project)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    Ok(Json(project))
}

/// `GET /projects/{id}/files` — everything the project tracks, grouped-ready.
pub async fn files_list(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Vec<ProjectFileView>>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;
    let rows = db
        .project_files(&id)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    let paths: Vec<String> = rows.iter().map(|row| row.source_path.clone()).collect();
    let live: HashSet<String> = db
        .entries_by_paths(&paths)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?
        .into_iter()
        .map(|entry| entry.path)
        .collect();

    let views = rows
        .into_iter()
        .map(|row| {
            let (base, marker) = version_key(&row.name);
            ProjectFileView {
                missing: !live.contains(&row.source_path),
                verdict: row.state.clone().unwrap_or_else(|| "new".to_string()),
                base,
                marker,
                row,
            }
        })
        .collect();
    Ok(Json(views))
}

/// `POST /projects/{id}/files` — review candidate files, copy the accepted ones
/// into the project folder, or stop tracking files.
///
/// A `check` is free: it only reports what the version rules say. An `accept`
/// copies each file into the project's library folder, numbering the version
/// and remembering the hash so a later duplicate is recognised.
pub async fn files_action(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<ProjectFilesRequest>,
) -> Result<Json<ProjectFilesReport>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;
    let project = db
        .load_project(&id)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?
        .ok_or_else(|| ApiError::NotFound(format!("project {id} not found")))?;

    let action = body.action.as_deref().unwrap_or("check");
    let limit = body
        .limit
        .unwrap_or(DEFAULT_GATHER_LIMIT)
        .clamp(1, MAX_GATHER_LIMIT);
    let target_dir = state
        .library_root()
        .join(&project.bucket)
        .join(crate::library::sanitize_segment(&project.name));

    let mut report = ProjectFilesReport {
        action: action.to_string(),
        target: target_dir.to_string_lossy().to_string(),
        ..ProjectFilesReport::default()
    };

    // An empty selection means "look at the project's own folders".
    let selected: Vec<String> = if body.paths.is_empty() {
        project
            .folders
            .iter()
            .map(|folder| folder.path.clone())
            .collect()
    } else {
        body.paths.clone()
    };
    let roots = outermost(&selected);

    let mut entries = db
        .entries_by_paths(&roots)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    let folders: Vec<String> = roots
        .iter()
        .filter(|path| {
            !entries
                .iter()
                .any(|entry| entry.path.eq_ignore_ascii_case(path))
        })
        .cloned()
        .collect();
    if !folders.is_empty() {
        let mut under = db
            .entries_under(&folders, limit)
            .await
            .map_err(|error| ApiError::Internal(error.to_string()))?;
        entries.append(&mut under);
    }

    if action == "forget" {
        let mut forgotten = 0i64;
        for entry in &entries {
            forgotten +=
                db.forget_project_file(&id, &entry.path)
                    .await
                    .map_err(|error| ApiError::Internal(error.to_string()))? as i64;
        }
        report.forgotten = forgotten;
        report.checked = entries.len() as i64;
        return Ok(Json(report));
    }

    let mut tracked = db
        .project_files(&id)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;

    if action != "accept" {
        report.verdicts = entries
            .iter()
            .map(|entry| {
                let mut verdict = verdict_for(entry, &tracked);
                verdict.allowed = !is_rejected_ext(&entry.ext, &project.accepted_exts);
                verdict
            })
            .collect();
        report.checked = report.verdicts.len() as i64;
        return Ok(Json(report));
    }

    std::fs::create_dir_all(&target_dir)
        .map_err(|error| ApiError::Internal(format!("cannot create {target_dir:?}: {error}")))?;

    for entry in &entries {
        let mut verdict = verdict_for(entry, &tracked);
        verdict.allowed = !is_rejected_ext(&entry.ext, &project.accepted_exts);
        if !verdict.allowed || verdict.verdict == "unchanged" || verdict.verdict == "duplicate" {
            report.skipped += 1;
            report.verdicts.push(verdict);
            continue;
        }
        let source = PathBuf::from(&entry.path);
        let library_path = crate::library::unique_target(&target_dir, &entry.name);
        match tokio::fs::copy(&source, &library_path).await {
            Ok(_) => {
                let row = ProjectFileRow {
                    entry_id: Some(entry.id.clone()),
                    source_path: entry.path.clone(),
                    library_path: library_path.to_string_lossy().to_string(),
                    name: entry.name.clone(),
                    ext: entry.ext.clone(),
                    hash: entry.hash.clone(),
                    size: entry.size,
                    modified_at: entry.modified_at,
                    version: verdict.version,
                    state: Some(verdict.verdict.clone()),
                    added_at: String::new(),
                };
                db.record_project_file_row(&id, &row)
                    .await
                    .map_err(|error| ApiError::Internal(error.to_string()))?;
                tracked.push(row);
                report.accepted += 1;
                report.verdicts.push(verdict);
            }
            Err(error) => {
                if report.errors.len() < MAX_GATHER_ERRORS {
                    report.errors.push(format!("{}: {error}", entry.name));
                }
            }
        }
    }

    report.checked = entries.len() as i64;
    Ok(Json(report))
}

/// The PARA bucket a request asked for, normalised to its canonical spelling.
pub(crate) fn normalize_bucket(value: Option<&str>) -> String {
    match value.unwrap_or("projects").to_lowercase().as_str() {
        "areas" => "Areas",
        "resources" => "Resources",
        "archive" => "Archive",
        _ => "Projects",
    }
    .to_string()
}

/// Trim a free-text field, dropping an empty string to `None`.
fn clean_optional(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| text.to_string())
}

/// Extensions are stored lower-case, without the dot, de-duplicated.
fn clean_exts(values: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for value in values {
        let ext = value
            .trim()
            .trim_start_matches('.')
            .to_lowercase()
            .replace(' ', "");
        if !ext.is_empty() && !out.contains(&ext) {
            out.push(ext);
        }
    }
    out
}

/// A file is rejected when the project lists accepted types and this is not
/// one of them. An empty list means every type is welcome.
fn is_rejected_ext(ext: &str, accepted: &[String]) -> bool {
    if accepted.is_empty() {
        return false;
    }
    let ext = ext.trim().trim_start_matches('.').to_lowercase();
    !accepted.iter().any(|entry| entry == &ext)
}

/// Rebuild the folder list with live totals, keeping any note already recorded
/// for a path so a resize never wipes the spec sheet.
pub(crate) async fn build_folder_refs(
    db: &crate::persist::Database,
    paths: Vec<String>,
    notes: &HashMap<String, String>,
    existing: &[FolderRef],
) -> Result<Vec<FolderRef>, ApiError> {
    let sizes = db
        .folder_sizes(&paths)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    Ok(paths
        .into_iter()
        .map(|path| {
            let (files, bytes) = sizes.get(&path).copied().unwrap_or((0, 0));
            let note = notes
                .get(&path)
                .map(|note| note.trim().to_string())
                .filter(|note| !note.is_empty())
                .or_else(|| {
                    existing
                        .iter()
                        .find(|folder| folder.path == path)
                        .and_then(|folder| folder.note.clone())
                });
            FolderRef {
                path,
                files,
                bytes,
                note,
            }
        })
        .collect())
}

/// Compare a candidate file with what the project already tracks.
///
/// The order matters: an exact re-add is `unchanged`, a second copy of the
/// same bytes is `duplicate`, different bytes under the same document name are
/// a `modified` (new) version, a look-alike name is `near-duplicate`, and
/// anything else is `new`.
fn verdict_for(entry: &crate::persist::FsEntry, tracked: &[ProjectFileRow]) -> FileVerdict {
    let (base, marker) = version_key(&entry.name);
    let same_base: Vec<&ProjectFileRow> = tracked
        .iter()
        .filter(|row| !row.source_path.is_empty() && version_key(&row.name).0 == base)
        .collect();

    let same_source = same_base
        .iter()
        .any(|row| row.source_path.eq_ignore_ascii_case(&entry.path));
    let same_content = same_base.iter().any(|row| match entry.hash.as_deref() {
        Some(hash) => row.hash.as_deref() == Some(hash),
        None => {
            row.size == entry.size
                && row.size > 0
                && (row.modified_at == 0 || row.modified_at == entry.modified_at)
        }
    });
    let look_alike = tracked.iter().any(|row| {
        !row.source_path.is_empty()
            && skeleton_ratio(&base, &version_key(&row.name).0) >= 0.86
            && version_key(&row.name).0 != base
    });

    let (verdict, label) = if same_source {
        ("unchanged", "قبلاً ثبت شده — همین فایل")
    } else if same_content {
        ("duplicate", "تکراری — محتوای یکسان با فایل ثبت‌شده")
    } else if !same_base.is_empty() {
        // The same document name with a different extension is a look-alike,
        // not a new version of the same file.
        let same_ext = same_base
            .iter()
            .any(|row| !row.ext.is_empty() && row.ext.eq_ignore_ascii_case(&entry.ext));
        if same_ext {
            ("modified", "نسخهٔ تغییریافته — نسخهٔ جدیدتر همان سند")
        } else {
            ("near-duplicate", "همان نام با پسوند دیگر — بازبینی لازم است")
        }
    } else if look_alike {
        (
            "near-duplicate",
            "نام مشابه یک فایل ثبت‌شده — بازبینی لازم است",
        )
    } else {
        ("new", "فایل تازه — در این پروژه ثبت نشده")
    };

    let highest = same_base
        .iter()
        .filter_map(|row| row.version)
        .max()
        .unwrap_or(same_base.len() as i64);
    let version = match verdict {
        "unchanged" => same_base
            .iter()
            .find(|row| row.source_path.eq_ignore_ascii_case(&entry.path))
            .and_then(|row| row.version),
        "duplicate" => same_base
            .iter()
            .find(|row| row.hash.as_deref() == entry.hash.as_deref() && entry.hash.is_some())
            .and_then(|row| row.version),
        "modified" => Some(highest + 1),
        _ => Some(1),
    };

    FileVerdict {
        path: entry.path.clone(),
        name: entry.name.clone(),
        ext: entry.ext.clone(),
        size: entry.size,
        modified_at: entry.modified_at,
        hash: entry.hash.clone(),
        verdict: verdict.to_string(),
        label: label.to_string(),
        base,
        version,
        marker,
        allowed: true,
        matches: same_base
            .iter()
            .take(4)
            .map(|row| row.source_path.clone())
            .collect(),
    }
}

/// How much two document names share, in skeletons (`samen` ≈ `ثامن` = 1.0).
fn skeleton_ratio(left: &str, right: &str) -> f64 {
    let a = skeleton(left);
    let b = skeleton(right);
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let longest = a.chars().count().max(b.chars().count());
    let edits = distance(&a, &b, longest);
    1.0 - (edits as f64 / longest as f64)
}

/// Drop any folder that already sits inside another selected folder, so a
/// parent and its child are not gathered (or counted) twice.
pub(crate) fn outermost(paths: &[String]) -> Vec<String> {
    let mut cleaned: Vec<String> = paths
        .iter()
        .map(|path| path.trim().trim_end_matches(['\\', '/']).to_string())
        .filter(|path| !path.is_empty())
        .collect();
    cleaned.sort();
    cleaned.dedup();
    let mut kept: Vec<String> = Vec::new();
    for path in cleaned {
        let covered = kept.iter().any(|parent| {
            path.len() > parent.len()
                && path.starts_with(parent.as_str())
                && path[parent.len()..].starts_with(['\\', '/'])
        });
        if !covered {
            kept.push(path);
        }
    }
    kept
}

pub(crate) fn dedupe_strings(values: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for value in values {
        let trimmed = value.trim();
        if trimmed.is_empty() || !seen.insert(trimmed.to_string()) {
            continue;
        }
        out.push(trimmed.to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalization_folds_letter_shapes() {
        assert_eq!(normalize("هتلِ ثامن"), normalize("هتل ثامن"));
        assert_eq!(normalize("علي"), normalize("علی"));
        assert_eq!(normalize("شركت"), normalize("شرکت"));
        assert_eq!(normalize("Samen 2"), "samen 2");
        assert_eq!(normalize("۱۳۹۹"), "1399");
    }

    #[test]
    fn skeleton_bridges_persian_and_latin() {
        assert_eq!(skeleton("ثامن"), "smn");
        assert_eq!(skeleton("samen"), "smn");
        assert_eq!(skeleton("saman"), "smn");
        assert_eq!(skeleton("سیمان"), "smn");
        assert_eq!(skeleton("asuman"), "smn");
        assert_eq!(skeleton("sammen"), "smn");
        assert_eq!(skeleton("هتل ثامن"), "htlsmn");
    }

    #[test]
    fn relation_separates_spelling_from_meaning() {
        assert_eq!(relation_of("ثامن", "ثامن").0, "exact");
        assert_eq!(relation_of("ثامن", "ثامت").0, "spelling");
        assert_eq!(relation_of("ثامن", "samen").0, "transliteration");
        assert_eq!(relation_of("ثامن", "هتل ثامن").0, "related");
        assert_eq!(relation_of("موسسه ثامن", "موسسه ثامن").0, "exact");
    }

    #[test]
    fn matched_segment_prefers_the_leaf() {
        let hit = matched_segment("D:\\x\\هتل ثامن\\samen", "ثامن", "smn", true).unwrap();
        assert_eq!(hit.0, "samen");
        assert_eq!(hit.1, "name");
        let hit = matched_segment("D:\\x\\هتل ثامن\\قرارداد", "ثامن", "smn", true).unwrap();
        assert_eq!(hit.0, "هتل ثامن");
        assert_eq!(hit.1, "ancestor");
    }

    #[test]
    fn word_matching_ignores_lookalikes() {
        // Real variants: one of the words is the project name.
        assert!(has_token_skeleton("Samen Ofiicial Building", "smn"));
        assert!(has_token_skeleton("siman Asia", "smn"));
        assert!(has_token_skeleton("28.samen +9", "smn"));
        assert!(has_token_skeleton("Saman Daroo", "smn"));
        // Look-alikes that must not match: the skeleton merely starts the same.
        assert!(!has_token_skeleton("Symantec Endpoint Protection", "smn"));
        assert!(!has_token_skeleton("pos_imin", "smn"));
        assert!(!has_token_skeleton("pass_management", "smn"));
        assert!(!has_token_skeleton("s mini nav bar", "smn"));
    }

    #[test]
    fn outermost_drops_nested_folders() {
        let folders = vec![
            "D:\\کار\\ثامن".to_string(),
            "D:\\کار\\ثامن\\قراردادها".to_string(),
            "G:\\پروژه ها\\ثامن".to_string(),
        ];
        assert_eq!(outermost(&folders).len(), 2);
    }

    #[test]
    fn generic_names_are_filtered() {
        assert!(is_generic("مدارک"));
        assert!(is_generic("new folder"));
        assert!(!is_generic("هتل ثامن"));
    }

    #[test]
    fn version_key_splits_name_from_marker() {
        assert_eq!(
            version_key("قرارداد ثامن - نسخه ۳.pdf"),
            ("قرارداد ثامن".to_string(), Some("نسخه 3".to_string()))
        );
        assert_eq!(
            version_key("samen plan v2.docx"),
            ("samen plan".to_string(), Some("v2".to_string()))
        );
        assert_eq!(version_key("گزارش.pdf"), ("گزارش".to_string(), None));
        // A bare number is part of the name until a version word opens one.
        assert_eq!(version_key("بلوک ۵.pdf"), ("بلوک 5".to_string(), None));
        assert_eq!(
            version_key("صورت‌جلسه نهایی.pdf"),
            ("صورتجلسه".to_string(), Some("نهایی".to_string()))
        );
    }

    #[test]
    fn extensions_normalise_and_filter() {
        assert_eq!(
            clean_exts(&[".PDF".into(), " docx ".into(), "pdf".into()]),
            vec!["pdf", "docx"]
        );
        assert!(!is_rejected_ext("pdf", &[]));
        assert!(!is_rejected_ext("PDF", &["pdf".into()]));
        assert!(is_rejected_ext("exe", &["pdf".into(), "docx".into()]));
    }

    fn entry(name: &str, path: &str, hash: Option<&str>, size: i64) -> crate::persist::FsEntry {
        crate::persist::FsEntry {
            id: path.to_string(),
            path: path.to_string(),
            name: name.to_string(),
            ext: name.rsplit('.').next().unwrap_or_default().to_string(),
            size,
            modified_at: 10,
            hash: hash.map(str::to_string),
            state: "indexed".to_string(),
        }
    }

    fn tracked(
        name: &str,
        path: &str,
        hash: Option<&str>,
        size: i64,
        version: i64,
    ) -> ProjectFileRow {
        ProjectFileRow {
            entry_id: Some(path.to_string()),
            source_path: path.to_string(),
            library_path: String::new(),
            name: name.to_string(),
            ext: name.rsplit('.').next().unwrap_or_default().to_string(),
            hash: hash.map(str::to_string),
            size,
            modified_at: 10,
            version: Some(version),
            state: Some("new".to_string()),
            added_at: String::new(),
        }
    }

    #[test]
    fn verdict_flags_duplicates_and_new_versions() {
        let held = vec![tracked(
            "قرارداد ثامن - نسخه ۱.pdf",
            "D:\\ثامن\\قرارداد ثامن - نسخه ۱.pdf",
            Some("aa"),
            100,
            1,
        )];

        // The very same file, already tracked.
        let same = verdict_for(
            &entry(
                "قرارداد ثامن - نسخه ۱.pdf",
                "D:\\ثامن\\قرارداد ثامن - نسخه ۱.pdf",
                Some("aa"),
                100,
            ),
            &held,
        );
        assert_eq!(same.verdict, "unchanged");

        // The same bytes under another spelling of the name.
        let dup = verdict_for(
            &entry(
                "قرارداد ثامن نسخه 1.pdf",
                "G:\\آرشیو\\x.pdf",
                Some("aa"),
                100,
            ),
            &held,
        );
        assert_eq!(dup.verdict, "duplicate");

        // Same document, new content → the next version.
        let newer = verdict_for(
            &entry(
                "قرارداد ثامن.pdf",
                "D:\\ثامن\\جدید\\قرارداد ثامن.pdf",
                Some("bb"),
                140,
            ),
            &held,
        );
        assert_eq!(newer.verdict, "modified");
        assert_eq!(newer.version, Some(2));

        // Nothing like it yet.
        let fresh = verdict_for(
            &entry("صورت‌جلسه.pdf", "D:\\ثامن\\صورت‌جلسه.pdf", Some("cc"), 10),
            &held,
        );
        assert_eq!(fresh.verdict, "new");
        assert_eq!(fresh.version, Some(1));
    }

    #[test]
    fn verdict_spots_a_look_alike_name() {
        let held = vec![tracked(
            "samen contract.pdf",
            "D:\\ثامن\\samen contract.pdf",
            Some("aa"),
            10,
            1,
        )];
        let near = verdict_for(
            &entry(
                "samen kontract.pdf",
                "D:\\ثامن\\kontract.pdf",
                Some("bb"),
                12,
            ),
            &held,
        );
        assert_eq!(near.verdict, "near-duplicate");
    }
}
