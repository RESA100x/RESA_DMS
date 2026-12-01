$ErrorActionPreference = 'Stop'
$root = 'D:\DMS RESA\RESA_DMS'
$bundle = Join-Path $root 'frontend\src-tauri\target\release\bundle'
$nsis = Join-Path $bundle 'nsis'
$version = '1.1.1'
$tag = "v$version"

$cred = "protocol=https`nhost=github.com`n`n" | git credential fill
$token = ($cred | Where-Object { $_ -like 'password=*' }) -replace '^password=', ''
if (-not $token) { throw 'no github token' }
$headers = @{
    Authorization = "Bearer $token"
    'User-Agent' = 'resa-dms-release'
    Accept = 'application/vnd.github+json'
}

$notes = [System.IO.File]::ReadAllText((Join-Path $root 'scripts\tmp-notes.md'), [System.Text.Encoding]::UTF8)
$body = @{ tag_name = $tag; name = "RESA_DMS $version"; body = $notes; draft = $false; prerelease = $false } | ConvertTo-Json
$release = Invoke-RestMethod -Method Post -Uri 'https://api.github.com/repos/RESA100x/RESA_DMS/releases' -Headers $headers -Body ([System.Text.Encoding]::UTF8.GetBytes($body))
Write-Host "release $($release.id) $($release.html_url)"

$upload = "https://uploads.github.com/repos/RESA100x/RESA_DMS/releases/$($release.id)/assets"
$assets = @(
    (Join-Path $nsis "RESA_DMS_${version}_x64-setup.exe"),
    (Join-Path $nsis "RESA_DMS_${version}_x64-setup.exe.sig"),
    (Join-Path $nsis 'latest.json'),
    (Join-Path $bundle "msi\RESA_DMS_${version}_x64_en-US.msi")
)
foreach ($file in $assets) {
    if (-not (Test-Path $file)) { Write-Warning "missing $file"; continue }
    $name = [System.Uri]::EscapeDataString((Split-Path $file -Leaf))
    $type = if ($file.EndsWith('.json')) { 'application/json' } elseif ($file.EndsWith('.sig')) { 'text/plain' } else { 'application/octet-stream' }
    $uri = '{0}?name={1}' -f $upload, $name
    $result = Invoke-RestMethod -Method Post -Uri $uri -Headers $headers -ContentType $type -InFile $file
    Write-Host "uploaded $($result.name) $($result.size)"
}
