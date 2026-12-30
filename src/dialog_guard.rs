//! Box 65: UI-dialog killer for hidden child installers. While a child runs, top-level windows that
//! are InstallShield / Windows Installer dialogs are read (title + control text), logged and closed.
#![allow(dead_code)]

use std::sync::atomic::{AtomicUsize, Ordering};

static SEEN: AtomicUsize = AtomicUsize::new(0);

/// Number of installer windows seen (and closed) since start.
pub fn seen_count() -> usize {
    SEEN.load(Ordering::Relaxed)
}

/// Pure: is this window one of the installer dialogs we never want on screen?
pub fn is_installer_dialog(title: &str, class: &str, text: &str) -> bool {
    let t = title.to_ascii_lowercase();
    let x = text.to_ascii_lowercase();
    if t.contains("installshield") || t.contains("installer information") || t.contains("windows installer") || t.contains("error reading setup initialization") {
        return true;
    }
    class == "#32770"
        && (x.contains("installshield")
            || x.contains("error reading setup initialization")
            || x.contains("installation source")
            || x.contains("source unavailable")
            || x.contains("error 1152")
            || x.contains("error 1155")
            || x.contains("amd_chipset_drivers.msi"))
}

/// Pure: the box Windows leaves on screen when one of the apps DriverForge opens has crashed
/// ("AMD Ryzen Master: AMD Ryzen Master.exe - Application Error"). It is often empty and never goes away by itself.
pub fn is_app_crash_box(title: &str, class: &str) -> bool {
    let t = title.to_ascii_lowercase();
    class == "#32770"
        && [" - application error", " - system error", " - bad image", " - unable to locate component"].iter().any(|e| t.ends_with(e))
        && ["ryzen master", "nvidia app", "gcc.exe", "gigabyte", "radeonsoftware", "amdrs", "driverforge"].iter().any(|a| t.contains(a))
}

/// Pure: a Windows Installer progress box ("Preparing to install... Cancel"): closing it CANCELS the install, so it is left alone.
pub fn is_progress_dialog(text: &str) -> bool {
    let x = text.to_ascii_lowercase();
    x.contains("cancel") && !x.contains("ok") && !x.contains("error")
}

/// Pure: classify an installer dialog into a loggable code ("1152", "1155", "init-file", "source-unavailable", "installer"); None if not ours.
pub fn classify_dialog(title: &str, class: &str, text: &str) -> Option<&'static str> {
    if !is_installer_dialog(title, class, text) {
        return None;
    }
    let x = format!("{} {}", title, text).to_ascii_lowercase();
    Some(if x.contains("1152") {
        "1152"
    } else if x.contains("1155") {
        "1155"
    } else if x.contains("error reading setup initialization") {
        "init-file"
    } else if x.contains("source unavailable") || x.contains("installation source") {
        "source-unavailable"
    } else {
        "installer"
    })
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::*;

    fn text_of(h: HWND) -> String {
        let mut b = [0u16; 512];
        let n = unsafe { GetWindowTextW(h, &mut b) }.max(0) as usize;
        String::from_utf16_lossy(&b[..n])
    }

    unsafe extern "system" fn child_cb(h: HWND, l: LPARAM) -> BOOL {
        let s = &mut *(l.0 as *mut String);
        let t = text_of(h);
        if !t.trim().is_empty() {
            s.push_str(t.trim());
            s.push(' ');
        }
        BOOL(1)
    }

    unsafe extern "system" fn top_cb(h: HWND, l: LPARAM) -> BOOL {
        let closed = &mut *(l.0 as *mut Vec<String>);
        if !IsWindowVisible(h).as_bool() {
            return BOOL(1);
        }
        let title = text_of(h);
        let mut cb = [0u16; 128];
        let n = GetClassNameW(h, &mut cb).max(0) as usize;
        let class = String::from_utf16_lossy(&cb[..n]);
        let mut body = String::new();
        let _ = EnumChildWindows(Some(h), Some(child_cb), LPARAM(&mut body as *mut _ as isize));
        if is_installer_dialog(&title, &class, &body) && !is_progress_dialog(&body) {
            let code = classify_dialog(&title, &class, &body).unwrap_or("installer");
            closed.push(format!("code={} title='{}' class={} text='{}'", code, title, class, body.trim()));
            // msiexec error boxes (1605 etc.) ignore WM_CLOSE and stay up forever: press the default
            // button (IDOK, then IDCANCEL) first, WM_CLOSE last.
            let _ = PostMessageW(Some(h), WM_COMMAND, WPARAM(1), LPARAM(0));
            let _ = PostMessageW(Some(h), WM_COMMAND, WPARAM(2), LPARAM(0));
            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        BOOL(1)
    }

    unsafe extern "system" fn crash_cb(h: HWND, l: LPARAM) -> BOOL {
        let mut cb = [0u16; 128];
        let n = GetClassNameW(h, &mut cb).max(0) as usize;
        let title = text_of(h);
        if IsWindowVisible(h).as_bool() && is_app_crash_box(&title, &String::from_utf16_lossy(&cb[..n])) {
            (*(l.0 as *mut Vec<String>)).push(title);
            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        BOOL(1)
    }

    /// Closes the crash boxes of the apps DriverForge opens; returns their titles.
    pub fn close_crash_boxes() -> Vec<String> {
        let mut found: Vec<String> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(crash_cb), LPARAM(&mut found as *mut _ as isize));
        }
        found
    }

    /// Enumerates top-level windows, closes installer dialogs, returns what was read from them.
    pub fn sweep() -> Vec<String> {
        let mut found: Vec<String> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(top_cb), LPARAM(&mut found as *mut _ as isize));
        }
        found
    }
}

