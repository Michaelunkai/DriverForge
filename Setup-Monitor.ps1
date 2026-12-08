# Setup-Monitor.ps1
# One-time setup: register the DriverForge real-time monitor scheduled task.
# Run as Admin. Safe to re-run: it removes any existing task of the same name
# first, then registers the fresh one. Does NOT run the monitor itself.
#
# Task: \DriverForge\DriverForgeMonitor
# Triggers: at logon (Admin), and daily at 06:00 repeating every 6 hours
#   (06:00, 12:00, 18:00, 00:00) — 6h is short enough to catch a new driver
#   quickly, long enough that a ~60s scan costs nothing measurable.
# Action: powershell.exe -NoProfile -NonInteractive -WindowStyle Hidden
#   -ExecutionPolicy Bypass -File
#   F:\study\projects\DriverForge\Monitor-DriverForge.ps1   (live mode)
# Runs as WIN-3J258HUL6HD\Admin, highest privileges, only when logged on.
# The task runs COMPLETELY HIDDEN: -WindowStyle Hidden means no console
# window ever appears on the interactive desktop, no pop-up, no focus
# steal. (The original registration lacked it, so the console popped up
# on every boot; on 2026-12-08 the visible window was closed mid-run and
# killed the monitor with exit 0xC000013A. The monitor script itself also
# hides its own console window at start as defense in depth.)
# Settings: 2h execution time limit, ignore a new instance if one is running,
#   start when available, do not stop on battery switch.
#
# Disable:  Disable-ScheduledTask -TaskName DriverForgeMonitor -TaskPath \DriverForge\
# Remove:   Unregister-ScheduledTask -TaskName DriverForgeMonitor -TaskPath \DriverForge\ -Confirm:$false
#
# NOTE: all output is plain ASCII on purpose (the PC console mangles non-ASCII).

$ErrorActionPreference = 'Stop'

$taskName = 'DriverForgeMonitor'
$taskPath = '\DriverForge\'
$scriptPath = 'F:\study\projects\DriverForge\Monitor-DriverForge.ps1'

if (-not (Test-Path $scriptPath)) {
    Write-Host "ERROR: monitor script not found: $scriptPath"
    exit 1
}
$principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Write-Host 'ERROR: run this as Administrator.'
    exit 1
}

$existing = Get-ScheduledTask -TaskName $taskName -TaskPath $taskPath -ErrorAction SilentlyContinue
if ($existing) {
    Write-Host 'Existing task found. Removing it first...'
    Unregister-ScheduledTask -TaskName $taskName -TaskPath $taskPath -Confirm:$false
}

New-Item -ItemType Directory -Force -Path 'F:\backup\driverforge\monitor\logs' | Out-Null
New-Item -ItemType Directory -Force -Path 'F:\backup\driverforge\monitor\before' | Out-Null

$action = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument ('-NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File "' + $scriptPath + '"')
$triggerLogon = New-ScheduledTaskTrigger -AtLogOn -User 'WIN-3J258HUL6HD\Admin'
# NOTE: in PowerShell 5.1, -RepetitionInterval only works with -Once, and the
# trigger object has no settable RepetitionInterval property. The supported
# way for a daily trigger is to attach an MSFT_TaskRepetitionPattern to the
# trigger's Repetition property (repeat every 6h, within each day).
$triggerDaily = New-ScheduledTaskTrigger -Daily -At '06:00'
$repetition = New-CimInstance -ClassName MSFT_TaskRepetitionPattern -Namespace Root/Microsoft/Windows/TaskScheduler -ClientOnly -Property @{ Interval = 'PT6H'; Duration = 'P1D'; StopAtDurationEnd = $false }
$triggerDaily.Repetition = $repetition
$principalObj = New-ScheduledTaskPrincipal -UserId 'WIN-3J258HUL6HD\Admin' -LogonType Interactive -RunLevel Highest
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable -ExecutionTimeLimit (New-TimeSpan -Hours 2) -MultipleInstances IgnoreNew

Register-ScheduledTask -TaskName $taskName -TaskPath $taskPath -Action $action -Trigger $triggerLogon, $triggerDaily -Principal $principalObj -Settings $settings `
    -Description 'DriverForge real-time monitor: scans for driver updates (logon + every 6h), installs genuine updates with before-state backup, never reboots.' | Out-Null

Write-Host 'Task registered. Verifying...'
$task = Get-ScheduledTask -TaskName $taskName -TaskPath $taskPath
Write-Host ('  Task: ' + $task.TaskPath + $task.TaskName)
Write-Host ('  State: ' + $task.State)
Write-Host ('  Next run: ' + (Get-ScheduledTaskInfo -TaskName $taskName -TaskPath $taskPath).NextRunTime)
foreach ($t in $task.Triggers) {
    Write-Host ('  Trigger: ' + $t.CimClass.CimClassName + ' / ' + $t.ToString())
}
Write-Host ('  Action: ' + $task.Actions[0].Execute + ' ' + $task.Actions[0].Arguments)
Write-Host 'Done. The monitor runs on next logon and at 06:00/12:00/18:00/00:00.'
Write-Host 'Logs: F:\backup\driverforge\monitor\logs\'
Write-Host 'Disable: Disable-ScheduledTask -TaskName DriverForgeMonitor -TaskPath \DriverForge\'
