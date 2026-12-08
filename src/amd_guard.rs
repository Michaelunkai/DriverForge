//! AMD safety net: snapshot of every installed AMD / Ryzen / Radeon package before the run and a
//! comparison after it. If anything present before is gone after, the run says so loudly (and logs it).
use std::path::Path;

const UNINSTALL: [&str; 2] = [
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
    r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
];

/// True for Add/Remove Programs names that belong to the AMD platform stack.
pub fn is_amd_entry(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.contains("amd") || n.contains("ryzen") || n.contains("radeon")
}

/// (DisplayName, DisplayVersion) of every installed AMD-related package, sorted.
pub fn snapshot() -> Vec<(String, String)> {
    use winreg::{enums::*, RegKey};
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let mut out: Vec<(String, String)> = Vec::new();
    for path in UNINSTALL {
        if let Ok(root) = hklm.open_subkey(path) {
            for k in root.enum_keys().flatten() {
                if let Ok(sk) = root.open_subkey(&k) {
                    if let Ok(n) = sk.get_value::<String, _>("DisplayName") {
                        if is_amd_entry(&n) {
                            let v = sk.get_value::<String, _>("DisplayVersion").unwrap_or_default();
                            if !out.iter().any(|(en, _)| en == &n) {
                                out.push((n, v));
                            }
                        }
                    }
                }
            }
        }
    }
    // Store/Appx packages (the AMD Ryzen app / AMD Software app ship this way).
    let ps = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", "Get-AppxPackage -AllUsers | Where-Object { $_.Name -match 'AMD|Ryzen|Radeon' } | ForEach-Object { $_.Name + '|' + $_.Version }"])
        .output();
    if let Ok(o) = ps {
        for (n, v) in parse_appx_list(&String::from_utf8_lossy(&o.stdout)) {
            if !out.iter().any(|(en, _)| en == &n) { out.push((n, v)); }
        }
    }
    out.sort();
    out
}

/// Parse `Name|Version` lines (Get-AppxPackage output) into ("Name (Appx)", version); blank/bad lines skipped.
pub fn parse_appx_list(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| l.trim().split_once('|'))
        .filter(|(n, v)| !n.trim().is_empty() && !v.trim().is_empty())
        .map(|(n, v)| (format!("{} (Appx)", n.trim()), v.trim().to_string()))
        .collect()
}

/// Version of the AMD Ryzen / AMD Software app found in a snapshot (Appx or Add/Remove entry), if present.
pub fn ryzen_app_version(snap: &[(String, String)]) -> Option<String> {
    snap.iter()
        .find(|(n, _)| {
            let l = n.to_ascii_lowercase();
            l.contains("ryzen") || l.contains("amd software") || l.contains("amdsoftware") || l.contains("radeonsoftware")
        })
        .map(|(_, v)| v.clone())
}

/// Winget/Store ids tried, in order, when no AMD Ryzen / AMD Software app is installed.
pub const RYZEN_APP_IDS: &[&str] = &["AMD.RyzenMaster", "9NL4K8GTQ4TR"];

/// Install args for one winget id (silent, exact id, no prompts).
pub fn winget_args(id: &str) -> Vec<String> {
    ["install", "-e", "--id", id, "--silent", "--accept-package-agreements", "--accept-source-agreements", "--disable-interactivity"].iter().map(|s| s.to_string()).collect()
}

/// When the snapshot has no Ryzen/AMD Software app, reinstall via winget; true if present afterwards.
pub fn ensure_ryzen_app(snap: &[(String, String)]) -> bool {
    if ryzen_app_version(snap).is_some() { return true; }
    let w = std::env::var("LOCALAPPDATA").unwrap_or_default() + "\\Microsoft\\WindowsApps\\winget.exe";
    for id in RYZEN_APP_IDS {
        crate::log::warn(&format!("AMD Ryzen app absent: winget install {id}"));
        let _ = std::process::Command::new(&w).args(winget_args(id)).output();
        if ryzen_app_version(&snapshot()).is_some() { return true; }
    }
    // winget/Store carry no Ryzen Master package (checked 2026-11-23): fall back to the official AMD installer.
    crate::log::warn("AMD Ryzen app absent: winget ids not found, installing latest from AMD installer");
    if let Ok((v, u, _)) = crate::amd_ryzenmaster::latest() {
        for c in crate::amd_ryzenmaster::build_candidate(None, Some((v, u))) { let _ = crate::installer::install(&c, false); }
    }
    ryzen_app_version(&snapshot()).is_some()
}

