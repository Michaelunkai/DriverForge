# Monitor-DriverForge.ps1
# Real-time driver monitoring for Michael Fedorovsky, WIN-3J258HUL6HD.
# Runs the Phase 6 DriverForge scan, and when a genuine driver update is
# found, backs up before-state, installs it, and records the result with
# rollback info. Never reboots the PC. Never silently skips a driver type:
# the scan's own coverage report is checked on every run.
#
# How it is run: scheduled task "DriverForgeMonitor" (task path \DriverForge\)
#   - trigger: at logon, and daily at 06:00 repeating every 6 hours
#   - action: powershell.exe -NoProfile -NonInteractive -WindowStyle Hidden
#     -ExecutionPolicy Bypass -File this script
#   - runs as WIN-3J258HUL6HD\Admin, highest privileges, only when logged on
#   - the task runs COMPLETELY HIDDEN: no console window ever appears on
#     the interactive desktop. The script also hides its own console window
#     at start (see below) as defense in depth, so it can never pop a
#     window even if launched without -WindowStyle Hidden. A visible console
#     is not just an annoyance: on 2026-12-08 the window was closed mid-run
#     and killed the monitor (exit 0xC000013A), and a click into the console
#     puts it in QuickEdit selection mode, which FREEZES the run.
# Logs: F:\backup\driverforge\monitor\logs\monitor-YYYYMMDD-HHmm.log (dated)
#       F:\backup\driverforge\monitor\latest.txt (one-line last status)
# State: F:\backup\driverforge\monitor\state.json (reboot-pending + cooldown)
#
# SAFETY:
# - The DriverForge binary is verified by SHA-256 before every run. A hash
#   mismatch aborts the run; an unexpected binary is never executed.
# - A reboot is NEVER performed by this script. If an install needs a reboot,
#   it is recorded and the next runs skip installs until a reboot is observed.
# - A failed install is not retried for 24 hours (cooldown in state.json).
# - Windows Update: the scan never uses it (scan mode excludes the WU
#   provider). A real install run may use WU only as a last resort (Phase 6
#   two-phase design) and re-pauses it immediately afterwards. WU is
#   currently paused until 2099-12-31.
# - BIOS latest-record refresh: every run tries a live check against
#   Gigabyte's site and refreshes F:\backup\driverforge\bios\latest-bios.json
#   (see Refresh-BiosLatest.ps1). A failed refresh never blocks the scan;
#   it is logged loudly, and Update-BIOS.ps1 will refuse to proceed once
#   the record is stale.
# - -DryRun does the scan only and never installs anything.
#
# NOTE: all output in this file is plain ASCII on purpose. The PC console
# mangles non-ASCII characters (mojibake), so no dashes, quotes or symbols
# outside ASCII appear anywhere below.

param(
    [switch]$DryRun,
    [string]$LogDir = 'F:\backup\driverforge\monitor\logs',
    [string]$BeforeDir = 'F:\backup\driverforge\monitor\before',
    [string]$StateFile = 'F:\backup\driverforge\monitor\state.json',
    [string]$LatestFile = 'F:\backup\driverforge\monitor\latest.txt',
    [string]$DriverForgeExe = 'F:\study\projects\DriverForge\DriverForge.exe',
    [string]$ExpectedHash = '0A9680F605A4ABB0E038A8EDC9C8AAA3792B1A7A9E84165216DAADE69EB96254'
)

# --- HIDE THIS SCRIPT'S OWN CONSOLE WINDOW (defense in depth) ---
# The scheduled task launches this script with -WindowStyle Hidden, so no
# window is ever created visible. This block is the second layer: if the
# script is ever started without that flag, it hides its own console
# window immediately, before any output. Failure to hide is harmless and
# never aborts the run (the task flag is the primary mechanism).
try {
    Add-Type -Name DFConsoleHide -Namespace DF -MemberDefinition '[DllImport("kernel32.dll")] public static extern IntPtr GetConsoleWindow(); [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);' -ErrorAction Stop
    [DF.DFConsoleHide]::ShowWindow([DF.DFConsoleHide]::GetConsoleWindow(), 0) | Out-Null
} catch { }

$ErrorActionPreference = 'Continue'
$stamp = Get-Date -Format 'yyyyMMdd-HHmm'
$runLog = Join-Path $LogDir ("monitor-" + $stamp + ".log")
$lockFile = 'F:\backup\driverforge\monitor\monitor.lock'
$lockHeld = $false

