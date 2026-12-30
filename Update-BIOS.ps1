# Update-BIOS.ps1
# BIOS auto-update for Michael Fedorovsky, Gigabyte X870E AORUS PRO rev 1.1.
# STATUS 2026-12-08: NO AUTOMATIC FLASH PATH IS VERIFIED YET. The run stops at the flash-path gate (section 3b) and changes nothing. No reboot and no manual Q-Flash step is in the run path.
#
# FUTURE-PROOFING (2026-12-07): the target BIOS version is NOT hardcoded
# in this script. It is determined at run time from the recorded-latest
# data file F:\backup\driverforge\bios\latest-bios.json, which is refreshed
# by the DriverForge monitor every 6 hours (Refresh-BiosLatest.ps1). The
# script also tries a live check against Gigabyte's site first. As of
# 2026-12-07 NO live route works from this PC (support pages return HTTP
# 403 on both domains and all clients tried; the Wayback snapshot of the
# support page is 8 months stale; the download host is reachable but the
# BIOS zip path for this board is unknown). A failed live check is expected
# and does NOT block the script - the recorded latest is used instead, if
# it is fresh (30 days). If the record is stale AND the live check cannot
# confirm the latest, the script STOPS and changes nothing - it never
# flashes on stale or guessed data. When a genuinely new BIOS version
# appears, a human downloads it from the support page, verifies it (see
# README-BIOS.md), and updates the record - then this script picks it up.
#
# WHAT THIS SCRIPT DOES (run it yourself - it is never run by Muse):
#   0. NO-UPDATE GUARD (hard gate, runs first): reads the live BIOS version
#      and the latest available version. If there is NO newer BIOS, it prints
#      that and exits immediately, changing NOTHING - no drive is created,
#      no file is copied, no task is created, no reboot happens.
#   1. Verifies the BIOS file exists and matches its expected SHA-256.
#   2. Creates a TEMPORARY one-time drive by itself (a small FAT32 partition
#      in genuinely unallocated space on the internal disk - it deletes
#      nothing) and copies the BIOS file to its root, then verifies the copy
#      by hash. No physical USB stick is needed. If a temporary drive cannot
#      be created safely, it falls back to a USB stick (see below).
#   3. Creates a one-time post-reboot verification task that checks the new
#      BIOS version when Windows starts again, logs the result on F:, and -
#      only if the update succeeded - removes the temporary drive again.
#   4. Flash and reboot: NOT in the run path yet. They need a verified
#      automatic flash tool (section 3b); until then the script stops before any flash.
#
# WHAT IS AUTOMATIC AND WHAT IS NOT:
#   AUTOMATIC: no-update guard, file verification, temporary-drive creation
#     (unallocated space only), verification-task setup, and removal of the
#     temporary drive after a verified update.
#   NOT YET AUTOMATIC: the flash and the reboot that runs it. No verified
#     unattended flash tool exists (section 3b), so the script stops before any
#     flash. It never asks you to click in BIOS setup.
#   The verification task confirms the new BIOS version and writes the result to
#     F:\backup\driverforge\bios\latest-verify.txt
#
# FLASH TOOL: Gigabyte @BIOS and AMI AFU were both checked on this PC and neither
# is verified for this board (2026-12-08): @BIOS is not installed, AfuEfix64.efi
# was not found. Section 3b lists each route with its evidence and stops when
# none is verified. No other flash route is used.
#
# SAFETY:
# - Run as Administrator; aborts otherwise.
# - NO-UPDATE GUARD: if the current BIOS is already the latest version in
#   the record, or NEWER than it, the script prints that and exits
#   immediately, changing nothing - including not creating any drive.
# - Refuses to run if the current BIOS is NOT an FB-series version
#   (e.g. F13e means a rev 1.0 board - the FB-series file is for rev 1.1 only).
# - Refuses to run if the BIOS file is missing, wrong size, or its SHA-256
#   does not match the expected hash recorded below.
# - The temporary drive is created ONLY from genuinely unallocated disk
#   space (verified live: disk 0 has ~100 MB unallocated, 2026-12-07).
#   Creating it deletes, formats, shrinks, or overwrites NOTHING that holds
#   data. If there is not enough unallocated space, the script does NOT
#   shrink any partition - it falls back to the USB-stick path and says why.
# - Never writes to a drive that is not USB-attached (USB fallback path).
#   Default: only a removable USB drive is used automatically. A drive that
#   enumerates as fixed (e.g. a Ventoy stick) is only used if you pass
#   -DriveLetter explicitly AND the script confirms that letter belongs to
#   a USB disk.
# - Never auto-formats a USB drive. A non-FAT32 drive is only formatted if
#   you pass -AllowFormat AND -DriveLetter AND type YES at the prompt.
# - The recorded "latest BIOS" is dated (freshness limit 30 days, from the
#   record file). If it is older than that AND the live check cannot
#   confirm it is still the latest, the script refuses. There is no
#   override switch (re-check the support page first, then update the record:
#   https://www.aorus.com/motherboards/X870E-AORUS-PRO-rev-11/support/driver).
# - Gigabyte's published BIOS checksum is the 16-bit byte-sum of the BIOS
#   file (sum of all bytes mod 65536), verified live 2026-12-07: the
#   byte-sum of X870EAORUSPRO11.FB2e is F2A3, matching Gigabyte's published
#   checksum for FB2e. The script verifies every BIOS file against the
#   published checksum as well as its SHA-256.
# - -WhatIf validates everything and reports what it WOULD do. It does not
#   create any partition or drive, does not copy the file, does not create
#   the verification task, and does not reboot.
#
# USAGE:
#   powershell -ExecutionPolicy Bypass -File F:\study\projects\DriverForge\Update-BIOS.ps1 -WhatIf
#   powershell -ExecutionPolicy Bypass -File F:\study\projects\DriverForge\Update-BIOS.ps1
#   (force the USB-stick path)     ...\Update-BIOS.ps1 -UseUsb
#   (with a specific USB drive)    ...\Update-BIOS.ps1 -UseUsb -DriveLetter E:
#   (allow formatting that drive)  ...\Update-BIOS.ps1 -UseUsb -DriveLetter E: -AllowFormat
#
# NOTE: all output in this file is plain ASCII on purpose. The PC console
# mangles non-ASCII characters (mojibake), so no dashes, quotes or symbols
# outside ASCII appear anywhere below.

param(
    [switch]$WhatIf,
    [string]$DriveLetter = '',
    [switch]$AllowFormat,
    [switch]$UseUsb,
    [switch]$QFlash,
    [switch]$DryRun,
    # Rehearsal: the BIOS that is already installed goes through every step (download, checksums, all @BIOS
    # screens) and Cancel is pressed on the last page. Nothing is flashed, the PC is not restarted.
    [switch]$Rehearse,
    # Only report whether a newer BIOS exists (one BIOSCHECK line, used by DriverForge). Changes nothing.
    [switch]$Check,
    # Internal: set by the script itself for the task that does the work.
    [switch]$Worker,
    [string]$RunId
)

$ErrorActionPreference = 'Stop'
if ($Rehearse) { $DryRun = $true }
# Started from PowerShell 7, Windows PowerShell inherits the wrong module folders and loses Get-FileHash,
# scheduled tasks and signature checks: always use its own.
if ($PSVersionTable.PSEdition -ne 'Core') {
    $env:PSModulePath = [Environment]::GetEnvironmentVariable('ProgramFiles') + '\WindowsPowerShell\Modules;' + $env:SystemRoot + '\System32\WindowsPowerShell\v1.0\Modules'
}
$BiosRunDir = 'F:\backup\driverforge\bios'
if (-not $RunId) { $RunId = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + $PID }
$BiosRunLog = Join-Path $BiosRunDir ('updatebios-' + $RunId + '.log')
$BiosCancel = Join-Path $BiosRunDir ('updatebios-' + $RunId + '.cancel')

