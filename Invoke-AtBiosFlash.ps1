# Invoke-AtBiosFlash.ps1
# Drives Gigabyte @BIOS (FlashBios.exe) through Windows UI Automation to flash a
# BIOS file with no human click. Dot-sourced by Update-BIOS.ps1. Plain ASCII.
#
# Screens (mapped on this PC 2026-12-08, @BIOS 4.26.0930.1, no flash was started):
#   main  : updateFromFileToggleButton  -> opens the 'filePicker' window
#   picker: ListViewItem rows (file names), btnOK
#   main  : _txtboxPathSetting shows the chosen path, _btnNextSetting (Next)
#   main  : WARNING page (_txtWarnMessage). _btnNextSetting = OK = START FLASH,
#           _btnBackSetting = Cancel. After OK the PC reboots itself.
#
# SAFETY RULES (each one aborts BEFORE the flash starts):
#   - @BIOS must report this board (X870E AORUS PRO) and the live BIOS version.
#   - The picker row, the path box and the WARNING page must all match.
#   - Every mouse click is first checked with ElementFromPoint: the pixel must
#     belong to the FlashBios process, otherwise nothing is clicked.
#   - No keystrokes are ever sent (they could land in another window).
#   - After the final OK the script NEVER kills @BIOS (killing mid-flash bricks).
#   - -DryRun does every step except the final OK, then presses Cancel.

# Compiler variables of a removed Visual Studio make Add-Type fail ("Invalid search path ... LIB"); not needed here.
foreach ($n in 'LIB', 'INCLUDE', 'LIBPATH') { Remove-Item -LiteralPath ('Env:' + $n) -ErrorAction SilentlyContinue }
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, WindowsBase
if (-not ('AtbNative' -as [type])) {
    Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public class AtbNative {
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr v);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint x, uint y, uint d, UIntPtr e);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
    [DllImport("user32.dll")] public static extern void keybd_event(byte b, byte s, uint f, UIntPtr e);
    [DllImport("kernel32.dll")] public static extern uint SetThreadExecutionState(uint f);
    public static void DpiInit() {
        try { if (!SetProcessDpiAwarenessContext(new IntPtr(-4))) SetProcessDPIAware(); } catch { try { SetProcessDPIAware(); } catch { } }
    }
    [StructLayout(LayoutKind.Sequential)] public struct PT { public int X, Y; }
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out PT p);
    [DllImport("user32.dll")] public static extern bool BlockInput(bool b);
    [StructLayout(LayoutKind.Sequential)] public struct RC { public int L, T, R, B; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RC r);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int w, int t, uint f);
    // Centres a window on the main screen (its top left corner is always 0,0) when any part of it is elsewhere.
    public static void ToMain(IntPtr h, int sw, int sh) {
        for (int i = 0; i < 2; i++) {
            RC r; if (!GetWindowRect(h, out r)) return;
            if (r.L >= 0 && r.T >= 0 && r.R <= sw && r.B <= sh) return;
            SetWindowPos(h, IntPtr.Zero, Math.Max(0, (sw - (r.R - r.L)) / 2), Math.Max(0, (sh - (r.B - r.T)) / 2), 0, 0, 0x0015);
            System.Threading.Thread.Sleep(250);
        }
    }
    // Moves and clicks while real mouse and keyboard input is held back for a moment, so nothing can push the
    // pointer away in between. Returns false (no click made) when the pointer is not on the target.
    public static bool Click(int x, int y) {
        BlockInput(true);
        try {
            PT p = new PT();
            for (int t = 0; t < 5; t++) {
                SetCursorPos(x, y);
                System.Threading.Thread.Sleep(120);
                GetCursorPos(out p);
                if (Math.Abs(p.X - x) <= 2 && Math.Abs(p.Y - y) <= 2) break;
            }
            if (Math.Abs(p.X - x) > 2 || Math.Abs(p.Y - y) > 2) return false;
            mouse_event(1, 1, 0, 0, UIntPtr.Zero);   // a real move, so the button sees the pointer enter
            System.Threading.Thread.Sleep(120);
            mouse_event(2, 0, 0, 0, UIntPtr.Zero);
            System.Threading.Thread.Sleep(90);
            mouse_event(4, 0, 0, 0, UIntPtr.Zero);
            return true;
        } finally { BlockInput(false); }
    }
    public static void Front(IntPtr h) {
        ShowWindow(h, 9);
        keybd_event(0x12, 0, 0, UIntPtr.Zero);
        SetForegroundWindow(h);
        keybd_event(0x12, 0, 2, UIntPtr.Zero);
    }
}
"@
}
[AtbNative]::DpiInit()

$script:AtbPid = 0
$script:AtbLog = {}

function Write-Atb { param([string]$Text) & $script:AtbLog ('[@BIOS] ' + $Text) }

