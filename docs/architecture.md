# RESA_DMS architecture

RESA_DMS implements the classic ECM lifecycle — **Capture → Store → Access → Workflow →
Search → Deliver → Preserve** — as three independently deployable layers. The founding
requirements come from a bachelor thesis on customizable document management; the
structured requirements catalog distilled from it lives in `docs/requirements/`.

That research validates this exact shape: its core finding is that an
organization-wide DMS needs *functional segmentation* into user interface, logic
(expressed entirely as workflows), and storage management, connected only through
APIs. One rule follows and binds all server work: **every core capability must be
exposed via API and callable by the workflow layer — nothing may be UI-only.**

## The three layers

### 1. Core server (`resa-dms-server`) — "Speicherverwaltung" and system of record

The only component with access to storage media. Responsibilities:

- **Storage abstraction** (`resa-dms-storage`): the `StorageProvider` trait hides the
  medium. Local filesystem (covers host-mounted NFS/SMB) exists; S3-compatible object
  storage and native SMB are planned. Admins configure providers at runtime; an
  ILM/media-migration strategy can later distribute documents across providers.
- **Documents & metadata**: IDs, custom metadata fields (per department, user-defined),
  document classes, E-Akte groupings (a document may appear in several files).
- **Versioning & history**: every change creates a version attributed to user + time;
  access and change logging with classification-dependent depth.
- **AuthN/AuthZ**: SSO/OIDC via the company identity provider, MFA-capable; permissions
  by user/group, document status, and granular rights within an E-Akte.
- **Retention & preservation (Preserve)**: deletion deadlines per document type or
  department, deletion evidence (Löschnachweis), tamper-evident audit trail, long-term
  format conversion hooks.
- **Search**: full-text (OCR-fed), filters, categories, boolean queries — exposed as an
  API the frontend builds visual search experiences on.

#### Metadata persistence

Records live in memory while the server runs and are written through to a
single SQLite file (`RESA_DMS_DATABASE_URL`, default `./data/resa-dms.db`) on
every mutation; startup restores the exact state that was last acknowledged.
Documents, extracted text, dossiers, policies, the retention plan, status
events, deletion certificates, and retention notifications each have a table,
with the whole record stored as JSON text so the domain types can evolve
without migrations. The discovery index (`fs_entries`, `scan_roots`) and the
PARA library mapping (`document_files`) live in the same database. Query logic
(search, permission filtering, retention sweeps) stays in Rust, where it is
already implemented and covered by tests. Without a database the server still
runs, in memory only.

#### Discovery index and PARA library

`POST /index/scan` runs in two phases. First a **walk** (read-only, no hashing)
streams path/size/mtime batches into `fs_entries` at several hundred files per
second. Then a resumable **hash** pass reads files up to 64 MB in the
background and fills in BLAKE3 hashes; unchanged files (same size and mtime)
reuse their previous hash, so rescanning is cheap. Unreadable files are marked
`hash_error` instead of being retried forever.
An unchanged file (same size and mtime) is left untouched by the upsert instead
of being rewritten, and the trigram search index is suspended for the bulk load
and rebuilt in one pass at the end — together these are the difference between a
scan that takes minutes and one that takes hours. `synchronous = NORMAL` on the
WAL keeps the last commit recoverable while dropping the per-commit fsync.
`GET /index/groups` derives duplicate clusters (identical hash) and probable
versions (same normalised name, different hash). `POST /library/import`
**copies** selected entries into `library/<Bucket>/<Project>/` and records a
document per file — originals are never moved or deleted.

##### First launch indexes the machine

`spawn_startup_scan` runs from the desktop shell (and the standalone server):
the first time, it scans every **local fixed** volume except `C:` — networked,
removable and optical drives are skipped, because they are usually a re-share of
a local disk (double counting) or too slow to crawl. The scan **prunes** the
index to exactly those roots and records them, so a `C:` left over from an
earlier scan is dropped rather than kept. A settings marker
(`index_initial_scan_done`) makes this a no-op on later launches.
The desktop shell's status strip and `GET /index/scan/current` follow the job
from memory, so progress is visible without polling the database.