/// Fallback candidate used when winget has no package: installs when nothing is installed.
// Retained for the AMD Ryzen-app fallback path; not called by the current ensure flow.
#[allow(dead_code)]
pub fn amd_fallback_candidate(v: &str, u: &str) -> usize {
    crate::amd_ryzenmaster::build_candidate(None, Some((v.to_string(), u.to_string()))).len()
}

#[cfg(test)]
mod ensure_tests {
    use super::*;
    #[test]
    fn fallback_candidate_built_when_absent() { assert_eq!(amd_fallback_candidate("3.1.2.5621", "https://drivers.amd.com/x.exe"), 1); }
    #[test]
    fn winget_args_silent_and_present_is_noop() {
        let a = winget_args("X.Y");
        assert!(a.contains(&"-e".to_string()) && a.contains(&"--silent".to_string()) && a.contains(&"X.Y".to_string()));
        assert!(ensure_ryzen_app(&[("AMD.RyzenApp (Appx)".into(), "1".into())]));
    }
}

/// Names present in `before` that are absent in `after` (an upgrade keeps the name, so it never counts).
pub fn missing_after(before: &[(String, String)], after: &[(String, String)]) -> Vec<String> {
    before
        .iter()
        .filter(|(n, _)| !after.iter().any(|(a, _)| a.eq_ignore_ascii_case(n)))
        .map(|(n, v)| format!("{n} {v}"))
        .collect()
}

/// True when INF text belongs to an AMD / ATI / Radeon / Ryzen package.
pub fn is_amd_inf(bytes: &[u8]) -> bool {
    let t = String::from_utf8_lossy(bytes).to_ascii_lowercase();
    t.contains("advanced micro devices") || t.contains("amd") || t.contains("radeon") || t.contains("ryzen") || t.contains("ati technologies")
}

/// Uninstalling an AMD product is allowed ONLY when the replacement installer file already exists
/// and its SHA-256 equals `expected_sha256`. Non-AMD targets pass. Err = refusal reason.
pub fn uninstall_allowed(target_is_amd: bool, installer: Option<&Path>, expected_sha256: Option<&str>) -> Result<(), String> {
    if !target_is_amd {
        return Ok(());
    }
    let (Some(f), Some(want)) = (installer, expected_sha256) else {
        return Err("AMD uninstall refused: replacement installer not downloaded/hash-verified".into());
    };
    if want.trim().is_empty() || !f.is_file() {
        return Err("AMD uninstall refused: replacement installer missing or no expected hash".into());
    }
    let got = crate::http::sha256_file(f)?;
    if got.eq_ignore_ascii_case(want.trim()) {
        Ok(())
    } else {
        Err(format!("AMD uninstall refused: installer hash mismatch ({got})"))
    }
}

/// Write the snapshot as a small JSON array to `path`.
pub fn save(path: &Path, snap: &[(String, String)]) -> std::io::Result<()> {
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let body: Vec<String> = snap
        .iter()
        .map(|(n, v)| format!("  {{\"name\":\"{}\",\"version\":\"{}\"}}", esc(n), esc(v)))
        .collect();
    if let Some(d) = path.parent() { let _ = std::fs::create_dir_all(d); }
    std::fs::write(path, format!("[\n{}\n]\n", body.join(",\n")))
}

