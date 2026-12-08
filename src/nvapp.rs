//! NVIDIA App provider.
//!
//! Latest version source (verified by real fetch 2026-11-10): the product page
//! https://www.nvidia.com/en-us/software/nvidia-app/ embeds the direct links
//! `https://us.download.nvidia.com/nvapp/client/<ver>/x64/NVIDIA_app_v<ver>_x64.exe`
//! (HEAD returned 200, 184718176 bytes). Installed version: Uninstall registry key
//! `{B2FE1952-0186-46C3-BAEC-A80AA35AC5B8}_Display.NvApp` (DisplayName "NVIDIA App <ver>").
//! Silent flags: the installer is NVIDIA's NSIS-style bootstrapper; `-s -noreboot -noeula` is the
//! documented community/NVIDIA-forum set (no vendor manifest exists to cite; not executed here).
use crate::provider::Provider;
use crate::types::{Candidate, Device, InstallKind, Outcome};
use crate::{http, install_guard, installer, version};
use regex::Regex;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Version of the NVIDIA Control Panel Store app (package `NVIDIACorp.NVIDIAControlPanel_<ver>_...`), read from the
/// per-user AppModel repository in the registry. None when it is not installed or the key is unreadable.
pub(crate) fn control_panel_version() -> Option<String> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
    let key = winreg::RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages", KEY_READ)
        .ok()?;
    key.enum_keys().flatten().find_map(|n| package_version(&n, "NVIDIACorp.NVIDIAControlPanel"))
}

/// `Name_1.2.3.4_x64__publisher` -> Some("1.2.3.4") when `Name` matches.
pub(crate) fn package_version(full: &str, name: &str) -> Option<String> {
    let rest = full.strip_prefix(name)?.strip_prefix('_')?;
    let v = rest.split('_').next()?;
    if v.is_empty() || !v.chars().all(|c| c.is_ascii_digit() || c == '.') { None } else { Some(v.to_string()) }
}

#[cfg(test)]
mod cp_tests {
    use super::package_version;
    #[test]
    fn parses_store_package_version() {
        assert_eq!(package_version("NVIDIACorp.NVIDIAControlPanel_8.1.964.0_x64__56jybvy8sckqj", "NVIDIACorp.NVIDIAControlPanel"), Some("8.1.964.0".into()));
        assert_eq!(package_version("Other.App_1.0_x64__x", "NVIDIACorp.NVIDIAControlPanel"), None);
        assert_eq!(package_version("NVIDIACorp.NVIDIAControlPanel_bad_x", "NVIDIACorp.NVIDIAControlPanel"), None);
    }
}

const PAGE: &str = "https://www.nvidia.com/en-us/software/nvidia-app/";

struct P;

/// Extract (version, url) of the newest x64 installer link on the page.
pub fn parse_latest(html: &str) -> Option<(String, String)> {
    let re = Regex::new(
        r"https://us\.download\.nvidia\.com/nvapp/client/([0-9]+(?:\.[0-9]+){2,3})/x64/NVIDIA_app_v[0-9.]+_x64\.exe",
    )
    .ok()?;
    let mut best: Option<(String, String)> = None;
    for c in re.captures_iter(html) {
        let (v, u) = (c[1].to_string(), c[0].to_string());
        if best.as_ref().map_or(true, |(b, _)| version::cmp(&v, b).is_gt()) {
            best = Some((v, u));
        }
    }
    best
}

/// Pick the NVIDIA App version from a DisplayName/DisplayVersion pair list.
pub fn pick_installed(entries: &[(String, String)]) -> Option<String> {
    // Only entries whose version has a digit are comparable; a garbage DisplayVersion
    // would otherwise compare as "older" and trigger a reinstall on every run.
    entries
        .iter()
        .filter(|(n, _)| n.trim().to_ascii_lowercase().starts_with("nvidia app") && !n.to_ascii_lowercase().contains("driver settings"))
        .map(|(_, v)| v.trim())
        .find(|v| v.bytes().any(|c| c.is_ascii_digit()))
        .map(str::to_string)
}

#[cfg(windows)]
fn installed_version() -> Option<String> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY};
    use winreg::RegKey;
    let path = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
    let mut entries = Vec::new();
    for flag in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
        if let Ok(root) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(path, KEY_READ | flag) {
            for name in root.enum_keys().flatten() {
                if let Ok(k) = root.open_subkey_with_flags(&name, KEY_READ | flag) {
                    let n: Result<String, _> = k.get_value("DisplayName");
                    let v: Result<String, _> = k.get_value("DisplayVersion");
                    if let (Ok(n), Ok(v)) = (n, v) {
                        entries.push((n, v));
                    }
                }
            }
        }
    }
    pick_installed(&entries)
}

