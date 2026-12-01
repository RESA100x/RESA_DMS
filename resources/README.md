# resources

Third-party binaries the installer bundles so RESA_DMS works on a machine that
has never had them installed. Everything here is copied verbatim from the
vendor; the repository does not carry the binaries themselves (see
`.gitignore`), they are fetched:

```powershell
powershell -ExecutionPolicy Bypass -File scripts/fetch-everything.ps1
```

## everything/

| File | What it is |
|---|---|
| `Everything.exe` | voidtools **Everything** (portable, x64) — the process that builds the live NTFS index |
| `Everything64.dll` | the official SDK client `resa-dms-server` loads over `libloading` to query that index |
| `Everything.lng` | Everything's language strings, shipped with the portable build |
| `License.txt` | the vendor's MIT licence, kept next to the binaries as it requires |

Everything is MIT licensed and redistributable, and is not modified. Both halves
are needed: the DLL on its own only talks to an engine that is already running.

RESA_DMS looks for the engine in this order:

1. `RESA_DMS_EVERYTHING_EXE`
2. `everything/` or `resources/everything/` next to the running executable, and
   in the five parent folders (this is what finds it during `cargo tauri dev`,
   five levels below the repository)
3. `%ProgramFiles%\Everything\Everything.exe` or `%ProgramFiles(x86)%`

and for the DLL in the same places plus
`%ProgramFiles%\Everything\Everything64.dll` (`RESA_DMS_EVERYTHING_DLL`).

At startup, when no engine answers over IPC, the bundled copy is started in the
background with its own settings and database under `<data dir>/everything/`.
Everything's IPC is per *name*, and the SDK we ship can only address the unnamed
instance — so RESA_DMS deliberately does **not** use `-instance`. If the user's
own Everything already runs as the unnamed instance, RESA_DMS uses it and says
whether its index is live (administrative rights, or the Everything service).

The seeded settings (`seed_config` in `crates/resa-dms-server/src/everything.rs`)
index every local fixed volume except `C:`, keep the window in the background
with no tray icon, and ask for administrative rights:

```ini
[Everything]
run_as_admin=1
show_tray_icon=0
ntfs_volume_paths="C:","D:","E:","F:","G:"
ntfs_volume_includes=0,1,1,1,1
```

The file is written once; after that Everything owns it and rewrites it on exit.
