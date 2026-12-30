//! Open GIGABYTE Control Center at the end of the run, ready to use.
//! Discovery order: installed-GCC detection, Program Files\GIGABYTE search, Start Menu shortcut.
//! Start is detached: ShellExecuteEx hands the process to the shell, we keep no handle after a short wait,
//! so GCC keeps running after DriverForge exits. Never called from tests (tests cover path resolution only).
#![allow(dead_code)]
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::gcc_detect;

/// Program Files roots searched for a GIGABYTE GCC executable when detection finds nothing.
const GIGABYTE_SUBDIR: &str = r"GIGABYTE";
/// Start Menu roots (relative to ProgramData / APPDATA).
const START_MENU_REL: &str = r"Microsoft\Windows\Start Menu\Programs";
/// Exact Authenticode publisher name required before GCC is started (exact match, not substring).
const GIGABYTE_SIGNER: &str = "GIGABYTE TECHNOLOGY Co., Ltd.";
/// Exact publisher names GIGABYTE signs GCC.exe with (the installed GCC.exe uses the hyphenated legal name).
const GIGABYTE_LAUNCH_SIGNERS: &[&str] = &["GIGABYTE TECHNOLOGY Co., Ltd.", "GIGA-BYTE TECHNOLOGY CO., LTD."];
/// Window title of GIGABYTE Control Center; windows with this title count even when owned by another process.
const GCC_WINDOW_TITLE: &str = "GIGABYTE Control Center";
/// How long to wait for a verified window (main window or error dialog) before a relaunch or failure.
const WINDOW_WAIT: Duration = Duration::from_secs(30);

/// True when a file name looks like the GCC executable (not an uninstaller or setup program).
fn is_gcc_exe_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    if !n.ends_with(".exe") { return false; }
    if n.contains("unins") || n.contains("setup") || n.contains("update") || n.contains("crash") { return false; }
    n.starts_with("gcc") || (n.contains("control") && n.contains("center"))
}

/// True when a Start Menu shortcut name points at GIGABYTE Control Center.
fn is_gcc_shortcut_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    if !n.ends_with(".lnk") { return false; }
    n.contains("gigabyte control center") || n.starts_with("gcc")
}

/// Executable path from an App Paths / shortcut command line: `"C:\x\GCC.exe" --arg` -> `C:\x\GCC.exe`.
fn exe_from_command_line(cmd: &str) -> Option<PathBuf> {
    let t = cmd.trim();
    let path = if let Some(rest) = t.strip_prefix('"') {
        rest.split('"').next()?
    } else {
        t.split(" --").next().unwrap_or(t).trim()
    };
    if path.is_empty() { None } else { Some(PathBuf::from(path)) }
}

/// First candidate that is an existing file with a GCC-looking name.
fn first_gcc_file<I: IntoIterator<Item = PathBuf>>(candidates: I) -> Option<PathBuf> {
    candidates.into_iter().find(|p| {
        p.is_file() && p.file_name().map(|n| is_gcc_exe_name(&n.to_string_lossy())).unwrap_or(false)
    })
}

/// GCC executable under `root`, depth <= 2 (GIGABYTE\<product>\<version>\GCC.exe layouts).
fn find_under(root: &Path) -> Option<PathBuf> {
    let mut stack = vec![(root.to_path_buf(), 0u8)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let mut subdirs = Vec::new();
        let mut files = Vec::new();
        for ent in rd.flatten() {
            let p = ent.path();
            if p.is_dir() { if depth < 2 { subdirs.push(p); } } else { files.push(p); }
        }
        if let Some(hit) = first_gcc_file(files) { return Some(hit); }
        stack.extend(subdirs.into_iter().map(|d| (d, depth + 1)));
    }
    None
}

/// Program Files\GIGABYTE (both 64-bit and x86) roots from the environment, falling back to defaults.
fn gigabyte_roots() -> Vec<PathBuf> {
    ["ProgramFiles", "ProgramFiles(x86)"]
        .iter()
        .filter_map(|v| std::env::var_os(v).map(PathBuf::from))
        .map(|p| p.join(GIGABYTE_SUBDIR))
        .collect()
}