#[cfg(not(windows))]
fn installed_version() -> Option<String> {
    None
}

pub fn build_candidate(installed: Option<String>, latest: String, url: String) -> Option<Candidate> {
    if let Some(i) = &installed {
        if !version::is_newer(&latest, i) {
            return None;
        }
    }
    Some(Candidate {
        vendor: "NVIDIA".into(),
        component: "NVIDIA App".into(),
        installed,
        latest,
        url,
        sha256: None,
        size_bytes: None,
        kind: InstallKind::ExeSilent,
        silent_args: vec!["-s".into(), "-noreboot".into(), "-noeula".into()],
        needs_reboot_hint: false,
    })
}

impl Provider for P {
    fn name(&self) -> &'static str {
        "nvapp"
    }
    fn check(&self, devices: &[Device]) -> Result<Vec<Candidate>, String> {
        // NVIDIA App only matters when an NVIDIA GPU is present.
        let has_nv = devices.is_empty()
            || devices.iter().any(|d| d.hardware_ids.iter().any(|h| h.to_ascii_uppercase().contains("VEN_10DE")));
        if !has_nv {
            return Ok(vec![]);
        }
        let html = http::get_text(PAGE)?;
        let (latest, url) = parse_latest(&html).ok_or("no NVIDIA App installer link found on product page")?;
        let installed = installed_version();
        crate::log::info(&format!("nvapp: installed={:?} latest={}", installed, latest));
        crate::report::step(&format!(
            "NVIDIA App: installed {} -> latest {}",
            installed.as_deref().unwrap_or("none"),
            latest
        ));
        crate::provider::note_app("NVIDIA App", installed.as_deref(), Some(&latest));
        let cp = control_panel_version();
        crate::provider::note_app("NVIDIA Control Panel (Microsoft Store app)", cp.as_deref(), Some("updated by the Microsoft Store (version not published)"));
        Ok(build_candidate(installed, latest, url).into_iter().collect())
    }
}

pub fn provider() -> Box<dyn Provider> {
    Box::new(P)
}

/// Services the NVIDIA App needs before its window can open (present on this PC).
const SERVICES: [&str; 2] = ["NvContainerLocalSystem", "NVDisplay.ContainerLocalSystem"];
const SERVICE_WAIT: Duration = Duration::from_secs(60);
const WINDOW_WAIT: Duration = Duration::from_secs(45);

#[derive(Debug, PartialEq, Eq)]
pub enum LaunchOutcome {
    Running,
    DryRun,
    RebootNeeded,
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    Error,
    Main,
    Other,
}

/// Classify one visible window title.
pub fn classify_title(title: &str) -> Window {
    let t = title.trim().to_ascii_lowercase();
    if t.contains("there was a problem with nvidia app") {
        Window::Error
    } else if t.starts_with("nvidia app") || t == "nvidia" {
        Window::Main
    } else {
        Window::Other
    }
}

/// Error dialog wins: a failed start can show the dialog next to other NVIDIA windows.
pub fn verdict(titles: &[String]) -> Window {
    let kinds: Vec<Window> = titles.iter().map(|t| classify_title(t)).collect();
    if kinds.contains(&Window::Error) {
        Window::Error
    } else if kinds.contains(&Window::Main) {
        Window::Main
    } else {
        Window::Other
    }
}

/// Parse `sc query` output. Some(true) running, Some(false) present but not running,
/// None service absent (error 1060).
pub fn parse_sc_state(out: &str) -> Option<bool> {
    if out.contains("1060") {
        None
    } else {
        Some(out.contains("RUNNING"))
    }
}