/// Close leftover crash boxes of the apps DriverForge opens (logged with their title).
pub fn close_app_crash_boxes() {
    #[cfg(windows)]
    for t in imp::close_crash_boxes() {
        crate::log::info(&format!("closed a leftover crash box: {t}"));
    }
}

/// One sweep: logs each installer dialog's text, sends WM_CLOSE, returns how many were hit.
pub fn sweep_and_close(who: &str) -> usize {
    #[cfg(windows)]
    {
        let v = imp::sweep();
        for d in &v {
            SEEN.fetch_add(1, Ordering::Relaxed);
            crate::log::warn(&format!("installer dialog closed ({who}): {d}"));
        }
        return v.len();
    }
    #[cfg(not(windows))]
    {
        let _ = who;
        0
    }
}

/// Count of visible installer windows right now (no closing) - for the run-end proof line.
pub fn visible_installer_windows() -> usize {
    #[cfg(windows)]
    {
        // sweep closes; a second look a moment later shows whether any survived
        return imp::sweep().len();
    }
    #[cfg(not(windows))]
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_crash_boxes_of_our_apps_are_closed() {
        assert!(is_app_crash_box("AMD Ryzen Master: AMD Ryzen Master.exe - Application Error", "#32770"));
        assert!(is_app_crash_box("NVIDIA App.exe - System Error", "#32770"));
        assert!(!is_app_crash_box("game.exe - Application Error", "#32770"));
        assert!(!is_app_crash_box("AMD Ryzen Master", "Qt6111QWindowIcon"));
        assert!(!is_app_crash_box("AMD Ryzen Master: AMD Ryzen Master.exe - Application Error", "Notepad"));
    }

    #[test]
    fn progress_box_is_left_alone() {
        assert!(is_progress_dialog("Preparing to install... Cancel"));
        assert!(!is_progress_dialog("&OK Error 2503.Called RunScript"));
        assert!(!is_progress_dialog("OK"));
    }

    #[test]
    fn msi_2503_information_box_is_ours() {
        assert!(is_installer_dialog("AMD_Chipset_Drivers Installer Information", "#32770", "Error 2503.Called RunScript when not marked in progress."));
    }

    #[test]
    fn classifies_installshield_and_msi_dialogs() {
        assert!(is_installer_dialog("AMD Chipset Software InstallShield Wizard", "#32770", ""));
        assert!(is_installer_dialog("Windows Installer", "#32770", "x"));
        assert!(is_installer_dialog("Setup", "#32770", "Error reading setup initialization file"));
        assert!(is_installer_dialog("AMD", "#32770", "Error 1155. The file AMD_Chipset_Drivers.msi"));
        assert!(is_installer_dialog("AMD", "#32770", "Error 1152. Error extracting AMD_Chipset_Drivers.msi to the temporary location"));
        assert!(!is_installer_dialog("Notepad", "Notepad", "hello"));
        assert!(!is_installer_dialog("Setup", "Chrome_WidgetWin_1", "error 1152"));
    }

    #[test]
    fn classify_dialog_codes() {
        assert_eq!(classify_dialog("AMD", "#32770", "Error 1152. Error extracting x.msi"), Some("1152"));
        assert_eq!(classify_dialog("AMD", "#32770", "Error 1155. The file x.msi"), Some("1155"));
        assert_eq!(classify_dialog("Setup", "#32770", "Error reading setup initialization file"), Some("init-file"));
        assert_eq!(classify_dialog("Windows Installer", "#32770", "source unavailable"), Some("source-unavailable"));
        assert_eq!(classify_dialog("Notepad", "Notepad", "hello"), None);
    }

    #[cfg(windows)]
    #[test]
    fn live_fake_installshield_window_is_closed_by_run() {
        let ps = "Add-Type -AssemblyName System.Windows.Forms; [void][System.Windows.Forms.MessageBox]::Show('Error 1155. File not found','InstallShield Wizard')";
        let args: Vec<String> = ["-NoProfile", "-WindowStyle", "Hidden", "-Command", ps].iter().map(|s| s.to_string()).collect();
        let t = std::time::Instant::now();
        let r = crate::install_guard::run_with_timeout("powershell.exe", &args, 60);
        assert!(r.is_ok(), "{r:?}");
        assert!(t.elapsed().as_secs() < 40, "dialog was not closed in time");
        assert!(seen_count() >= 1);
        assert_eq!(sweep_and_close("test"), 0);
    }
}
