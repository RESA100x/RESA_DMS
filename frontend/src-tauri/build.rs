//! Tauri build hook.
//!
//! Besides the usual context generation this replaces the default Windows
//! application manifest with one that requests elevation
//! (`requestedExecutionLevel level="requireAdministrator"`). The app needs
//! administrative rights: it reads and copies files from every local drive,
//! and it is the only way a bundled Everything service can be installed and
//! kept live. Windows shows one UAC prompt at launch; `uiAccess` stays false
//! because the app is not an accessibility tool.

const APP_MANIFEST: &str = r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v2">
    <security>
      <requestedPrivileges xmlns="urn:schemas-microsoft-com:asm.v3">
        <requestedExecutionLevel level="requireAdministrator" uiAccess="false" />
      </requestedPrivileges>
    </security>
  </trustInfo>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity
        type="win32"
        name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0"
        processorArchitecture="*"
        publicKeyToken="6595b64144ccf1df"
        language="*"
      />
    </dependentAssembly>
  </dependency>
</assembly>
"#;

fn main() {
    warn_if_engine_missing();
    // Escape hatch for headless checks (CI / automated probes) that cannot
    // answer the UAC prompt: build without the elevation manifest.
    if std::env::var_os("RESA_DMS_NO_ADMIN_MANIFEST").is_some() {
        tauri_build::try_build(tauri_build::Attributes::new()).expect("failed to run tauri-build");
        return;
    }
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .windows_attributes(tauri_build::WindowsAttributes::new().app_manifest(APP_MANIFEST)),
    )
    .expect("failed to run tauri-build");
}

/// The installer bundles `resources/everything`, so a checkout without those
/// vendor binaries still builds — it just falls back to walking folders
/// instead of Everything's live NTFS index.
fn warn_if_engine_missing() {
    let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let engine = manifest
        .join("..")
        .join("..")
        .join("resources")
        .join("everything")
        .join("Everything.exe");
    if engine.exists() {
        println!(
            "cargo:rerun-if-changed={}",
            engine.to_string_lossy()
        );
    } else {
        println!(
            "cargo:warning=resources/everything/Everything.exe is missing; \
             run scripts/fetch-everything.ps1 first so the installer ships the index engine"
        );
    }
}
