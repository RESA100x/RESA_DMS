# Build the updater manifest (`latest.json`) for a GitHub Release.
#
# Tauri v2 writes the signed installer and its `.sig`, but not the manifest the
# app polls. This script assembles it from the NSIS bundle so a release is one
# command away:
#
#   powershell -ExecutionPolicy Bypass -File scripts/make-latest-json.ps1 `
#     -Version 1.0.0 -Repo RESA100x/RESA_DMS
#
# Upload the resulting `latest.json`, the NSIS `*-setup.exe` and its `.sig` as
# assets of the GitHub Release tagged `v<Version>`.

param(
    [Parameter(Mandatory = $true)][string]$Version,
    [string]$Repo = "RESA100x/RESA_DMS",
    [string]$Notes = "",
    [string]$BundleDir = "frontend/src-tauri/target/release/bundle"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$nsis = Join-Path $root (Join-Path $BundleDir "nsis")
$installer = Join-Path $nsis "RESA_DMS_${Version}_x64-setup.exe"
$signature = "$installer.sig"

if (-not (Test-Path $installer)) {
    throw "installer not found: $installer (run 'npm run tauri build' first)"
}
if (-not (Test-Path $signature)) {
    throw "signature not found: $signature (build with TAURI_SIGNING_PRIVATE_KEY set)"
}

$url = "https://github.com/$Repo/releases/download/v$Version/RESA_DMS_${Version}_x64-setup.exe"
$manifest = [ordered]@{
    version   = $Version
    notes     = $Notes
    pub_date  = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
    platforms = [ordered]@{
        "windows-x86_64" = [ordered]@{
            signature = (Get-Content -Raw $signature).Trim()
            url       = $url
        }
    }
}

$out = Join-Path $nsis "latest.json"
# Write UTF-8 *without* a BOM: the updater parses this file as strict JSON and
# a leading BOM makes it fail with "expected value at line 1 column 1".
$json = $manifest | ConvertTo-Json -Depth 6
[System.IO.File]::WriteAllText($out, $json, (New-Object System.Text.UTF8Encoding($false)))
Write-Host "wrote $out"
Write-Host "upload to release v$Version :"
Write-Host "  $installer"
Write-Host "  $signature"
Write-Host "  $out"
