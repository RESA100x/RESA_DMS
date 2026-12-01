# Fetches voidtools' official Everything SDK and the portable Everything engine
# into resources/everything/, which is what the RESA_DMS installer bundles.
#
# Everything is MIT licensed (the vendor's License.txt is fetched alongside the
# binaries) and is copied verbatim, so RESA_DMS still works on a machine that
# has never had Everything installed.
#
#   powershell -ExecutionPolicy Bypass -File scripts/fetch-everything.ps1
#   powershell -ExecutionPolicy Bypass -File scripts/fetch-everything.ps1 -Force

[CmdletBinding()]
param(
    [string]$Version = "1.4.1.1032",
    [switch]$Force
)

$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
$target = Join-Path $repoRoot "resources\everything"

$sdkUrl = "https://www.voidtools.com/Everything-SDK.zip"
$engineUrl = "https://www.voidtools.com/Everything-$Version.x64.zip"
$licenseUrl = "https://www.voidtools.com/License.txt"

New-Item -ItemType Directory -Force -Path $target | Out-Null
Add-Type -AssemblyName System.IO.Compression.FileSystem

function Get-Remote($url, $path) {
    Write-Host "Downloading $url"
    Invoke-WebRequest -Uri $url -OutFile $path -UseBasicParsing
}

function Expand-Entry($zip, $entryName, $destination) {
    $archive = [System.IO.Compression.ZipFile]::OpenRead($zip)
    try {
        $entry = $archive.Entries | Where-Object { $_.FullName -eq $entryName }
        if (-not $entry) {
            throw "$entryName not found in $zip"
        }
        [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $destination, $true)
        Write-Host "Wrote $destination ($($entry.Length) bytes)"
    }
    finally {
        $archive.Dispose()
    }
}

# 1. The SDK DLL — the client RESA_DMS loads to ask the engine for files.
$dll = Join-Path $target "Everything64.dll"
if ($Force -or -not (Test-Path $dll)) {
    $zip = Join-Path $env:TEMP "Everything-SDK.zip"
    Get-Remote $sdkUrl $zip
    Expand-Entry $zip "dll/Everything64.dll" $dll
    [System.IO.File]::Delete($zip)
}
else {
    Write-Host "Keeping $dll"
}

# 2. The portable engine — Everything itself, so the live NTFS index works on a
#    machine that has never had Everything installed.
$exe = Join-Path $target "Everything.exe"
if ($Force -or -not (Test-Path $exe)) {
    $zip = Join-Path $env:TEMP "Everything-$Version.x64.zip"
    Get-Remote $engineUrl $zip
    Expand-Entry $zip "everything.exe" $exe
    Expand-Entry $zip "Everything.lng" (Join-Path $target "Everything.lng")
    [System.IO.File]::Delete($zip)
}
else {
    Write-Host "Keeping $exe"
}

# 3. The licence, which MIT wants kept next to the copies.
$license = Join-Path $target "License.txt"
if ($Force -or -not (Test-Path $license)) {
    Get-Remote $licenseUrl $license
}