#[cfg(windows)]
fn service_running(name: &str) -> Option<bool> {
    let out = std::process::Command::new("sc.exe").args(["query", name]).output().ok()?;
    parse_sc_state(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(not(windows))]
fn service_running(_name: &str) -> Option<bool> {
    None
}

/// Poll `check` every `poll` until it yields Some or `timeout` passes. Emits a heartbeat
/// line every 10 s so a long wait never looks frozen.
fn wait_with_heartbeat<T>(label: &str, timeout: Duration, poll: Duration, mut check: impl FnMut() -> Option<T>) -> Option<T> {
    let start = std::time::Instant::now();
    let mut last_beat = start;
    loop {
        if let Some(v) = check() {
            return Some(v);
        }
        if start.elapsed() >= timeout {
            return None;
        }
        if last_beat.elapsed() >= Duration::from_secs(10) {
            crate::report::emit(&crate::report::heartbeat(label));
            last_beat = std::time::Instant::now();
        }
        std::thread::sleep(poll);
    }
}

/// True once every present NVIDIA service is RUNNING, or false on timeout.
fn wait_services(timeout: Duration) -> bool {
    // Start any stopped NVIDIA service first (NVDisplay.ContainerLocalSystem is Manual on
    // current drivers and often sits stopped). A service that refuses to start is optional:
    // only the main container (SERVICES[0]) is required for the app.
    let mut required: Vec<&str> = vec![SERVICES[0]];
    for s in SERVICES.iter() {
        if service_running(s) == Some(false) {
            start_service(s);
        }
        if *s != SERVICES[0] && service_running(s) == Some(true) {
            required.push(s);
        }
    }
    wait_with_heartbeat("NVIDIA services", timeout, Duration::from_secs(2), || {
        required.iter().all(|s| service_running(s) != Some(false)).then_some(())
    })
    .is_some()
}

#[cfg(windows)]
fn visible_titles() -> Vec<String> {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM, TRUE};
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, IsWindowVisible};
    unsafe extern "system" fn collect(hwnd: HWND, lp: LPARAM) -> BOOL {
        let out = &mut *(lp.0 as *mut Vec<String>);
        if IsWindowVisible(hwnd).as_bool() {
            let mut buf = [0u16; 512];
            let n = GetWindowTextW(hwnd, &mut buf);
            if n > 0 {
                out.push(String::from_utf16_lossy(&buf[..n as usize]));
            }
        }
        TRUE
    }
    let mut titles: Vec<String> = Vec::new();
    // SAFETY: `titles` outlives the synchronous EnumWindows call; the callback only
    // reads the window text and pushes into that Vec.
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut titles as *mut Vec<String> as isize));
    }
    titles
}

#[cfg(not(windows))]
fn visible_titles() -> Vec<String> {
    Vec::new()
}

/// Poll top-level windows until the main window or the error dialog shows, or timeout.
fn wait_window(timeout: Duration) -> Window {
    wait_with_heartbeat("NVIDIA App window", timeout, Duration::from_secs(1), || match verdict(&visible_titles()) {
        Window::Other => None,
        v => Some(v),
    })
    .unwrap_or(Window::Other)
}

fn app_exe() -> PathBuf {
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
    PathBuf::from(pf).join(r"NVIDIA Corporation\NVIDIA App\CEF\NVIDIA App.exe")
}

/// Start the app through explorer.exe so it runs in the interactive user's shell at medium
/// integrity, not inherited from this elevated process.
#[cfg(windows)]
fn launch_deelevated(exe: &Path) -> Result<(), String> {
    std::process::Command::new("explorer.exe")
        .arg(exe)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("explorer.exe launch failed: {e}"))
}

#[cfg(not(windows))]
fn launch_deelevated(_exe: &Path) -> Result<(), String> {
    Err("NVIDIA App launch needs Windows".into())
}

/// How long a window that already looks like the main one is watched for the startup failure.
const SETTLE: Duration = Duration::from_secs(30);

/// The app's own log; the in-page "There was a problem with NVIDIA App" dialog is drawn inside the
/// main window (title stays "NVIDIA"), so the window title alone cannot reveal it.
fn app_log_path() -> Option<PathBuf> {
    let base = std::env::var("LOCALAPPDATA").ok()?;
    Some(PathBuf::from(base).join(r"NVIDIA Corporation\NVIDIA App\console.log"))
}

/// True when this slice of the app log holds the startup failure that precedes the problem dialog.
pub fn log_shows_failure(text: &str) -> bool {
    text.contains("Unknown error or cef query failure")
}

/// Length of the app log now, so a later check only reads what this launch wrote.
fn log_len() -> u64 {
    app_log_path().and_then(|p| std::fs::metadata(p).ok()).map_or(0, |m| m.len())
}

/// Text the app log gained since `from` bytes.
fn log_since(from: u64) -> String {
    let Some(p) = app_log_path() else { return String::new() };
    let Ok(bytes) = std::fs::read(p) else { return String::new() };
    let start = (from as usize).min(bytes.len());
    String::from_utf8_lossy(&bytes[start..]).into_owned()
}

