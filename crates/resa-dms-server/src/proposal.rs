//! «وضعیت پیشنهادی» — a reviewable draft of how the archive could be filed.
//!
//! A build reads the same folder rollup the detection page uses and groups
//! the folders whose names are one word written differently (`هتل ثامن` /
//! `samen`), keeps each group's folders as tickable chips, and proposes a
//! PARA bucket for the group. Nothing is applied on its own: the draft is
//! stored in the `settings` table so it survives a restart, the user renames,
//! merges, splits and drops whatever looks wrong, and «ایجاد پروژه‌ها» turns
//! the accepted groups into real project records — the same records the rest
//! of the app already knows how to work with.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::error::ApiError;
use crate::identity::Principal;
use crate::projects::{self, ProjectRecord};

/// Where the draft lives between restarts.
const PROPOSAL_KEY: &str = "project_proposal";
/// Most suggestions one build keeps; the rest are dropped for the sake of a
/// page a human can actually review.
const MAX_SUGGESTIONS: usize = 300;
/// Spellings kept per suggestion.
const MAX_VARIANTS: usize = 12;
/// Folder roles listed under one folder.
const MAX_ROLES: usize = 6;
/// A folder with more direct children than this is a container (a drive root,
/// a `Padvish` tree), not a project folder, so its children are not roles.
const MAX_ROLE_CHILDREN: usize = 24;
/// A skeleton shorter than this is too generic to name a project.
const MIN_SKELETON: usize = 3;
/// A group this large is not one project: it is several that happen to share
/// a name, so it is proposed switched off and marked for a human to split.
const MAX_GROUP_FOLDERS: usize = 80;

/// Folder names that describe a *document type* inside a project rather than
/// the project itself. Every project has a `نقشه‌ها`, so a folder whose whole
/// name is one of these never names a project. Compared after `normalize`,
/// which folds the zero-width non-joiner and the Arabic letter shapes away.
const ROLE_NAMES: &[&str] = &[
    "قرارداد",
    "قراردادها",
    "نقشه",
    "نقشه‌ها",
    "نقشه های",
    "نقشه کشی",
    "طراحی",
    "drawing",
    "drawings",
    "plan",
    "plans",
    "گزارش",
    "گزارش‌ها",
    "گزارش های",
    "گزارشات",
    "report",
    "reports",
    "فاکتور",
    "فاکتورها",
    "صورتحساب",
    "صورت حساب",
    "مالی",
    "حسابداری",
    "حسابرسی",
    "invoice",
    "invoices",
    "حقوق",
    "دستمزد",
    "بیمه",
    "مالیات",
    "نامه",
    "نامه‌ها",
    "نامه ها",
    "مکاتبات",
    "مکاتبه",
    "letter",
    "letters",
    "correspondence",
    "صورتجلسه",
    "صورت جلسه",
    "جلسات",
    "صورت مذاکرات",
    "minutes",
    "meetings",
    "پیوست",
    "پیوست‌ها",
    "ضمیمه",
    "attachment",
    "attachments",
    "مشخصات",
    "مشخصات فنی",
    "مدارک فنی",
    "technical",
    "spec",
    "specs",
    "datasheet",
    "پیش‌نویس",
    "پیش نویس",
    "مناقصه",
    "مزایده",
    "برآورد",
    "متره",
    "صورت وضعیت",
    "فرم",
    "فرم‌ها",
    "فرم ها",
    "چک لیست",
    "چک‌لیست",
    "checklist",
    "forms",
    "اسکن",
    "اسکن شده",
    "اسکن‌ها",
    "scan",
    "scans",
    "تایپ",
    "تایپ شده",
    "typed",
];

/// Words that only *qualify* a folder — a stage or a copy of something else —
/// so a folder called `قدیمی` inside `هتل ثامن` must not steal the name.
/// Compared after `normalize` like the role names.
const MODIFIER_NAMES: &[&str] = &[
    "قدیمی",
    "نهایی",
    "آخرین",
    "اخرین",
    "اصل",
    "اصلی",
    "فرعی",
    "اولیه",
    "مقدماتی",
    "بازنگری",
    "ویرایش شده",
    "تکمیل",
    "تکمیل شده",
    "ناتمام",
    "فاز",
    "مرحله",
    "بخش",
    "بخش ها",
    "قسمت",
    "phase",
    "draft",
    "final",
    "latest",
    "old",
    "main",
    "orig",
    "original",
    "edited",
    "updated",
];