function Get-AtbTops {
    $c = New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::ProcessIdProperty, $script:AtbPid)
    @([Windows.Automation.AutomationElement]::RootElement.FindAll([Windows.Automation.TreeScope]::Children, $c))
}
function Find-AtbById {
    param($Root, [string]$Id)
    if (-not $Root) { return $null }
    $Root.FindFirst([Windows.Automation.TreeScope]::Descendants, (New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::AutomationIdProperty, $Id)))
}
function Find-AtbAnyById {
    param([string]$Id)
    foreach ($t in (Get-AtbTops)) { $e = Find-AtbById $t $Id; if ($e) { return $e } }
    $null
}
function Get-AtbTopByName {
    param([string]$Name)
    foreach ($t in (Get-AtbTops)) { if ($t.Current.Name -eq $Name) { return $t } }
    $null
}
function Get-AtbTexts {
    param($Root)
    $cond = New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::ControlTypeProperty, [Windows.Automation.ControlType]::Text)
    @($Root.FindAll([Windows.Automation.TreeScope]::Descendants, $cond) | ForEach-Object { $_.Current.Name } | Where-Object { $_ })
}
function Wait-Atb {
    param([scriptblock]$Test, [int]$TimeoutSec = 30, [string]$What = 'condition')
    $end = (Get-Date).AddSeconds($TimeoutSec)
    while ((Get-Date) -lt $end) {
        if ($script:AtbProc -and $script:AtbProc.HasExited) { throw ('@BIOS exited while waiting for ' + $What) }
        $r = $null
        try { $r = & $Test } catch { $r = $null }
        if ($r) { return $r }
        Start-Sleep -Milliseconds 400
    }
    throw ('timeout waiting for ' + $What)
}
function Get-AtbTopOf {
    param($El)
    $walker = [Windows.Automation.TreeWalker]::ControlViewWalker
    $cur = $El
    while ($true) {
        $p = $walker.GetParent($cur)
        if (-not $p -or $p -eq [Windows.Automation.AutomationElement]::RootElement -or [Windows.Automation.Automation]::Compare($p, [Windows.Automation.AutomationElement]::RootElement)) { return $cur }
        $cur = $p
    }
}
function Invoke-AtbClick {
    # Clicks the centre of an element after proving the pixel belongs to FlashBios.
    param($El, [string]$Label)
    $ok = $false
    $diag = ''
    try { $El.GetCurrentPattern([Windows.Automation.ScrollItemPattern]::Pattern).ScrollIntoView(); Start-Sleep -Milliseconds 500 } catch { }
    for ($try = 1; $try -le 6; $try++) {
        $r = $El.Current.BoundingRectangle
        if ($r.IsEmpty -or $r.Width -lt 5 -or $r.Height -lt 5) { Start-Sleep -Milliseconds 500; continue }
        $top = Get-AtbTopOf $El
        $h = $top.Current.NativeWindowHandle
        if ($h -ne 0) {
            $pb = [Windows.Forms.Screen]::PrimaryScreen.Bounds
            [AtbNative]::ToMain([IntPtr]$h, $pb.Width, $pb.Height)
            [AtbNative]::Front([IntPtr]$h)
        }
        Start-Sleep -Milliseconds 400
        $r = $El.Current.BoundingRectangle
        $x = [int]($r.X + $r.Width / 2); $y = [int]($r.Y + $r.Height / 2)
        $vs = [Windows.Forms.SystemInformation]::VirtualScreen
        if ($x -lt $vs.Left -or $x -ge $vs.Right -or $y -lt $vs.Top -or $y -ge $vs.Bottom) { Start-Sleep -Milliseconds 500; continue }
        $hit = $null
        try { $hit = [Windows.Automation.AutomationElement]::FromPoint((New-Object Windows.Point($x, $y))) } catch { }
        $diag = ('x=' + $x + ' y=' + $y + ' rect=' + $r + ' hit=' + $(if ($hit) { $hit.Current.ProcessId.ToString() + ':' + $hit.Current.Name } else { 'none' }))
        if ($hit -and $hit.Current.ProcessId -eq $script:AtbPid) {
            if ([AtbNative]::Click($x, $y)) { $ok = $true; break }
            $diag += ' pointer moved away'
        }
        Start-Sleep -Milliseconds 500
    }
    if (-not $ok) { throw ('refused to click "' + $Label + '": the pixel is not owned by FlashBios (another window is in the way, or the screen is locked) ' + $diag) }
    Write-Atb ('clicked ' + $Label)
}

function Stop-AtbSafe {
    # Only ever used BEFORE the flash has started.
    Get-Process -Name FlashBios -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
}

