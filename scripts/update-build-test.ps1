# Update, compile and test DriverForge, then replace DriverForge.exe. Run it yourself any time:
#   powershell -ExecutionPolicy Bypass -File scripts\update-build-test.ps1
# Every install and setting is done by DriverForge.exe itself; this script only rebuilds the project.
$ErrorActionPreference = 'Continue'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
if (Test-Path .git) { git pull --ff-only; if ($LASTEXITCODE -ne 0) { Write-Warning 'git pull skipped (local changes or no remote)' } }
cargo update
$env:CARGO_TARGET_DIR = if ($env:DF_TARGET) { $env:DF_TARGET } else { Join-Path $root 'target' }
Get-Process DriverForge -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$env:CARGO_TARGET_DIR*" } | Stop-Process -Force
cargo build --release
if ($LASTEXITCODE -ne 0) { Write-Error 'build failed'; exit 1 }
cargo test --release
if ($LASTEXITCODE -ne 0) { Write-Error 'tests failed'; exit 1 }
$exe = Get-ChildItem $env:CARGO_TARGET_DIR -Recurse -Filter DriverForge.exe | Where-Object { $_.FullName -match 'release' -and $_.DirectoryName -notmatch 'deps' } | Sort-Object LastWriteTime -Descending | Select-Object -First 1
Copy-Item $exe.FullName (Join-Path $root 'DriverForge.exe') -Force
Write-Host "OK: DriverForge.exe updated ($($exe.LastWriteTime)). Right-click it, Run as administrator." -ForegroundColor Green
exit 0
