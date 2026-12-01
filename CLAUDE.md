# RESA_DMS — project conventions

RESA_DMS is a single-user Windows desktop document archive and file management
system (AGPL-3.0-or-later). One Rust core server (SQLite + local library) runs
in-process inside a Tauri window that renders a React UI. See
`docs/architecture.md` before making cross-layer changes.

## Layout

- `crates/resa-dms-common` — types shared across services (wire format lives here)
- `crates/resa-dms-storage` — `StorageProvider` trait + backends; only stores bytes, no metadata logic
- `crates/resa-dms-server` — core API: documents, metadata, versioning, auth, audit, retention, search
- `crates/resa-dms-workflow` — workflow engine: flow definitions (JSON graphs), execution, logging
- `frontend/` — React 19 + Vite + TypeScript, hand-written CSS (no Tailwind)
- `frontend/src-tauri/` — Tauri v2 desktop shell; starts the core server in-process
- `docs/` — architecture and requirements (distilled from the founding thesis + mind maps)

## Architecture rules

- Only `resa-dms-server` talks to storage. The workflow engine and frontend go through its API.
- API-first: every server capability is exposed via API and callable by the workflow
  layer — nothing may be UI-only. Requirements carry stable IDs (`STORE-03`); reference
  them in issues and PRs (see `docs/requirements/README.md`).
- Storage providers implement `StorageProvider` and store *bytes only* — versioning,
  permissions, and metadata belong to the server.
- Documents are addressed by `DocumentId`, never by storage path.
- Types crossing a service boundary go in `resa-dms-common`.
- Workflow definitions must stay plain serializable data (JSON graphs) — the visual
  editor, textual view, and engine all consume the same structure.

## Checks (run before every push)

```powershell
cargo fmt --check
cargo clippy --workspace -- -D warnings
cargo test --workspace
cd frontend; npm run build
```

## Git workflow

- Feature branch per issue; branch from `main`.
- PRs land via **"Rebase and merge"** — keep linear history. Resolve conflicts by
  rebasing onto `main` and force-pushing with `--force-with-lease`; never merge `main` in.
- One issue = one PR, even if the issue has multiple phases.

## Frontend conventions

- Persian / RTL first. Use the RESA design tokens in `src/styles/tokens.css`;
  never hard-code colors or radii.
- Hand-written BEM CSS in `src/styles/app.css` — no Tailwind, no CSS-in-JS.
- One module per dashboard panel under `src/modules/`; each panel owns its own
  data loading and renders inside the 12-column grid.