/// Start Menu program roots (all-users and current user).
fn start_menu_roots() -> Vec<PathBuf> {
    ["ProgramData", "APPDATA"]
        .iter()
        .filter_map(|v| std::env::var_os(v).map(PathBuf::from))
        .map(|p| p.join(START_MENU_REL))
        .collect()
}

/// `.lnk` files whose names match GCC, searched under `root` to depth 3.
fn gcc_shortcuts_under(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0u8)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for ent in rd.flatten() {
            let p = ent.path();
            if p.is_dir() {
                if depth < 3 { stack.push((p, depth + 1)); }
            } else if p.file_name().map(|n| is_gcc_shortcut_name(&n.to_string_lossy())).unwrap_or(false) {
                out.push(p);
            }
        }
    }
    out
}

/// Target exe of a .lnk file via IShellLinkW (COM). None when the link cannot be read or target is not a file.
fn shortcut_target(lnk: &Path) -> Option<PathBuf> {
    use windows::core::{Interface, HSTRING, PCWSTR};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED, STGM_READ,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let owned = hr.is_ok();
    let result = (|| unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        let wide = HSTRING::from(lnk.as_os_str());
        file.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let p = PathBuf::from(String::from_utf16_lossy(&buf[..len]));
        if p.is_file() { Some(p) } else { None }
    })();
    if owned && hr != windows::Win32::Foundation::S_FALSE {
        unsafe { CoUninitialize() };
    }
    result
}

/// Find the GCC executable: detection (registry, InstallLocation, App Paths), then Program Files\GIGABYTE,
/// then Start Menu shortcuts. None when nothing usable exists.
pub fn find_gcc_exe() -> Option<PathBuf> {
    if let Some(p) = gcc_detect::detect().and_then(|g| g.exe).filter(|p| p.is_file()) {
        return Some(p);
    }
    for root in gigabyte_roots() {
        if root.is_dir() {
            if let Some(p) = find_under(&root) { return Some(p); }
        }
    }
    for root in start_menu_roots() {
        for lnk in gcc_shortcuts_under(&root) {
            if let Some(p) = shortcut_target(&lnk).filter(|p| is_gcc_exe_name(&p.file_name().unwrap_or_default().to_string_lossy())) {
                return Some(p);
            }
        }
    }
    None
}

/// Start an app that runs as administrator anyway (AMD Ryzen Master) directly from this elevated process. It then
/// inherits `quiet_crashes`: if it ever crashes, Windows ends it without leaving an empty error box on screen.
/// The app gets none of this program's handles: with the output pipe inherited, a terminal that reads DriverForge
/// through a pipe would wait until the app is closed.
fn start_elevated(exe: &Path) -> Result<(), String> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{CreateProcessW, CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS, PROCESS_INFORMATION, STARTUPINFOW};
    let dir = exe.parent().ok_or_else(|| format!("no folder for {}", exe.display()))?;
    let (file, folder) = (HSTRING::from(exe.as_os_str()), HSTRING::from(dir.as_os_str()));
    let base = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
    let start = |flags| unsafe {
        let si = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
        let mut pi = PROCESS_INFORMATION::default();
        CreateProcessW(PCWSTR(file.as_ptr()), None, None, None, false, flags, None, PCWSTR(folder.as_ptr()), &si, &mut pi)?;
        let _ = CloseHandle(pi.hThread);
        let _ = CloseHandle(pi.hProcess);
        windows::core::Result::Ok(())
    };
    // Outside the terminal's job, so closing the terminal never closes the app; not every job allows that.
    start(base | CREATE_BREAKAWAY_FROM_JOB).or_else(|_| start(base)).map_err(|e| format!("could not start {}: {e}", exe.display()))
}

/// Crashes of this program and of everything it starts end quietly instead of leaving an error box on screen.
pub fn quiet_crashes() {
    use windows::Win32::System::Diagnostics::Debug::{SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX};
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX) };
}

