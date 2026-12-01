$ErrorActionPreference = 'Stop'
Start-Process -WindowStyle Hidden -FilePath "python" -ArgumentList "-m","http.server","4173","--bind","127.0.0.1" -WorkingDirectory "D:\DMS RESA\RESA_DMS\frontend\dist"
Start-Sleep -Seconds 2
try { (Invoke-WebRequest http://127.0.0.1:4173/ -UseBasicParsing -TimeoutSec 5).StatusCode } catch { $_.Exception.Message }
$paths = @("C:\Program Files\Google\Chrome\Application\chrome.exe", "C:\Program Files (x86)\Google\Chrome\Application\chrome.exe", "$env:LOCALAPPDATA\Google\Chrome\Application\chrome.exe")
foreach ($p in $paths) { if (Test-Path $p) { $p } }
