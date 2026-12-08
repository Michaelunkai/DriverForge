# Re-create DriverForge scheduled tasks (run elevated). Source: task-backup-DriverForgeAuto.xml / -MaxPerformance.xml.
# DriverForgeAuto runs as the logged-on user (highest privileges) so winget / Microsoft Store checks for
# peripheral apps (GameSir, Logitech, Corsair...) work; SYSTEM has no winget.
$ErrorActionPreference = 'Stop'
$exe = 'F:\study\projects\DriverForge\DriverForge.exe'
$user = "$env:USERDOMAIN\$env:USERNAME"
$auto = @"
<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.4" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>DriverForge: find and install missing/outdated drivers and vendor apps (weekly, at logon, on new device).</Description></RegistrationInfo>
  <Triggers>
    <CalendarTrigger><StartBoundary>2026-12-07T03:00:00</StartBoundary><ScheduleByWeek><WeeksInterval>1</WeeksInterval><DaysOfWeek><Monday /></DaysOfWeek></ScheduleByWeek></CalendarTrigger>
    <LogonTrigger><UserId>$user</UserId><Delay>PT2M</Delay></LogonTrigger>
    <EventTrigger><Delay>PT1M</Delay><Subscription>&lt;QueryList&gt;&lt;Query Id="0"&gt;&lt;Select Path="Microsoft-Windows-Kernel-PnP/Device Management"&gt;*[System[(EventID=20001 or EventID=20003)]]&lt;/Select&gt;&lt;/Query&gt;&lt;/QueryList&gt;</Subscription></EventTrigger>
  </Triggers>
  <Principals><Principal id="A"><UserId>$user</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <StartWhenAvailable>true</StartWhenAvailable><RunOnlyIfNetworkAvailable>true</RunOnlyIfNetworkAvailable>
    <ExecutionTimeLimit>PT2H</ExecutionTimeLimit><Enabled>true</Enabled>
  </Settings>
  <Actions Context="A"><Exec><Command>$exe</Command><WorkingDirectory>F:\study\projects\DriverForge</WorkingDirectory></Exec></Actions>
</Task>
"@
Register-ScheduledTask -TaskName 'DriverForgeAuto' -Xml $auto -Force | Out-Null
$a = New-ScheduledTaskAction -Execute $exe -Argument '--apply-performance'
$t = New-ScheduledTaskTrigger -AtLogOn -User $user
$p = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Highest
Register-ScheduledTask -TaskName 'DriverForge-MaxPerformance' -Action $a -Trigger $t -Principal $p -Force | Out-Null
Get-ScheduledTask DriverForgeAuto, DriverForge-MaxPerformance | ForEach-Object { "$($_.TaskName) $($_.State) $($_.Principal.UserId) $($_.Principal.RunLevel)" }