/// Start `exe` as the interactive desktop user: Shell.Application::ShellExecute runs in explorer.exe,
/// so the app does not inherit this process's elevation. Exe and folder are separate BSTR arguments (no cmd, no shell string).
/// The window is verified by the caller (`wait_for_window`), not here.
fn start_detached(exe: &Path) -> Result<(), String> {
    if exe.file_name().is_some_and(|n| n.eq_ignore_ascii_case("AMD Ryzen Master.exe")) && crate::installer::is_admin() {
        return start_elevated(exe);
    }
    use windows::core::{BSTR, GUID, PCWSTR, w};
    use windows::Win32::System::Com::{
        CLSIDFromProgID, CoCreateInstance, CoInitializeEx, CoUninitialize, IDispatch, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED, DISPATCH_METHOD, DISPPARAMS,
    };
    use windows::Win32::System::Variant::VARIANT;

    let dir = exe.parent().ok_or_else(|| format!("no folder for {}", exe.display()))?;
    let file = BSTR::from(exe.as_os_str().to_string_lossy().as_ref());
    let folder = BSTR::from(dir.as_os_str().to_string_lossy().as_ref());
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let owned = hr.is_ok();
    let result = unsafe {
        (|| -> Result<(), String> {
            let clsid = CLSIDFromProgID(w!("Shell.Application")).map_err(|e| format!("Shell.Application unavailable: {e}"))?;
            let shell: IDispatch = CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("Shell.Application unavailable: {e}"))?;
            let name = w!("ShellExecute");
            let mut dispid = 0i32;
            shell
                .GetIDsOfNames(&GUID::zeroed(), &PCWSTR(name.as_ptr()), 1, 0, &mut dispid)
                .map_err(|e| format!("ShellExecute not found: {e}"))?;
            // Arguments are passed in reverse order: Show, Operation, Directory, Arguments, File.
            let mut args = [
                VARIANT::from(1i32),
                VARIANT::from(BSTR::from("open")),
                VARIANT::from(folder),
                VARIANT::from(BSTR::new()),
                VARIANT::from(file),
            ];
            let params = DISPPARAMS {
                rgvarg: args.as_mut_ptr(),
                rgdispidNamedArgs: std::ptr::null_mut(),
                cArgs: args.len() as u32,
                cNamedArgs: 0,
            };
            shell
                .Invoke(dispid, &GUID::zeroed(), 0, DISPATCH_METHOD, &params, None, None, None)
                .map_err(|e| format!("could not start {}: {e}", exe.display()))?;
            Ok(())
        })()
    };
    if owned {
        unsafe { CoUninitialize() };
    }
    result
}

/// Window state of the started app, decided from its top-level visible windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowState {
    Ready,
    ErrorDialog,
    Pending,
}

/// Title of an error/crash dialog ("There was a problem with NVIDIA App", "... has stopped working").
fn is_error_title(title: &str) -> bool {
    let t = title.to_ascii_lowercase();
    t.contains("problem with") || t.contains("has stopped working") || t.contains("relaunch")
}

/// Error dialogs win over normal windows; a visible titled window means Ready; nothing visible means Pending.
fn classify(windows: &[(bool, String)]) -> WindowState {
    let visible: Vec<&String> = windows.iter().filter(|(v, t)| *v && !t.trim().is_empty()).map(|(_, t)| t).collect();
    if visible.iter().any(|t| is_error_title(t)) {
        WindowState::ErrorDialog
    } else if visible.is_empty() {
        WindowState::Pending
    } else {
        WindowState::Ready
    }
}

/// (visible, title, pid) of every top-level window.
fn top_level_windows() -> Vec<(bool, String, u32)> {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible};

    unsafe extern "system" fn collect(hwnd: HWND, lp: LPARAM) -> BOOL {
        let out = &mut *(lp.0 as *mut Vec<(bool, String, u32)>);
        let mut buf = [0u16; 512];
        let n = GetWindowTextW(hwnd, &mut buf).max(0) as usize;
        let title = String::from_utf16_lossy(&buf[..n]);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        out.push((IsWindowVisible(hwnd).as_bool(), title, pid));
        BOOL(1)
    }

    let mut found: Vec<(bool, String, u32)> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut found as *mut _ as isize));
    }
    found
}