##### Index sources

The walk phase can be sourced from **voidtools Everything** instead of our own
directory traversal (`source: "everything"`, or `"auto"` to prefer it when
available — `GET /index/sources` reports the choice). Everything keeps a live
NTFS index in its own process, so this is roughly an order of magnitude faster
on a multi-million file machine.

Everything is MIT licensed and redistributed unmodified, so RESA_DMS ships both
halves of it in `resources/everything/` (`scripts/fetch-everything.ps1` fetches
them; see `resources/README.md`): `everything.rs` loads the vendor's official
`Everything64.dll` over `libloading` as the client, and `ensure_engine()` starts
the bundled `Everything.exe` when nothing answers over IPC — with its own
settings and database under `<data dir>/everything/`, seeded to index every
local fixed volume except `C:`. The engine inherits the app's elevation (the
manifest requests administrator rights), which is what makes the index live; a
user instance that is already running is used as-is instead of starting a
second engine. When no engine is available the walker covers everything. Each
root is queried as a quoted path term so the cost stays proportional to the
subtree being scanned, and every result is still filtered against the root
prefix in Rust. A root that matches nothing while existing on disk (a volume
Everything does not index, or a stale index) is handed back to the caller and
walked directly, instead of paging the whole multi-million-file index or
silently looking empty.

The walker prunes tooling folders while it descends; Everything reports the
whole volume, so the same rule is applied to its results and the index is purged
against it, keeping both sources producing the same catalogue.

Everything only keeps a **live** index when it runs with administrative rights
(or its service is running); otherwise its index is a snapshot and files created
since the last rebuild are missing. `status()` reports `live`, `admin`,
`db_loaded`, `total_items`, the engine executable and the Everything version,
the API returns them from `GET /index/sources`, and the Collector module shows
them so the difference is visible rather than implicit. The engine handshake
runs on a background task at startup and the first catalogue sweep waits for it,
so the window never waits for the engine to read the master file tables.

##### File map

`GET /index/map/*` answers "where are my bytes?" for the whole machine.
Aggregating a million rows per click is not interactive, so a scan ends by
folding `fs_entries` into `fs_folders` — one row per directory with subtree
file/byte totals, immediate subfolder count, and the files sitting directly in
that folder. The same pass captures the totals, file-type and month buckets into
`fs_folders_summary`, and `fs_folders_entries` records which index generation the
rollup describes.

- `GET /index/map/summary` — totals plus drive / type / month breakdowns, served
  from the rollup (about 30 ms cold, cached for a minute).
- `GET /index/map/children?prefix=D:\…` — one level of the folder tree, an index
  lookup per level (about 25 ms) instead of a group-by.
- `POST /index/map/rebuild` — refresh the rollup after an out-of-band index
  change; the scan job does this automatically.

Grouping by hash needs `size` as well, so duplicates are found through the
covering index `fs_entries_hash_size ON fs_entries(hash, size)`.

##### Search

The **Search** module is its own full-width module (not a corner of the
dashboard): one text box plus type, folder, size, date, state and sort filters,
a result table with open / reveal actions, matching-folder shortcuts, and a
stale-index notice with a rebuild button.

- `GET /index/files` — one filtered page: free text, `ext` list, folder prefix,
  size and date ranges, `only` (`hashed`/`unhashed`/`error`/`oversize`), sort
  and order, limit/offset. Answers with the page, the total count and bytes, the
  folders whose names match, the answer time, and the search-index state.
- Name matching rides `fs_entries_fts`, an FTS5 **trigram** virtual table over
  `fs_entries.name`, so `LIKE '%term%'` becomes an index lookup rather than a
  scan over a million rows. Terms shorter than three characters fall back to a
  prefix `LIKE`, which the trigram tokeniser cannot serve. The folder and drive
  filters use the same `path` range trick as the map.
