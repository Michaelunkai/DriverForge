# Ryzen Master UI driver (Qt Quick UI exposes no UI Automation names, so it is driven by
# fixed coordinates on a window forced to 0,0 2000x1221 at 100% layout, with a screenshot after each step).
# Usage: rm-ui.ps1 -Clicks "627,36;614,320" -Shot <png> [-WaitMs 2500]
param([string]$Clicks = '', [string]$Shot = '', [int]$WaitMs = 2500)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
if (-not ('RmUi' -as [type])) {
Add-Type @'
using System; using System.Runtime.InteropServices;
public class RmUi {
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int ht, bool r);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(int f, int x, int y, int d, int e);
  [DllImport("user32.dll")] public static extern void keybd_event(byte k, byte s, int f, int e);
}
'@
}
[RmUi]::SetProcessDPIAware() | Out-Null
$exe = 'C:\Program Files\AMD\RyzenMaster\bin\AMD Ryzen Master.exe'
$p = Get-Process 'AMD Ryzen Master' -ErrorAction SilentlyContinue | Where-Object MainWindowHandle -ne 0 | Select-Object -First 1
if (-not $p) { Start-Process $exe; for ($i = 0; $i -lt 30 -and -not $p; $i++) { Start-Sleep 1; $p = Get-Process 'AMD Ryzen Master' -ErrorAction SilentlyContinue | Where-Object MainWindowHandle -ne 0 | Select-Object -First 1 } }
if (-not $p) { throw 'Ryzen Master window not found' }
$h = $p.MainWindowHandle
(New-Object -ComObject Shell.Application).MinimizeAll(); Start-Sleep -Milliseconds 800
function Focus-Rm { [RmUi]::ShowWindow($h, 9) | Out-Null; [RmUi]::MoveWindow($h, 0, 0, 2000, 1221, $true) | Out-Null
  [RmUi]::keybd_event(0x12, 0, 0, 0); [RmUi]::SetForegroundWindow($h) | Out-Null; [RmUi]::keybd_event(0x12, 0, 2, 0); Start-Sleep -Milliseconds 400 }
foreach ($c in ($Clicks -split ';' | Where-Object { $_ })) {
  $x, $y = $c -split ',' | ForEach-Object { [int]$_ }
  Focus-Rm
  [RmUi]::SetCursorPos($x, $y) | Out-Null; [RmUi]::mouse_event(2, 0, 0, 0, 0); [RmUi]::mouse_event(4, 0, 0, 0, 0)
  Start-Sleep -Milliseconds $WaitMs
}
if ($Shot) { Focus-Rm; $b = New-Object Drawing.Bitmap 2000, 1221; [Drawing.Graphics]::FromImage($b).CopyFromScreen(0, 0, 0, 0, $b.Size); $b.Save($Shot); "shot $Shot" }