/// Guard around one AMD installer run: snapshot, install, and when an installer (failed or not) left an
/// AMD component removed, run `restore` (reinstall the package) once and re-check.
/// Returns the install outcome, downgraded to Failed when a component is still missing at the end.
pub fn guarded_install(
    snap: &mut dyn FnMut() -> Vec<(String, String)>,
    install: &mut dyn FnMut() -> crate::types::Outcome,
    restore: &mut dyn FnMut() -> crate::types::Outcome,
) -> crate::types::Outcome {
    use crate::types::Outcome;
    let before = snap();
    let out = install();
    let gone = missing_after(&before, &snap());
    if gone.is_empty() {
        return out;
    }
    let _ = restore();
    let still = missing_after(&before, &snap());
    if still.is_empty() {
        return match out {
            Outcome::Failed(e) => Outcome::Failed(format!("{e} (AMD component was removed and has been restored: {})", gone.join("; "))),
            o => o,
        };
    }
    Outcome::Failed(format!("AMD component removed and could not be restored: {}", still.join("; ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn e(n: &str, v: &str) -> (String, String) { (n.into(), v.into()) }
    #[test]
    fn parses_appx_sample_and_finds_ryzen_app() {
        let sample = "AdvancedMicroDevicesInc-2.AMDRyzenMasterSDK|1.2.0.0
AdvancedMicroDevicesInc-RSXCM|9.0.1.0

badline
AMD.RyzenApp|2.14.0.5
";
        let v = parse_appx_list(sample);
        assert_eq!(v.len(), 3);
        assert!(v.contains(&e("AMD.RyzenApp (Appx)", "2.14.0.5")));
        assert_eq!(ryzen_app_version(&v), Some("1.2.0.0".to_string()));
        assert_eq!(ryzen_app_version(&[e("AMD.RyzenApp (Appx)", "2.14.0.5")]), Some("2.14.0.5".into()));
        assert_eq!(ryzen_app_version(&[e("NVIDIA App", "1")]), None);
        assert_eq!(ryzen_app_version(&[e("AMD Software: Adrenalin Edition", "26.1")]), Some("26.1".into()));
    }
    #[test]
    fn detects_a_removed_component() {
        let before = vec![e("AMD Ryzen Master", "3.1"), e("AMD_Chipset_Drivers", "8.09")];
        let after = vec![e("AMD_Chipset_Drivers", "8.10")];
        assert_eq!(missing_after(&before, &after), vec!["AMD Ryzen Master 3.1".to_string()]);
        assert!(missing_after(&before, &before).is_empty());
    }
    #[test]
    fn upgrade_is_not_removal_and_filter_matches_amd_only() {
        assert!(missing_after(&[e("AMD Software", "26.1")], &[e("AMD Software", "26.2")]).is_empty());
        assert!(is_amd_entry("AMD Ryzen Master") && is_amd_entry("Radeon Settings") && !is_amd_entry("NVIDIA App"));
    }
    #[test]
    fn uninstall_refused_without_verified_installer() {
        assert!(uninstall_allowed(true, None, None).is_err());
        let p = std::env::temp_dir().join("amd_guard_inst.bin");
        std::fs::write(&p, b"abc").unwrap();
        assert!(uninstall_allowed(true, Some(&p), None).is_err());
        assert!(uninstall_allowed(true, Some(&p), Some("deadbeef")).is_err());
        assert!(uninstall_allowed(true, Some(&p.with_extension("nope")), Some("x")).is_err());
        let ok = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(uninstall_allowed(true, Some(&p), Some(ok)).is_ok());
        assert!(uninstall_allowed(false, None, None).is_ok());
        assert!(is_amd_inf(b"Provider=%AMD%") && !is_amd_inf(b"Provider=Realtek"));
        let _ = std::fs::remove_file(&p);
    }
    #[test]
    fn save_writes_json() {
        let p = std::env::temp_dir().join("amd_guard_test.json");
        save(&p, &[e("AMD X", "1.0")]).unwrap();
        let s = std::fs::read_to_string(&p).unwrap();
        assert!(s.contains("\"name\":\"AMD X\"") && s.contains("\"version\":\"1.0\""));
        let _ = std::fs::remove_file(&p);
    }
    #[test]
    fn failed_install_that_removed_component_is_restored() {
        use crate::types::Outcome;
        use std::cell::RefCell;
        let state = RefCell::new(vec![e("AMD Ryzen Master", "3.1")]);
        let r = guarded_install(
            &mut || state.borrow().clone(),
            &mut || { state.borrow_mut().clear(); Outcome::Failed("exit 1".into()) },
            &mut || { *state.borrow_mut() = vec![e("AMD Ryzen Master", "3.1")]; Outcome::Installed },
        );
        assert!(matches!(&r, Outcome::Failed(m) if m.contains("restored")));
        assert_eq!(state.borrow().len(), 1, "component must still be present");
        let st2 = RefCell::new(vec![e("AMD Chipset", "8")]);
        let r2 = guarded_install(&mut || st2.borrow().clone(), &mut || { st2.borrow_mut().clear(); Outcome::Failed("x".into()) }, &mut || Outcome::Failed("y".into()));
        assert!(matches!(&r2, Outcome::Failed(m) if m.contains("could not be restored") && m.contains("AMD Chipset")));
    }
}