/// True when process `pid` runs an image inside `dir` (the app itself or its helpers).
fn pid_runs_under(pid: u32, dir: &Path) -> bool {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    if pid == 0 { return false; }
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        ok && Path::new(&String::from_utf16_lossy(&buf[..len as usize])).starts_with(dir)
    }
}

/// True when a window title contains `hint` (case-insensitive). Empty hint never matches.
fn matches_hint(title: &str, hint: &str) -> bool {
    !hint.is_empty() && title.to_ascii_lowercase().contains(&hint.to_ascii_lowercase())
}

/// Windows of this app: owned by a process running under the exe folder, or titled with the app name (any process).
fn instance_windows(exe: &Path, hint: &str) -> Vec<(bool, String)> {
    let Some(dir) = exe.parent() else { return Vec::new() };
    top_level_windows().into_iter()
        .filter(|(_, t, pid)| matches_hint(t, hint) || pid_runs_under(*pid, dir))
        .map(|(v, t, _)| (v, t))
        .collect()
}

/// Before starting: reuse a live window, wait on an instance that has no visible window yet, or start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartAction {
    Reuse,
    Wait,
    Start,
}

fn start_action(existing: &[(bool, String)]) -> StartAction {
    match classify(existing) {
        WindowState::Ready => StartAction::Reuse,
        WindowState::Pending if !existing.is_empty() => StartAction::Wait,
        _ => StartAction::Start,
    }
}