function Write-MonLog {
    param([string]$Text)
    $line = (Get-Date -Format 'yyyy-MM-dd HH:mm:ss') + ' ' + $Text
    $line | Out-File -FilePath $runLog -Append -Encoding ascii
    Write-Host $line
}

function Read-JsonFile {
    param([string]$Path)
    # BOM-aware read: DriverForge --json stdout redirected by PowerShell is
    # UTF-16LE; a direct capture may be UTF-8. Also strips any leading
    # characters before the first '{' (mangled BOM bytes from a copy).
    $bytes = [System.IO.File]::ReadAllBytes($Path)
    if ($bytes.Length -ge 2 -and $bytes[0] -eq 0xFF -and $bytes[1] -eq 0xFE) {
        $text = [System.Text.Encoding]::Unicode.GetString($bytes, 2, $bytes.Length - 2)
    } elseif ($bytes.Length -ge 3 -and $bytes[0] -eq 0xEF -and $bytes[1] -eq 0xBB -and $bytes[2] -eq 0xBF) {
        $text = [System.Text.Encoding]::UTF8.GetString($bytes, 3, $bytes.Length - 3)
    } else {
        $text = [System.Text.Encoding]::UTF8.GetString($bytes)
    }
    $idx = $text.IndexOf('{')
    if ($idx -gt 0) { $text = $text.Substring($idx) }
    return ($text | ConvertFrom-Json)
}

function Get-LastBoot {
    return (Get-CimInstance Win32_OperatingSystem).LastBootUpTime
}

