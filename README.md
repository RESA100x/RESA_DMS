# RESA_DMS

**A single-user document archive and file management system for Windows.**

RESA_DMS is a local desktop application: one window, one SQLite database, no
login, no server to deploy. It scans the machine, indexes every file, finds
duplicates and versions, and lets you pull the files you care about into a
PARA-structured library (`Projects`, `Areas`, `Resources`, `Archive`) that you
can browse and filter.

> **Status: working prototype.** Scanning, duplicate/version detection, PARA
> import, the file map and the Persian RTL desktop UI work end to end. Next up:
> a richer project view, global search, and PostgreSQL as an optional backend.

## What it does

- **Index** the machine — about 1.2 million files across the local drives of the
  machine this was built on — from either the built-in walker or
  [voidtools Everything](https://www.voidtools.com/)'s NTFS index. Everything's
  engine **ships inside RESA_DMS** (`scripts/fetch-everything.ps1` puts the
  vendor binaries in `resources/everything/`, the installer bundles them), so a
  fresh machine needs no separate installation: RESA_DMS starts the engine
  itself, elevated, seeded to index every local fixed volume except `C:`.
- **Start by itself.** The first launch indexes every local fixed drive except
  `C:` in the background; a marker in the database means later launches start
  instantly.
- **Search** the whole index from its own module: name text (trigram index, so
  partial words work), file type, folder, size range, date range, and
  hash/error state, with a result count, total size and answer time.
- **Map** where the bytes are: a treemap of drives and folders sized by real
  bytes, drilled down level by level, plus per-type and per-month breakdowns.
- **Find** duplicates (identical BLAKE3 hash) and probable versions (same name,
  different content).
- **Detect** one project's folders even when its name is spelled differently —
  Persian, Latin, or a typo (`هتل ثامن` / `samen`) — group the spellings, then
  gather the files into one folder in the library.
- **File** the files worth keeping into a PARA library — imports copy, never
  move, so consolidation stays reversible.

## Index sources

| Source | When | Notes |
|---|---|---|
| `everything` | An Everything engine answers (ours or the user's) | Fastest by far; needs administrative rights (or the Everything service) to track files created since its last rebuild |
| `walk` | Always available | Our own traversal; slower, but needs nothing installed |
| `auto` | Default | Prefers Everything, falls back to the walker |

`GET /index/sources` reports what is available, the Everything version, how many
items it knows about, and whether its index is live. The Collector module shows
the same line, so it is obvious which source produced the current index.

### The bundled index engine

RESA_DMS ships Everything's portable engine in `resources/everything/`
(`Everything.exe` + `Everything64.dll`, MIT licensed, copied verbatim). At
startup, if nothing answers on Everything's IPC, the app starts that copy in the
background with its own settings and database under `data/everything/`, seeded
to index `D:`–`Z:` and to leave `C:` out — the system drive would cost a master
file table read and millions of rows RESA_DMS never imports.

The engine inherits RESA_DMS' elevation (the app's manifest requests
administrator rights, one UAC prompt at launch), which is what keeps the index
**live** rather than a stale snapshot; `run_as_admin=1` in the seeded settings
asks for the same when Everything is started by other means. If a user's own
Everything is already running, RESA_DMS uses it and says so instead of starting
a second engine.

Our engine runs from a copy staged next to its database
(`data/everything/Everything.exe`, refreshed when the shipped build changes), so
the files the installer wrote are never locked or written to — that keeps an
install under `Program Files` working and lets a development build be rebuilt
while an engine is running.

Both sources apply the same skip rule — version-control, package-manager and
temporary folders (`node_modules`, `.git`, `Temp`, …) are never indexed, and an
existing index is purged against that rule, so switching sources cannot change
what the catalogue contains.

## Project consolidation («همان‌ندیابی پروژه‌ها»)

One project is rarely filed under one spelling: the same job appears as
`هتل ثامن`, `موسسه ثامن`, `اداری ثامن`, `samen` — sometimes with a typo. The
**همان‌ندیابی پروژه‌ها** module finds those folders and turns them into one
project, without ever merging on its own:

- Type a bare project name, Persian or Latin. Matching has two layers: a
  normalisation pass (`ي`→`ی`, `ك`→`ک`, no diacritics, no digits, lower-case)
  and a consonant *skeleton* — `ثامن` and `samen` both reduce to `smn`. The
  skeleton is the only bridge between the two scripts, because Persian leaves
  short vowels unwritten.
- Every hit is labelled by how it is written: **املای یکسان** (exact), **غلط
  املایی نزدیک** (a one-letter typo), **نوشتار لاتین** (`samen`) or **نام
  مرتبط، متفاوت** (`سیمان` — same script, different word). Only the first two
  are pre-ticked: a skeleton match is a *candidate*, never a merge.
- Grouping is per phrase, so `هتل ثامن` and `اداری ثامن` stay separate projects
  until you tick them together.
- Confirming a project stores its name variants and folders. «جمع‌آوری در
  کتابخانه» then **copies** every file under those folders into
  `library/<Bucket>/<Project>/` (originals untouched) and records each copy, so
  a second run skips what is already there. A dry run reports the size first.

API: `GET /projects/candidates?q=ثامن`, `GET`/`POST /projects`,
`DELETE /projects/{id}`, `POST /projects/{id}/gather`.

## Defining a project («پروژه‌ها»)

Every project carries its own شناسنامه: a spec document, the PARA bucket it
belongs to, the spellings of its name, the folders it owns (each with an
optional role) and the file types it accepts. A project can be created from
همان‌ندیابی results or from scratch in the three-step wizard, and the whole
record is kept in SQLite, so the spec can be read back and edited at any time.

Nothing enters a project by accident. Before a file is copied in, its **version
identity** is computed — the file name with every version marker stripped
(`نسخه ۳`, `نهایی`, `v2`, `(2)`, `کپی`, …) — and compared with what is already
registered under that document name in the project:

| Verdict | Meaning |
| --- | --- |
| `new` | first time the project sees this document |
| `unchanged` | the exact file is already registered |
| `duplicate` | same content as a registered file, under another spelling |
| `modified` | same document, different content → the next version number |
| `near-duplicate` | look-alike name (Persian/Latin skeletons) or another extension |

The review sheet shows the verdict for every candidate file before anything is
copied; already-registered, duplicate and rejected-type rows cannot be ticked.
Accepted files are copied into `library/<Bucket>/<Project>/`, numbered, and
remembered with their hash, size and timestamp, so the next run recognises them.

API: `GET`/`PATCH /projects/{id}`, `POST /projects/{id}/folders`,
`GET`/`POST /projects/{id}/files` (`action: check | accept | forget`).

## Architecture

```mermaid
flowchart LR
    subgraph Desktop["RESA_DMS desktop · Tauri v2"]
        UI[React UI<br/>Persian / RTL]
    end
    subgraph Core["Core server · resa-dms-server"]
        API[REST API<br/>index · library · documents]
        IDX[Scanner<br/>duplicates · versions]
    end
    DB[(SQLite<br/>data/resa-dms.db)]
    LIB[(Library<br/>library/PARA/…)]
    FS[(Local disks)]

    UI --> API
    API --> IDX
    IDX --> FS
    API --> DB
    API --> LIB
```

| Layer | Directory | Responsibility |
|---|---|---|
| **Core server** | `crates/resa-dms-server` | System of record: documents, metadata, versioning, permissions, audit, retention, search. Only layer that touches storage. |
| **Storage abstraction** | `crates/resa-dms-storage` | `StorageProvider` trait with pluggable backends (local FS today; S3, SMB planned). |
| **Workflow engine** | `crates/resa-dms-workflow` | Stores and executes user-defined flows (JSON graphs) with per-execution logging. |
| **Shared types** | `crates/resa-dms-common` | Types that cross service boundaries. |
| **Frontend** | `frontend/` | React + Vite app rendered inside the native Tauri window. |
| **Desktop shell** | `frontend/src-tauri` | Tauri v2 window; starts the core server in-process on `127.0.0.1:8080`. |

## Development

Prerequisites: Rust (stable) and Node.js ≥ 22. No database server needed —
metadata lives in a single SQLite file.

### Windows desktop app

The primary way to run RESA_DMS is the native Windows window, which starts the
core API server in-process — no browser and no separate server process.

```powershell
# once per checkout: vendor binaries the installer bundles (engine + SDK)
powershell -ExecutionPolicy Bypass -File scripts/fetch-everything.ps1

cd frontend
npm install
npm run tauri dev      # dev window with hot reload
npm run tauri build    # MSI / NSIS installer in src-tauri/target/release/bundle
```

Two build flavours exist and they behave differently in one important way: a
plain `cargo build` (or `cargo run`) produces a **development** binary whose
window loads the UI from the Vite dev server, so it only works while
`npm run dev` is running and shows `localhost refused to connect` otherwise. A
binary built through the Tauri CLI has the UI **embedded** and needs no Node,
no dev server and no network at all:

```powershell
cd frontend
npm run tauri build -- --no-bundle           # standalone window, optimised (use this)
npm run tauri build                          # release + MSI/NSIS installer
npm run tauri build -- --debug --no-bundle   # debug window, keeps debug logs
```

Build **release** for everyday use. A debug build compiles the bundled SQLite
without optimisation, which turns a sub-second query over the million-row index
into ten seconds — the whole app feels broken while it is only unoptimised.

The build warns (but does not fail) when `resources/everything/Everything.exe`
is missing: the app then indexes by walking folders instead of using
Everything's live NTFS index.

Where the data lives (the shell resolves this before starting the server, so
starting the app from a shortcut cannot create a second, empty index):

| What | Where | Override |
|---|---|---|
| Metadata database | `<checkout>/data/resa-dms.db`, or `%LOCALAPPDATA%\RESA_DMS\data\resa-dms.db` when installed | `RESA_DMS_DATABASE_URL` |
| PARA library | `<checkout>/library`, or `%LOCALAPPDATA%\RESA_DMS\library` | `RESA_DMS_LIBRARY_ROOT` |
| Everything engine + SDK | `resources/everything/` (bundled by the installer), next to the executable, or `%ProgramFiles%\Everything` | `RESA_DMS_EVERYTHING_EXE`, `RESA_DMS_EVERYTHING_DLL` |
| Everything settings/database | `<data dir>/everything/` | `RESA_DMS_DATABASE_URL` (its parent folder) |
| API address | `127.0.0.1:8080` | `RESA_DMS_SERVER_ADDR` |
| Process log (`info` by default) | `<data dir>/logs/resa-dms.log`, rotated to `.log.1` at 4 MB | `RUST_LOG` sets the level |

The file map is served from a folder rollup that a scan rebuilds when it
finishes; `POST /index/map/rebuild` refreshes it on demand (see
`docs/architecture.md` for the map endpoints).

### Services separately

```powershell
# Core server only (http://127.0.0.1:8080/healthz)
cargo run -p resa-dms-server

# Frontend in a browser (http://localhost:5173) — for quick UI work
cd frontend && npm install && npm run dev
```

Before pushing:

```powershell
cargo fmt --check; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace
cd frontend; npm run build
```

## Updates («به‌روزرسانی»)

The installed app updates itself from the «به‌روزرسانی» page: it reads a
`latest.json` manifest, compares it with the running version, and downloads and
installs the signed installer, then restarts. Nothing needs to be re-entered on
each launch — the manifest URL and an optional access token live in
`update.json` in the app's data folder.

| Setting | Default | Notes |
|---|---|---|
| Manifest URL | `https://github.com/RESA100x/RESA_DMS/releases/latest/download/latest.json` | Editable on the page, or `RESA_DMS_UPDATE_ENDPOINT` |
| Access token | none | Only needed for a private repository; `RESA_DMS_UPDATE_TOKEN` |

Updates are verified with a minisign keypair. The **public** key is baked into
`frontend/src-tauri/tauri.conf.json` (`plugins.updater.pubkey`); the **private**
key stays on the release machine and must never be committed. Generate it once:

```powershell
cd frontend
npx tauri signer generate -w "$env:USERPROFILE\.tauri\resa.key"
```

To publish a release, bump the version in `Cargo.toml`, `frontend/package.json`
and `frontend/src-tauri/tauri.conf.json`, then build with the signing key set:

```powershell
cd frontend
$env:TAURI_SIGNING_PRIVATE_KEY = "$env:USERPROFILE\.tauri\resa.key"
$env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ""   # only if the key has a password
npm run tauri build
```

This writes `target/release/bundle/nsis/*.exe`, `msi/*.msi`, and the updater
artifacts (`latest.json` + `.sig`). Create a GitHub Release tagged `vX.Y.Z` and
upload the NSIS installer, `latest.json` and its `.sig` as assets; the app's
default manifest URL points at `releases/latest`.

## License

[AGPL-3.0-or-later](LICENSE) — RESA_DMS is and stays open source, including when offered as a hosted service.

---

Based on [Strata](https://github.com/firn-labs/strata) by Firn Labs, maintained as RESA_DMS.
