# Verify-BIOS.ps1
# Post-reboot BIOS verification. Created by Update-BIOS.ps1 as a one-time
# scheduled task "DriverForge-BIOS-Verify" that runs at startup (as SYSTEM)
# after a BIOS flash. It reads the live BIOS version, compares it to the
# expected version, writes the result to a log on F:, then removes its own
# scheduled task so it never runs again.
#
# Expected version is read from F:\backup\driverforge\bios\expected.json
# (written by Update-BIOS.ps1 when it registers the task). If that file is
# missing or has no expected version, the verification FAILS LOUDLY - it
# never assumes a version (an assumed FB2e could falsely report SUCCESS
# for a different target version).
#
# TEMPORARY DRIVE: if Update-BIOS.ps1 created a temporary one-time drive
# (a FAT32 partition labelled DF-BIOS-TMP), its disk/partition/letter are
# recorded in expected.json. AFTER the BIOS update is confirmed successful,
# this script removes that temporary drive and verifies it is gone, then
# logs the result. If the update did NOT succeed, the drive is NOT removed
#  - it is left in place for retry/diagnosis and this is logged. The drive
# is only ever removed if it is verifiably ours (volume label DF-BIOS-TMP
# and the recorded disk/partition numbers match); anything else is refused.
#
# NOTE: all output is plain ASCII on purpose (the PC console mangles non-ASCII).

$ErrorActionPreference = 'Continue'
$logDir = 'F:\backup\driverforge\bios'
$expectedFile = Join-Path $logDir 'expected.json'
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$logFile = Join-Path $logDir ("verify-" + $stamp + ".log")
$latestFile = Join-Path $logDir 'latest-verify.txt'
$taskName = 'DriverForge-BIOS-Verify'
$taskPath = '\DriverForge\'
$TempDriveLabel = 'DF-BIOS-TMP'

New-Item -ItemType Directory -Force -Path $logDir | Out-Null
function Write-VLog { param([string]$Text)
    $line = (Get-Date -Format 'yyyy-MM-dd HH:mm:ss') + ' ' + $Text
    $line | Out-File -FilePath $logFile -Append -Encoding ascii
    Write-Host $line
}

function Get-TempDrivePartitionInfo {
    # For a logical disk letter, returns @{ DiskIndex; PartitionIndex } of
    # the partition behind it, or $null.
    param([string]$Letter)
    $ld = Get-CimInstance Win32_LogicalDisk -Filter ("DeviceID='" + $Letter + "'")
    if (-not $ld) { return $null }
    $part = Get-CimAssociatedInstance -InputObject $ld -ResultClassName Win32_DiskPartition | Select-Object -First 1
    if (-not $part) { return $null }
    return @{ DiskIndex = [int]$part.DiskIndex; PartitionIndex = [int]$part.Index }
}

function Remove-TempBiosDrive {
    # Removes the temporary drive, but ONLY if it is verifiably ours: the
    # recorded disk/partition numbers must match the partition currently
    # behind the recorded letter, AND that volume must carry the
    # DF-BIOS-TMP label. Returns $true if the drive is gone afterwards,
    # $false otherwise. Never touches any other partition.
    param($TempDrive)
    $letter = $TempDrive.letter
    $disk = [int]$TempDrive.disk
    $part = [int]$TempDrive.partition
    Write-VLog ('Temporary drive removal: recorded drive is ' + $letter + ' (disk ' + $disk + ', partition ' + $part + ', label ' + $TempDriveLabel + ').')
    $ld = Get-CimInstance Win32_LogicalDisk -Filter ("DeviceID='" + $letter + "'")
    if (-not $ld) {
        Write-VLog ('Temporary drive ' + $letter + ' is already gone (no such volume). Nothing to remove.')
        return $true
    }
    if ($ld.VolumeName -ne $TempDriveLabel) {
        Write-VLog ('REFUSING to remove drive ' + $letter + ' - its volume label is "' + $ld.VolumeName + '", not "' + $TempDriveLabel + '". It is not the temporary drive.')
        return $false
    }
    $info = Get-TempDrivePartitionInfo -Letter $letter
    if (-not $info -or $info.DiskIndex -ne $disk -or $info.PartitionIndex -ne $part) {
        Write-VLog ('REFUSING to remove ' + $letter + ': the partition behind it is not the recorded one (disk ' + $info.DiskIndex + ', partition ' + $info.PartitionIndex + ' vs recorded disk ' + $disk + ', partition ' + $part + '). It is not the temporary drive.')
        return $false
    }
    Write-VLog ('Removing temporary drive ' + $letter + ' (disk ' + $disk + ', partition ' + $part + ') via diskpart...')
    $dpFile = Join-Path $env:TEMP 'df-bios-verify-diskpart.txt'
    @('select disk ' + $disk, 'select partition ' + $part, 'delete partition') | Out-File -FilePath $dpFile -Encoding ascii
    $out = & diskpart.exe /s $dpFile 2>&1 | Out-String
    Remove-Item $dpFile -Force -ErrorAction SilentlyContinue
    Write-VLog ('diskpart output: ' + ($out -replace "`r`n", ' | '))
    # Verify it is really gone: no volume with our label, and no partition
    # at the recorded disk/partition numbers.
    Start-Sleep -Seconds 2
    $stillThere = Get-CimInstance Win32_LogicalDisk | Where-Object { $_.VolumeName -eq $TempDriveLabel } | Select-Object -First 1
    if ($stillThere) {
        Write-VLog ('WARNING: the temporary drive is STILL present after removal (volume ' + $stillThere.DeviceID + '). It was NOT removed.')
        Write-VLog 'Remove it manually (diskpart: select disk, select partition, delete partition) only after confirming it is the DF-BIOS-TMP partition.'
        return $false
    }
    Write-VLog 'Temporary drive removed and verified gone.'
    return $true
}

