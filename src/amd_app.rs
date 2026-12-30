//! Open AMD Software (Adrenalin) at the end of a run and apply its max-performance settings.
//! Install/update of Adrenalin itself is done by amd_gpu; here only settings + launch (de-elevated, window verified).
use std::path::PathBuf;

const AMD_SIGNER: &str = "Advanced Micro Devices";
const WINDOW_HINT: &str = "AMD Software";
const DISPLAY_CLASS: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";

/// Known RadeonSoftware.exe locations, first existing wins.
pub fn candidate_paths() -> Vec<PathBuf> {
    ["C:/Program Files/AMD/CNext/CNext/RadeonSoftware.exe", "C:/Program Files (x86)/AMD/CNext/CNext/RadeonSoftware.exe"]
        .iter().map(PathBuf::from).collect()
}

pub fn find_exe() -> Option<PathBuf> {
    first_existing(candidate_paths())
}

fn first_existing(c: Vec<PathBuf>) -> Option<PathBuf> {
    c.into_iter().find(|p| p.is_file())
}

/// Find ccc2_install.exe (the Radeon Software app installer) anywhere under the extracted AMD package root.
pub fn find_ccc2_install(root: &std::path::Path) -> Option<PathBuf> {
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() { stack.push(p) }
            else if p.file_name().map_or(false, |n| n.to_string_lossy().eq_ignore_ascii_case("ccc2_install.exe")) { return Some(p) }
        }
    }
    None
}

/// Hollow install (driver + branding but no RadeonSoftware.exe): run ccc2_install.exe from the extracted full package.
/// `run` executes the (already signature-checked) installer and returns its exit code. Ok(true) = repaired now.
pub fn repair_hollow(root: &std::path::Path, run: impl Fn(&std::path::Path) -> Result<i32, String>) -> Result<bool, String> {
    if find_exe().is_some() { return Ok(false) }
    let ccc = find_ccc2_install(root).ok_or("hollow AMD Software: package has no ccc2_install.exe")?;
    let code = run(&ccc)?;
    if find_exe().is_some() {
        crate::log::info("Radeon Software repaired");
        Ok(true)
    } else {
        Err(format!("ccc2_install.exe exit {code} but RadeonSoftware.exe is still missing"))
    }
}