/// Poll the app's windows until Ready or an error dialog shows, or `timeout` passes.
fn wait_for_window(exe: &Path, hint: &str, timeout: Duration) -> WindowState {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let state = classify(&instance_windows(exe, hint));
        if state != WindowState::Pending || std::time::Instant::now() >= deadline {
            return state;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// True when a process with the exe's file name is alive (tasklist, no window needed).
fn process_running(exe: &Path) -> bool {
    use std::os::windows::process::CommandExt;
    let Some(name) = exe.file_name().map(|n| n.to_string_lossy().to_string()) else { return false };
    std::process::Command::new("tasklist").args(["/FI", &format!("IMAGENAME eq {name}"), "/NH"]).creation_flags(0x0800_0000).output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains(&name.to_ascii_lowercase())).unwrap_or(false)
}

/// Reuse a running instance when one has a live window; otherwise start `exe` and verify its window.
/// One relaunch on failure. Err with the reason when both attempts fail.
pub fn launch_verified(exe: &Path, hint: &str) -> Result<(), String> {
    let mut last = String::new();
    for attempt in 1..=2 {
        match start_action(&instance_windows(exe, hint)) {
            StartAction::Reuse => return Ok(()),
            StartAction::Wait => {}
            StartAction::Start => start_detached(exe)?,
        }
        match wait_for_window(exe, hint, WINDOW_WAIT) {
            WindowState::Ready => return Ok(()),
            WindowState::ErrorDialog => last = format!("attempt {attempt}: error dialog shown by {}", exe.display()),
            WindowState::Pending => {
                // Running in the tray without a window is not "open": starting it again makes it show its window.
                if process_running(exe) {
                    start_detached(exe)?;
                    if wait_for_window(exe, hint, WINDOW_WAIT) == WindowState::Ready { return Ok(()); }
                    last = format!("attempt {attempt}: running in the tray but no window appeared");
                } else {
                    last = format!("attempt {attempt}: no window within {}s", WINDOW_WAIT.as_secs())
                }
            }
        }
    }
    Err(format!("{} did not open cleanly after relaunch ({last}); reinstall needed", exe.display()))
}

/// True when the app shows a live window right now.
pub fn is_open(exe: &Path, hint: &str) -> bool {
    classify(&instance_windows(exe, hint)) == WindowState::Ready
}

/// Open `exe` and make sure it stays open: some apps show a window and exit seconds later on their first start
/// (AMD Ryzen Master while its kernel driver loads). Relaunched up to `tries` times. `check`/`open`/`wait` injected for tests.
fn open_and_hold(tries: u32, open: &dyn Fn() -> Result<(), String>, check: &dyn Fn() -> bool, wait: &dyn Fn()) -> Result<(), String> {
    let mut last = String::new();
    for t in 1..=tries {
        match open() {
            Ok(()) => {
                wait();
                if check() { return Ok(()); }
                last = "its window closed again by itself".into();
            }
            Err(e) => last = e,
        }
        crate::log::info(&format!("app start {t} of {tries} did not hold: {last}"));
    }
    Err(format!("{last} ({tries} starts tried)"))
}

pub fn launch_stable(exe: &Path, hint: &str, settle: Duration) -> Result<(), String> {
    open_and_hold(4, &|| launch_verified(exe, hint), &|| is_open(exe, hint), &|| std::thread::sleep(settle))
}

/// Where a window of size `w`x`h` goes on the main screen's work area (left, top, right, bottom): centred, never
/// larger than the screen and never partly outside it.
fn main_screen_rect(work: (i32, i32, i32, i32), w: i32, h: i32) -> (i32, i32, i32, i32) {
    let (sw, sh) = (work.2 - work.0, work.3 - work.1);
    let (w, h) = (w.clamp(200, sw.max(200)), h.clamp(150, sh.max(150)));
    (work.0 + (sw - w).max(0) / 2, work.1 + (sh - h).max(0) / 2, w, h)
}

/// Put the app's visible windows on the main screen, un-minimised and in front. Windows that are already there are
/// only brought forward. Returns how many windows are NOT on the main screen afterwards (0 = all fine).
pub fn show_on_main_screen(exe: &Path, hint: &str) -> usize {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY};
    use windows::Win32::UI::WindowsAndMessaging::*;

    unsafe extern "system" fn collect(hwnd: HWND, lp: LPARAM) -> BOOL {
        (*(lp.0 as *mut Vec<HWND>)).push(hwnd);
        BOOL(1)
    }
    let Some(dir) = exe.parent() else { return 0 };
    let mut off = 0;
    unsafe {
        // Real pixels: with scaled screens an unaware program gets translated coordinates and its moves go nowhere.
        use windows::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
        let old = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut all: Vec<HWND> = Vec::new();
        let _ = EnumWindows(Some(collect), LPARAM(&mut all as *mut _ as isize));
        let main = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(main, &mut mi).as_bool() { return 0; }
        let work = (mi.rcWork.left, mi.rcWork.top, mi.rcWork.right, mi.rcWork.bottom);
        for h in all {
            let mut buf = [0u16; 512];
            let n = GetWindowTextW(h, &mut buf).max(0) as usize;
            let title = String::from_utf16_lossy(&buf[..n]);
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            // Untitled helpers and overlays keep their place.
            if !IsWindowVisible(h).as_bool() || title.is_empty() || title.to_ascii_lowercase().contains("overlay") { continue; }
            if !(matches_hint(&title, hint) || pid_runs_under(pid, dir)) { continue; }
            let elsewhere = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) != main;
            // Already shown on the main screen by an earlier call and still there: left alone.
            if !elsewhere && !IsIconic(h).as_bool() && !first_time(h.0 as isize) { continue; }
            // A window that is still loading is never moved or raised: AMD Ryzen Master freezes for seconds while its
            // kernel driver loads.
            if !wait_responsive(h, Duration::from_secs(20)) {
                crate::log::info(&format!("window '{title}' is not responding, left where it is"));
                if elsewhere { off += 1; }
                continue;
            }
            if IsIconic(h).as_bool() { let _ = ShowWindow(h, SW_RESTORE); }
            if MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) != main {
                let was_max = IsZoomed(h).as_bool();
                if was_max { let _ = ShowWindow(h, SW_RESTORE); }
                // Checked after every try: some apps put themselves back or resize on arrival.
                for _ in 0..6 {
                    if MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) == main { break; }
                    let mut r = RECT::default();
                    if GetWindowRect(h, &mut r).is_err() { break; }
                    let (x, y, w, hh) = main_screen_rect(work, r.right - r.left, r.bottom - r.top);
                    let _ = SetWindowPos(h, None, x, y, w, hh, SWP_NOZORDER | SWP_NOACTIVATE);
                    std::thread::sleep(Duration::from_millis(400));
                }
                if was_max { let _ = ShowWindow(h, SW_MAXIMIZE); }
                if MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) != main { off += 1; }
            }
            // Topmost for a moment, then normal: comes to the front without needing the foreground right.
            let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
            let _ = SetWindowPos(h, Some(HWND_NOTOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
            let _ = SetForegroundWindow(h);
        }
        if !old.is_invalid() { let _ = SetThreadDpiAwarenessContext(old); }
    }
    off
}

