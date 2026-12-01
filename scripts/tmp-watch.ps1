$ErrorActionPreference = 'Stop'
$cred = "protocol=https`nhost=github.com`n`n" | git credential fill
$token = ($cred | Where-Object { $_ -like 'password=*' }) -replace '^password=', ''
$headers = @{
    Authorization = "Bearer $token"
    'User-Agent' = 'resa-dms-ci'
    Accept = 'application/vnd.github+json'
}
$sha = (git -C 'D:\DMS RESA\RESA_DMS' rev-parse HEAD).Trim()
for ($i = 0; $i -lt 40; $i++) {
    $runs = Invoke-RestMethod -Uri "https://api.github.com/repos/RESA100x/RESA_DMS/actions/runs?head_sha=$sha" -Headers $headers
    if ($runs.workflow_runs.Count -gt 0) {
        $run = $runs.workflow_runs[0]
        Write-Host "run $($run.id) status=$($run.status) conclusion=$($run.conclusion)"
        if ($run.status -eq 'completed') {
            $jobs = Invoke-RestMethod -Uri "https://api.github.com/repos/RESA100x/RESA_DMS/actions/runs/$($run.id)/jobs" -Headers $headers
            foreach ($job in $jobs.jobs) {
                Write-Host "JOB $($job.name) $($job.conclusion)"
                if ($job.conclusion -ne 'success') {
                    $log = Invoke-RestMethod -Uri "https://api.github.com/repos/RESA100x/RESA_DMS/actions/jobs/$($job.id)/logs" -Headers $headers
                    $lines = ($log -split "`n") | Select-String -Pattern 'error|warning:|Diff in|FAILED|panicked' | Select-Object -First 40
                    $lines | ForEach-Object { Write-Host $_.Line }
                }
            }
            break
        }
    } else {
        Write-Host 'no run yet'
    }
    Start-Sleep -Seconds 20
}