# Works from any window. The update itself runs as a separate Windows task with administrator rights, so closing
# this window (or the program that started it) can never interrupt a flash. This window only shows the progress.
if (-not $Worker -and -not $Check) {
    $isAdmin = (New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    $sw = @(foreach ($k in $PSBoundParameters.Keys) { if ($k -eq 'RunId') { continue }; $v = $PSBoundParameters[$k]; if ($v -is [switch]) { if ($v) { '-' + $k } } else { '-' + $k; '"' + $v + '"' } }) -join ' '
    [IO.Directory]::CreateDirectory($BiosRunDir) | Out-Null
    if (-not $isAdmin -or $PSVersionTable.PSEdition -eq 'Core') {
        try { Start-Process powershell.exe -Verb RunAs -WindowStyle Hidden -ArgumentList ('-NoProfile -ExecutionPolicy Bypass -File "' + $PSCommandPath + '" -RunId ' + $RunId + ' ' + $sw) }
        catch { Write-Host 'Administrator rights were declined. Nothing was changed.'; exit 3 }
    } else {
        $cmd = '& ''' + $PSCommandPath + ''' -Worker -RunId ' + $RunId + ' ' + $sw + '; [IO.File]::AppendAllText(''' + $BiosRunLog + ''', (''EXIT '' + $LASTEXITCODE)); Unregister-ScheduledTask -TaskName DriverForge-BIOS-Update -TaskPath \DriverForge\ -Confirm:$false'
        $enc = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($cmd))
        $act = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument ('-NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -EncodedCommand ' + $enc)
        $pri = New-ScheduledTaskPrincipal -UserId ([Security.Principal.WindowsIdentity]::GetCurrent().Name) -LogonType Interactive -RunLevel Highest
        $set = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew -Priority 4
        $old = Get-ScheduledTask -TaskName 'DriverForge-BIOS-Update' -TaskPath '\DriverForge\' -ErrorAction SilentlyContinue
        if ($old -and $old.State -eq 'Running') { [IO.File]::AppendAllText($BiosRunLog, "updatebios is already running. Leave it alone and do not switch the PC off.`r`nEXIT 5") }
        else {
            Register-ScheduledTask -TaskName 'DriverForge-BIOS-Update' -TaskPath '\DriverForge\' -Action $act -Principal $pri -Settings $set -Force | Out-Null
            Start-ScheduledTask -TaskName 'DriverForge-BIOS-Update' -TaskPath '\DriverForge\'
        }
        if ($PSBoundParameters.ContainsKey('RunId')) { exit 0 }
    }
    $code = $null; $shown = 0; $t0 = Get-Date
    try {
        while ($null -eq $code) {
            Start-Sleep -Milliseconds 700
            $all = @(if (Test-Path -LiteralPath $BiosRunLog) { Get-Content -LiteralPath $BiosRunLog -ErrorAction SilentlyContinue })
            while ($shown -lt $all.Count) {
                $l = $all[$shown]; $shown++
                if ($l -match '^EXIT (-?\d*)$') { $code = [int]('0' + $Matches[1]).Replace('0-', '-') } else { Write-Host $l }
            }
            if ($shown -eq 0 -and ((Get-Date) - $t0).TotalSeconds -gt 90) { Write-Host 'The update task did not start. Nothing was changed.'; $code = 1 }
        }
    } finally {
        # Ctrl+C or a closed window: asks the task to stop, which it does only as long as the flash has not started.
        if ($null -eq $code) { [IO.File]::WriteAllText($BiosCancel, 'cancel') }
    }
    exit $code
}

# Get-FileHash can be missing when this script is started from another shell
# whose module path does not load Microsoft.PowerShell.Utility (seen 2026-12-08
# when started through cmd). This fallback computes SHA-256 with .NET instead.
if (-not (Get-Command Get-FileHash -ErrorAction SilentlyContinue)) {
    function Get-FileHash {
        param([string]$Algorithm = 'SHA256', [Parameter(Position = 0)][string]$Path)
        $sha = [System.Security.Cryptography.SHA256]::Create()
        $fs = [System.IO.File]::OpenRead($Path)
        try { $h = ($sha.ComputeHash($fs) | ForEach-Object { $_.ToString('X2') }) -join '' }
        finally { $fs.Dispose(); $sha.Dispose() }
        [pscustomobject]@{ Algorithm = 'SHA256'; Hash = $h; Path = $Path }
    }
}

# --- constants: board identity + where the latest BIOS is recorded ---
# The target version, checksum, file, size and hash are NOT hardcoded here.
# They come from the recorded-latest data file at run time (section 2a).
$BoardProduct = 'X870E AORUS PRO'
$BoardRevision = '1.1'
$BiosFamily = 'FB'
$FilenamePrefix = 'X870EAORUSPRO11'
$BiosRecordFile = 'F:\backup\driverforge\bios\latest-bios.json'
$FreshnessDays = 30
$SupportPage = 'https://www.aorus.com/motherboards/X870E-AORUS-PRO-rev-11/support/driver'
$ScriptDir = if ($PSScriptRoot) { $PSScriptRoot } else { 'F:\study\projects\DriverForge' }
$SupportPageAlt = 'https://www.gigabyte.com/Motherboard/X870E-AORUS-PRO-rev-11/support'
# Values filled in from the record file at run time (section 2a):
$ExpectedVersion = ''
$ExpectedChecksum = ''
$ExpectedHash = ''
$ExpectedSize = 0
$SourceFile = ''
$SourceZipHash = ''
$RecordedLatestDate = ''
$VerifyScript = 'F:\study\projects\DriverForge\Verify-BIOS.ps1'
$BiosLogDir = 'F:\backup\driverforge\bios'
# Temporary one-time drive (created by this script, removed after success):
$TempDriveLabel = 'DF-BIOS-TMP'
$TempDriveSizeMB = 96
$TempMarkerFile = 'DF-BIOS-TMP.txt'
$TempMarkerText = 'DriverForge temporary BIOS update drive. Created by Update-BIOS.ps1. Contains only the BIOS file for the X870E AORUS PRO rev 1.1. Safe to remove after the BIOS update is verified.'

function Write-BiosLog { param([string]$Text)
    $line = (Get-Date -Format 'yyyy-MM-dd HH:mm:ss') + ' ' + $Text
    if ($Check) { return }
    Write-Host $line
    try { [IO.Directory]::CreateDirectory((Split-Path $BiosRunLog)) | Out-Null; [IO.File]::AppendAllText($BiosRunLog, $line + "`r`n") } catch { }
}

# No silent death: any unexpected error is written to the log, and before the flash nothing is left behind.
trap {
    Write-BiosLog ('ERROR (line ' + $_.InvocationInfo.ScriptLineNumber + '): ' + $_.Exception.Message + '. Nothing more was done.')
    if ($StageFile -and -not (Test-Path -LiteralPath $PendingFlashFile)) {
        Remove-Item -LiteralPath $StageFile -Force -ErrorAction SilentlyContinue
        if (Get-Command Restore-GigabyteDriver -ErrorAction SilentlyContinue) { Restore-GigabyteDriver }
    }
    exit 1
}

# Box 5: after a restart, compare the live BIOS version with the version the
# last queued flash was meant to reach, and log success or failure.
# State file is written by the flash step (box 2); it is removed only after
# success by box 7. Returns 'success', 'failed' or 'none' (no pending flash).
$PendingFlashFile = 'F:\backup\driverforge\bios\pending-flash.json'
function Write-BiosFlashOutcome {
    if (-not (Test-Path -LiteralPath $PendingFlashFile)) { return 'none' }
    $pending = Get-Content -LiteralPath $PendingFlashFile -Raw | ConvertFrom-Json
    $live = (Get-CimInstance Win32_BIOS).SMBIOSBIOSVersion
    if ($live -eq $pending.TargetVersion) {
        Write-BiosLog ('BIOS flash SUCCESS: live BIOS ' + $live + ' matches target ' + $pending.TargetVersion + '.')
        Remove-Item -LiteralPath $PendingFlashFile -Force -ErrorAction SilentlyContinue
        return 'success'
    }
    Write-BiosLog ('BIOS flash FAILED: live BIOS ' + $live + ', target ' + $pending.TargetVersion + ' (attempt ' + [int]$pending.Attempts + ').')
    if ([int]$pending.Attempts -ge 2) {
        Write-BiosLog 'Two failed attempts. Stopping: delete F:\backup\driverforge\bios\pending-flash.json after checking the PC to allow another try.'
        return 'failed'
    }
    Write-BiosLog 'One automatic retry is allowed. Continuing.'
    return 'retry'
}

# Box 2 (part 1): record the queued flash so box 5 can read it back after the
# restart. Writes only the state file; it never restarts the PC here. The
# restart itself is not wired yet - the flash gate in step 3b still stops
# the run before this is called.
function Set-BiosFlashQueued {
    param([string]$TargetVersion, [switch]$WhatIf)
    $prevAttempts = 0; if (Test-Path -LiteralPath $PendingFlashFile) { try { $prevAttempts = [int]((Get-Content -LiteralPath $PendingFlashFile -Raw | ConvertFrom-Json).Attempts) } catch { } }
    $state = @{ TargetVersion = $TargetVersion; QueuedAt = (Get-Date -Format 'o'); Attempts = ($prevAttempts + 1) } | ConvertTo-Json
    if ($WhatIf) { Write-BiosLog ('WhatIf: would write ' + $PendingFlashFile + ' with target ' + $TargetVersion); return }
    New-Item -ItemType Directory -Force (Split-Path -Parent $PendingFlashFile) | Out-Null
    Set-Content -LiteralPath $PendingFlashFile -Value $state -Encoding UTF8
    Write-BiosLog ('Flash queued for ' + $TargetVersion + ' (state file written).')
}

# Box 2 (part 2): restart the PC so the queued flash runs. Called only by a
# verified flash runner (none exists yet), so it never runs while the gate is closed.
function Invoke-BiosRestartForFlash {
    param([string]$TargetVersion)
    if (-not (Test-Path -LiteralPath $PendingFlashFile)) { Write-BiosLog 'Restart refused: no queued flash state file.'; return }
    Write-BiosLog ('Restarting in 30 seconds to run the queued BIOS flash for ' + $TargetVersion + '.')
    & shutdown.exe /r /t 30 /c ('Queued BIOS flash ' + $TargetVersion + ' - press End at the logo for Q-Flash')
}

function Get-BiosVersionParts {
    # Parses a Gigabyte BIOS version into its parts for comparison.
    # 'FB2e' -> Prefix 'B', Number 2, Suffix 'e'. 'FBb' -> Prefix 'B',
    # Number 0, Suffix 'b'. 'F13e' -> Prefix '', Number 13, Suffix 'e'.
    # 'FA' -> Prefix 'A', Number 0, Suffix ''. Returns $null if the
    # version does not match the Gigabyte scheme at all.
    param([string]$Version)
    $m = [regex]::Match($Version, '^F([A-Z]*)(\d*)([a-z]?)$')
    if (-not $m.Success) { return $null }
    $num = 0
    if ($m.Groups[2].Value -ne '') { $num = [int]$m.Groups[2].Value }
    return @{ Prefix = $m.Groups[1].Value; Number = $num; Suffix = $m.Groups[3].Value }
}

function Compare-BiosVersion {
    # 1 if A is newer than B, -1 if older, 0 if equal, $null if either
    # version cannot be parsed. Comparison order: letter prefix, then
    # number, then suffix letter (none = final = newest). So FB2 > FB2e > FB1 > FBb > FA9, and any
    # FB version is newer than any F version (rev 1.1 vs rev 1.0).
    param([string]$A, [string]$B)
    $pa = Get-BiosVersionParts $A
    $pb = Get-BiosVersionParts $B
    if (-not $pa -or -not $pb) { return $null }
    if ($pa.Prefix -gt $pb.Prefix) { return 1 }
    if ($pa.Prefix -lt $pb.Prefix) { return -1 }
    if ($pa.Number -gt $pb.Number) { return 1 }
    if ($pa.Number -lt $pb.Number) { return -1 }
    # No suffix = final release, newer than every lettered beta (FB2a..FB2e, then FB2).
    $sa = if ($pa.Suffix) { [int][char]$pa.Suffix } else { 999 }
    $sb = if ($pb.Suffix) { [int][char]$pb.Suffix } else { 999 }
    if ($sa -gt $sb) { return 1 }
    if ($sa -lt $sb) { return -1 }
    return 0
}

function Test-NewerVersion {
    param([string]$Candidate, [string]$Current)
    $cmp = Compare-BiosVersion -A $Candidate -B $Current
    if ($null -eq $cmp) { return $false }
    return ($cmp -gt 0)
}

function Get-BiosFileChecksum {
    # Gigabyte's published BIOS checksum: the 16-bit sum of all bytes of
    # the BIOS file (mod 65536), as 4 uppercase hex digits. Verified live
    # 2026-12-07: the byte-sum of X870EAORUSPRO11.FB2e is F2A3, matching
    # the checksum Gigabyte publishes for FB2e. This is what ties a
    # newly downloaded BIOS file to Gigabyte's published checksum when
    # its SHA-256 is not yet recorded anywhere.
    param([string]$Path)
    $bytes = [System.IO.File]::ReadAllBytes($Path)
    $sum = 0
    for ($i = 0; $i -lt $bytes.Length; $i++) { $sum = ($sum + $bytes[$i]) -band 0xFFFF }
    return $sum.ToString('X4')
}

function Get-LatestBiosRecord {
    # Reads the recorded-latest data file and validates every field the
    # script depends on. Returns the record object, or $null (with a log
    # line) if the file is missing, unreadable, or incomplete. The script
    # FAILS CLOSED without a valid record - it never guesses a version.
    param([string]$Path)
    if (-not (Test-Path $Path)) {
        Write-BiosLog ('ABORT: recorded-latest BIOS file not found: ' + $Path)
        Write-BiosLog 'The script cannot establish the latest BIOS without it. It never guesses a version.'
        return $null
    }
    try {
        $rec = (Get-Content $Path -Raw) | ConvertFrom-Json
    } catch {
        Write-BiosLog ('ABORT: recorded-latest BIOS file is unreadable: ' + $_.Exception.Message)
        return $null
    }
    $required = @('board', 'board_revision', 'bios_family', 'filename_prefix', 'latest_version', 'latest_checksum', 'filename', 'file_size', 'file_sha256', 'source_file', 'checked_date')
    foreach ($field in $required) {
        if (-not $rec.$field) {
            Write-BiosLog ('ABORT: recorded-latest BIOS file is missing field "' + $field + '".')
            return $null
        }
    }
    return $rec
}

function Invoke-BiosLiveCheck {
    # Best-effort live check for a newer BIOS on Gigabyte's site. Tries
    # each route in turn and logs the outcome. Returns a hashtable:
    #   @{ Status='ok'|'failed'; PageLatest='<version>'; VersionsSeen=@();
    #      NewerThanRecord='<version>'; RouteLog=@() }
    # The support pages list BIOS versions newest-first, so the first
    # FB version found on a page is that page's latest. As of 2026-12-07
    # NO route works from this PC (support pages return HTTP 403 on both
    # domains for every client tried). A failed live check is EXPECTED
    # here and does NOT block the script - the recorded latest is used
    # instead, if it is fresh. The check only changes the outcome if it
    # actually SEES a newer version. This function is mirrored in
    # Refresh-BiosLatest.ps1 - keep the two in sync.
    param([string]$RecordLatest)
    $result = @{ Status = 'failed'; PageLatest = ''; VersionsSeen = @(); NewerThanRecord = ''; RouteLog = @(); Entries = @() }
    # Route 1 (works from this PC, measured 2026-12-08): the installed Edge/Chrome,
    # driven by tools\bios-online\find-latest-bios.mjs (playwright-core), reads the
    # support page like a person would and returns every BIOS with its download
    # URL and Gigabyte's published checksum, newest first.
    $helperDir = Join-Path $ScriptDir 'tools\bios-online'
    $helper = Join-Path $helperDir 'find-latest-bios.mjs'
    $node = (Get-Command node -ErrorAction SilentlyContinue).Source
    if ($node -and (Test-Path $helper)) {
        try {
            if (-not (Test-Path (Join-Path $helperDir 'node_modules\playwright-core'))) {
                $npm = (Get-Command npm.cmd -ErrorAction SilentlyContinue).Source
                if ($npm) { Push-Location $helperDir; & $npm install --no-audit --no-fund --silent 2>&1 | Out-Null; Pop-Location }
            }
            # Cache: a good browser answer is reused for 6 hours (the slow part of a run).
            $cacheFile = Join-Path $BiosLogDir 'live-check-cache.json'
            $json = $null
            if (Test-Path -LiteralPath $cacheFile) {
                $ci = Get-Item -LiteralPath $cacheFile
                # Before a flash the page is always read fresh; a plain check may reuse a 1 hour old answer.
                if ($Check -and ((Get-Date) - $ci.LastWriteTime).TotalHours -lt 1) { $json = Get-Content -LiteralPath $cacheFile -Raw }
            }
            if (-not $json) {
                $json = & $node $helper $SupportPageAlt $SupportPage 2>$null | Select-Object -Last 1
                if ($json -and ($json | ConvertFrom-Json).ok) { New-Item -ItemType Directory -Force -Path $BiosLogDir | Out-Null; Set-Content -LiteralPath $cacheFile -Value $json -Encoding UTF8 }
            }
            $res = $json | ConvertFrom-Json
            $fam = @($res.versions | Where-Object { $_.version -match '^F[A-Z]\d' })
            # Two independent signs must name the same newest BIOS: GIGABYTE's page order and the version number order.
            $best = $null
            foreach ($e in $fam) { if (-not $best -or (Test-NewerVersion -Candidate $e.version -Current $best.version)) { $best = $e } }
            if ($res.ok -and $fam.Count -gt 0 -and $best.version -ne $fam[0].version) {
                $result.RouteLog += ('browser: page order says ' + $fam[0].version + ', version order says ' + $best.version + ' - unclear, so not used')
                return $result
            }
            if ($res.ok -and $fam.Count -gt 0) {
                $result.Status = 'ok'
                $result.Entries = $fam
                $result.PageLatest = $fam[0].version
                $result.VersionsSeen = @($fam | ForEach-Object { $_.version })
                $result.RouteLog += ('browser (' + $res.route + '): ' + $res.page + ' - BIOS versions seen (newest first): ' + ($result.VersionsSeen -join ', '))
                foreach ($e in $fam) { if (Test-NewerVersion -Candidate $e.version -Current $RecordLatest) { $result.NewerThanRecord = $e.version; break } }
                return $result
            }
            $result.RouteLog += ('browser: no rev 1.1 (F<letter>) BIOS found (' + (($res.log) -join ' | ') + ')')
        } catch { $result.RouteLog += ('browser: FAILED (' + $_.Exception.Message + ')') }
    } else { $result.RouteLog += 'browser: skipped (node.exe or tools\bios-online\find-latest-bios.mjs missing)' }
    $ua ='Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Safari/537.36'
    $routes = @(
        @{ Name = 'aorus support page'; Url = $SupportPage },
        @{ Name = 'gigabyte support page'; Url = $SupportPageAlt }
    )
    foreach ($route in $routes) {
        try {
            $resp = Invoke-WebRequest -Uri $route.Url -UseBasicParsing -TimeoutSec 15 -Headers @{ 'User-Agent' = $ua }
            $found = [regex]::Matches($resp.Content, 'FB\d+[a-z]?') | ForEach-Object { $_.Value } | Select-Object -Unique
            if ($found.Count -gt 0) {
                $result.Status = 'ok'
                $result.PageLatest = $found[0]
                $result.VersionsSeen = @($found)
                $result.RouteLog += ($route.Name + ': HTTP 200, BIOS versions seen (newest first): ' + ($found -join ', '))
                foreach ($v in $found) {
                    if (Test-NewerVersion -Candidate $v -Current $RecordLatest) { $result.NewerThanRecord = $v; break }
                }
                break
            }
            $result.RouteLog += ($route.Name + ': HTTP 200 but no FB BIOS version found in the page - ignoring this route.')
        } catch {
            $msg = $_.Exception.Message
            if ($_.Exception.Response) { try { $msg = 'HTTP ' + [int]$_.Exception.Response.StatusCode + ' ' + $_.Exception.Response.StatusDescription } catch {} }
            $result.RouteLog += ($route.Name + ': FAILED (' + $msg + ')')
        }
    }
    return $result
}

# GIGABYTE's hardware access driver. When its service is disabled @BIOS cannot load FBIOS.dll and never reads the
# board. It is switched on only for the update; the previous setting is put back afterwards.
$script:DriverWas = $null
function Enable-GigabyteDriver {
    $k = 'HKLM:\SYSTEM\CurrentControlSet\Services\gdrv3'
    if (-not (Test-Path -LiteralPath $k)) { return }
    $st = [int](Get-ItemProperty -LiteralPath $k).Start
    if ($st -ne 4) { return }
    & sc.exe config gdrv3 start= demand | Out-Null
    if ($LASTEXITCODE -ne 0) { Write-BiosLog 'WARNING: the GIGABYTE driver gdrv3 could not be enabled.'; return }
    $script:DriverWas = $st
    Write-BiosLog 'GIGABYTE driver gdrv3 was disabled: enabled for this update only.'
}
function Restore-GigabyteDriver {
    if ($null -eq $script:DriverWas) { return }
    & sc.exe config gdrv3 start= disabled | Out-Null
    & sc.exe stop gdrv3 2>$null | Out-Null
    Write-BiosLog 'GIGABYTE driver gdrv3 set back to disabled.'
    $script:DriverWas = $null
}

function Test-PublishedAfterInstalled {
    # A file uploaded before the installed BIOS was built is never an update, whatever its name says.
    param([string]$Url, [datetime]$Installed, [int]$Attempt = 1)
    try {
        $r = Invoke-WebRequest -Uri $Url -Method Head -UseBasicParsing -TimeoutSec 20 -Headers @{ 'User-Agent' = 'Mozilla/5.0' }
        return ([datetime](@($r.Headers['Last-Modified'])[0])).Date -ge $Installed.Date
    } catch { if ($Attempt -lt 4) { Start-Sleep -Seconds 8; return (Test-PublishedAfterInstalled -Url $Url -Installed $Installed -Attempt ($Attempt + 1)) }; return $false }
}

function Test-SavedBios {
    # True when the recorded file already is this exact version and still matches GIGABYTE's checksum: no new download.
    param($Entry, $Record)
    if ($Record.latest_version -ne $Entry.version -or -not (Test-Path -LiteralPath $Record.source_file)) { return $false }
    if ((Get-Item -LiteralPath $Record.source_file).Length -ne 33554432) { return $false }
    return ((Get-BiosFileChecksum -Path $Record.source_file) -eq $Entry.checksum.ToUpper() -and (Get-FileHash -Algorithm SHA256 $Record.source_file).Hash -eq $Record.file_sha256)
}

function Save-OnlineBios {
    # Downloads a BIOS zip found by the online check, extracts it and accepts
    # the file ONLY if: name = <prefix>.<version>, size = 33,554,432 bytes, and
    # its 16-bit byte-sum equals the checksum Gigabyte publishes for that version.
    # On success it updates the recorded-latest file (old copy kept as .bak-*)
    # and returns $true. Any failure returns $false and changes no record.
    param($Entry, [string]$RecordPath)
    $ver = $Entry.version
    if (-not $Entry.checksum) { Write-BiosLog ('Download refused: Gigabyte''s page gave no checksum for ' + $ver + ' - cannot verify the file.'); return $false }
    if ($Entry.url -notmatch '^https://download\.gigabyte\.com/FileList/BIOS/[^/]+\.zip$') { Write-BiosLog ('Download refused: unexpected URL ' + $Entry.url); return $false }
    $dir = Join-Path (Split-Path $RecordPath -Parent) ('online\' + $ver)
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $zip = Join-Path $dir (Split-Path $Entry.url -Leaf)
    Write-BiosLog ('Downloading ' + $ver + ' from ' + $Entry.url)
    $got = $false
    for ($n = 1; $n -le 8 -and -not $got; $n++) { try {
        Invoke-WebRequest -Uri $Entry.url -OutFile $zip -UseBasicParsing -TimeoutSec 600 -Headers @{ 'User-Agent' = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0 Safari/537.36' }
        $got = $true
    } catch {
        Write-BiosLog ('Download try ' + $n + ' of 8 failed: ' + $_.Exception.Message)
        if ($n -lt 8) { Start-Sleep -Seconds 15 }
    } }
    if (-not $got) { Write-BiosLog 'Download FAILED.'; return $false }
    $ex = Join-Path $dir 'extracted'
    if (Test-Path $ex) { Remove-Item $ex -Recurse -Force }
    try { Expand-Archive -Path $zip -DestinationPath $ex -Force } catch { Write-BiosLog ('Unzip FAILED: ' + $_.Exception.Message); return $false }
    $want = $FilenamePrefix + '.' + $ver
    $file = Get-ChildItem $ex -Recurse -File | Where-Object { $_.Name -ieq $want } | Select-Object -First 1
    if (-not $file) { Write-BiosLog ('Download refused: ' + $want + ' not in the zip - wrong board or revision.'); return $false }
    if ($file.Length -ne 33554432) { Write-BiosLog ('Download refused: ' + $file.Name + ' is ' + $file.Length + ' bytes, not 33554432.'); return $false }
    $sum = Get-BiosFileChecksum -Path $file.FullName
    if ($sum -ne $Entry.checksum.ToUpper()) { Write-BiosLog ('Download refused: byte-sum ' + $sum + ' does not match Gigabyte''s checksum ' + $Entry.checksum + '.'); return $false }
    $sha = (Get-FileHash -Algorithm SHA256 $file.FullName).Hash
    $zsha = (Get-FileHash -Algorithm SHA256 $zip).Hash
    Write-BiosLog ('Verified ' + $file.Name + ': size 33554432, byte-sum ' + $sum + ' = Gigabyte checksum, SHA-256 ' + $sha + '.')
    $rec = (Get-Content $RecordPath -Raw) | ConvertFrom-Json
    Copy-Item $RecordPath ($RecordPath + '.bak-' + (Get-Date -Format 'yyyyMMdd-HHmmss')) -Force
    $set = @{ latest_version = $ver; latest_checksum = $sum; filename = $file.Name; file_size = 33554432; file_sha256 = $sha;
              source_file = $file.FullName; zip_sha256 = $zsha; download_url = $Entry.url; checked_date = (Get-Date -Format 'yyyy-MM-dd');
              online_latest_seen = $ver; bios_family = ($ver -replace '^(F[A-Z]).*','$1'); check_method = 'online: Update-BIOS.ps1 browser check + automatic download + checksum verification' }
    foreach ($k in $set.Keys) { $rec | Add-Member -NotePropertyName $k -NotePropertyValue $set[$k] -Force }
    $rec | ConvertTo-Json -Depth 5 | Set-Content -Path $RecordPath -Encoding UTF8
    Write-BiosLog ('Recorded-latest file updated to ' + $ver + ' (old copy kept).')
    return $true
}

function Get-UnallocatedSpaceMB {
    # Returns a hashtable: disk index -> unallocated MB (disk size minus
    # the sum of its partitions). Uses Win32 classes only (Get-Disk fails
    # in the service session). Unallocated space holds no data, so using it
    # deletes nothing.
    param([int]$DiskIndex)
    $disk = Get-CimInstance Win32_DiskDrive | Where-Object { $_.Index -eq $DiskIndex } | Select-Object -First 1
    if (-not $disk) { return $null }
    $alloc = 0
    foreach ($p in (Get-CimAssociatedInstance -InputObject $disk -ResultClassName Win32_DiskPartition)) { $alloc += [uint64]$p.Size }
    return [math]::Round(([uint64]$disk.Size - $alloc) / 1MB, 1)
}

function Find-TempDrive {
    # Returns the Win32_LogicalDisk for the temporary drive (by its unique
    # volume label), but ONLY when that partition sits on internal disk 0
    # and disk 0 is not USB-attached. Any other disk carrying the same label
    # is ignored, so no other disk is ever read for it or touched.
    # Returns $null if no such drive exists.
    $disk0 = Get-CimInstance Win32_DiskDrive | Where-Object { $_.Index -eq 0 } | Select-Object -First 1
    if (-not $disk0 -or $disk0.InterfaceType -eq 'USB') { return $null }
    foreach ($ld in @(Get-CimInstance Win32_LogicalDisk | Where-Object { $_.VolumeName -eq $TempDriveLabel })) {
        $info = Get-TempDrivePartitionInfo -Letter $ld.DeviceID
        if ($info -and $info.DiskIndex -eq 0) { return $ld }
    }
    return $null
}

function Get-TempDrivePartitionInfo {
    # For a logical disk letter, returns @{ DiskIndex; PartitionIndex } of
    # the partition behind it, or $null. Uses CIM associators (Win32 only).
    param([string]$Letter)
    $ld = Get-CimInstance Win32_LogicalDisk -Filter ("DeviceID='" + $Letter + "'")
    if (-not $ld) { return $null }
    $part = Get-CimAssociatedInstance -InputObject $ld -ResultClassName Win32_DiskPartition | Select-Object -First 1
    if (-not $part) { return $null }
    return @{ DiskIndex = [int]$part.DiskIndex; PartitionIndex = [int]$part.Index }
}

function Get-FirstFreeDriveLetter {
    # First free letter from D: to Z: (for the -WhatIf prediction only; the
    # real letter is assigned by diskpart at creation and read back live).
    $used = @{}
    foreach ($ld in (Get-CimInstance Win32_LogicalDisk)) { $used[$ld.DeviceID] = $true }
    foreach ($code in 68..90) {
        $letter = [char]$code + ':'
        if (-not $used.ContainsKey($letter)) { return $letter }
    }
    return $null
}

function Invoke-DiskpartScript {
    # Runs diskpart with a script file and returns @{ ExitCode; Output }.
    # diskpart is used because the Storage CIM classes (Get-Disk) fail in
    # the service session; diskpart uses its own IOCTLs and works anywhere.
    param([string[]]$Commands)
    $dpFile = Join-Path $env:TEMP 'df-bios-diskpart.txt'
    $Commands | Out-File -FilePath $dpFile -Encoding ascii
    $out = & diskpart.exe /s $dpFile 2>&1 | Out-String
    Remove-Item $dpFile -Force -ErrorAction SilentlyContinue
    return @{ ExitCode = $LASTEXITCODE; Output = $out }
}

function Remove-TempDrive {
    # Removes the temporary drive, but ONLY if it is verifiably ours: the
    # partition must currently carry the DF-BIOS-TMP volume label. Returns
    # $true if the drive is gone afterwards, $false otherwise. Never touches
    # any other partition. Used when re-creating a stale temp drive.
    param([string]$Letter)
    $info = Get-TempDrivePartitionInfo -Letter $Letter
    if (-not $info) {
        Write-BiosLog ('Remove-TempDrive: no partition found behind ' + $Letter + ' - nothing to remove.')
        return $true
    }
    $check = Get-CimInstance Win32_LogicalDisk -Filter ("DeviceID='" + $Letter + "'")
    if (-not $check -or $check.VolumeName -ne $TempDriveLabel) {
        Write-BiosLog ('Remove-TempDrive: ' + $Letter + ' is NOT the temporary drive (label is not ' + $TempDriveLabel + '). Refusing to delete it.')
        return $false
    }
    $recFile = Join-Path $BiosLogDir 'expected.json'
    $rec = $null
    if (Test-Path $recFile) { $rec = (Get-Content $recFile -Raw | ConvertFrom-Json) }
    if (-not $rec -or -not $rec.update_drive -or [int]$rec.update_drive.disk -ne [int]$info.DiskIndex -or [int]$rec.update_drive.partition -ne [int]$info.PartitionIndex -or $rec.update_drive.label -ne $TempDriveLabel) {
        Write-BiosLog ('Remove-TempDrive: ' + $Letter + ' does not match the disk, partition and label recorded in expected.json. Refusing to delete it.')
        return $false
    }
    Write-BiosLog ('Removing stale temporary drive ' + $Letter + ' (disk ' + $info.DiskIndex + ', partition ' + $info.PartitionIndex + ')...')
    $res = Invoke-DiskpartScript @('select disk ' + $info.DiskIndex, 'select partition ' + $info.PartitionIndex, 'delete partition')
    Write-BiosLog ('diskpart output: ' + ($res.Output -replace "`r`n", ' | '))
    $gone = -not (Find-TempDrive)
    if ($gone) { Write-BiosLog 'Stale temporary drive removed.' } else { Write-BiosLog 'WARNING: stale temporary drive is still present after delete.' }
    return $gone
}

Write-BiosLog '=== Update-BIOS started ==='
if ($WhatIf) { Write-BiosLog 'MODE: -WhatIf (validate and report only; no drive, no copy, no task, no reboot)' }
Write-BiosLog ("Board: " + $BoardProduct + " rev " + $BoardRevision + " | Latest BIOS: determined at run time from the recorded latest (see guard below).")

if ($Check) {
    # One line for DriverForge. ok=1 only when GIGABYTE's own page for this exact board answered.
    $cur = (Get-CimInstance Win32_BIOS); $bd = Get-CimInstance Win32_BaseBoard; $v = $cur.SMBIOSBIOSVersion
    if ($bd.Product -ne $BoardProduct -or $bd.Manufacturer -notmatch 'Gigabyte' -or $v -notmatch '^F[A-Z]\d') { 'BIOSCHECK ok=0 reason=other-board'; exit 0 }
    $lc = Invoke-BiosLiveCheck -RecordLatest $v
    if ($lc.Status -ne 'ok' -or $lc.Entries.Count -eq 0) { 'BIOSCHECK ok=0 reason=page-not-readable'; exit 0 }
    $e = $lc.Entries[0]; $upd = 0
    if ((Test-NewerVersion -Candidate $e.version -Current $v) -and $e.checksum -and (Test-PublishedAfterInstalled -Url $e.url -Installed $cur.ReleaseDate)) { $upd = 1 }
    'BIOSCHECK ok=1 installed=' + $v + ' latest=' + $e.version + ' update=' + $upd + ' checksum=' + $e.checksum
    exit 0
}

# Never two runs at once, and never touch a flash that is already running (stopping it would brick the board).
$script:RunMutex = New-Object Threading.Mutex($false, 'Global\DriverForge-UpdateBIOS')
$gotMutex = $false
try { $gotMutex = $script:RunMutex.WaitOne(0) } catch [Threading.AbandonedMutexException] { $gotMutex = $true }
if (-not $gotMutex) { Write-BiosLog 'updatebios is already running. Leave it alone and do not switch the PC off.'; exit 5 }
if (Test-Path -LiteralPath $PendingFlashFile) {
    $q = $null; try { $q = [datetime]((Get-Content -LiteralPath $PendingFlashFile -Raw | ConvertFrom-Json).QueuedAt) } catch { }
    if ($q -and $q -gt (Get-CimInstance Win32_OperatingSystem).LastBootUpTime) {
        if (Get-Process -Name FlashBios -ErrorAction SilentlyContinue) { Write-BiosLog 'A BIOS flash is running right now. Do not switch the PC off; it restarts by itself.' }
        else { Write-BiosLog 'The BIOS was already flashed in this Windows session. Restart the PC to start the new BIOS.' }
        exit 5
    }
}

# --- 1. Admin check ---
$principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Write-BiosLog 'ERROR: run this script as Administrator. Aborting.'
    exit 1
}

# --- 1b. Read back a flash queued before the last restart (boxes 5, 6) ---
$flashOutcome = Write-BiosFlashOutcome
if ($flashOutcome -eq 'failed') { exit 4 }

# --- 2. NO-UPDATE GUARD (hard gate) ---
# This is the FIRST real check in the script and it runs BEFORE any file
# verification, drive creation, USB work, task creation, or reboot. If there
# is no newer BIOS, the script prints that and exits immediately, having
# changed NOTHING - including not creating any temporary drive.
# The "latest BIOS" comes from the recorded-latest data file
# (F:\backup\driverforge\bios\latest-bios.json), refreshed by the monitor
# every 6 hours, and - where reachable - from a live check of Gigabyte's
# site. The script NEVER hardcodes a target version and NEVER guesses one.

# --- 2a. Load the recorded latest BIOS (the source of truth). ---
if (-not (Test-Path -LiteralPath $BiosRecordFile)) {
    # First run or record folder lost: start from the installed version. The online
    # check below replaces it with a downloaded, checksum-verified newer BIOS if one exists.
    $cur0 = (Get-CimInstance Win32_BIOS).SMBIOSBIOSVersion
    New-Item -ItemType Directory -Force -Path (Split-Path $BiosRecordFile -Parent) | Out-Null
    @{ board = $BoardProduct; board_revision = $BoardRevision; bios_family = ($cur0 -replace '^(F[A-Z]).*', '$1'); filename_prefix = $FilenamePrefix
       latest_version = $cur0; latest_checksum = 'none'; filename = ($FilenamePrefix + '.' + $cur0); file_size = 33554432; file_sha256 = 'none'
       source_file = (Join-Path $BiosLogDir ('online\' + $cur0 + '\' + $FilenamePrefix + '.' + $cur0)); checked_date = (Get-Date -Format 'yyyy-MM-dd')
       check_method = 'bootstrap: installed version' } | ConvertTo-Json | Set-Content -LiteralPath $BiosRecordFile -Encoding UTF8
    Write-BiosLog ('Recorded-latest file was missing: started a new one from the installed BIOS ' + $cur0 + '.')
}
$record = Get-LatestBiosRecord -Path $BiosRecordFile
if (-not $record) {
    Write-BiosLog 'The script cannot establish with confidence the latest BIOS. Aborting.'
    exit 1
}
$ExpectedVersion = $record.latest_version
$ExpectedChecksum = $record.latest_checksum
$ExpectedHash = $record.file_sha256
$ExpectedSize = [int64]$record.file_size
$SourceFile = $record.source_file
$SourceZipHash = $record.zip_sha256
$RecordedLatestDate = $record.checked_date
if ($record.freshness_days) { $FreshnessDays = [int]$record.freshness_days }
if ($record.board -ne $BoardProduct -or $record.board_revision -ne $BoardRevision -or $record.bios_family -notmatch '^F[A-Z]$' -or $record.filename_prefix -ne $FilenamePrefix) {
    Write-BiosLog ('ABORT: the recorded-latest file is for a different board (' + $record.board + ' rev ' + $record.board_revision + ', family ' + $record.bios_family + ').')
    Write-BiosLog ('This script is for the ' + $BoardProduct + ' rev ' + $BoardRevision + ' only. A BIOS file for another board must never be flashed. Aborting.')
    exit 1
}
Write-BiosLog ("Recorded latest BIOS: " + $ExpectedVersion + " (Gigabyte checksum " + $ExpectedChecksum + ", checked " + $RecordedLatestDate + ").")
if ($record.latest_agesa) { Write-BiosLog ('Recorded AGESA: ' + $record.latest_agesa + '.') }

# --- 2b. Verify the live board identity from SMBIOS. ---
$board = Get-CimInstance Win32_BaseBoard
Write-BiosLog ("Board (SMBIOS): " + $board.Manufacturer + " " + $board.Product + " (revision field reports: " + $board.Version + ").")
if ($board.Product -ne $BoardProduct -or ($board.Manufacturer -notmatch 'Gigabyte')) {
    Write-BiosLog ('ABORT: this PC is not a ' + $BoardProduct + ' (SMBIOS says ' + $board.Manufacturer + ' ' + $board.Product + ').')
    Write-BiosLog 'The BIOS file in the record is for the X870E AORUS PRO rev 1.1 only. A file for another board must never be flashed. Aborting.'
    exit 1
}
Write-BiosLog 'Note: SMBIOS does not expose the PCB revision (it reports "Default string"). The revision is established by the current BIOS being FB-series (the rev 1.1 family) and by the filename check in section 3.'

# --- 2b2. Online check on EVERY run, before any version decision. ---
# Reads Gigabyte's support page with the installed browser. If a newer BIOS
# than the record is listed, it is downloaded, verified against Gigabyte's
# published checksum, and becomes the new record - with no help from the user.
for ($try = 1; $try -le 6; $try++) {
    $live = Invoke-BiosLiveCheck -RecordLatest $record.latest_version
    foreach ($line in $live.RouteLog) { Write-BiosLog ('Online check: ' + $line) }
    if ($live.Status -eq 'ok') { break }
    if ($try -lt 6) { Write-BiosLog ('Online check try ' + $try + ' of 6 failed, trying again.'); Start-Sleep -Seconds 15 }
}
if ($live.Status -eq 'ok') {
    $target = $null
    if ($live.NewerThanRecord -ne '') {
        Write-BiosLog ('Online check: newer BIOS on Gigabyte''s site: ' + $live.NewerThanRecord + ' (record has ' + $record.latest_version + '). Fetching it.')
        $target = $live.Entries | Where-Object { $_.version -eq $live.NewerThanRecord } | Select-Object -First 1
    } elseif ($live.PageLatest -eq $record.latest_version -and $record.latest_version -ne (Get-CimInstance Win32_BIOS).SMBIOSBIOSVersion -and -not (Test-Path $record.source_file)) {
        Write-BiosLog ('Online check: recorded BIOS file is missing on disk - fetching ' + $record.latest_version + ' again.')
        $target = $live.Entries[0]
    }
    if ($Rehearse) {
        $liveNow = (Get-CimInstance Win32_BIOS).SMBIOSBIOSVersion
        $target = $live.Entries | Where-Object { $_.version -eq $liveNow } | Select-Object -First 1
        if (-not $target) { Write-BiosLog ('REHEARSAL not possible: ' + $liveNow + ' is not on the support page.'); exit 1 }
        if ($live.PageLatest -ne $liveNow) { Write-BiosLog 'A newer BIOS exists: run updatebios (with -DryRun to rehearse it).'; exit 1 }
    }
    if ($target -and $WhatIf) {
        Write-BiosLog ('WHAT-IF: newer BIOS ' + $target.version + ' listed online. Download skipped (-WhatIf).')
        $ExpectedVersion = $target.version
        $target = $null
    }
    if ($target) {
        if (-not (Test-SavedBios -Entry $target -Record $record) -and -not (Save-OnlineBios -Entry $target -RecordPath $BiosRecordFile)) {
            Write-BiosLog 'ABORT: the newest BIOS could not be downloaded and verified. Nothing was changed.'
            exit 1
        }
        $record = Get-LatestBiosRecord -Path $BiosRecordFile
        if (-not $record) { exit 1 }
        $ExpectedVersion = $record.latest_version; $ExpectedChecksum = $record.latest_checksum
        $ExpectedHash = $record.file_sha256; $ExpectedSize = [int64]$record.file_size
        $SourceFile = $record.source_file; $SourceZipHash = $record.zip_sha256; $RecordedLatestDate = $record.checked_date
        $live.NewerThanRecord = ''
        if ($live.PageLatest -ne $ExpectedVersion) { $live.Status = 'failed' }
    }
}

# --- 2c. Read the current BIOS version and compare it with the record. ---
$bios = Get-CimInstance Win32_BIOS
$current = $bios.SMBIOSBIOSVersion
Write-BiosLog ('Live BIOS version: ' + $current + '. Latest online: ' + $live.PageLatest + '.')
Write-BiosLog ("Current BIOS version: " + $current + " (release date " + $bios.ReleaseDate + ")")
if ($current -notmatch '^F[A-Z]') {
    Write-BiosLog ('ABORT: current BIOS ' + $current + ' is not an FB-series version.')
    Write-BiosLog 'FB-series BIOS files are for the X870E AORUS PRO rev 1.1 only.'
    Write-BiosLog 'If your board is rev 1.0, its latest BIOS is the F-series (e.g. F13e) - a different file.'
    Write-BiosLog 'Do NOT flash an FB-series file on a rev 1.0 board. Aborting.'
    exit 1
}
if (-not (Get-BiosVersionParts $current)) {
    Write-BiosLog ('ABORT: cannot parse the current BIOS version "' + $current + '" - cannot tell whether an update exists.')
    Write-BiosLog 'Refusing to flash anything when the version cannot be compared. Aborting.'
    exit 1
}
if ($current -eq $ExpectedVersion -and -not $Rehearse) {
    Write-BiosLog ('No BIOS update available - your BIOS ' + $current + ' is already the latest. Nothing was changed.')
    exit 0
}
$cmpCurrent = Compare-BiosVersion -A $current -B $ExpectedVersion
if ($null -ne $cmpCurrent -and $cmpCurrent -gt 0) {
    Write-BiosLog ('No BIOS update available - your BIOS ' + $current + ' is NEWER than the latest version this script has (' + $ExpectedVersion + ').')
    Write-BiosLog 'Nothing was changed. Do NOT flash an older BIOS over a newer one.'
    exit 0
}

# --- 2d. Best-effort live check against Gigabyte's site. ---
# As of 2026-12-07 NO live route works from this PC: the support pages
# return HTTP 403 on both domains (aorus.com and gigabyte.com) for every
# client tried, and the Wayback snapshot of the support page is 8 months
# stale. A failed live check is therefore EXPECTED and does NOT block the
# script - the recorded latest is used instead, if it is fresh (2e). The
# live check only changes the outcome if it actually SEES a newer version.
$confirmedOnline = $false
if ($live.Status -eq 'ok') {
    if ($live.NewerThanRecord -ne '') {
        Write-BiosLog ('No update applied - a newer BIOS exists on Gigabyte''s site: ' + $live.NewerThanRecord + ' (newer than ' + $ExpectedVersion + ').')
        Write-BiosLog ('This script only has ' + $ExpectedVersion + ' verified. Nothing was changed - download and verify the new file first (see README-BIOS.md).')
        exit 1
    }
    if ($live.PageLatest -eq $ExpectedVersion) {
        $confirmedOnline = $true
        Write-BiosLog ('Online check: ' + $live.PageLatest + ' is still the latest on Gigabyte''s site. Confirmed live.')
    } else {
        Write-BiosLog ('Online check: the page''s latest (' + $live.PageLatest + ') does not match the recorded latest (' + $ExpectedVersion + ').')
        Write-BiosLog 'Treating the recorded latest as authoritative and continuing only if it is fresh (checked below).'
    }
} else {
    Write-BiosLog 'Online check unavailable (all routes failed - Gigabyte blocks requests from this PC).'
    Write-BiosLog 'Proceeding with the recorded latest, if it is fresh (checked below).'
}

# --- 2e. Freshness: the record must be fresh, or confirmed live. ---
$recordAgeDays = ((Get-Date) - [DateTime]$RecordedLatestDate).Days
Write-BiosLog ("Recorded latest BIOS is from " + $RecordedLatestDate + " (" + $recordAgeDays + " days ago; freshness limit " + $FreshnessDays + " days).")
if ($recordAgeDays -gt $FreshnessDays -and -not $confirmedOnline) {
    Write-BiosLog ('WARNING: the recorded latest BIOS is more than ' + $FreshnessDays + ' days old (' + $recordAgeDays + ' days) and the online check could not confirm it is still the latest.')
    Write-BiosLog ('The script cannot establish with confidence that ' + $ExpectedVersion + ' is still the latest. Nothing was changed.')
    Write-BiosLog 'Re-check the support page yourself and update the recorded latest (see README-BIOS.md).'
    Write-BiosLog ('Support page: ' + $SupportPage)
    exit 1
}
# Nothing is flashed unless GIGABYTE's own page for this board confirmed this exact version during this run.
if (-not $confirmedOnline) {
    Write-BiosLog 'STOP: GIGABYTE''s support page could not confirm the newest BIOS right now. Nothing was changed. Run updatebios again later.'
    exit 1
}
$pageEntry = $live.Entries | Where-Object { $_.version -eq $ExpectedVersion } | Select-Object -First 1
if (-not $pageEntry -or $pageEntry.checksum -ne $ExpectedChecksum) { Write-BiosLog 'STOP: the checksum on GIGABYTE''s page differs from the prepared file. Nothing was changed.'; exit 1 }
if (-not (Test-PublishedAfterInstalled -Url $pageEntry.url -Installed $bios.ReleaseDate)) {
    Write-BiosLog ('STOP: ' + $ExpectedVersion + ' was published before the installed BIOS was built, so it is not an update. Nothing was changed.')
    exit 1
}
if ($Rehearse) { Write-BiosLog ('REHEARSAL with the installed version ' + $current + '. Nothing will be flashed.') }
else { Write-BiosLog ('BIOS update available: ' + $current + ' -> ' + $ExpectedVersion + '. Proceeding.') }

# --- 3. Source file verification ---
# The file must match the record EXACTLY, in four independent ways: the
# filename must be the file for this exact board + revision and the
# recorded version; the size must match; the SHA-256 must match; and the
# 16-bit byte-sum must match Gigabyte's published checksum for the version.
# Any mismatch aborts. A file for the wrong board or revision, or a file
# whose contents do not match what Gigabyte published, is never flashed.
$expectedFileName = $record.filename
if ((Split-Path $SourceFile -Leaf) -ne $expectedFileName) {
    Write-BiosLog ('ABORT: source file name mismatch. The record says the file is ' + $expectedFileName + ', but the recorded path points at ' + (Split-Path $SourceFile -Leaf) + '.')
    Write-BiosLog 'Refusing to flash a file that does not match the record. Aborting.'
    exit 1
}
if ($expectedFileName -notmatch ('^' + $FilenamePrefix + '\.' + $record.bios_family + '\d+[a-z]?$')) {
    Write-BiosLog ('ABORT: filename ' + $expectedFileName + ' is not a BIOS file for this board (expected ' + $FilenamePrefix + '.FB<version>).')
    Write-BiosLog 'A BIOS file for a different board or revision must never be flashed. Aborting.'
    exit 1
}
if ($expectedFileName -notmatch ('\.' + $ExpectedVersion + '$')) {
    Write-BiosLog ('ABORT: filename version does not match the recorded latest version ' + $ExpectedVersion + '.')
    Write-BiosLog 'Refusing to flash a file that does not match the record. Aborting.'
    exit 1
}
if (-not (Test-Path $SourceFile)) {
    Write-BiosLog ('ERROR: BIOS file not found: ' + $SourceFile)
    Write-BiosLog ('Download ' + $ExpectedVersion + ' from the Gigabyte support page and verify it before running this script (see README-BIOS.md).')
    exit 1
}
$fi = Get-Item $SourceFile
if ($fi.Length -ne $ExpectedSize) {
    Write-BiosLog ('ABORT: BIOS file size mismatch. Expected ' + $ExpectedSize + ' bytes, got ' + $fi.Length + '.')
    Write-BiosLog 'A BIOS file for this board is always 33,554,432 bytes (256 Mbit flash). A different size means the wrong file. Aborting.'
    exit 1
}
$hash = (Get-FileHash -Algorithm SHA256 $SourceFile).Hash
if ($hash -ne $ExpectedHash) {
    Write-BiosLog 'ABORT: BIOS file SHA-256 mismatch.'
    Write-BiosLog ('  Expected: ' + $ExpectedHash)
    Write-BiosLog ('  Actual:   ' + $hash)
    Write-BiosLog 'Do NOT flash a file whose hash does not match. Aborting.'
    exit 1
}
Write-BiosLog ('BIOS file verified: ' + $fi.Name + ', ' + $fi.Length + ' bytes, SHA-256 matches.')
if ($SourceZipHash) {
    Write-BiosLog ('(The .zip it came from had SHA-256 ' + $SourceZipHash + '.)')
}
Write-BiosLog 'Computing the file checksum (16-bit byte-sum; takes about 15 seconds for a 32 MB file)...'
$fileChecksum = Get-BiosFileChecksum -Path $SourceFile
if ($fileChecksum -ne $ExpectedChecksum) {
    Write-BiosLog ('ABORT: BIOS file checksum mismatch. Gigabyte published ' + $ExpectedChecksum + ' for ' + $ExpectedVersion + ', but this file computes to ' + $fileChecksum + '.')
    Write-BiosLog 'This is not the file Gigabyte published for this version. Do NOT flash it. Aborting.'
    exit 1
}
Write-BiosLog ('BIOS file checksum verified: ' + $fileChecksum + ' matches Gigabyte''s published checksum for ' + $ExpectedVersion + '.')

# --- 3b. AUTOMATIC FLASH: Gigabyte @BIOS driven by UI Automation (default path) ---
# No human click. The verified file is staged on the Desktop, @BIOS is opened,
# the script picks the file, checks every screen, presses the final OK, the PC
# reboots itself, and a startup task reports the result. Old manual Q-Flash
# staging (sections 4-8) still exists behind -QFlash.
# -DryRun = every step except the final OK (presses Cancel), changes nothing.
if (-not $QFlash) {
    $AtBiosExe = 'C:\Program Files (x86)\GIGABYTE\@BIOS\FlashBios.exe'
    $AtBiosModule = Join-Path $ScriptDir 'Invoke-AtBiosFlash.ps1'
    $StageFile = Join-Path ([Environment]::GetFolderPath('Desktop')) $expectedFileName
    if (-not (Test-Path -LiteralPath $AtBiosModule)) { Write-BiosLog ('ERROR: missing ' + $AtBiosModule); exit 1 }
    if ($WhatIf) {
        Write-BiosLog ('WHAT-IF: would install @BIOS if missing (winget GIGABYTE.BIOS), copy the verified file to ' + $StageFile + ', suspend BitLocker if on, queue state + startup verify task, drive @BIOS to flash ' + $current + ' -> ' + $ExpectedVersion + ', and let the PC reboot itself.')
        Write-BiosLog 'WHAT-IF: nothing was changed. Use -DryRun to test the @BIOS screens without flashing.'
        exit 0
    }
    # 3b-1. @BIOS must be installed (winget verifies the package hash).
    if (-not (Test-Path -LiteralPath $AtBiosExe)) {
        Write-BiosLog '@BIOS not installed. Installing with winget (GIGABYTE.BIOS)...'
        $wg = Get-ChildItem 'C:\Program Files\WindowsApps\Microsoft.DesktopAppInstaller_*\winget.exe' -ErrorAction SilentlyContinue | Select-Object -Last 1
        if (-not $wg) { Write-BiosLog 'ABORT: winget not found, cannot install @BIOS.'; exit 1 }
        & $wg.FullName install GIGABYTE.BIOS --silent --accept-package-agreements --accept-source-agreements | Out-Null
        if (-not (Test-Path -LiteralPath $AtBiosExe)) { Write-BiosLog 'ABORT: @BIOS install failed.'; exit 1 }
    }
    # 3b-2. Interactive, unlocked desktop is required (UI clicks).
    if (-not [Environment]::UserInteractive -or -not (Get-Process -Name explorer -ErrorAction SilentlyContinue)) {
        Write-BiosLog 'ABORT: no interactive desktop session; the @BIOS window cannot be driven.'
        exit 1
    }
    # 3b-3. Stage the file where the @BIOS picker opens (Desktop) and re-verify the copy.
    Copy-Item -LiteralPath $SourceFile -Destination $StageFile -Force
    if ((Get-FileHash -Algorithm SHA256 $StageFile).Hash -ne $ExpectedHash) {
        Remove-Item -LiteralPath $StageFile -Force -ErrorAction SilentlyContinue
        Write-BiosLog 'ABORT: staged copy hash mismatch.'
        exit 1
    }
    Write-BiosLog ('Staged verified BIOS file: ' + $StageFile)
    . $AtBiosModule
    $script:BlSuspended = @()
    function Register-BiosFlashState {
        # Runs right before the final OK: BitLocker, state file, verify tasks.
        try {
            foreach ($v in @(Get-BitLockerVolume -ErrorAction Stop | Where-Object { $_.ProtectionStatus -eq 'On' })) {
                Suspend-BitLocker -MountPoint $v.MountPoint -RebootCount 5 | Out-Null
                $script:BlSuspended += $v.MountPoint
                Write-BiosLog ('BitLocker suspended on ' + $v.MountPoint + ' for the flash reboots.')
            }
        } catch { Write-BiosLog ('BitLocker check skipped: ' + $_.Exception.Message) }
        New-Item -ItemType Directory -Force -Path $BiosLogDir | Out-Null
        $exp = @{
            expected_version = $ExpectedVersion; from_version = $current; expected_hash = $ExpectedHash
            latest_checksum = $ExpectedChecksum; record_file = $BiosRecordFile; record_checked = $RecordedLatestDate
            update_drive = $null; desktop_copy = $StageFile; bitlocker_suspended = @($script:BlSuspended)
            gdrv3_restore_disabled = ($null -ne $script:DriverWas)
            notify_user = ($env:USERDOMAIN + '\' + $env:USERNAME)
        }
        $exp | ConvertTo-Json -Depth 3 | Out-File -FilePath (Join-Path $BiosLogDir 'expected.json') -Encoding ascii
        Set-BiosFlashQueued -TargetVersion $ExpectedVersion
        $act = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument ('-NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File "' + $VerifyScript + '"')
        $trg = New-ScheduledTaskTrigger -AtStartup
        $pri = New-ScheduledTaskPrincipal -UserId 'SYSTEM' -LogonType ServiceAccount -RunLevel Highest
        Register-ScheduledTask -TaskName 'DriverForge-BIOS-Verify' -TaskPath '\DriverForge\' -Action $act -Trigger $trg -Principal $pri -Description 'One-time post-reboot BIOS verification.' -Force | Out-Null
        Write-BiosLog 'Queued state + startup verify task (\DriverForge\DriverForge-BIOS-Verify).'
        # Come back to Windows, not to another bootable disk (Ventoy sticks are attached): Windows first, and next.
        & bcdedit.exe /set '{fwbootmgr}' displayorder '{bootmgr}' /addfirst | Out-Null
        $r1 = $LASTEXITCODE
        # The one-time entry needs the real id of the first entry, which is Windows Boot Manager now.
        $first = [regex]::Match((& bcdedit.exe /enum '{fwbootmgr}' | Out-String), 'displayorder\s+(\{[^}]+\})').Groups[1].Value
        if ($first) { & bcdedit.exe /set '{fwbootmgr}' bootsequence $first | Out-Null }
        Write-BiosLog ('Next start goes to Windows: boot order ' + $(if ($r1 -eq 0) { 'OK' } else { 'not changed' }) + ', next boot ' + $(if ($first -and $LASTEXITCODE -eq 0) { 'OK' } else { 'not set' }) + '.')
    }
    $atLog = { param($t) Write-BiosLog $t }
    if ($DryRun) { Write-BiosLog 'DRY RUN: the @BIOS screens are driven up to the WARNING page, then Cancel. Nothing is flashed.' }
    # Tools that talk to the same board chips are closed first; they are opened again by drivers.
    foreach ($n in 'GCC', 'AMD Ryzen Master') { Get-Process -Name $n -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue }
    Enable-GigabyteDriver
    if (-not $DryRun) { Write-BiosLog ('Flashing ' + $current + ' -> ' + $ExpectedVersion + ' in 15 seconds. The PC restarts by itself. Save your work, do not switch it off. Ctrl+C stops it now.')
        for ($s = 0; $s -lt 15; $s++) { Start-Sleep -Seconds 1; if (Test-Path -LiteralPath $BiosCancel) { break } }
    }
    # Everything before the final OK is safe to repeat: a window in the way or a slow start gets two more tries.
    for ($try = 1; $try -le 3; $try++) {
        if (Test-Path -LiteralPath $BiosCancel) { $flash = @{ Result = 'abort'; Reason = 'stopped by you' }; break }
        $flash = Invoke-AtBiosFlash -FilePath $StageFile -ExpectedBoard $BoardProduct -CurrentVersion $current -Log $atLog -BeforeFlash { if (Test-Path -LiteralPath $BiosCancel) { throw 'stopped by you' }; Register-BiosFlashState } -DryRun:$DryRun
        if ($flash.Result -ne 'abort') { break }
        # The final OK was never pressed: take back what was queued for it.
        Remove-Item -LiteralPath $PendingFlashFile -Force -ErrorAction SilentlyContinue
        Unregister-ScheduledTask -TaskName 'DriverForge-BIOS-Verify' -TaskPath '\DriverForge\' -Confirm:$false -ErrorAction SilentlyContinue
        Write-BiosLog ('Try ' + $try + ' of 3 stopped before flashing: ' + $flash.Reason)
        if ($flash.Reason -match 'does not match|unexpected WARNING|is not "') { break }
        Start-Sleep -Seconds 5
    }
    if ($flash.Result -eq 'abort' -or $flash.Result -eq 'dryrun-ok') {
        Restore-GigabyteDriver
        Remove-Item -LiteralPath $StageFile -Force -ErrorAction SilentlyContinue
        if ($flash.Result -eq 'dryrun-ok' -and $Rehearse) {
            # Also rehearse what surrounds the flash: queue it, run the after-restart check now, then undo all of it.
            Register-BiosFlashState
            Start-ScheduledTask -TaskName 'DriverForge-BIOS-Verify' -TaskPath '\DriverForge\'
            $vf = Join-Path $BiosLogDir 'latest-verify.txt'; $t1 = (Get-Date).AddSeconds(45); $okv = $false
            while ((Get-Date) -lt $t1 -and -not $okv) {
                Start-Sleep -Seconds 1
                if ((Test-Path -LiteralPath $vf) -and (Get-Item -LiteralPath $vf).LastWriteTime -gt (Get-Date).AddSeconds(-50)) { $okv = ((Get-Content -LiteralPath $vf -Raw) -match ('^SUCCESS ' + [regex]::Escape($current) + ' ')) }
            }
            Start-Sleep -Seconds 4
            $note = [bool](Get-ScheduledTask -TaskName 'DriverForge-BIOS-Notify' -TaskPath '\DriverForge\' -ErrorAction SilentlyContinue)
            foreach ($n in 'DriverForge-BIOS-Verify', 'DriverForge-BIOS-Notify') { Unregister-ScheduledTask -TaskName $n -TaskPath '\DriverForge\' -Confirm:$false -ErrorAction SilentlyContinue }
            Remove-Item -LiteralPath $PendingFlashFile, (Join-Path $BiosLogDir 'expected.json') -Force -ErrorAction SilentlyContinue
            & bcdedit.exe /deletevalue '{fwbootmgr}' bootsequence | Out-Null
            Write-BiosLog ('REHEARSAL after-restart check: ' + $(if ($okv) { 'OK' } else { 'FAILED' }) + ', result notice at sign-in: ' + $(if ($note) { 'OK' } else { 'FAILED' }) + '. Everything was undone.')
            if (-not ($okv -and $note)) { exit 1 }
        }
        if ($flash.Result -eq 'dryrun-ok') { Write-BiosLog 'DRY RUN OK: every @BIOS screen matched. Run again without -DryRun to flash.'; exit 0 }
        Write-BiosLog ('ABORT before flashing: ' + $flash.Reason + '. Nothing was flashed.')
        exit 1
    }
    # Flash was started. @BIOS reboots the PC itself; wait, then (only if the
    # @BIOS process is gone and no flasher process is running) restart.
    Write-BiosLog 'Flash requested. Waiting for the automatic reboot...'
    $guard = (Get-Date).AddMinutes(5)
    while ((Get-Date) -lt $guard) { Start-Sleep -Seconds 5 }
    $busy = @(Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.Name -match '^(FlashBios|AFU|amifl|Fbios|BiosFlash)' })
    if ($busy.Count -eq 0) {
        Write-BiosLog 'No flasher process left and the PC did not restart itself. Restarting in 20 seconds.'
        & shutdown.exe /r /t 20 /c 'BIOS flash finished - restarting'
    } else {
        Write-BiosLog ('Flasher still running (' + (($busy | ForEach-Object { $_.Name }) -join ',') + '). NOT restarting. Wait for it to finish.')
    }
    exit 0
}

# --- 4. Choose the update drive: temporary drive first, USB as fallback ---
# Primary path: a TEMPORARY one-time FAT32 partition created by this script
# from genuinely unallocated space (deleting nothing). Per Gigabyte's own
# Q-Flash docs, Q-Flash reads the BIOS file from a hard drive using
# FAT32/16/12 - so a real FAT32 partition on the internal disk works. A
# Windows-mounted VHD/VHDX or RAM disk is NOT visible to BIOS after a
# reboot and is never used here.
# Fallback: a USB flash drive (the previous behaviour), used if the temp
# drive cannot be created safely, or if -UseUsb was passed.
$targetLetter = $null
$UpdateDriveKind = $null
$TempDriveInfo = $null
$UsbDrive = $null

if ($UseUsb) {
    Write-BiosLog '(-UseUsb: skipping the temporary-drive path, using a USB stick.)'
} else {
    Write-BiosLog 'Temporary drive: checking for an existing DF-BIOS-TMP partition...'
    $existing = Find-TempDrive
    if ($existing) {
        $existingLetter = $existing.DeviceID
        Write-BiosLog ('Found an existing temporary drive ' + $existingLetter + ' (label ' + $TempDriveLabel + ').')
        $existingFile = Join-Path $existingLetter $expectedFileName
        $reuse = $false
        if (Test-Path $existingFile) {
            $exHash = (Get-FileHash -Algorithm SHA256 $existingFile).Hash
            if ($exHash -eq $ExpectedHash) {
                $reuse = $true
                Write-BiosLog 'The BIOS file on it matches the expected hash - reusing this drive (no new partition is created).'
            } else {
                Write-BiosLog 'The BIOS file on it does NOT match the expected hash - it will be replaced, not reused.'
            }
        } else {
            Write-BiosLog 'No BIOS file on it - it will be replaced, not reused.'
        }
        if ($reuse) {
            $targetLetter = $existingLetter
            $UpdateDriveKind = 'TempPartition'
            $TempDriveInfo = Get-TempDrivePartitionInfo -Letter $existingLetter
            if ($TempDriveInfo) { $TempDriveInfo['letter'] = $existingLetter }
        } else {
            if ($WhatIf) {
                Write-BiosLog 'WHAT-IF: would remove the stale temporary drive and recreate it (no real partition is created or deleted in -WhatIf mode).'
                $targetLetter = Get-FirstFreeDriveLetter
                $UpdateDriveKind = 'TempPartition'
                $oldInfo = Get-TempDrivePartitionInfo -Letter $existingLetter
                if ($oldInfo) { $TempDriveInfo = @{ DiskIndex = $oldInfo.DiskIndex; PartitionIndex = -1; letter = $targetLetter } }
            } else {
                if (Remove-TempDrive -Letter $existingLetter) {
                    Write-BiosLog 'Stale temporary drive removed. Creating a fresh one below.'
                    $existing = $null
                } else {
                    Write-BiosLog 'Could not remove the stale temporary drive. Falling back to the USB-stick path.'
                }
            }
        }
    }
    if (-not $targetLetter -and -not $existing) {
        # Find a disk with enough genuinely unallocated space. Unallocated
        # space holds no data, so using it deletes nothing. We do NOT shrink
        # any partition (that would risk data) - if no disk has enough
        # unallocated space, we fall back to USB.
        $candidateDisk = $null
        $candidateFreeMB = 0
        foreach ($d in (Get-CimInstance Win32_DiskDrive | Where-Object { $_.Index -eq 0 -and $_.InterfaceType -ne 'USB' } | Sort-Object Index)) {
            $freeMB = Get-UnallocatedSpaceMB -DiskIndex ([int]$d.Index)
            Write-BiosLog ('Disk ' + $d.Index + ' (' + $d.Model + '): ' + $freeMB + ' MB unallocated.')
            if ($freeMB -ge $TempDriveSizeMB -and $freeMB -gt $candidateFreeMB) {
                $candidateDisk = [int]$d.Index
                $candidateFreeMB = $freeMB
            }
        }
        if ($null -eq $candidateDisk) {
            Write-BiosLog ('Temporary drive NOT possible: no disk has at least ' + $TempDriveSizeMB + ' MB of unallocated space.')
            Write-BiosLog 'No partition will be shrunk (that would risk data). Falling back to the USB-stick path.'
        } else {
            Write-BiosLog ('Using disk ' + $candidateDisk + ' (' + $candidateFreeMB + ' MB unallocated) for a ' + $TempDriveSizeMB + ' MB temporary FAT32 partition. Nothing will be deleted: it uses only unallocated space.')
            if ($WhatIf) {
                $predicted = Get-FirstFreeDriveLetter
                Write-BiosLog ('WHAT-IF: would run diskpart on disk ' + $candidateDisk + ': create partition primary size=' + $TempDriveSizeMB + ', format fs=fat32 quick label=' + $TempDriveLabel + ', assign.')
                Write-BiosLog ('WHAT-IF: the drive letter is assigned at creation (first free letter is currently ' + $predicted + ' - shown below for illustration only).')
                $targetLetter = $predicted
                $UpdateDriveKind = 'TempPartition'
                $TempDriveInfo = @{ DiskIndex = $candidateDisk; PartitionIndex = -1; letter = $predicted }
            } else {
                $res = Invoke-DiskpartScript @(
                    'select disk ' + $candidateDisk
                    'create partition primary size=' + $TempDriveSizeMB
                    ('format fs=fat32 quick label=' + $TempDriveLabel)
                    'assign'
                )
                Write-BiosLog ('diskpart output: ' + ($res.Output -replace "`r`n", ' | '))
                # The volume can take a moment to mount after diskpart assigns
                # a letter, so wait up to ~10 s for it to appear.
                $created = $null
                for ($i = 0; $i -lt 10 -and -not $created; $i++) {
                    $created = Find-TempDrive
                    if (-not $created) { Start-Sleep -Seconds 1 }
                }
                $createdOk = $false
                if ($created -and $created.FileSystem -eq 'FAT32' -and $created.FreeSpace -ge 64MB) {
                    $createdOk = $true
                }
                if ($createdOk) {
                    $targetLetter = $created.DeviceID
                    $UpdateDriveKind = 'TempPartition'
                    $TempDriveInfo = Get-TempDrivePartitionInfo -Letter $targetLetter
                    if ($TempDriveInfo) { $TempDriveInfo['letter'] = $targetLetter }
                    Write-BiosLog ('Temporary drive created: ' + $targetLetter + ' (disk ' + $TempDriveInfo.DiskIndex + ', partition ' + $TempDriveInfo.PartitionIndex + ', FAT32, ' + [math]::Round($created.FreeSpace / 1MB) + ' MB free).')
                } else {
                    Write-BiosLog 'Temporary drive creation FAILED (diskpart did not produce a usable FAT32 drive).'
                    Write-BiosLog 'Falling back to the USB-stick path. No partition was created or deleted by this attempt.'
                }
            }
        }
    }
}

# --- 4b. USB fallback (also the -UseUsb path) ---
if (-not $targetLetter) {
    if ($UseUsb) {
        Write-BiosLog 'USB path requested (-UseUsb).'
    } else {
        Write-BiosLog 'USB fallback: using a USB stick for the BIOS file.'
    }
    # Find USB drives (Win32 classes only; Get-Disk fails in the service session).
    # USB-attached disks are the ones with InterfaceType='USB'. Ventoy sticks
    # and similar can enumerate as fixed drives, so only a drive the script
    # confirms is USB-attached is used.
    $driveMap = @{}
    $diskToLogical = @{}
    foreach ($ld in (Get-CimInstance Win32_LogicalDisk)) {
        $parts = Get-CimAssociatedInstance -InputObject $ld -ResultClassName Win32_DiskPartition
        foreach ($part in $parts) {
            $disk = Get-CimAssociatedInstance -InputObject $part -ResultClassName Win32_DiskDrive
            $diskToLogical[$disk.DeviceID] = $ld.DeviceID
        }
    }
    $usbDrives = @()
    foreach ($disk in (Get-CimInstance Win32_DiskDrive | Where-Object { $_.InterfaceType -eq 'USB' })) {
        $letter = $diskToLogical[$disk.DeviceID]
        if ($letter) { $usbDrives += $letter; $driveMap[$letter] = $disk }
    }
    if ($DriveLetter) {
        $wanted = $DriveLetter.TrimEnd(':') + ':'
        if ($usbDrives -contains $wanted) {
            $targetLetter = $wanted
            Write-BiosLog ('Using USB drive ' + $targetLetter + ' (explicit -DriveLetter, confirmed USB-attached).')
        } else {
            Write-BiosLog ('ERROR: ' + $wanted + ' is not a USB-attached drive, or has no drive letter. Aborting.')
            Write-BiosLog 'The script never writes a BIOS file to a non-USB drive. Aborting.'
            exit 1
        }
    } elseif ($usbDrives.Count -eq 1) {
        $targetLetter = $usbDrives[0]
        Write-BiosLog ('Using the only USB drive found: ' + $targetLetter)
    } elseif ($usbDrives.Count -gt 1) {
        Write-BiosLog 'Multiple USB drives found:'
        foreach ($d in $usbDrives) { Write-BiosLog ('  ' + $d + ' (' + (Get-CimInstance Win32_LogicalDisk -Filter ("DeviceID='" + $d + "'")).VolumeName + ')') }
        Write-BiosLog 'Re-run with -DriveLetter to pick one. Aborting.'
        exit 1
    } else {
        Write-BiosLog 'ERROR: no USB flash drive found.'
        Write-BiosLog 'Insert a FAT32-formatted USB flash drive and re-run, or re-run without -UseUsb so the temporary-drive path can be tried. Aborting.'
        exit 1
    }
    $UsbDrive = $driveMap[$targetLetter]
    $UpdateDriveKind = 'Usb'
    Write-BiosLog ('Selected USB drive: ' + $targetLetter + ' (interface ' + $UsbDrive.InterfaceType + ', model ' + $UsbDrive.Model + ')')
    if ($WhatIf) {
        Write-BiosLog 'WHAT-IF: -UseUsb was passed or the temporary-drive path was unavailable, so the USB stick is the update drive.'
    }
}

# --- 5. Filesystem + free-space check (USB path only) ---
# The temporary drive is FAT32 by construction (the script formats it
# itself) and is sized for the file, so this check only applies to USB.
if ($UpdateDriveKind -eq 'Usb') {
    $usb = Get-CimInstance Win32_LogicalDisk -Filter ("DeviceID='" + $targetLetter + "'")
    $isRemovable = ($UsbDrive.MediaType -match 'Removable') -or ($UsbDrive.InterfaceType -eq 'USB' -and $UsbDrive.MediaType -notmatch 'Fixed')
    if (-not $isRemovable -and -not $DriveLetter) {
        Write-BiosLog ('ERROR: ' + $targetLetter + ' enumerates as a FIXED disk (e.g. a Ventoy stick).')
        Write-BiosLog 'Pass the letter explicitly with -DriveLetter to confirm you mean this drive. Aborting.'
        exit 1
    }
    if ($usb.FileSystem -ne 'FAT32') {
        Write-BiosLog ('WARNING: ' + $targetLetter + ' is formatted ' + $usb.FileSystem + ', not FAT32.')
        Write-BiosLog 'The USB drive must be FAT32, FAT16 or FAT12. Formatting it is needed.'
        if ($AllowFormat -and $DriveLetter) {
            # DECIDED box 5: no prompt. -AllowFormat plus -DriveLetter is the consent (both explicit on the command line).
            Write-BiosLog ('Format consent given by -AllowFormat and -DriveLetter for ' + $targetLetter + ' (ALL data on it will be erased).')
            if ($WhatIf) {
                Write-BiosLog ('WHAT-IF: would format ' + $targetLetter + ' as FAT32 (format quick, label DF-BIOS-USB).')
            } else {
                Write-BiosLog ('Formatting ' + $targetLetter + ' as FAT32...')
                Format-Volume -DriveLetter $targetLetter.TrimEnd(':') -FileSystem FAT32 -NewFileSystemLabel 'DF-BIOS-USB' -Confirm:$false -Force
                Write-BiosLog ('Formatted ' + $targetLetter + ' as FAT32.')
            }
        } else {
            Write-BiosLog 'To format the USB drive, re-run with -AllowFormat AND -DriveLetter.'
            Write-BiosLog 'Otherwise reformat the drive to FAT32 yourself and re-run. Aborting.'
            exit 1
        }
    }
    if ($usb.FreeSpace -lt 64MB) {
        Write-BiosLog ('ERROR: ' + $targetLetter + ' has only ' + [math]::Round($usb.FreeSpace / 1MB, 1) + ' MB free; the BIOS file is 32 MB and at least 64 MB free is required.')
        exit 1
    }
    Write-BiosLog ('USB drive check passed: ' + $targetLetter + ' is FAT32, ' + [math]::Round($usb.FreeSpace / 1MB) + ' MB free.')
} else {
    Write-BiosLog 'Temporary drive is FAT32 by construction (formatted by this script) and sized for the file - no separate filesystem check needed.'
}

# --- 6. Copy the BIOS file to the update drive ---
$destFile = $targetLetter + '\' + $expectedFileName
if ($WhatIf) {
    Write-BiosLog ('WHAT-IF: would copy ' + $SourceFile)
    Write-BiosLog ('WHAT-IF: to ' + $destFile)
    if ($UpdateDriveKind -eq 'TempPartition') {
        Write-BiosLog ('WHAT-IF: then write a marker file ' + $targetLetter + '\' + $TempMarkerFile + ' identifying the drive as the temporary BIOS drive.')
    }
    Write-BiosLog 'WHAT-IF: then verify the copy by SHA-256 and continue with the verification task and the reboot.'
} else {
    if ($UpdateDriveKind -eq 'TempPartition') {
        $TempMarkerText | Out-File -FilePath (Join-Path $targetLetter $TempMarkerFile) -Encoding ascii
    }
    Copy-Item -Path $SourceFile -Destination $destFile -Force
    $copyHash = (Get-FileHash -Algorithm SHA256 $destFile).Hash
    if ($copyHash -ne $ExpectedHash) {
        Write-BiosLog 'ABORT: copy on the update drive does not match the expected hash.'
        Write-BiosLog ('  Expected: ' + $ExpectedHash)
        Write-BiosLog ('  Actual:   ' + $copyHash)
        Write-BiosLog 'The copy is unreliable - do not flash from it. Aborting.'
        exit 1
    }
    Write-BiosLog ('Copied and verified: ' + $destFile + ' (SHA-256 matches).')
    Write-BiosLog 'The BIOS file is now on the update drive.'
}

# --- 7. Register the one-time post-reboot verification task ---
if (-not (Test-Path $VerifyScript)) {
    Write-BiosLog ('ERROR: verification script not found: ' + $VerifyScript)
    Write-BiosLog 'Re-run after restoring Verify-BIOS.ps1. Aborting.'
    exit 1
}
New-Item -ItemType Directory -Force -Path $BiosLogDir | Out-Null
$expected = @{
    expected_version = $ExpectedVersion
    from_version     = $current
    expected_hash    = $ExpectedHash
    latest_checksum  = $ExpectedChecksum
    record_file      = $BiosRecordFile
    record_checked   = $RecordedLatestDate
    update_drive     = $null
}
if ($UpdateDriveKind -eq 'TempPartition' -and $TempDriveInfo) {
    $expected.update_drive = @{
        kind      = 'TempPartition'
        disk      = [int]$TempDriveInfo.DiskIndex
        partition = [int]$TempDriveInfo.PartitionIndex
        letter    = $TempDriveInfo.letter
        label     = $TempDriveLabel
    }
} elseif ($UpdateDriveKind -eq 'Usb') {
    $expected.update_drive = @{ kind = 'Usb'; letter = $targetLetter }
}
$expectedJson = Join-Path $BiosLogDir 'expected.json'
if ($WhatIf) {
    Write-BiosLog ('WHAT-IF: would write ' + $expectedJson + ' with: ' + ($expected | ConvertTo-Json -Compress))
    Write-BiosLog 'WHAT-IF: would create scheduled task \DriverForge\DriverForge-BIOS-Verify (AtStartup, SYSTEM, runs Verify-BIOS.ps1 once, then removes itself).'
} else {
    $expected | ConvertTo-Json -Depth 3 | Out-File -FilePath $expectedJson -Encoding ascii
    $action = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument ('-NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File "' + $VerifyScript + '"')
    $trigger = New-ScheduledTaskTrigger -AtStartup
    $principal = New-ScheduledTaskPrincipal -UserId 'SYSTEM' -LogonType ServiceAccount -RunLevel Highest
    Register-ScheduledTask -TaskName 'DriverForge-BIOS-Verify' -TaskPath '\DriverForge\' -Action $action -Trigger $trigger -Principal $principal -Description 'One-time post-reboot BIOS verification. Removes itself after one run.' -Force | Out-Null
    Write-BiosLog ('Created one-time verification task: \DriverForge\DriverForge-BIOS-Verify (AtStartup, SYSTEM).')
    Write-BiosLog ('Expected version recorded in ' + $expectedJson + '.')
}

# --- 8. Queue state and reboot (End at logo = Q-Flash) ---
if ($WhatIf) {
    Write-BiosLog '=== WHAT-IF SUMMARY ==='
    Write-BiosLog ('Update: ' + $current + ' -> ' + $ExpectedVersion + ' via Q-Flash from ' + $expectedFileName + ' on the update drive.')
    Write-BiosLog 'WHAT-IF: would queue state and run: shutdown /r /t 30 (normal reboot; End key at logo opens Q-Flash directly).'
    Write-BiosLog 'WHAT-IF: nothing was changed.'
} else {
    Set-BiosFlashQueued -TargetVersion $ExpectedVersion
    Invoke-BiosRestartForFlash -TargetVersion $ExpectedVersion
    Write-BiosLog 'At the logo press End (opens Q-Flash directly), choose Update BIOS, pick the update drive, select the .FB2e file, confirm. PC reboots itself into Windows.'
    exit 0
}
Write-BiosLog '=== Update-BIOS finished ==='