/// Names that are not a project but a *place*: source trees, media folders,
/// generic work words. Kept here rather than in the detection page's list, so
/// searching for `project` there still finds folders literally called that.
const GENERIC_EXTRA: &[&str] = &[
    "src",
    "source",
    "sources",
    "bin",
    "obj",
    "build",
    "builds",
    "dist",
    "lib",
    "libs",
    "assets",
    "static",
    "public",
    "vendor",
    "packages",
    "modules",
    "models",
    "modals",
    "components",
    "views",
    "pages",
    "routes",
    "services",
    "helpers",
    "utils",
    "tests",
    "spec",
    "specs",
    "migrations",
    "config",
    "scripts",
    "styles",
    "fonts",
    "node modules",
    "app",
    "apps",
    "web",
    "site",
    "www",
    "project",
    "projects",
    "proj",
    "prj",
    "work",
    "works",
    "test data",
    "backup",
    "backups",
    "video",
    "videos",
    "movie",
    "movies",
    "music",
    "audio",
    "photo",
    "photos",
    "data",
    "datas",
    "کار",
    "کارها",
    "پروژه",
    "پروژه ها",
    "پروژه‌ها",
    "نصب",
    "برنامه",
    "برنامه ها",
    "درایو",
    "دیسک",
    "داده",
    "داده ها",
    "فیلم",
    "فیلم ها",
    "ویدیو",
    "موسیقی",
    "آهنگ",
    "نمونه",
    "نمونه ها",
    "شماره",
    "شماره ها",
    "number",
    "numbers",
    "صفحه",
    "ریز",
    "متفرقه ها",
    // Windows and driver folders: they are never projects.
    "system",
    "system32",
    "syswow64",
    "windows",
    "windows bt",
    "windows old",
    "system volume information",
    "program files",
    "program files x86",
    "programdata",
    "users",
    "appdata",
    "recovery",
    "recycler",
    "recycle bin",
    "perflogs",
    "msocache",
    "drivers",
    "intel",
    "nvidia",
    "onedrive",
    "esd",
    "سیستم",
    "ویندوز",
    "کاربران",
    "فایل های برنامه",
];

fn internal(error: impl std::fmt::Display) -> ApiError {
    ApiError::Internal(error.to_string())
}

/// One folder inside a suggestion: a tickable chip.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProposalFolder {
    pub path: String,
    #[serde(default)]
    pub files: i64,
    #[serde(default)]
    pub bytes: i64,
    /// The folder names directly under this one (`قراردادها`, `نقشه‌ها`, …),
    /// so the proposed structure is visible without opening Explorer.
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default = "yes")]
    pub include: bool,
}

/// One proposed project: a name, a PARA bucket, and the folders that look
/// like they belong to it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProposalSuggestion {
    pub id: String,
    pub name: String,
    pub bucket: String,
    #[serde(default)]
    pub variants: Vec<String>,
    #[serde(default)]
    pub folders: Vec<ProposalFolder>,
    #[serde(default)]
    pub files: i64,
    #[serde(default)]
    pub bytes: i64,
    /// `high | medium | low`.
    #[serde(default)]
    pub confidence: String,
    /// A Persian one-liner saying why this group was proposed.
    #[serde(default)]
    pub reason: String,
    #[serde(default = "yes")]
    pub include: bool,
    /// A project that already owns one of these folders.
    #[serde(default)]
    pub existing_id: Option<String>,
    #[serde(default)]
    pub existing_name: Option<String>,
}

/// How many projects the proposal would put in each PARA bucket.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BucketPlan {
    pub bucket: String,
    pub label: String,
    pub projects: i64,
    pub folders: i64,
    pub files: i64,
    pub bytes: i64,
}

/// The whole draft, as stored and as served to the UI.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectProposal {
    #[serde(default)]
    pub built_at: Option<String>,
    #[serde(default)]
    pub revision: Option<String>,
    /// Folder rows the build looked at.
    #[serde(default)]
    pub scanned: i64,
    #[serde(default)]
    pub min_files: i64,
    /// Suggestions that already belong to a registered project.
    #[serde(default)]
    pub owned: i64,
    #[serde(default)]
    pub took_ms: u64,
    #[serde(default)]
    pub suggestions: Vec<ProposalSuggestion>,
    #[serde(default)]
    pub buckets: Vec<BucketPlan>,
}