/// Run ccc2_install.exe. It installs RadeonSoftware.exe within ~1 min but then lingers (its UI never exits on
/// its own), so poll for the exe, give it a few seconds to settle and kill the installer. A stale CCC2App64.exe
/// from an earlier run blocks it, so that is killed first. Ok(0) = app present, Ok(-1) = timed out without it.
pub fn run_ccc2(exe: &std::path::Path, timeout: std::time::Duration) -> Result<i32, String> {
    use std::process::{Command, Stdio};
    let _ = Command::new("taskkill").args(["/F", "/IM", "CCC2App64.exe"]).stdout(Stdio::null()).stderr(Stdio::null()).status();
    let mut child = Command::new(exe)
        .current_dir(exe.parent().unwrap_or(std::path::Path::new(".")))
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().map_err(|e| format!("failed to start {}: {e}", exe.display()))?;
    let start = std::time::Instant::now();
    loop {
        if let Ok(Some(st)) = child.try_wait() { return Ok(st.code().unwrap_or(-1)); }
        if find_exe().is_some() {
            std::thread::sleep(std::time::Duration::from_secs(5));
            let _ = child.kill();
            let _ = child.wait();
            let _ = Command::new("taskkill").args(["/F", "/IM", "CCC2App64.exe"]).stdout(Stdio::null()).stderr(Stdio::null()).status();
            return Ok(0);
        }
        if start.elapsed() >= timeout { let _ = child.kill(); let _ = child.wait(); return Ok(-1); }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}

/// True when a display-class driver description belongs to an AMD/Radeon adapter.
pub fn is_amd_adapter(desc: &str, provider: &str) -> bool {
    let d = format!("{desc} {provider}").to_ascii_lowercase();
    d.contains("radeon") || d.contains("amd") || d.contains("advanced micro")
}

/// Max-performance settings every AMD display adapter allows through the driver key: ULPS off (no power-down of the GPU).
/// One line per step: "ok ..." or "FAIL ...". Never removes anything.
pub fn apply_settings() -> Vec<String> {
    use winreg::enums::*;
    use winreg::RegKey;
    let mut out = Vec::new();
    let Ok(class) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(DISPLAY_CLASS) else {
        return vec!["FAIL AMD Software settings: display class key not readable".into()];
    };
    let mut found = 0;
    for name in class.enum_keys().flatten().filter(|n| n.len() == 4 && n.chars().all(|c| c.is_ascii_digit())) {
        let Ok(k) = class.open_subkey_with_flags(&name, KEY_READ | KEY_WRITE) else { continue };
        let desc: String = k.get_value("DriverDesc").unwrap_or_default();
        let prov: String = k.get_value("ProviderName").unwrap_or_default();
        if !is_amd_adapter(&desc, &prov) { continue; }
        found += 1;
        match k.set_value("EnableUlps", &0u32) {
            Ok(()) => out.push(format!("ok AMD Software setting EnableUlps=0 on {desc} ({name})")),
            Err(e) => out.push(format!("FAIL AMD Software setting EnableUlps on {desc} ({name}): {e}")),
        }
    }
    if found == 0 { out.push("FAIL AMD Software settings: no AMD display adapter found".into()); }
    out
}

/// Open AMD Software ready to use. Err with the reason when missing / unsigned / not opening.
pub fn launch() -> Result<(), String> {
    let exe = find_exe().ok_or_else(|| match crate::amd_gpu::installed_adrenalin() {
        Some(v) => format!("AMD Software {v} is registered but RadeonSoftware.exe is not on disk (checked CNext folders): reinstall AMD Software"),
        None => "AMD Software not installed".to_string(),
    })?;
    let signer = crate::gcc_pkg::verify_gigabyte_signer(&exe).map_err(|e| format!("refusing to launch {}: signature check failed ({e})", exe.display()))?;
    if !signer.contains(AMD_SIGNER) {
        return Err(format!("refusing to launch {}: signer is '{signer}'", exe.display()));
    }
    crate::gcc_launch::launch_stable(&exe, WINDOW_HINT, std::time::Duration::from_secs(4))?;
    crate::log::info(&format!("AMD Software started: {} (installed={})", exe.display(), crate::amd_gpu::installed_adrenalin().unwrap_or_default()));
    Ok(())
}

/// Bring the AMD windows to the main screen.
pub fn show_amd_software() -> usize { find_exe().map_or(0, |e| crate::gcc_launch::show_on_main_screen(&e, WINDOW_HINT)) }
pub fn show_ryzen_master() -> usize { crate::ryzen_master::exe_path().map_or(0, |e| crate::gcc_launch::show_on_main_screen(&e, "")) }

/// Is Ryzen Master's window open right now?
pub fn ryzen_master_open() -> bool {
    crate::ryzen_master::exe_path().is_some_and(|e| crate::gcc_launch::is_open(&e, ""))
}

/// Ryzen Master sometimes crashes (0xC0000005) half a minute after it opened. Watch it until it has been open for
/// `need`; if it is gone, open it again, up to 3 times. Injected for tests: `open_now`, `reopen`, `tick`.
pub fn keep_open(need: u32, open_now: &dyn Fn() -> bool, reopen: &dyn Fn() -> Result<(), String>, tick: &dyn Fn()) -> Result<u32, String> {
    let (mut held, mut restarts) = (0, 0);
    while held < need {
        tick();
        if open_now() { held += 1; continue; }
        if restarts == 3 { return Err("it closed by itself again after 3 restarts".into()); }
        restarts += 1;
        crate::log::info(&format!("AMD Ryzen Master closed by itself after {held} s: opening it again ({restarts} of 3)"));
        reopen()?;
        held = 0;
    }
    Ok(restarts)
}

/// Open AMD Ryzen Master (its own window; it asks Windows for elevation itself).
pub fn launch_ryzen_master() -> Result<(), String> {
    let exe = crate::ryzen_master::exe_path().ok_or("AMD Ryzen Master not installed")?;
    let signer = crate::gcc_pkg::verify_gigabyte_signer(&exe).map_err(|e| format!("refusing to launch {}: signature check failed ({e})", exe.display()))?;
    if !signer.contains(AMD_SIGNER) {
        return Err(format!("refusing to launch {}: signer is '{signer}'", exe.display()));
    }
    // No title hint: only a window of the program itself counts. It needs ~8 s to load or to give up.
    crate::gcc_launch::launch_stable(&exe, "", std::time::Duration::from_secs(14))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crashed_app_is_opened_again_and_gives_up_after_three() {
        use std::cell::Cell;
        let t = Cell::new(0u32);
        // Gone at second 5, fine afterwards.
        let r = keep_open(10, &|| t.get() != 5, &|| Ok(()), &|| t.set(t.get() + 1));
        assert_eq!((r, t.get()), (Ok(1), 15));
        assert!(keep_open(10, &|| false, &|| Ok(()), &|| {}).is_err());
        assert!(keep_open(10, &|| false, &|| Err("no".into()), &|| {}).is_err());
    }
    #[test]
    fn run_ccc2_missing_exe_errors() {
        assert!(run_ccc2(std::path::Path::new("Z:/nope/ccc2_install.exe"), std::time::Duration::from_secs(1)).is_err());
    }

    #[test]
    fn hollow_finds_ccc2_install() {
        let d = std::env::temp_dir().join(format!("df_hollow_{}", std::process::id()));
        let sub = d.join("Packages/Drivers/Display/WT6A_INF/B1");
        std::fs::create_dir_all(&sub).unwrap();
        assert!(find_ccc2_install(&d).is_none());
        std::fs::write(sub.join("ccc2_install.exe"), b"x").unwrap();
        assert_eq!(find_ccc2_install(&d).unwrap(), sub.join("ccc2_install.exe"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn hollow_without_package_errors_when_app_missing() {
        if find_exe().is_none() {
            let d = std::env::temp_dir().join(format!("df_hollow_empty_{}", std::process::id()));
            std::fs::create_dir_all(&d).unwrap();
            assert!(repair_hollow(&d, |_| Ok(0)).is_err());
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn amd_adapter_detection() {
        assert!(is_amd_adapter("AMD Radeon(TM) Graphics", "Advanced Micro Devices, Inc."));
        assert!(!is_amd_adapter("NVIDIA GeForce RTX 5080", "NVIDIA"));
    }
    #[test]
    fn first_existing_skips_missing() {
        assert!(first_existing(vec![PathBuf::from("C:/nope/x.exe")]).is_none());
        assert!(first_existing(vec![PathBuf::from("C:/nope/x.exe"), PathBuf::from("C:/Windows/System32/cmd.exe")]).is_some());
    }
}