/// End every running NVIDIA App process so a launch always starts a fresh instance; a stale broken one
/// would otherwise just be re-activated by explorer and keep showing its error.
#[cfg(windows)]
fn kill_app() {
    let _ = std::process::Command::new(installer::sys32("taskkill.exe")).args(["/F", "/T", "/IM", "NVIDIA App.exe"]).output();
    std::thread::sleep(Duration::from_secs(2));
}

#[cfg(not(windows))]
fn kill_app() {}

/// Restart the NVIDIA backend container the app talks to (a hung one makes every app start fail).
#[cfg(windows)]
fn restart_backend() {
    let net = installer::sys32("net.exe");
    let _ = std::process::Command::new(&net).args(["stop", SERVICES[0], "/y"]).output();
    let _ = std::process::Command::new(&net).args(["start", SERVICES[0]]).output();
}

#[cfg(not(windows))]
fn restart_backend() {}

#[cfg(windows)]
fn start_service(name: &str) {
    let net = installer::sys32("net.exe");
    let _ = std::process::Command::new(&net).args(["start", name]).output();
}

#[cfg(not(windows))]
fn start_service(_name: &str) {}

/// One launch attempt from a fresh process: Other on launch failure or no window within WINDOW_WAIT,
/// Error when the error dialog shows or the app log reports the startup failure within SETTLE.
fn attempt(exe: &Path) -> Window {
    kill_app();
    let mark = log_len();
    if let Err(e) = launch_deelevated(exe) {
        crate::log::warn(&format!("nvapp: {e}"));
        return Window::Other;
    }
    let first = wait_window(WINDOW_WAIT);
    if first != Window::Main {
        return first;
    }
    let start = std::time::Instant::now();
    while start.elapsed() < SETTLE {
        if verdict(&visible_titles()) == Window::Error || log_shows_failure(&log_since(mark)) {
            crate::log::warn("nvapp: the app reported a startup failure after its window opened");
            return Window::Error;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    Window::Main
}

/// Silent reinstall of the latest NVIDIA App, through the normal installer path.
fn repair() -> Result<(), String> {
    let html = http::get_text(PAGE)?;
    let (latest, url) = parse_latest(&html).ok_or("no NVIDIA App installer link found on product page")?;
    let c = build_candidate(None, latest, url).ok_or("no NVIDIA App candidate")?;
    match installer::install(&c, false) {
        Outcome::Installed | Outcome::InstalledRebootNeeded => Ok(()),
        Outcome::Failed(e) | Outcome::Skipped(e) => Err(e),
        Outcome::DryRun => Err("installer returned DryRun".into()),
    }
}

/// Launch NVIDIA App and verify its main window opens without the error dialog.
/// Order: reboot check, wait services, launch, relaunch once, reinstall once, launch.
/// Dry run performs no I/O and launches nothing.
pub fn launch_verified(dry_run: bool) -> LaunchOutcome {
    if dry_run {
        return LaunchOutcome::DryRun;
    }
    if install_guard::reboot_pending() {
        return LaunchOutcome::RebootNeeded;
    }
    let exe = app_exe();
    if !exe.is_file() {
        return LaunchOutcome::Failed(format!("NVIDIA App not found at {}", exe.display()));
    }
    crate::report::step("NVIDIA App: waiting for NVIDIA services");
    if !wait_services(SERVICE_WAIT) {
        crate::log::warn("nvapp: NVIDIA services not all running after wait; launching anyway");
    }
    crate::report::step("NVIDIA App: launching (attempt 1 of 2)");
    if attempt(&exe) == Window::Main {
        crate::report::step("NVIDIA App: main window open");
        return LaunchOutcome::Running;
    }
    crate::log::warn("nvapp: no clean main window on first launch; restarting the NVIDIA backend and relaunching once");
    crate::report::step("NVIDIA App: error or no window; restarting NVIDIA backend, relaunching (attempt 2 of 2)");
    kill_app();
    restart_backend();
    if !wait_services(SERVICE_WAIT) {
        crate::log::warn("nvapp: NVIDIA services not all running after backend restart; launching anyway");
    }
    if attempt(&exe) == Window::Main {
        crate::report::step("NVIDIA App: main window open");
        return LaunchOutcome::Running;
    }
    crate::log::warn("nvapp: still failing; reinstalling once");
    crate::report::step("NVIDIA App: still failing; reinstalling silently");
    if let Err(e) = repair() {
        return LaunchOutcome::Failed(format!("NVIDIA App repair failed: {e}"));
    }
    if install_guard::reboot_pending() {
        return LaunchOutcome::RebootNeeded;
    }
    if !wait_services(SERVICE_WAIT) {
        crate::log::warn("nvapp: NVIDIA services still not running after reinstall; launching anyway");
    }
    crate::report::step("NVIDIA App: launching after reinstall");
    match attempt(&exe) {
        Window::Main => {
            crate::report::step("NVIDIA App: main window open");
            LaunchOutcome::Running
        }
        other => LaunchOutcome::Failed(format!("NVIDIA App still not clean after reinstall ({other:?})")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const PAGE_FIXTURE: &str = r#"<a href="https://us.download.nvidia.com/nvapp/client/11.0.9.585/arm64/NVIDIA_app_v11.0.9.585_arm64.exe">arm</a>
<a href="https://us.download.nvidia.com/nvapp/client/11.0.9.585/x64/NVIDIA_app_v11.0.9.585_x64.exe">x64</a>"#;

    #[test]
    fn real_main_window_title_nvidia_is_main_and_overlay_is_not() {
        assert_eq!(classify_title("NVIDIA"), Window::Main);
        assert_eq!(classify_title("NVIDIA GeForce Overlay"), Window::Other);
    }
    #[test]
    fn log_failure_detected_only_when_present() {
        assert!(log_shows_failure("2026-11-20 17:09:02.159 ERROR  ExceptionService  Unknown error or cef query failure. Skipping exception event"));
        assert!(!log_shows_failure("2026-11-20 17:08:19.091 INFO  app.config  appConfig loaded"));
        assert!(!log_shows_failure(""));
    }
    #[test]
    fn parses_x64_only() {
        let (v, u) = parse_latest(PAGE_FIXTURE).unwrap();
        assert_eq!(v, "11.0.9.585");
        assert!(u.ends_with("NVIDIA_app_v11.0.9.585_x64.exe"));
    }
    #[test]
    fn none_when_absent() {
        assert!(parse_latest("<html></html>").is_none());
    }
    #[test]
    fn installed_pick() {
        let e = vec![
            ("NVIDIA App driver settings".to_string(), "1.0".to_string()),
            ("NVIDIA App 11.0.9.585".to_string(), "11.0.9.585".to_string()),
        ];
        assert_eq!(pick_installed(&e).as_deref(), Some("11.0.9.585"));
        assert_eq!(pick_installed(&[]), None);
    }
    #[test]
    fn installed_skips_unversioned_entry() {
        let e = vec![
            ("NVIDIA App".to_string(), "Unknown".to_string()),
            ("NVIDIA App 11.0.8.1".to_string(), "11.0.8.1".to_string()),
        ];
        assert_eq!(pick_installed(&e).as_deref(), Some("11.0.8.1"));
        assert_eq!(pick_installed(&[("NVIDIA App".into(), "".into())]), None);
    }
    #[test]
    fn latest_picks_highest_version_numerically() {
        let html = r#"<a href="https://us.download.nvidia.com/nvapp/client/11.0.9.585/x64/NVIDIA_app_v11.0.9.585_x64.exe">a</a>
<a href="https://us.download.nvidia.com/nvapp/client/11.0.10.1/x64/NVIDIA_app_v11.0.10.1_x64.exe">b</a>"#;
        let (v, _) = parse_latest(html).unwrap();
        assert_eq!(v, "11.0.10.1");
    }
    #[test]
    fn candidate_logic() {
        let u = "https://x/y.exe".to_string();
        assert!(build_candidate(Some("11.0.9.585".into()), "11.0.9.585".into(), u.clone()).is_none());
        assert!(build_candidate(Some("11.0.8.1".into()), "11.0.9.585".into(), u.clone()).is_some());
        let c = build_candidate(None, "11.0.9.585".into(), u).unwrap();
        assert!(c.installed.is_none());
    }
    #[test]
    fn fixture_product_page_yields_latest() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/qa/fixtures/nvidia-app-product-page.html");
        let Ok(html) = std::fs::read_to_string(path) else { return }; // fixture not shipped: skip
        let html = html.as_str();
        let (v, u) = parse_latest(html).unwrap();
        assert_eq!(v, "11.0.9.585");
        assert!(u.ends_with("NVIDIA_app_v11.0.9.585_x64.exe"));
    }
    #[test]
    #[cfg(windows)]
    #[ignore = "live: reads registry + network"]
    fn live_check() {
        let c = P.check(&[]).unwrap();
        println!("installed={:?} cands={:?}", installed_version(), c);
    }
}
