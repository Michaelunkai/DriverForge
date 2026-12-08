//! Keeps windows of apps DriverForge opens (NVIDIA App, GIGABYTE Control Center, Ryzen Master, installers)
//! off the PRIMARY monitor, so a game running there is never covered. No-op with a single monitor.
//! A background thread polls top-level windows and moves matching ones, without activating them.

#[cfg(windows)]
mod win {
    use std::time::{Duration, Instant};
    use windows::core::{BOOL, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, TRUE};
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, MonitorFromWindow, HDC, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, IsZoomed, SetWindowPos, ShowWindow,
        SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOWNOACTIVATE,
    };

    /// Process image names (lower case) whose windows must not appear on the primary monitor.
    const NAMES: [&str; 12] = [
        "nvidia app.exe", "nvidia overlay.exe", "gcc.exe", "launchgcc.exe", "gigabyte control center.exe",
        "amd ryzen master.exe", "radeonsoftware.exe", "amdrsserv.exe", "setup.exe", "nvcplui.exe",
        "gbt_rgb_sync_control.exe", "gbt_mb_update.exe",
    ];

    struct Mons {
        primary: Option<RECT>,
        secondary: Option<RECT>,
    }

    unsafe extern "system" fn mon_cb(m: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
        let mons = &mut *(lp.0 as *mut Mons);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(m, &mut mi).as_bool() {
            if mi.dwFlags & 1 != 0 {
                mons.primary = Some(mi.rcWork);
            } else if mons.secondary.is_none() {
                mons.secondary = Some(mi.rcWork);
            }
        }
        TRUE
    }

    fn monitors() -> Mons {
        let mut m = Mons { primary: None, secondary: None };
        // SAFETY: synchronous call; `m` outlives it and the callback only writes into it.
        unsafe {
            let _ = EnumDisplayMonitors(None, None, Some(mon_cb), LPARAM(&mut m as *mut Mons as isize));
        }
        m
    }

    fn image_name(hwnd: HWND) -> Option<String> {
        // SAFETY: plain Win32 queries with local buffers; handle closed before return.
        unsafe {
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = [0u16; 520];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
            let _ = CloseHandle(h);
            if !ok {
                return None;
            }
            let p = String::from_utf16_lossy(&buf[..len as usize]);
            p.rsplit(['\\', '/']).next().map(|s| s.to_ascii_lowercase())
        }
    }

    struct Ctx {
        prim: RECT,
        sec: RECT,
        moved: u32,
    }

    unsafe extern "system" fn win_cb(hwnd: HWND, lp: LPARAM) -> BOOL {
        let c = &mut *(lp.0 as *mut Ctx);
        if !IsWindowVisible(hwnd).as_bool() {
            return TRUE;
        }
        let mut r = RECT::default();
        if GetWindowRect(hwnd, &mut r).is_err() || (r.right - r.left) < 50 {
            return TRUE;
        }
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if !GetMonitorInfoW(mon, &mut mi).as_bool() || mi.dwFlags & 1 == 0 {
            return TRUE; // not on the primary monitor
        }
        match image_name(hwnd) {
            Some(n) if NAMES.contains(&n.as_str()) => {}
            _ => return TRUE,
        }
        if IsZoomed(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        let _ = GetWindowRect(hwnd, &mut r);
        let x = c.sec.left + 60 + (r.left - c.prim.left).clamp(0, 200);
        let y = c.sec.top + 60;
        let _ = SetWindowPos(hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        c.moved += 1;
        TRUE
    }

    /// Move matching windows once; returns how many were moved (0 with a single monitor).
    pub fn sweep() -> u32 {
        let m = monitors();
        let (Some(prim), Some(sec)) = (m.primary, m.secondary) else { return 0 };
        let mut c = Ctx { prim, sec, moved: 0 };
        // SAFETY: synchronous EnumWindows; `c` outlives it.
        unsafe {
            let _ = EnumWindows(Some(win_cb), LPARAM(&mut c as *mut Ctx as isize));
        }
        c.moved
    }

    pub fn start_guard() {
        std::thread::spawn(|| {
            let t = Instant::now();
            let mut total = 0;
            while t.elapsed() < Duration::from_secs(6 * 3600) {
                let n = sweep();
                if n > 0 {
                    total += n;
                    crate::log::info(&format!("monitor guard: moved {n} window(s) to the secondary monitor ({total} total)"));
                }
                std::thread::sleep(Duration::from_millis(150));
            }
        });
    }
}

/// Start the background guard (idempotent per process call site: call once at startup).
pub fn start_guard() {
    #[cfg(windows)]
    win::start_guard();
}