- Folder-name search scans the ~130k-row `fs_folders` rollup instead of keeping a
  second full-text index over paths.
- `POST /index/files/reindex` — rebuild the trigram index from `fs_entries` (the
  scan does this automatically as its last phase). `GET /index/sources` reports
  whether the index still covers the current row count, which is what the UI's
  "stale index" notice reads.

##### Project consolidation («همان‌ندیابی»)

Consolidation is the reason the index exists: one project is filed under
several spellings across the drives — `هتل ثامن`, `موسسه ثامن`, `اداری ثامن`,
`samen`, sometimes with a typo — and the files of those spellings have to end
up in one folder.

The **همان‌ندیابی پروژه‌ها** module (`crates/resa-dms-server/src/projects.rs`)
answers with *candidates*, never with merges:

- **`normalize`** folds the Arabic letter shapes (`ي`→`ی`, `ك`→`ک`), drops
  diacritics, tatweel and zero-width joiners, turns Persian digits into ASCII,
  lower-cases Latin, and collapses non-alphanumerics to single spaces.
- **`skeleton`** reduces a word to its consonant skeleton in Latin letters:
  `ثامن`, `samen`, `saman` and `siman` all become `smn`. This is the only
  bridge between the Persian and the Latin spelling, because Persian does not
  write short vowels. It is deliberately lossy, so `سیمان` ("cement") shares
  the skeleton too — which is why a skeleton hit is a *candidate*.
- Each hit is labelled by how it is **written**: `exact`, `spelling`
  (Levenshtein ≤ 1–2 in the same script), `transliteration` (a different
  script), or `related` (same script, different words). Only `exact` and
  `spelling` are pre-ticked in the UI; the rest are there to be confirmed.
- Matching is per *word*: `Samen Ofiicial Building` matches on `samen`, while
  `Symantec Endpoint Protection` does not, even though its skeleton starts the
  same way. Only the leaf folder name defines a variant — a folder matched
  through a parent is a descendant of a folder already counted.
- Groups are per phrase, so `هتل ثامن` and `اداری ثامن` stay apart until a
  human ticks them together. The snapshot is cached in memory and keyed by the
  folder-rollup revision, so a search after any idle time is an in-memory scan
  of ~135k folders (~50 ms) rather than a rebuild.

`GET /projects/candidates?q=ثامن` returns the variants (with sample paths,
file and byte totals) and the matching folders. Confirming a project writes
`projects` + `project_files`; `POST /projects/{id}/gather` then **copies**
(never moves) every file under those folders into
`library/<Bucket>/<Project>/`, recording each copy so a second run skips what
is already there. A dry run reports the size before anything is written.

### 2. Workflow engine (`resa-dms-workflow`) — the routing brain

Departments automate document handling without code:

- Flows are **JSON graph definitions** (trigger / step / condition nodes + edges) —
  see `crates/resa-dms-workflow/src/flow.rs`. The same structure powers the graphical,
  textual, and semantic representations.
- The **visual editor lives in the frontend**; this service stores,
  validates, versions, exports, and executes definitions.
- Every execution is **logged step-by-step** (Protokollierung während der Ausführung).
- Flow permissions: who may create, edit, and run each flow.
- Steps call the core server's API for all document operations; integration steps can
  call external tools (e.g. Stirling PDF) over HTTP.

### 3. Frontend (`frontend/`) — "Benutzeroberfläche"

React 19 + Vite + TypeScript, hand-written BEM CSS, Persian / RTL, rendered
inside a **Tauri v2** window (`frontend/src-tauri`). The window starts the core
server in-process on `127.0.0.1:8080`, so there is no browser and no separate
server process.

The window has a module tab bar; the overview tab is the original 12-column grid
of self-contained modules, and every other tab shows one module filling the
page. Today they are:

