param([string]$Log='C:/Temp/firmware-check.log')
$ErrorActionPreference='Continue'
$out=New-Object System.Collections.Generic.List[string]
function L($s){ $out.Add($s); Write-Host $s }
L "FIRMWARE CHECK $(Get-Date -f s)"
# 1 BIOS
try{ $b=Get-CimInstance Win32_BIOS; $bb=Get-CimInstance Win32_BaseBoard
 L "FW-CHECK BIOS: board=$($bb.Manufacturer) $($bb.Product) installed=$($b.SMBIOSBIOSVersion) date=$($b.ReleaseDate.ToString('yyyy-MM-dd')) | latest-source=src/bios.rs mirror fallback (see DriverForge log 'BIOS' lines) | result=CHECKED" }catch{ L "FW-CHECK BIOS: ERROR $_" }
# 2 SSD/NVMe
try{ $d=Get-PhysicalDisk; foreach($x in $d){ L "FW-CHECK DISK: $($x.FriendlyName) bus=$($x.BusType) media=$($x.MediaType) firmware=$($x.FirmwareVersion) health=$($x.HealthStatus) | vendor-feed=none-public-generic (needs vendor tool: Samsung Magician/WD Dashboard/Crucial Storage Executive) | result=CHECKED-no-auto-feed" } }catch{ L "FW-CHECK DISK: ERROR $_" }
# 3 monitors
try{ $m=Get-CimInstance -Namespace root/wmi WmiMonitorID -ErrorAction Stop; foreach($x in $m){ $n=-join ($x.UserFriendlyName|?{$_ -gt 0}|%{[char]$_}); $mf=-join ($x.ManufacturerName|?{$_ -gt 0}|%{[char]$_}); L "FW-CHECK MONITOR: $mf $n week/year=$($x.WeekOfManufacture)/$($x.YearOfManufacture) | firmware not exposed via EDID; vendor feed=none | result=CHECKED-no-auto-feed" } }catch{ L "FW-CHECK MONITOR: none/ERROR $_" }
# 4 USB dongles / gamepads
try{ $p=Get-PnpDevice -PresentOnly -ErrorAction Stop | ?{ ($_.InstanceId -like 'USB*VID_*' -or $_.InstanceId -like 'HID*VID_*') -and $_.Class -in 'USB','HIDClass','Bluetooth','XboxComposite','Xbox360Peripherals','Media' }
 $g=$p|Select-Object FriendlyName,InstanceId -Unique|?{$_.FriendlyName -match 'game|controller|xbox|dualsense|dualshock|receiver|dongle|wireless|bluetooth|usb input|mouse|keyboard'}
 $cnt=0; foreach($x in $g){ $cnt++; $v=($x.InstanceId -replace '^.*VID_(\w{4}).*PID_(\w{4}).*$','VID=$1 PID=$2'); L "FW-CHECK USBDEV: $($x.FriendlyName) $v | vendor feed=none-generic | result=CHECKED-no-auto-feed" }
 L "FW-CHECK USBDEV: total listed=$cnt" }catch{ L "FW-CHECK USBDEV: ERROR $_" }
# 5 Windows optional driver updates (Settings > Advanced > Optional updates equivalent)
try{ $s=New-Object -ComObject Microsoft.Update.Session; $se=$s.CreateUpdateSearcher(); $r=$se.Search("IsInstalled=0 and Type='Driver'")
 L "FW-CHECK WU-OPTIONAL-DRIVERS: pending=$($r.Updates.Count) | result=CHECKED"
 foreach($u in $r.Updates){ L "FW-CHECK WU-OPTIONAL-DRIVER: $($u.Title) | driver=$($u.DriverModel) ver=$($u.DriverVerVersion) date=$($u.DriverVerDate)" } }catch{ L "FW-CHECK WU-OPTIONAL-DRIVERS: ERROR $_" }
$out | Set-Content -Encoding utf8 $Log