try {
    New-Item -ItemType Directory -Force -Path $LogDir | Out-Null
    New-Item -ItemType Directory -Force -Path $BeforeDir | Out-Null
    New-Item -ItemType Directory -Force -Path (Split-Path $StateFile -Parent) | Out-Null

    # --- lock: never run two monitors at once ---
    # PID alone is NOT proof the lock is live: Windows reuses PIDs, so a
    # stale lock can name a live UNRELATED process (observed 2026-12-08:
    # lock PID 8912 was msedgewebview2, and the old liveness-only check
    # would have made the next run abort wrongly). Verify the process is
    # really this monitor by its command line before treating the lock
    # as a live run.
    if (Test-Path $lockFile) {
        $oldPid = (Get-Content $lockFile -Raw).Trim()
        $isMonitor = $false
        if ($oldPid -match '^\d+$') {
            $oldProc = Get-CimInstance Win32_Process -Filter ('ProcessId=' + $oldPid) -ErrorAction SilentlyContinue
            if ($oldProc -and $oldProc.CommandLine -and ($oldProc.CommandLine -like '*Monitor-DriverForge.ps1*')) { $isMonitor = $true }
        }
        if ($isMonitor) {
            Write-MonLog ("ABORT: another monitor run is active (PID " + $oldPid + "). Exiting quietly.")
            exit 0
        }
        Write-MonLog ("Stale lock found (PID " + $oldPid + " is not a running monitor). Removing it.")
        Remove-Item $lockFile -Force
    }
    $PID | Out-File -FilePath $lockFile -Encoding ascii -NoNewline
    $lockHeld = $true

    Write-MonLog '=== DriverForge monitor run started ==='
    if ($DryRun) { Write-MonLog 'MODE: DRY RUN (scan only, no installs)' } else { Write-MonLog 'MODE: LIVE (installs genuine updates when found)' }
    Write-MonLog ("DriverForge: " + $DriverForgeExe)
    try {
        $ver = & $DriverForgeExe --version 2>$null
        Write-MonLog ("DriverForge version: " + $ver)
    } catch { Write-MonLog ("Version check failed: " + $_.Exception.Message) }

    # --- admin check ---
    $principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        Write-MonLog 'ERROR: not running as Administrator. Aborting.'
        exit 1
    }

    # --- binary verification (never run an unexpected binary) ---
    if (-not (Test-Path $DriverForgeExe)) {
        Write-MonLog ("ERROR: DriverForge EXE not found: " + $DriverForgeExe)
        exit 1
    }
    $actualHash = (Get-FileHash -Algorithm SHA256 $DriverForgeExe).Hash
    if ($actualHash -ne $ExpectedHash) {
        Write-MonLog 'ERROR: DriverForge EXE hash mismatch. Expected:'
        Write-MonLog ("  " + $ExpectedHash)
        Write-MonLog ("Actual: " + $actualHash)
        Write-MonLog 'Refusing to run an unexpected binary. Aborting.'
        exit 1
    }
    Write-MonLog 'Binary verified: SHA-256 matches Phase 6 build.'

    # --- STEP 0: BIOS latest-record refresh (never blocks the driver scan) ---
    # Tries a live check against Gigabyte's site and refreshes the
    # recorded-latest BIOS record (F:\backup\driverforge\bios\latest-bios.json).
    # If every route fails it logs loudly and leaves the record alone;
    # Update-BIOS.ps1 will refuse to proceed once the record is stale.
    # This step never aborts the monitor run.
    $refreshScript = 'F:\study\projects\DriverForge\Refresh-BiosLatest.ps1'
    if (Test-Path $refreshScript) {
        Write-MonLog 'STEP 0: BIOS latest-record refresh...'
        try {
            $refreshOut = & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $refreshScript 2>&1 | Out-String
            $refreshExit = $LASTEXITCODE
            Write-MonLog ('BIOS refresh finished, exit code ' + $refreshExit + '.')
            foreach ($rl in ($refreshOut -split "`r`n")) {
                $t = $rl.Trim()
                if ($t -match 'BIOS-REFRESH') { Write-MonLog ('  ' + $t) }
            }
        } catch {
            Write-MonLog ('WARNING: BIOS latest-record refresh failed to run: ' + $_.Exception.Message + '. Continuing with the driver scan.')
        }
    } else {
        Write-MonLog 'WARNING: BIOS refresh script not found (Refresh-BiosLatest.ps1). Skipping BIOS refresh; the recorded latest will go stale.'
    }

    # --- state: reboot-pending guard + failed-install cooldown ---
    $state = $null
    if (Test-Path $StateFile) {
        try { $state = (Get-Content $StateFile -Raw) | ConvertFrom-Json } catch { Write-MonLog 'WARNING: state file unreadable, starting fresh.' }
    }
    $skipInstall = $false
    $skipReason = ''
    $bootNow = Get-LastBoot
    if ($state -and $state.reboot_pending -eq $true) {
        if ($state.reboot_pending_boot -and $state.reboot_pending_boot -eq $bootNow.ToString('o')) {
            $skipInstall = $true
            $skipReason = 'reboot still pending since ' + $state.reboot_pending_since + ' (no reboot observed yet)'
            Write-MonLog ('GUARD: ' + $skipReason + '. Scan only, no install attempt.')
        } else {
            Write-MonLog 'GUARD: a reboot was observed since the pending install. Clearing reboot-pending flag.'
            $state.reboot_pending = $false
        }
    }
    if ($state -and $state.last_install_result -eq 'failed' -and $state.last_install_attempt) {
        $lastAttempt = [DateTime]$state.last_install_attempt
        if (((Get-Date) - $lastAttempt).TotalHours -lt 24) {
            $skipInstall = $true
            $skipReason = 'last install attempt failed at ' + $state.last_install_attempt + ' (24h cooldown)'
            Write-MonLog ('GUARD: ' + $skipReason + '. Scan only, no install attempt.')
        }
    }

    # --- step 1: scan (dry-run, JSON) ---
    $scanJson = Join-Path $LogDir ("scan-" + $stamp + ".json")
    $scanLog = Join-Path $LogDir ("scan-" + $stamp + ".log")
    Write-MonLog 'STEP 1: dry-run scan (JSON)...'
    $scanStart = Get-Date
    & $DriverForgeExe --scan-only --dry-run --json --no-launch --log $scanLog > $scanJson 2> (Join-Path $LogDir ("scan-" + $stamp + ".err"))
    $scanExit = $LASTEXITCODE
    $scanSecs = [math]::Round(((Get-Date) - $scanStart).TotalSeconds, 1)
    Write-MonLog ("Scan finished in " + $scanSecs + " s, process exit code " + $scanExit + ".")
    Write-MonLog ("Scan JSON: " + $scanJson)
    Write-MonLog ("Scan log: " + $scanLog)

    $updates = 0
    $coverageChecked = 0
    $coverageTotal = 0
    $scanOk = $false
    $resultsList = @()
    try {
        $j = Read-JsonFile -Path $scanJson
        foreach ($row in $j.driver_coverage) {
            $coverageChecked += [int]$row.checked
            $coverageTotal += [int]$row.total
            $updates += [int]$row.updates_available
        }
        if ($j.results) { $resultsList = @($j.results); $updates = [math]::Max($updates, $resultsList.Count) }
        $scanOk = $true
        Write-MonLog ("Coverage: " + $coverageChecked + " of " + $coverageTotal + " devices checked.")
        if ($coverageChecked -eq 0) {
            Write-MonLog 'ERROR: scan checked 0 devices. Treating as a failed scan, not as up to date.'
            $scanOk = $false
        }
    } catch {
        Write-MonLog ('WARNING: could not parse scan JSON (' + $_.Exception.Message + '). Falling back to exit code + log text.')
        if ($scanExit -eq 5) { $updates = 1; $scanOk = $true }
        elseif ($scanExit -eq 0) { $updates = 0; $scanOk = $true }
        else { $scanOk = $false }
    }
    if (-not $scanOk) {
        Write-MonLog ("ERROR: scan did not complete cleanly (exit " + $scanExit + "). No install attempted. See scan log.")
        ("FAIL scan exit=" + $scanExit + " " + (Get-Date -Format 'yyyy-MM-dd HH:mm:ss')) | Out-File -FilePath $LatestFile -Encoding ascii
        exit 1
    }

    if ($updates -eq 0) {
        Write-MonLog 'RESULT: no driver updates available. Everything checked is current.'
        if ($state) { $state.last_scan = (Get-Date).ToString('o'); $state.last_scan_result = 'up-to-date' }
        else { $state = [PSCustomObject]@{ last_scan = (Get-Date).ToString('o'); last_scan_result = 'up-to-date'; reboot_pending = $false; last_install_attempt = $null; last_install_result = $null } }
        ($state | ConvertTo-Json) | Out-File -FilePath $StateFile -Encoding ascii
        ("OK no updates " + (Get-Date -Format 'yyyy-MM-dd HH:mm:ss') + " coverage " + $coverageChecked + "/" + $coverageTotal) | Out-File -FilePath $LatestFile -Encoding ascii
        Write-MonLog '=== Monitor run finished: up to date ==='
        exit 0
    }

    Write-MonLog ("RESULT: " + $updates + " driver update(s) available.")
    foreach ($r in $resultsList) { Write-MonLog ("  Update: " + ($r | ConvertTo-Json -Compress)) }

    if ($DryRun) {
        Write-MonLog 'DRY RUN: updates found, stopping here. Nothing installed, nothing staged by this run.'
        ("DRYRUN updates=" + $updates + " " + (Get-Date -Format 'yyyy-MM-dd HH:mm:ss')) | Out-File -FilePath $LatestFile -Encoding ascii
        Write-MonLog '=== Monitor dry run finished ==='
        exit 0
    }
    if ($skipInstall) {
        Write-MonLog ('SKIP INSTALL: ' + $skipReason)
        ("SKIP updates=" + $updates + " (" + $skipReason + ") " + (Get-Date -Format 'yyyy-MM-dd HH:mm:ss')) | Out-File -FilePath $LatestFile -Encoding ascii
        Write-MonLog '=== Monitor run finished: install skipped by guard ==='
        exit 0
    }

    # --- step 2: before-state backup (same 4 exports as Phase 5) ---
    $beforeFolder = Join-Path $BeforeDir $stamp
    New-Item -ItemType Directory -Force -Path $beforeFolder | Out-Null
    Write-MonLog ("STEP 2: before-state backup to " + $beforeFolder)
    try {
        Get-CimInstance Win32_PnPSignedDriver | Select-Object DeviceName, DriverVersion, DriverDate, Manufacturer, InfName, DriverProviderName, DeviceID |
            Export-Csv -Path (Join-Path $beforeFolder 'drivers-before.csv') -NoTypeInformation -Encoding ascii
        & pnputil /enum-drivers > (Join-Path $beforeFolder 'enum-drivers-before.txt')
        & pnputil /enum-devices /connected > (Join-Path $beforeFolder 'enum-devices-before.txt')
        $sysState = @(
            ('Windows: ' + (Get-CimInstance Win32_OperatingSystem).Caption + ' build ' + (Get-CimInstance Win32_OperatingSystem).BuildNumber),
            ('BIOS: ' + (Get-CimInstance Win32_BIOS).SMBIOSBIOSVersion + ' (' + (Get-CimInstance Win32_BIOS).ReleaseDate + ')'),
            ('Last boot: ' + (Get-LastBoot)),
            ('Restore points: ' + ((Get-ComputerRestorePoint | Measure-Object).Count))
        )
        $sysState | Out-File -FilePath (Join-Path $beforeFolder 'system-state-before.txt') -Encoding ascii
        foreach ($f in Get-ChildItem $beforeFolder) {
            Write-MonLog ("  backup: " + $f.Name + " (" + $f.Length + " bytes, SHA-256 " + (Get-FileHash -Algorithm SHA256 $f.FullName).Hash + ")")
        }
    } catch {
        Write-MonLog ('ERROR: before-state backup failed: ' + $_.Exception.Message + '. Aborting install.')
        exit 1
    }

    # --- step 3: real install run (no --dry-run, no --auto-reboot) ---
    $installLog = Join-Path $LogDir ("install-" + $stamp + ".log")
    Write-MonLog 'STEP 3: real install run (DriverForge --yes). No auto-reboot.'
    Write-MonLog 'NOTE: the install run may use Windows Update only as a last resort (Phase 6 design) and re-pauses it immediately afterwards. WU is paused until 2099-12-31.'
    $instStart = Get-Date
    & $DriverForgeExe --yes --log $installLog
    $instExit = $LASTEXITCODE
    $instSecs = [math]::Round(((Get-Date) - $instStart).TotalSeconds, 1)
    Write-MonLog ("Install run finished in " + $instSecs + " s, process exit code " + $instExit + ".")
    Write-MonLog ("Install log: " + $installLog)

    $rebootNeeded = $false
    $rebootLine = ''
    try {
        $logText = Get-Content $installLog -Raw -ErrorAction Stop
        if ($logText -match 'Reboot needed:\s*YES') { $rebootNeeded = $true }
        $m = [regex]::Match($logText, 'Reboot needed:[^\r\n]*')
        if ($m.Success) { $rebootLine = $m.Value.Trim() }
    } catch { Write-MonLog 'WARNING: could not read install log for reboot verdict.' }
    if ($instExit -eq 2) { $rebootNeeded = $true }

    if (-not $state) { $state = [PSCustomObject]@{ last_scan = (Get-Date).ToString('o'); last_scan_result = 'updates-found'; reboot_pending = $false; last_install_attempt = $null; last_install_result = $null } }
    $state.last_scan = (Get-Date).ToString('o')
    $state.last_scan_result = 'updates-found'
    $state.last_install_attempt = (Get-Date).ToString('o')
    if ($instExit -eq 0 -and -not $rebootNeeded) {
        $state.last_install_result = 'ok'
        $state.reboot_pending = $false
        Write-MonLog 'RESULT: install completed, exit 0, no reboot needed.'
        ("OK installed updates=" + $updates + " " + (Get-Date -Format 'yyyy-MM-dd HH:mm:ss')) | Out-File -FilePath $LatestFile -Encoding ascii
    } elseif ($rebootNeeded) {
        $state.last_install_result = 'ok-reboot-pending'
        $state.reboot_pending = $true
        $state.reboot_pending_since = (Get-Date).ToString('o')
        $state.reboot_pending_boot = $bootNow.ToString('o')
        Write-MonLog 'RESULT: install completed, BUT A REBOOT IS NEEDED TO APPLY IT.'
        Write-MonLog 'This script NEVER reboots the PC. Michael, reboot when ready.'
        if ($rebootLine) { Write-MonLog ("  " + $rebootLine) }
        ("REBOOT-NEEDED updates=" + $updates + " " + (Get-Date -Format 'yyyy-MM-dd HH:mm:ss')) | Out-File -FilePath $LatestFile -Encoding ascii
    } else {
        $state.last_install_result = 'failed'
        Write-MonLog ("RESULT: install run FAILED (exit " + $instExit + "). See install log. No retry for 24h.")
        ("FAIL install exit=" + $instExit + " " + (Get-Date -Format 'yyyy-MM-dd HH:mm:ss')) | Out-File -FilePath $LatestFile -Encoding ascii
    }
    Write-MonLog ("Before-state (rollback reference): " + $beforeFolder)
    Write-MonLog 'Rollback: pnputil /delete-driver oemXX.inf /uninstall + reinstall previous driver (see phase5-install-list.md section 5), or System Restore to the pre-install restore point (needs a reboot).'
    ($state | ConvertTo-Json) | Out-File -FilePath $StateFile -Encoding ascii
    Write-MonLog '=== Monitor run finished ==='
    if ($state.last_install_result -eq 'failed') { exit 1 } else { exit 0 }
} finally {
    if ($lockHeld -and (Test-Path $lockFile)) { Remove-Item $lockFile -Force -ErrorAction SilentlyContinue }
}
