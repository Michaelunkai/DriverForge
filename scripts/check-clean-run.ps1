param([string]$Log = 'C:\Temp\DriverForge.log', [int]$Minutes = 30)
# Only MsiInstaller events that name an AMD/Ryzen/DriverForge product count (other software's installers are not ours).
# Pass/fail: no MsiInstaller errors, no ERROR lines, no BROKEN MSI products, no visible installer windows in the newest run.
$ev = @(Get-WinEvent -FilterHashtable @{LogName='Application';ProviderName='MsiInstaller';Level=2,3;StartTime=(Get-Date).AddMinutes(-$Minutes)} -ErrorAction SilentlyContinue | Where-Object { $_.Message -match 'AMD|Ryzen|DriverForge' }).Count
$cut = (Get-Date).AddMinutes(-$Minutes)
$t = Get-Content $Log -ErrorAction Stop | Where-Object { $_ -match '^(\d{4}-\d\d-\d\d \d\d:\d\d:\d\d)' -and [datetime]$Matches[1] -ge $cut }
$err = ($t | Select-String -CaseSensitive ' ERROR ').Count
$brk = ($t | Select-String 'BROKEN AMD').Count
$win = ($t | Select-String 'visible installer windows: 0').Count
"MsiInstaller error/warn events (last $Minutes min): $ev | ERROR lines: $err | BROKEN AMD: $brk | 'visible installer windows: 0' lines: $win"
if ($ev -eq 0 -and $err -eq 0 -and $brk -eq 0 -and $win -ge 1) { 'CLEAN: PASS'; exit 0 } else { 'CLEAN: FAIL'; exit 1 }
