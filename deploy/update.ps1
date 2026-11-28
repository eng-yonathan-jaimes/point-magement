# Sends the code on this PC to the event's server and restarts it there.
# Run from PowerShell, anywhere inside the repository:
#
#   .\deploy\update.ps1 -Server root@203.0.113.7 -RemoteDir /opt/puntos
#
# It packs every file git knows about or would add (so nothing ignored:
# no .env, no build output), copies the package to the VPS, unpacks it
# over the old code, and runs deploy/apply-update.sh there: a backup, the
# rebuild, and a health check. deploy/.env and deploy/backups on the VPS
# are never touched. See docs/local_server.md, section 5, for when to
# update and how to go back.

param(
    # How you log in to the VPS, for example root@203.0.113.7.
    [Parameter(Mandatory = $true)][string]$Server,
    # The folder on the VPS that holds the code.
    [string]$RemoteDir = '/opt/puntos'
)

$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)

# Uncommitted work goes up too, so say so before it does.
$pending = @(git status --porcelain)
if ($pending.Count -gt 0) {
    Write-Host "$($pending.Count) files have changes that are not committed:" -ForegroundColor Yellow
    $pending | Select-Object -First 15 | ForEach-Object { Write-Host "  $_" }
    if ($pending.Count -gt 15) { Write-Host "  ..." }
    $answer = Read-Host 'Send them to the server as they are now? (y/n)'
    if ($answer -ne 'y') { Write-Host 'Nothing was sent.'; exit 1 }
}

# The Android app is not built on the server (see .dockerignore), and the ID
# card folder holds participants' personal data, which the server never needs.
$files = @(git -c core.quotepath=false ls-files --cached --others --exclude-standard |
    Where-Object { $_ -notlike 'apps/android/*' -and $_ -notlike 'idcard/*' -and (Test-Path -LiteralPath $_) })
$list = Join-Path $env:TEMP 'puntos-update-files.txt'
$package = Join-Path $env:TEMP 'puntos-update.tar.gz'
[IO.File]::WriteAllLines($list, $files)

& "$env:SystemRoot\System32\tar.exe" -czf $package -T $list
if ($LASTEXITCODE -ne 0) { throw 'Could not pack the files.' }
Write-Host "Packed $($files.Count) files. Copying to $Server ..."

scp $package "${Server}:/tmp/puntos-update.tar.gz"
if ($LASTEXITCODE -ne 0) { throw 'Could not copy the package to the server.' }

Write-Host 'Updating the server. The rebuild can take ten minutes or more.'
ssh $Server "mkdir -p '$RemoteDir' && tar -xzf /tmp/puntos-update.tar.gz -C '$RemoteDir' && rm /tmp/puntos-update.tar.gz && sh '$RemoteDir/deploy/apply-update.sh'"
if ($LASTEXITCODE -ne 0) { throw 'The update failed on the server. Read the messages above.' }

Remove-Item $list, $package
Write-Host 'The server is updated.' -ForegroundColor Green