#[derive(Debug, Default, Deserialize)]
pub struct ProposalBuildRequest {
    #[serde(default)]
    pub min_files: Option<i64>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub struct ProposalPatch {
    #[serde(default)]
    pub suggestions: Vec<ProposalSuggestion>,
}

#[derive(Debug, Default, Deserialize)]
pub struct ProposalCommit {
    /// Suggestion ids to turn into projects. Empty means "everything ticked".
    #[serde(default)]
    pub ids: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct CommittedProject {
    pub id: String,
    pub name: String,
    pub bucket: String,
    pub folders: i64,
    pub files: i64,
}

#[derive(Debug, Default, Serialize)]
pub struct CommitReport {
    pub created: i64,
    pub folders: i64,
    pub files: i64,
    pub projects: Vec<CommittedProject>,
}

fn yes() -> bool {
    true
}

// ---------------------------------------------------------------------------
// Naming
// ---------------------------------------------------------------------------

/// The role-name set, normalised once per build instead of per folder.
fn role_set() -> HashSet<String> {
    ROLE_NAMES
        .iter()
        .map(|name| projects::normalize(name))
        .collect()
}

/// Everything a folder may *not* be named if it is to name a project:
/// document roles and qualifiers together.
fn skip_set() -> HashSet<String> {
    ROLE_NAMES
        .iter()
        .chain(MODIFIER_NAMES.iter())
        .chain(GENERIC_EXTRA.iter())
        .map(|name| projects::normalize(name))
        .collect()
}

/// `New folder (3)`, `پوشه جدید ۲`, `backup 1403` — a generic word with a
/// counter glued to it. `normalize` has already folded the brackets away, so
/// only the digits are left to drop.
fn generic_like(norm: &str, skip: &HashSet<String>) -> bool {
    if projects::is_generic(norm) || skip.contains(norm) {
        return true;
    }
    let trimmed = norm
        .trim_end_matches(|ch: char| ch.is_ascii_digit())
        .trim_end_matches(['-', '_', '.', ','])
        .trim_end();
    trimmed.len() != norm.len()
        && (trimmed.is_empty() || projects::is_generic(trimmed) || skip.contains(trimmed))
}

/// Whether a name may join a cluster that already holds `cluster_norm`.
///
/// A cross-script match (`هتل قدس` / `hotel ghods`) is the whole point of the
/// page, but a three-consonant skeleton joins too much: `src` would swallow
/// `سرك`. So a short, cross-script skeleton only merges when one of the two
/// names is at least five characters long on its own terms.
fn may_join(cluster_norm: &str, norm: &str, skeleton: &str) -> bool {
    let (relation, _) = projects::relation_of(cluster_norm, norm);
    if relation == "related" {
        return false;
    }
    // Two short words in one script that differ by a letter or two are just as
    // likely to be two unrelated projects (`rust` / `rest`), so a same-script
    // merge needs a longer skeleton to be believed.
    if relation == "spelling" && skeleton.chars().count() < 4 {
        return false;
    }
    if relation == "transliteration" && skeleton.chars().count() < 4 {
        let longest = cluster_norm.chars().count().max(norm.chars().count());
        return longest >= 5;
    }
    true
}

fn is_persian(text: &str) -> bool {
    text.chars()
        .any(|ch| ('\u{0600}'..='\u{06FF}').contains(&ch))
}

/// The deepest path segment that names the project: the leaf unless it is a
/// document-role folder (`نقشه‌ها`) or a generic one (`اسناد`), in which case
/// the walk continues outward to the folder that does carry the name.
fn anchor_of(path: &str, skip: &HashSet<String>) -> Option<(usize, String, String)> {
    let segments: Vec<&str> = path.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
    let start = if segments.first().is_some_and(|s| s.ends_with(':')) {
        1
    } else {
        0
    };
    for index in (start..segments.len()).rev() {
        let segment = segments[index].trim();
        let norm = projects::normalize(segment);
        if norm.is_empty()
            || generic_like(&norm, skip)
            || norm.chars().all(|ch| ch.is_ascii_digit())
        {
            continue;
        }
        if projects::skeleton(&norm).chars().count() < MIN_SKELETON {
            continue;
        }
        return Some((index, segment.to_string(), norm));
    }
    None
}

/// Pick the label the project should carry: the touched spelling, unless a
/// Persian spelling exists and the representative is Latin.
fn pick_name(label: &str, variants: &[String]) -> String {
    if !is_persian(label)
        && let Some(persian) = variants.iter().find(|variant| is_persian(variant))
    {
        return persian.clone();
    }
    label.to_string()
}

/// Which PARA bucket a path suggests. A folder already filed under a PARA
/// root is believed; otherwise the name decides, and `Projects` is the
/// default because that is what most unfiled work turns out to be.
fn bucket_for(path: &str) -> String {
    const HINTS: &[(&str, &str)] = &[
        ("projects", "Projects"),
        ("پروژه‌ها", "Projects"),
        ("پروژه", "Projects"),
        ("areas", "Areas"),
        ("حوزه‌ها", "Areas"),
        ("حوزه", "Areas"),
        ("resources", "Resources"),
        ("منابع", "Resources"),
        ("آموزش", "Resources"),
        ("جزوه", "Resources"),
        ("دوره", "Resources"),
        ("archive", "Archive"),
        ("آرشیو", "Archive"),
        ("بایگانی", "Archive"),
    ];
    let norm = projects::normalize(path);
    for (needle, bucket) in HINTS {
        if norm.contains(&projects::normalize(needle)) {
            return (*bucket).to_string();
        }
    }
    "Projects".to_string()
}

fn confidence_of(variants: usize, folders: usize, spans_scripts: bool) -> &'static str {
    if variants >= 3 || (variants >= 2 && spans_scripts) {
        "high"
    } else if variants >= 2 || folders >= 3 {
        "medium"
    } else {
        "low"
    }
}

fn reason_of(variants: usize, folders: usize, spans_scripts: bool) -> String {
    if variants >= 2 && spans_scripts {
        "یک نام با املای فارسی و لاتین در چند مسیر".to_string()
    } else if variants >= 2 {
        "چند املای نزدیک از یک نام".to_string()
    } else if folders >= 3 {
        "همین نام در چند مسیر تکرار شده".to_string()
    } else {
        "یک نام یکتا — بررسی کن که پروژه است یا نه".to_string()
    }
}

/// A path is claimed when it is the same folder as, or sits inside, or holds
/// a folder that a registered project already owns.
fn same_or_inside(path: &str, other: &str) -> bool {
    let inside = |outer: &str, inner: &str| {
        inner.len() > outer.len()
            && inner.starts_with(outer)
            && inner[outer.len()..].starts_with(['\\', '/'])
    };
    path == other || inside(other, path) || inside(path, other)
}

fn owner_of(projects: &[ProjectRecord], folders: &[ProposalFolder]) -> Option<(String, String)> {
    for project in projects {
        for owned in &project.folders {
            let owned_path = owned.path.trim_end_matches(['\\', '/']);
            if owned_path.is_empty() {
                continue;
            }
            for folder in folders {
                let path = folder.path.trim_end_matches(['\\', '/']);
                if same_or_inside(path, owned_path) {
                    return Some((project.id.clone(), project.name.clone()));
                }
            }
        }
    }
    None
}

/// The proposed PARA tree: one row per bucket that would receive something.
/// It describes what the draft holds — independent of which cards the user has
/// ticked yet — so the strip is a preview of the structure, not of the plan.
fn plan(suggestions: &[ProposalSuggestion]) -> Vec<BucketPlan> {
    const ORDER: &[(&str, &str)] = &[
        ("Projects", "پروژه‌ها"),
        ("Areas", "حوزه‌ها"),
        ("Resources", "منابع"),
        ("Archive", "آرشیو"),
    ];
    ORDER
        .iter()
        .filter_map(|(bucket, label)| {
            let picked: Vec<&ProposalSuggestion> = suggestions
                .iter()
                .filter(|item| item.bucket == *bucket && item.existing_id.is_none())
                .collect();
            if picked.is_empty() {
                return None;
            }
            Some(BucketPlan {
                bucket: (*bucket).to_string(),
                label: (*label).to_string(),
                projects: picked.len() as i64,
                folders: picked.iter().map(|item| item.folders.len() as i64).sum(),
                files: picked.iter().map(|item| item.files).sum(),
                bytes: picked.iter().map(|item| item.bytes).sum(),
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Build
// ---------------------------------------------------------------------------

struct Member {
    path: String,
    files: i64,
    bytes: i64,
    depth: usize,
}

struct Cluster {
    /// The written form of the representative member, used to judge whether a
    /// later name is genuinely the same word.
    norm: String,
    label: String,
    variants: Vec<String>,
    variants_norm: Vec<String>,
    members: Vec<Member>,
}

/// `POST /projects/proposal/build` — read the index and draft a proposal.
pub async fn build(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
    Json(body): Json<ProposalBuildRequest>,
) -> Result<Json<ProjectProposal>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;
    let started = Instant::now();
    let min_files = body.min_files.unwrap_or(1).max(0);
    let limit = body
        .limit
        .unwrap_or(MAX_SUGGESTIONS)
        .clamp(1, MAX_SUGGESTIONS);

    let rows = projects::folder_rows(&db).await.map_err(internal)?;
    let revision = db.rollup_built_at().await;
    let registered = db.list_projects().await.map_err(internal)?;
    let roles = role_set();
    let skip = skip_set();
    // Role words, split into tokens, so `اسکن مدارک` is recognised as an
    // `اسکن` folder even though the exact name is not in the list.
    let role_tokens: HashSet<String> = roles
        .iter()
        .flat_map(|role| role.split(' ').map(str::to_string))
        .filter(|token| token.chars().count() >= 3)
        .collect();

    let mut order: Vec<String> = Vec::new();
    let mut clusters: HashMap<String, Cluster> = HashMap::new();

    for row in rows.iter() {
        if row.files < min_files {
            continue;
        }
        let Some((_index, label, norm)) = anchor_of(&row.path, &skip) else {
            continue;
        };
        let skeleton = projects::skeleton(&norm);
        let mut key = skeleton.clone();
        // The skeleton matched, but the written forms are not close: two
        // different words that merely sound alike. Keep them apart.
        if let Some(cluster) = clusters.get(&skeleton)
            && !may_join(&cluster.norm, &norm, &skeleton)
        {
            let tag: String = norm.chars().take(3).collect();
            key = format!("{skeleton}#{tag}");
        }

        let cluster = clusters.entry(key.clone()).or_insert_with(|| {
            order.push(key);
            Cluster {
                norm: norm.clone(),
                label: label.clone(),
                variants: vec![label.clone()],
                variants_norm: vec![norm.clone()],
                members: Vec::new(),
            }
        });
        if !cluster.variants_norm.contains(&norm) && cluster.variants.len() < MAX_VARIANTS {
            cluster.variants_norm.push(norm.clone());
            cluster.variants.push(label.clone());
        }
        cluster.members.push(Member {
            path: row.path.clone(),
            files: row.files,
            bytes: row.bytes,
            depth: row
                .path
                .split(['\\', '/'])
                .filter(|s| !s.is_empty())
                .count(),
        });
    }

    let mut suggestions: Vec<ProposalSuggestion> = Vec::new();
    let mut wanted: HashSet<String> = HashSet::new();

    for key in order {
        let Some(mut cluster) = clusters.remove(&key) else {
            continue;
        };
        cluster
            .members
            .sort_by(|a, b| a.depth.cmp(&b.depth).then_with(|| a.path.cmp(&b.path)));

        // A folder that sits inside another member is already counted by the
        // parent, so only the outermost folders become chips.
        let paths: Vec<String> = cluster.members.iter().map(|m| m.path.clone()).collect();
        let kept = projects::outermost(&paths);
        if kept.is_empty() {
            continue;
        }

        let mut folders: Vec<ProposalFolder> = Vec::new();
        let mut files = 0i64;
        let mut bytes = 0i64;
        for path in kept {
            let member = cluster.members.iter().find(|m| m.path == path);
            let (folder_files, folder_bytes) = member.map(|m| (m.files, m.bytes)).unwrap_or((0, 0));
            files += folder_files;
            bytes += folder_bytes;
            wanted.insert(path.clone());
            folders.push(ProposalFolder {
                path,
                files: folder_files,
                bytes: folder_bytes,
                roles: Vec::new(),
                include: true,
            });
        }
        if files == 0 {
            continue;
        }
        // The folders that matter come first, so the first chips on a card are
        // the ones worth looking at.
        folders.sort_by(|a, b| b.files.cmp(&a.files).then_with(|| a.path.cmp(&b.path)));

        let representative = &cluster.members[0];
        let representative_path = representative.path.clone();
        let label = cluster.label.clone();
        let variants = cluster.variants.clone();
        let spans_scripts = variants.iter().any(|variant| is_persian(variant))
            && variants.iter().any(|variant| !is_persian(variant));
        let (existing_id, existing_name) = match owner_of(&registered, &folders) {
            Some((id, name)) => (Some(id), Some(name)),
            None => (None, None),
        };
        // A group with hundreds of folders is several projects that share a
        // name, so it arrives switched off with a warning instead of silently
        // becoming one giant project.
        let oversize = folders.len() > MAX_GROUP_FOLDERS;
        let confidence = if oversize {
            "low"
        } else {
            confidence_of(variants.len(), folders.len(), spans_scripts)
        };
        let reason = if oversize {
            "گروه بزرگ — احتمالاً چند پروژه در هم؛ جدا کن یا فقط پوشه‌های درست را نگه دار".to_string()
        } else {
            reason_of(variants.len(), folders.len(), spans_scripts)
        };

        suggestions.push(ProposalSuggestion {
            id: uuid::Uuid::new_v4().to_string(),
            name: pick_name(&label, &variants),
            bucket: bucket_for(&representative_path),
            confidence: confidence.to_string(),
            reason,
            variants,
            folders,
            files,
            bytes,
            // Nothing is created by accident: every card arrives switched off
            // and the user ticks what the proposal got right.
            include: false,
            existing_id,
            existing_name,
        });
    }

    // One more pass over the rollup, only for the folders that survived, to
    // name the roles inside each one (`قراردادها`, `نقشه‌ها`, …).
    if !wanted.is_empty() {
        let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
        for row in rows.iter() {
            let Some((parent, _)) = row.path.rsplit_once(['\\', '/']) else {
                continue;
            };
            if wanted.contains(parent) {
                children.entry(parent).or_default().push(&row.name);
            }
        }
        for suggestion in suggestions.iter_mut() {
            for folder in suggestion.folders.iter_mut() {
                let Some(kids) = children.get(folder.path.as_str()) else {
                    continue;
                };
                if kids.len() > MAX_ROLE_CHILDREN {
                    continue;
                }
                let mut seen: HashSet<String> = HashSet::new();
                let mut picks: Vec<&str> = Vec::new();
                for kid in kids.iter().copied() {
                    let norm = projects::normalize(kid);
                    if norm.is_empty() || projects::is_generic(&norm) || !seen.insert(norm.clone())
                    {
                        continue;
                    }
                    // Only the folders that say what they hold (`قراردادها`,
                    // `نقشه‌ها`, `اسکن مدارک`) are worth showing; a random
                    // subfolder name is noise on a review card.
                    let role_like = norm.split(' ').any(|token| role_tokens.contains(token));
                    if role_like {
                        picks.push(kid);
                    }
                }
                folder.roles = picks
                    .into_iter()
                    .take(MAX_ROLES)
                    .map(str::to_string)
                    .collect();
            }
        }
    }

    let owned = suggestions
        .iter()
        .filter(|item| item.existing_id.is_some())
        .count() as i64;
    suggestions.sort_by(|a, b| {
        (a.existing_id.is_some())
            .cmp(&b.existing_id.is_some())
            .then_with(|| {
                let rank = |value: &str| match value {
                    "high" => 2,
                    "medium" => 1,
                    _ => 0,
                };
                rank(&b.confidence).cmp(&rank(&a.confidence))
            })
            .then_with(|| b.files.cmp(&a.files))
    });
    suggestions.truncate(limit);

    let proposal = ProjectProposal {
        built_at: Some(jiff::Timestamp::now().to_string()),
        revision,
        scanned: rows.len() as i64,
        min_files,
        owned,
        took_ms: started.elapsed().as_millis() as u64,
        buckets: plan(&suggestions),
        suggestions,
    };

    db.write_json_setting(PROPOSAL_KEY, &proposal)
        .await
        .map_err(internal)?;
    Ok(Json(proposal))
}

/// `GET /projects/proposal` — the saved draft, or an empty one.
pub async fn show(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
) -> Result<Json<ProjectProposal>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;
    let proposal = db
        .read_json_setting::<ProjectProposal>(PROPOSAL_KEY)
        .await
        .unwrap_or_default();
    Ok(Json(proposal))
}

/// `PATCH /projects/proposal` — save the corrected draft.
pub async fn patch(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
    Json(body): Json<ProposalPatch>,
) -> Result<Json<ProjectProposal>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;
    let mut draft = db
        .read_json_setting::<ProjectProposal>(PROPOSAL_KEY)
        .await
        .ok_or_else(|| ApiError::NotFound("پیشنهادی برای ذخیره وجود ندارد".into()))?;

    let mut suggestions = Vec::with_capacity(body.suggestions.len());
    for mut suggestion in body.suggestions {
        if suggestion.id.trim().is_empty() {
            suggestion.id = uuid::Uuid::new_v4().to_string();
        }
        suggestion.name = suggestion.name.trim().to_string();
        if suggestion.name.is_empty() {
            continue;
        }
        suggestion.bucket = projects::normalize_bucket(Some(&suggestion.bucket));
        suggestion.variants = projects::dedupe_strings(&suggestion.variants);
        suggestion
            .folders
            .retain(|folder| !folder.path.trim().is_empty());
        // Totals always follow the ticks, so a card can never lie about what
        // the user is about to create.
        suggestion.files = suggestion
            .folders
            .iter()
            .filter(|folder| folder.include)
            .map(|folder| folder.files)
            .sum();
        suggestion.bytes = suggestion
            .folders
            .iter()
            .filter(|folder| folder.include)
            .map(|folder| folder.bytes)
            .sum();
        suggestions.push(suggestion);
    }

    draft.suggestions = suggestions;
    draft.buckets = plan(&draft.suggestions);
    db.write_json_setting(PROPOSAL_KEY, &draft)
        .await
        .map_err(internal)?;
    Ok(Json(draft))
}

/// `DELETE /projects/proposal` — throw the draft away.
pub async fn discard(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
) -> Result<Json<serde_json::Value>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;
    db.clear_setting(PROPOSAL_KEY).await.map_err(internal)?;
    Ok(Json(serde_json::json!({ "cleared": true })))
}

/// `POST /projects/proposal/commit` — turn accepted suggestions into projects.
pub async fn commit(
    State(state): State<Arc<AppState>>,
    Principal(_actor): Principal,
    Json(body): Json<ProposalCommit>,
) -> Result<Json<CommitReport>, ApiError> {
    let db = state
        .db_handle()
        .ok_or_else(|| ApiError::Internal("no database attached".into()))?;
    let mut draft = db
        .read_json_setting::<ProjectProposal>(PROPOSAL_KEY)
        .await
        .ok_or_else(|| ApiError::NotFound("پیشنهادی ساخته نشده است".into()))?;

    let wanted: HashSet<&str> = body.ids.iter().map(String::as_str).collect();
    let mut report = CommitReport::default();
    let mut kept: Vec<ProposalSuggestion> = Vec::new();

    for suggestion in std::mem::take(&mut draft.suggestions) {
        let selected = if wanted.is_empty() {
            suggestion.include
        } else {
            wanted.contains(suggestion.id.as_str())
        };
        let paths: Vec<String> = suggestion
            .folders
            .iter()
            .filter(|folder| folder.include)
            .map(|folder| folder.path.clone())
            .collect();
        let name = suggestion.name.trim().to_string();
        if !selected || paths.is_empty() || name.is_empty() {
            kept.push(suggestion);
            continue;
        }

        let mut notes: HashMap<String, String> = HashMap::new();
        for folder in &suggestion.folders {
            if folder.include && !folder.roles.is_empty() {
                notes.insert(folder.path.clone(), folder.roles.join(" · "));
            }
        }

        let bucket = projects::normalize_bucket(Some(&suggestion.bucket));
        let folders =
            projects::build_folder_refs(db.as_ref(), projects::outermost(&paths), &notes, &[])
                .await?;
        let files: i64 = folders.iter().map(|folder| folder.files).sum();
        let now = jiff::Timestamp::now().to_string();
        let record = ProjectRecord {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.clone(),
            bucket: bucket.clone(),
            variants: projects::dedupe_strings(&suggestion.variants),
            folders,
            note: None,
            spec: None,
            accepted_exts: Vec::new(),
            created_at: now.clone(),
            updated_at: now,
            gathered: None,
        };
        db.save_project(&record).await.map_err(internal)?;

        report.created += 1;
        report.folders += record.folders.len() as i64;
        report.files += files;
        report.projects.push(CommittedProject {
            id: record.id,
            name,
            bucket,
            folders: record.folders.len() as i64,
            files,
        });
    }

    draft.suggestions = kept;
    draft.buckets = plan(&draft.suggestions);
    if draft.suggestions.is_empty() {
        db.clear_setting(PROPOSAL_KEY).await.map_err(internal)?;
    } else {
        db.write_json_setting(PROPOSAL_KEY, &draft)
            .await
            .map_err(internal)?;
    }
    Ok(Json(report))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(path: &str, include: bool) -> ProposalFolder {
        ProposalFolder {
            path: path.to_string(),
            files: 1,
            bytes: 10,
            roles: Vec::new(),
            include,
        }
    }

    fn suggestion(name: &str, bucket: &str, folders: Vec<ProposalFolder>) -> ProposalSuggestion {
        ProposalSuggestion {
            id: name.to_string(),
            name: name.to_string(),
            bucket: bucket.to_string(),
            variants: Vec::new(),
            folders,
            files: 1,
            bytes: 10,
            confidence: "low".into(),
            reason: String::new(),
            include: true,
            existing_id: None,
            existing_name: None,
        }
    }

    #[test]
    fn anchor_skips_roles_and_generics() {
        let roles = skip_set();
        let (_, label, _) =
            anchor_of(r"D:\Work\هتل ثامن\نقشه‌ها\قدیمی", &roles).expect("a project name exists");
        assert_eq!(label, "هتل ثامن");
        let (_, label, _) =
            anchor_of(r"D:\Work\samen\Docs", &roles).expect("a project name exists");
        assert_eq!(label, "samen");
        assert!(anchor_of(r"D:\اسناد", &roles).is_none());
    }

    #[test]
    fn paths_are_compared_by_folder_not_by_prefix() {
        assert!(same_or_inside(r"D:\a\b", r"D:\a\b"));
        assert!(same_or_inside(r"D:\a\b\c", r"D:\a\b"));
        assert!(same_or_inside(r"D:\a\b", r"D:\a\b\c"));
        assert!(!same_or_inside(r"D:\ab", r"D:\a\b"));
        assert!(!same_or_inside(r"D:\a\bc", r"D:\a\b"));
    }

    #[test]
    fn the_bucket_follows_the_para_root_that_is_already_there() {
        assert_eq!(bucket_for(r"D:\Library\Archive\سازمان"), "Archive");
        assert_eq!(bucket_for(r"D:\Library\Resources\آموزش اکسل"), "Resources");
        assert_eq!(bucket_for(r"G:\کار\بی‌نام"), "Projects");
    }

    #[test]
    fn the_plan_only_lists_buckets_that_receive_something() {
        let list = vec![
            suggestion("ثامن", "Projects", vec![folder(r"D:\a", true)]),
            suggestion("سازمان", "Archive", vec![folder(r"D:\b", true)]),
            suggestion(
                "قدیمی",
                "Projects",
                vec![folder(r"D:\c", false), folder(r"D:\d", true)],
            ),
        ];
        let plan = plan(&list);
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].bucket, "Projects");
        assert_eq!(plan[0].projects, 2);
        // The plan previews the whole structure, so it counts every folder of
        // a card, ticked or not.
        assert_eq!(plan[0].folders, 3);
        assert_eq!(plan[1].bucket, "Archive");
    }

    #[test]
    fn a_latin_group_takes_the_persian_spelling_as_its_name() {
        let variants = vec!["samen".to_string(), "هتل ثامن".to_string()];
        assert_eq!(pick_name("samen", &variants), "هتل ثامن");
        assert_eq!(pick_name("هتل ثامن", &variants), "هتل ثامن");
    }
}
