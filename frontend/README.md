# RESA_DMS frontend

React 19 + Vite UI, rendered inside the native Tauri v2 window. Persian / RTL,
hand-written CSS (no Tailwind), RESA design tokens in `src/styles/tokens.css`.

```powershell
npm install
npm run dev          # browser at http://localhost:5173 (talks to 127.0.0.1:8080)
npm run build        # type-check + bundle to dist/
npm run tauri dev    # native desktop window with hot reload
npm run tauri build  # MSI / NSIS installer
```

## Modules

| File | Purpose |
|---|---|
| `src/modules/Collector.tsx` | Pick a folder, scan it, filter the results, import files into PARA |
| `src/modules/AllFiles.tsx` | Everything already in the library |
| `src/modules/Projects.tsx` | PARA buckets and project cards |
| `src/modules/Groups.tsx` | Duplicate files and probable versions |
| `src/modules/Stats.tsx` | Index and library counters |