Write-VLog '=== BIOS post-reboot verification started ==='
$expected = ''
$expectedKnown = $false
$tempDrive = $null
if (Test-Path $expectedFile) {
    try {
        $exp = (Get-Content $expectedFile -Raw) | ConvertFrom-Json
        if ($exp.expected_version) { $expected = $exp.expected_version; $expectedKnown = $true }
        if ($exp.update_drive -and $exp.update_drive.kind -eq 'TempPartition') { $tempDrive = $exp.update_drive }
        Write-VLog ("Expected BIOS version (from " + $expectedFile + "): " + $expected)
        if ($tempDrive) {
            Write-VLog ('Temporary drive recorded: ' + $tempDrive.letter + ' (disk ' + $tempDrive.disk + ', partition ' + $tempDrive.partition + ', label ' + $TempDriveLabel + ').')
        } else {
            Write-VLog 'No temporary drive recorded (USB path was used, or no drive info).'
        }
    } catch { Write-VLog ('WARNING: could not read expected.json: ' + $_.Exception.Message) }
} else {
    Write-VLog 'WARNING: expected.json is missing.'
}
if (-not $expectedKnown) {
    Write-VLog 'FAILURE: cannot determine the expected BIOS version (expected.json is missing or has no expected_version).'
    Write-VLog 'Refusing to guess: the verification cannot confirm the flash. The current BIOS version is reported below for manual checking.'
}

$bios = Get-CimInstance Win32_BIOS
$actual = $bios.SMBIOSBIOSVersion
$releaseDate = $bios.ReleaseDate
Write-VLog ("Board: " + (Get-CimInstance Win32_BaseBoard).Product)
Write-VLog ("Current BIOS version: " + $actual)
Write-VLog ("BIOS release date: " + $releaseDate)

if ($expectedKnown -and $actual -eq $expected) {
    Write-VLog ('SUCCESS: BIOS is now ' + $actual + ' as expected. Flash worked.')
    ('SUCCESS ' + $actual + ' ' + (Get-Date -Format 'yyyy-MM-dd HH:mm:ss')) | Out-File -FilePath $latestFile -Encoding ascii
    $code = 0
    # Only now that success is confirmed, remove the temporary drive.
    if ($tempDrive) {
        $removed = Remove-TempBiosDrive -TempDrive $tempDrive
        if ($removed) {
            Write-VLog 'Temporary drive dismounted and removed after successful BIOS update.'
        } else {
            Write-VLog 'WARNING: the temporary drive could NOT be removed automatically. The BIOS update itself succeeded.'
            Write-VLog 'Check the log above: if the DF-BIOS-TMP drive is still present, remove it manually with diskpart (select disk, select partition, delete partition). If it was refused because it is not ours, leave it alone.'
        }
    }
} else {
    if (-not $expectedKnown) {
        Write-VLog ('FAILURE: expected BIOS version is unknown, so the flash cannot be confirmed. Current BIOS is ' + $actual + '.')
        Write-VLog 'Check the BIOS version yourself against the support page before doing anything else.'
        ('FAILURE actual=' + $actual + ' expected=UNKNOWN ' + (Get-Date -Format 'yyyy-MM-dd HH:mm:ss')) | Out-File -FilePath $latestFile -Encoding ascii
    } else {
        Write-VLog ('FAILURE: BIOS is still ' + $actual + ', expected ' + $expected + '.')
        Write-VLog 'The flash did not take effect, or the board rebooted without flashing.'
        Write-VLog 'Do NOT retry blindly. Re-run Update-BIOS.ps1 -WhatIf and check the update drive and the Q-Flash steps in README-BIOS.md.'
        ('FAILURE actual=' + $actual + ' expected=' + $expected + ' ' + (Get-Date -Format 'yyyy-MM-dd HH:mm:ss')) | Out-File -FilePath $latestFile -Encoding ascii
    }
    $code = 1
    # The update did NOT succeed: do NOT remove the temporary drive. It is
    # kept for retry/diagnosis (the BIOS file is still on it).
    if ($tempDrive) {
        Write-VLog ('Temporary drive ' + $tempDrive.letter + ' was KEPT because the update did not succeed. It still holds the BIOS file for a retry.')
    }
}