- **Search** — the global file search and index-status module described above.
- **Collector** — pick a folder, scan it, filter results, import into PARA.
- **All files** — everything already in the library.
- **Projects** — PARA buckets and project cards.
- **Duplicates & versions** — review clusters before consolidating.
- **File map** — a squarified treemap of drives and folders sized by real bytes,
  drilled down level by level, plus type and timeline breakdowns.
- **Stats** — index and library counters.

Design tokens follow the RESA design system (`frontend/src/styles/tokens.css`).

## Deployment

Single-user desktop install: an MSI / NSIS installer produced by
`npm run tauri build`. The desktop shell decides where the data lives before the
server starts, so a shortcut cannot start the app in a folder that has no index:
a checkout build (a workspace manifest above the executable) uses
`<checkout>/data/resa-dms.db` and `<checkout>/library`, an installed build uses
`%LOCALAPPDATA%\RESA_DMS`, and `RESA_DMS_DATABASE_URL` / `RESA_DMS_LIBRARY_ROOT`
still win. No containers, no database server.

## Decisions log

| # | Decision | Why |
|---|---|---|
| 1 | Monorepo | Tightly coupled APIs at this stage; split later if needed |
| 2 | Rust for both backend services | One toolchain, shared types via `resa-dms-common`, performance |
| 3 | AGPL-3.0-or-later | Server product; network copyleft keeps hosted forks open |
| 4 | React + Vite frontend inside Tauri | Native Windows window, no browser, matches the RESA design system |
| 5 | WOPI for office documents | Battle-tested (Nextcloud model); avoids building an editor |
| 6 | API-first: every server capability callable by the workflow layer | Logic lives in workflows (founding research); UI-only features would break that model |
| 7 | SQLite instead of PostgreSQL | Single-user desktop app; one file, no server to install |
| 8 | PARA (Projects / Areas / Resources / Archive) as the library model | Matches how the user actually files project material |
| 9 | Import copies files, never moves them | Scanning and consolidation must be reversible |
| 10 | Voidtools Everything as the index source, bundled (engine + SDK) and started by the app | Its NTFS index is far faster than walking; MIT licensing allows redistributing it unmodified, and bundling means a new machine needs nothing installed |
| 11 | Folder rollup (`fs_folders`) instead of live aggregation for the file map | A group-by over a million rows cannot back an interactive treemap |
| 12 | Search is its own module, not a panel on the dashboard | It is the primary way the archive is used, and mixing it with the other management modules made both harder to grow |
| 13 | The first launch indexes every local fixed drive except `C:` automatically | The catalogue has to exist before anything else is useful, and `C:` is the operating system, not the user's documents |
| 14 | Trigram FTS5 over file names, suspended during a bulk scan and rebuilt once at the end | Substring search has to feel instant, but per-row trigram maintenance made the scan itself the bottleneck |
| 15 | An unchanged file is not rewritten by the scan upsert | Re-scanning a settled drive must be cheap; rewriting a million untouched rows churns every index page for no gain |
| 16 | Project detection returns candidates: a consonant skeleton finds likely spellings, the written form decides the relation, and only the user merges | Sound-alike names collide across meanings (`ثامن` / `سیمان`), and a wrong automatic merge is far worse than a missed one |
| 17 | Gathering copies into `library/<Bucket>/<Project>/` and records every copy | Same rule as import: originals stay untouched, and a gather can be re-run and inspected |
| 18 | The bundled engine keeps the unnamed Everything instance, not `-instance RESA_DMS` | The SDK we ship addresses the unnamed instance only; a named one answers `EVERYTHING_ERROR_IPC` (verified against 1.4.1.1032), so isolation would cost the engine |
| 19 | The app requests administrator rights in its manifest, and the engine inherits them | The live index needs elevation; inheriting one UAC prompt at launch is the only way a bundled engine stays live without installing a machine-wide service |
| 20 | The seeded engine config lists volumes explicitly, `C:` disabled | Everything's default is "every local NTFS volume", and the system drive is millions of rows RESA_DMS never imports |