function Invoke-AtBiosFlash {
    param(
        [Parameter(Mandatory)][string]$FilePath,
        [Parameter(Mandatory)][string]$ExpectedBoard,
        [Parameter(Mandatory)][string]$CurrentVersion,
        [scriptblock]$Log = { param($t) Write-Host $t },
        [scriptblock]$BeforeFlash = {},
        [switch]$DryRun,
        [int]$FlashTimeoutMin = 25
    )
    Add-Type -AssemblyName System.Windows.Forms
    $script:AtbLog = $Log
    $exe = 'C:\Program Files (x86)\GIGABYTE\@BIOS\FlashBios.exe'
    if (-not (Test-Path -LiteralPath $exe)) { return @{ Result = 'abort'; Reason = '@BIOS not installed' } }
    if (-not (Test-Path -LiteralPath $FilePath)) { return @{ Result = 'abort'; Reason = ('file missing: ' + $FilePath) } }

    # keep the PC awake and the display on while the UI is driven
    [void][AtbNative]::SetThreadExecutionState([uint32]2147483651)
    try { (New-Object -ComObject Shell.Application).MinimizeAll() } catch { }
    Stop-AtbSafe
    Start-Sleep -Seconds 1
    $script:AtbProc = Start-Process -FilePath $exe -PassThru
    $script:AtbPid = $script:AtbProc.Id
    $flashStarted = $false
    try {
        $main = Wait-Atb -TimeoutSec 60 -What '@BIOS main window' -Test {
            foreach ($t in (Get-AtbTops)) { if (Find-AtbById $t 'updateFromFileToggleButton') { return $t } }
        }
        Start-Sleep -Seconds 2

        # 1. @BIOS must identify THIS board and the live BIOS version.
        $verEl = Wait-Atb -TimeoutSec 30 -What 'board/version text' -Test { Find-AtbAnyById '_txtBiosVersion' }
        # @BIOS first shows a placeholder ("Message") while it reads the board: wait for the real text, up to 90 s.
        $verText = ''
        $verEnd = (Get-Date).AddSeconds(90)
        do {
            try { $verText = (Find-AtbAnyById '_txtBiosVersion').Current.Name } catch { }
            if ($verText -match [regex]::Escape($ExpectedBoard) -and $verText -match ('\b' + [regex]::Escape($CurrentVersion) + '\b')) { break }
            Start-Sleep -Milliseconds 500
        } while ((Get-Date) -lt $verEnd)
        Write-Atb ('@BIOS reports: ' + $verText)
        if ($verText -notmatch [regex]::Escape($ExpectedBoard) -or $verText -notmatch ('\b' + [regex]::Escape($CurrentVersion) + '\b')) {
            Stop-AtbSafe
            return @{ Result = 'abort'; Reason = ('@BIOS board/version "' + $verText + '" does not match "' + $ExpectedBoard + ' ' + $CurrentVersion + '"') }
        }

        # 2. Update from File -> picker
        Invoke-AtbClick (Find-AtbById $main 'updateFromFileToggleButton') 'Update from File'
        $picker = $null
        for ($c = 1; $c -le 4 -and -not $picker; $c++) {
            try { $picker = Wait-Atb -TimeoutSec 10 -What 'file picker' -Test { Get-AtbTopByName 'filePicker' } }
            catch {
                if ($c -eq 4 -or $_.Exception.Message -notlike 'timeout*') { throw }
                Write-Atb 'the button did not react, clicking it again'
                Invoke-AtbClick (Find-AtbById $main 'updateFromFileToggleButton') 'Update from File'
            }
        }
        Start-Sleep -Seconds 2
        $leaf = Split-Path $FilePath -Leaf
        $rowCond = New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::ClassNameProperty, 'ListViewItem')
        $row = Wait-Atb -TimeoutSec 20 -What ('picker row ' + $leaf) -Test {
            foreach ($r in @($picker.FindAll([Windows.Automation.TreeScope]::Descendants, $rowCond))) {
                if ((Get-AtbTexts $r) -contains $leaf) { return $r }
            }
        }
        Invoke-AtbClick $row ('file row ' + $leaf)
        Start-Sleep -Milliseconds 800
        Invoke-AtbClick (Find-AtbById $picker 'btnOK') 'picker OK'
        [void](Wait-Atb -TimeoutSec 15 -What 'picker closed' -Test { -not (Get-AtbTopByName 'filePicker') })

        # 3. Path box must be exactly our file, then Next
        $main = Wait-Atb -TimeoutSec 10 -What 'main window' -Test { foreach ($t in (Get-AtbTops)) { if (Find-AtbById $t '_txtboxPathSetting') { return $t } } }
        $pathBox = Find-AtbById $main '_txtboxPathSetting'
        $shown = $pathBox.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).Current.Value
        Write-Atb ('@BIOS file path: ' + $shown)
        if ($shown.ToLowerInvariant() -ne $FilePath.ToLowerInvariant()) {
            Stop-AtbSafe
            return @{ Result = 'abort'; Reason = ('picked path "' + $shown + '" is not "' + $FilePath + '"') }
        }
        $next = Find-AtbById $main '_btnNextSetting'
        [void](Wait-Atb -TimeoutSec 10 -What 'Next enabled' -Test { (Find-AtbById $main '_btnNextSetting').Current.IsEnabled })
        Invoke-AtbClick $next 'Next'

        # 4. WARNING page must be showing
        $warn = Wait-Atb -TimeoutSec 30 -What 'WARNING page' -Test { Find-AtbAnyById '_txtWarnMessage' }
        $warnText = $warn.Current.Name
        Write-Atb ('WARNING page: ' + $warnText)
        if ($warnText -notmatch 'update the BIOS') {
            Stop-AtbSafe
            return @{ Result = 'abort'; Reason = ('unexpected WARNING text: ' + $warnText) }
        }

        if ($DryRun) {
            Write-Atb 'DRY RUN: pressing Cancel on the WARNING page. Nothing is flashed.'
            Invoke-AtbClick (Find-AtbAnyById '_btnBackSetting') 'Cancel'
            Start-Sleep -Seconds 2
            Stop-AtbSafe
            return @{ Result = 'dryrun-ok' }
        }

        # 5. Last gate: caller queues state/tasks, then we press OK.
        & $BeforeFlash
        $okBtn = Find-AtbAnyById '_btnNextSetting'
        $okName = ((Get-AtbTexts $okBtn) -join '')
        if ($okName -ne 'OK') {
            Stop-AtbSafe
            return @{ Result = 'abort'; Reason = ('final button reads "' + $okName + '", not OK') }
        }
        Write-Atb 'FLASH STARTS NOW (pressing OK on the WARNING page). Do not touch the PC.'
        $flashStarted = $true
        try { Invoke-AtbClick $okBtn 'WARNING OK (start flash)' }
        catch {
            # "refused to click" is thrown only when no click was made, so the flash did not start.
            if ($_.Exception.Message -like 'refused to click*') { $flashStarted = $false }
            throw
        }

        # 6. Watch: answer only affirmative prompts, never kill, wait for reboot.
        $seen = @{}
        $end = (Get-Date).AddMinutes($FlashTimeoutMin)
        $exitedAt = $null
        while ((Get-Date) -lt $end) {
            if ($script:AtbProc.HasExited) {
                if (-not $exitedAt) { $exitedAt = Get-Date; Write-Atb '@BIOS process exited; waiting for the automatic reboot.' }
                if (((Get-Date) - $exitedAt).TotalSeconds -gt 300) { break }
                Start-Sleep -Seconds 2
                continue
            }
            foreach ($t in (Get-AtbTops)) {
                $texts = Get-AtbTexts $t
                $sig = ($t.Current.Name + '|' + ($texts -join '|'))
                if (-not $seen.ContainsKey($sig)) { $seen[$sig] = $true; Write-Atb ('screen: ' + $sig) }
                if ($t.Current.Name -eq 'filePicker') { continue }
                $btnCond = New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::ControlTypeProperty, [Windows.Automation.ControlType]::Button)
                foreach ($b in @($t.FindAll([Windows.Automation.TreeScope]::Descendants, $btnCond))) {
                    $bt = ((Get-AtbTexts $b) -join '')
                    if (-not $bt) { $bt = $b.Current.Name }
                    $id = $b.Current.AutomationId
                    $isMsgBox = ($t.Current.ClassName -eq '#32770')
                    $isFlowBtn = ($id -eq '_btnNextSetting')
                    if (($isMsgBox -or $isFlowBtn) -and $b.Current.IsEnabled -and $bt -match '^(OK|Yes|Continue)$' -and -not $b.Current.BoundingRectangle.IsEmpty) {
                        $k = 'click|' + $sig + '|' + $bt
                        if (-not $seen.ContainsKey($k)) {
                            $seen[$k] = $true
                            try { Invoke-AtbClick $b ('prompt button ' + $bt) } catch { Write-Atb ('prompt click skipped: ' + $_.Exception.Message) }
                        }
                    }
                }
            }
            Start-Sleep -Seconds 2
        }
        return @{ Result = 'flash-requested'; ProcessExited = $script:AtbProc.HasExited }
    }
    catch {
        $msg = $_.Exception.Message
        Write-Atb ('ERROR: ' + $msg)
        if (-not $flashStarted) { Stop-AtbSafe; return @{ Result = 'abort'; Reason = $msg } }
        return @{ Result = 'flash-requested'; Error = $msg }
    }
    finally {
        if (-not $flashStarted) { [void][AtbNative]::SetThreadExecutionState([uint32]2147483648) }
    }
}