/// True the first time this window is seen.
fn first_time(h: isize) -> bool {
    static SEEN: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(Vec::new());
    let mut v = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if v.contains(&h) { false } else { v.push(h); true }
}

/// Wait until the window has answered twice in a row, half a second apart. False when it never does within `limit`.
fn wait_responsive(h: windows::Win32::Foundation::HWND, limit: Duration) -> bool {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{IsHungAppWindow, SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_NULL};
    let end = std::time::Instant::now() + limit;
    let mut good = 0;
    loop {
        let ok = unsafe { !IsHungAppWindow(h).as_bool() && SendMessageTimeoutW(h, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 500, None).0 != 0 };
        good = if ok { good + 1 } else { 0 };
        if good >= 2 { return true; }
        if std::time::Instant::now() >= end { return false; }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// `show_on_main_screen` for GIGABYTE Control Center.
pub fn show_gcc() -> usize { find_gcc_exe().map_or(0, |e| show_on_main_screen(&e, GCC_WINDOW_TITLE)) }

/// End every GCC process so a fresh start loads newly installed modules.
pub fn stop_gcc() {
    for n in ["GCC.exe", "LaunchGCC.exe"] {
        let _ = std::process::Command::new(crate::installer::sys32("taskkill.exe")).args(["/F", "/IM", n]).output();
    }
    std::thread::sleep(Duration::from_secs(2));
}

/// Reason text when no GCC exe exists. A registry version without files = a broken install that must be reinstalled.
fn missing_message(registered_version: Option<&str>) -> String {
    match registered_version {
        Some(v) => format!(
            "GIGABYTE Control Center {v} is registered in Windows but its program files are missing on disk \
             (no GCC exe under Program Files\\GIGABYTE or the Start Menu): broken install, reinstall GIGABYTE Control Center"
        ),
        None => "GIGABYTE Control Center not found (checked installed-software registry, Program Files\\GIGABYTE, Start Menu shortcuts)".to_string(),
    }
}

/// Open GIGABYTE Control Center, ready to use. Err with the reason when it cannot be found, started or verified.
/// Opened even while a restart is pending: a pending restart does not stop the installed version from running.
pub fn launch_gcc() -> Result<(), String> {
    let exe = find_gcc_exe().ok_or_else(|| missing_message(gcc_detect::detect().map(|g| g.version).as_deref()))?;
    gate_signer(&exe)?;
    launch_stable(&exe, GCC_WINDOW_TITLE, Duration::from_secs(4))
}

/// Refuse unless `exe` is Authenticode-signed by GIGABYTE (exact publisher name). Runs before any start.
fn gate_signer(exe: &Path) -> Result<(), String> {
    let signer = crate::gcc_pkg::verify_gigabyte_signer(exe)
        .map_err(|e| format!("refusing to launch {}: signature check failed ({e})", exe.display()))?;
    if !GIGABYTE_LAUNCH_SIGNERS.iter().any(|s| s.eq_ignore_ascii_case(&signer)) {
        return Err(format!("refusing to launch {}: signer is '{signer}', expected '{GIGABYTE_SIGNER}'", exe.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_goes_fully_onto_the_main_screen() {
        let work = (0, 0, 3840, 2088);
        assert_eq!(main_screen_rect(work, 1920, 1088), (960, 500, 1920, 1088));
        assert_eq!(main_screen_rect(work, 9000, 9000), (0, 0, 3840, 2088));
        let (x, y, w, h) = main_screen_rect((-1920, 40, 0, 1080), 800, 600);
        assert!(x >= -1920 && x + w <= 0 && y >= 40 && y + h <= 1080);
    }

    #[test]
    fn app_that_closes_itself_is_started_again() {
        // Real case 2026-12-30: Ryzen Master showed "Loading...", exited after 8 s, stayed open on a later start.
        let starts = std::cell::Cell::new(0);
        let open = || { starts.set(starts.get() + 1); Ok(()) };
        assert_eq!(open_and_hold(4, &open, &|| starts.get() == 3, &|| ()), Ok(()));
        assert_eq!(starts.get(), 3);
        assert!(open_and_hold(2, &open, &|| false, &|| ()).unwrap_err().contains("closed again"));
        assert!(open_and_hold(2, &|| Err("missing".into()), &|| true, &|| ()).unwrap_err().contains("missing"));
    }

    #[test]
    fn hyphenated_gigabyte_signer_is_allowed_but_lookalike_is_not() {
        let ok = |s: &str| GIGABYTE_LAUNCH_SIGNERS.iter().any(|a| a.eq_ignore_ascii_case(s));
        assert!(ok("GIGA-BYTE TECHNOLOGY CO., LTD."));
        assert!(ok("GIGABYTE TECHNOLOGY Co., Ltd."));
        assert!(!ok("GIGA-BYTE TECHNOLOGY CO., LTD. Evil"));
    }

    #[test]
    fn missing_message_distinguishes_broken_install() {
        assert!(missing_message(Some("26.10.21.01")).contains("program files are missing"));
        assert!(missing_message(Some("26.10.21.01")).contains("reinstall"));
        assert!(missing_message(None).contains("not found"));
    }

    #[test]
    fn gcc_exe_names() {
        assert!(is_gcc_exe_name("GCC.exe"));
        assert!(is_gcc_exe_name("GIGABYTE Control Center.exe"));
        assert!(is_gcc_exe_name("gcc_launcher.EXE"));
        assert!(!is_gcc_exe_name("unins000.exe"));
        assert!(!is_gcc_exe_name("GCC-setup.exe"));
        assert!(!is_gcc_exe_name("GCC.dll"));
        assert!(!is_gcc_exe_name("MBEasyTune.exe"));
    }

    #[test]
    fn shortcut_names() {
        assert!(is_gcc_shortcut_name("GIGABYTE Control Center.lnk"));
        assert!(is_gcc_shortcut_name("GCC.lnk"));
        assert!(!is_gcc_shortcut_name("GIGABYTE Control Center.url"));
        assert!(!is_gcc_shortcut_name("Notepad.lnk"));
    }

    #[test]
    fn command_line_parsing() {
        assert_eq!(
            exe_from_command_line(r#""C:\Program Files\GIGABYTE\GCC\GCC.exe" --tray"#),
            Some(PathBuf::from(r"C:\Program Files\GIGABYTE\GCC\GCC.exe"))
        );
        assert_eq!(exe_from_command_line(r"C:\x\GCC.exe"), Some(PathBuf::from(r"C:\x\GCC.exe")));
        assert_eq!(exe_from_command_line(r"C:\x\GCC.exe --min"), Some(PathBuf::from(r"C:\x\GCC.exe")));
        assert_eq!(exe_from_command_line("   "), None);
        assert_eq!(exe_from_command_line(r#""""#), None);
    }

    #[test]
    fn first_gcc_file_skips_non_gcc_and_missing() {
        let dir = std::env::temp_dir().join(format!("dfgcc-launch-first-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let uninst = dir.join("unins000.exe");
        let gcc = dir.join("GCC.exe");
        std::fs::write(&uninst, b"x").unwrap();
        std::fs::write(&gcc, b"x").unwrap();
        let hit = first_gcc_file(vec![dir.join("missing-GCC.exe"), uninst.clone(), gcc.clone()]);
        assert_eq!(hit, Some(gcc.clone()));
        assert_eq!(first_gcc_file(vec![uninst]), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn window_state_classification() {
        let w = |v: bool, t: &str| (v, t.to_string());
        assert_eq!(classify(&[]), WindowState::Pending);
        assert_eq!(classify(&[w(false, "GIGABYTE Control Center")]), WindowState::Pending);
        assert_eq!(classify(&[w(true, "")]), WindowState::Pending);
        assert_eq!(classify(&[w(true, "GIGABYTE Control Center")]), WindowState::Ready);
        assert_eq!(
            classify(&[w(true, "GIGABYTE Control Center"), w(true, "There was a problem with NVIDIA App")]),
            WindowState::ErrorDialog
        );
        assert_eq!(classify(&[w(true, "Program has stopped working")]), WindowState::ErrorDialog);
        assert!(!is_error_title("NVIDIA App"));
        assert!(is_error_title("There was a problem with NVIDIA App - Relaunch your app"));
    }

    #[test]
    fn start_action_reuses_running_instance() {
        let w = |v: bool, t: &str| (v, t.to_string());
        // No instance: start a new one.
        assert_eq!(start_action(&[]), StartAction::Start);
        // Live GCC window (any owner): reuse, never start a second instance.
        assert_eq!(start_action(&[w(true, "GIGABYTE Control Center")]), StartAction::Reuse);
        // Instance without a visible window yet: wait, do not start another.
        assert_eq!(start_action(&[w(false, "GIGABYTE Control Center")]), StartAction::Wait);
        // Error dialog from the running instance: relaunch.
        assert_eq!(start_action(&[w(true, "There was a problem with GIGABYTE Control Center")]), StartAction::Start);
    }

    #[test]
    fn title_hint_matching() {
        assert!(matches_hint("GIGABYTE Control Center 26.11", GCC_WINDOW_TITLE));
        assert!(matches_hint("gigabyte control center", GCC_WINDOW_TITLE));
        assert!(!matches_hint("Notepad", GCC_WINDOW_TITLE));
        assert!(!matches_hint("GIGABYTE Control Center", ""));
    }

    #[test]
    fn gigabyte_signer_is_exact_publisher() {
        assert_eq!(GIGABYTE_SIGNER, "GIGABYTE TECHNOLOGY Co., Ltd.");
    }

    #[test]
    fn unsigned_or_non_gigabyte_exe_is_refused_before_start() {
        // Copy of a Microsoft-signed system binary: its publisher is not GIGABYTE, so the gate must refuse.
        let dir = std::env::temp_dir().join(format!("dfgcc-launch-sign-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("GCC.exe");
        std::fs::copy(r"C:\Windows\System32\cmd.exe", &fake).unwrap();
        let err = gate_signer(&fake).expect_err("non-GIGABYTE exe must be refused");
        assert!(err.contains("refusing to launch"), "{err}");
        let not_signed = dir.join("GCC-unsigned.exe");
        std::fs::write(&not_signed, b"MZ not a real pe").unwrap();
        assert!(gate_signer(&not_signed).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn find_under_depth_and_missing_root() {
        let base = std::env::temp_dir().join(format!("dfgcc-launch-depth-{}", std::process::id()));
        let deep = base.join("a").join("b");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("GIGABYTE Control Center.exe"), b"x").unwrap();
        assert_eq!(find_under(&base), Some(deep.join("GIGABYTE Control Center.exe")));
        let too_deep = base.join("c").join("d").join("e");
        std::fs::create_dir_all(&too_deep).unwrap();
        std::fs::remove_file(deep.join("GIGABYTE Control Center.exe")).unwrap();
        std::fs::write(too_deep.join("GCC.exe"), b"x").unwrap();
        assert_eq!(find_under(&base), None);
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(find_under(Path::new(r"Z:\definitely\not\here")), None);
    }
}

#[cfg(test)]
mod tray_tests {
    #[test]
    fn process_running_sees_own_process_and_not_a_fake() {
        assert!(super::process_running(std::path::Path::new(r"C:\Windows\System32\svchost.exe")));
        assert!(!super::process_running(std::path::Path::new(r"C:
ope\definitely_not_running_zz.exe")));
    }
}