# Was the flash queued only moments ago? A boot between the queue and the real
# flash must not be reported as a final failure.
$ageMin = 9999
$pendingFile = Join-Path $logDir 'pending-flash.json'
if (Test-Path $pendingFile) {
    try { $ageMin = ((Get-Date) - [datetime]((Get-Content $pendingFile -Raw | ConvertFrom-Json).QueuedAt)).TotalMinutes } catch { }
}
$keepTask = ($code -ne 0 -and $expectedKnown -and $ageMin -lt 30)
if ($keepTask) {
    Write-VLog ('BIOS still ' + $actual + ' only ' + [int]$ageMin + ' min after the flash was queued: keeping this task for the next boot.')
    ('PENDING actual=' + $actual + ' expected=' + $expected + ' ' + (Get-Date -Format 'yyyy-MM-dd HH:mm:ss')) | Out-File -FilePath $latestFile -Encoding ascii
}

# Clean up what the flash needed: Desktop copy of the BIOS file, BitLocker.
if (-not $keepTask) {
    if ($exp -and $exp.desktop_copy -and (Test-Path -LiteralPath $exp.desktop_copy)) {
        Remove-Item -LiteralPath $exp.desktop_copy -Force -ErrorAction SilentlyContinue
        Write-VLog ('Removed staged BIOS copy ' + $exp.desktop_copy)
    }
}
if (-not $keepTask -and $exp -and $exp.gdrv3_restore_disabled) {
    & sc.exe config gdrv3 start= disabled | Out-Null
    Write-VLog 'GIGABYTE driver gdrv3 set back to disabled, as it was before the update.'
}
if ($code -eq 0 -and $exp -and $exp.bitlocker_suspended) {
    foreach ($mp in @($exp.bitlocker_suspended)) {
        try { Resume-BitLocker -MountPoint $mp -ErrorAction Stop | Out-Null; Write-VLog ('BitLocker resumed on ' + $mp) } catch { Write-VLog ('BitLocker resume skipped on ' + $mp + ': ' + $_.Exception.Message) }
    }
}

# Report back to Windows: a message box at the next logon (this task runs at
# startup, before anyone is signed in).
if ($exp -and $exp.notify_user) {
    try {
        $msgCmd = '$t = Get-Content -LiteralPath ''' + $latestFile + ''' -Raw; [void](New-Object -ComObject WScript.Shell).Popup((''BIOS update result: '' + $t + '' (closes by itself)''), 60, ''DriverForge BIOS'', 4160); Unregister-ScheduledTask -TaskName DriverForge-BIOS-Notify -TaskPath ''\DriverForge\'' -Confirm:$false'
        $nAct = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument ('-NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -Command "' + $msgCmd.Replace('"', '\"') + '"')
        $nTrg = New-ScheduledTaskTrigger -AtLogOn -User $exp.notify_user
        $nPri = New-ScheduledTaskPrincipal -UserId $exp.notify_user -LogonType Interactive -RunLevel Limited
        Register-ScheduledTask -TaskName 'DriverForge-BIOS-Notify' -TaskPath '\DriverForge\' -Action $nAct -Trigger $nTrg -Principal $nPri -Force | Out-Null
        Write-VLog 'Registered a logon message box with the result.'
    } catch { Write-VLog ('WARNING: could not register the logon notice: ' + $_.Exception.Message) }
}

# Self-remove: one-time task (kept only while the result is still pending).
if (-not $keepTask) {
    try {
        Unregister-ScheduledTask -TaskName $taskName -TaskPath $taskPath -Confirm:$false -ErrorAction Stop
        Write-VLog 'One-time verification task removed itself.'
    } catch {
        Write-VLog ('WARNING: could not remove the verification task: ' + $_.Exception.Message)
        Write-VLog 'Remove it manually: Unregister-ScheduledTask -TaskName DriverForge-BIOS-Verify -TaskPath \DriverForge\ -Confirm:$false'
    }
}
Write-VLog '=== BIOS verification finished ==='
exit $code
