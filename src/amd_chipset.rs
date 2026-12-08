//! AMD chipset (Ryzen platform) provider: installed version from the registry
//! Uninstall keys, latest from the AMD chipset download page (AM5 by default).
use crate::provider::Provider;
use crate::types::{Candidate, Device, InstallKind};
use regex::Regex;

const PAGE_URL: &str = "https://www.amd.com/en/support/downloads/drivers.html/chipsets/am5/x870.html";
/// Primary page first, then 2 fallback mirrors (other AMD chipset pages that list the same unified package).
pub const PAGE_URLS: [&str; 3] = [
    PAGE_URL,
    "https://www.amd.com/en/support/downloads/drivers.html/chipsets/am5/b650.html",
    "https://www.amd.com/en/support/downloads/drivers.html/chipsets/am4/x570.html",
];

/// Latest (version, url): every mirror tried, schema-checked, loud warning on format change, cached last-known-good.
pub fn fetch_latest() -> Result<(String, String), String> {
    crate::feedguard::resolve("amd_chipset", &PAGE_URLS, &crate::feedguard::cache_dir(),
        &|u| crate::http::get_text(u), &|h| h.contains("amd_chipset_software") || h.contains("drivers.amd.com"), &parse_latest)
        .map(|o| o.value)
}
const UNINSTALL: [&str; 2] = [
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
    r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
];

/// Latest chipset package version and URL found in the AMD page HTML.
pub fn parse_latest(html: &str) -> Option<(String, String)> {
    let re = Regex::new(r#"https://drivers\.amd\.com/drivers/amd_chipset_software_(\d+(?:\.\d+)+)\.exe"#).ok()?;
    let mut best: Option<(String, String)> = None;
    for c in re.captures_iter(html) {
        let (v, u) = (c[1].to_string(), c[0].to_string());
        if best.as_ref().map_or(true, |(b, _)| crate::version::is_newer(&v, b)) {
            best = Some((v, u));
        }
    }
    best
}

/// True for names of the AMD chipset package entry in Add/Remove Programs.
pub fn is_chipset_entry(display_name: &str) -> bool {
    let n = display_name.to_ascii_lowercase().replace('_', " ");
    n.contains("amd chipset software") || n.contains("amd chipset drivers")
}

/// Highest installed chipset package version from the given (name, version) pairs.
pub fn pick_installed(entries: &[(String, String)]) -> Option<String> {
    let mut best: Option<String> = None;
    for (_, v) in entries.iter().filter(|(n, _)| is_chipset_entry(n)) {
        if best.as_ref().map_or(true, |b| crate::version::is_newer(v, b)) {
            best = Some(v.clone());
        }
    }
    best
}

fn registry_entries() -> Vec<(String, String)> {
    use winreg::{enums::*, RegKey};
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let mut out = Vec::new();
    for path in UNINSTALL {
        if let Ok(root) = hklm.open_subkey(path) {
            for k in root.enum_keys().flatten() {
                if let Ok(sk) = root.open_subkey(&k) {
                    if let (Ok(n), Ok(v)) = (
                        sk.get_value::<String, _>("DisplayName"),
                        sk.get_value::<String, _>("DisplayVersion"),
                    ) {
                        out.push((n, v));
                    }
                }
            }
        }
    }
    out
}

/// Original INF names that belong to the AMD chipset package.
const CHIPSET_INFS: [&str; 10] = [
    "amdpsp", "amdgpio", "amdi2c", "amdppm", "amdsmbus", "amdpmf", "amdfendr", "amdacpbus", "amdusb", "amdpcibridge",
];

/// Highest AMD chipset driver version in `pnputil /enum-drivers` output.
pub fn parse_pnputil(out: &str) -> Option<String> {
    let mut best: Option<String> = None;
    for block in out.split("

").filter(|b| !b.trim().is_empty()) {
        let (mut orig, mut ver, mut prov) = (String::new(), String::new(), String::new());
        for line in block.lines() {
            let Some((k, v)) = line.split_once(':') else { continue };
            let v = v.trim();
            match k.trim().to_ascii_lowercase().as_str() {
                "original name" => orig = v.to_ascii_lowercase(),
                "provider name" => prov = v.to_ascii_lowercase(),
                "driver version" => ver = v.split_whitespace().last().unwrap_or("").to_string(),
                _ => {}
            }
        }
        let stem = orig.trim_end_matches(".inf");
        if (prov.contains("advanced micro devices") || prov.contains("amd"))
            && CHIPSET_INFS.contains(&stem)
            && !ver.is_empty()
            && best.as_ref().map_or(true, |b| crate::version::is_newer(&ver, b))
        {
            best = Some(ver);
        }
    }
    best
}

fn pnputil_version() -> Option<String> {
    use std::os::windows::process::CommandExt;
    let o = std::process::Command::new("pnputil").arg("/enum-drivers").creation_flags(0x0800_0000).output().ok()?;
    parse_pnputil(&String::from_utf8_lossy(&o.stdout))
}

/// Registry version of the AMD chipset package right now.
pub fn installed_now() -> Option<String> {
    pick_installed(&registry_entries())
}

/// The AMD exe returns 2 when its second Windows Installer pass is refused (error 1625) although the
/// MSI itself installed fine; treat that as success only if the registry now shows the wanted version.
pub fn exit_ok_after_install(code: i32, installed: Option<&str>, latest: &str) -> bool {
    code == 2 && installed.map_or(false, |i| !crate::version::is_newer(latest, i))
}

/// Build the candidate when the page offers a newer (or any, if none installed) package.
pub fn build_candidate(installed: Option<String>, latest: Option<(String, String)>) -> Vec<Candidate> {
    let Some((ver, url)) = latest else { return vec![] };
    if let Some(i) = &installed {
        if !crate::version::is_newer(&ver, i) {
            return vec![];
        }
    }
    vec![Candidate {
        vendor: "AMD".into(),
        component: "AMD Chipset Software".into(),
        installed,
        latest: ver,
        url,
        sha256: None,
        size_bytes: None,
        kind: InstallKind::ExeSilent,
        silent_args: vec!["-install".into()],
        needs_reboot_hint: true,
    }]
}

struct P;
impl Provider for P {
    fn name(&self) -> &'static str { "amd_chipset" }
    fn check(&self, _d: &[Device]) -> Result<Vec<Candidate>, String> {
        crate::log::progress("AMD chipset: reading installed package from registry");
        let pnp = pnputil_version();
        let installed = pick_installed(&registry_entries()).or(pnp.clone());
        crate::log::progress(&format!("AMD chipset: pnputil driver version {}", pnp.as_deref().unwrap_or("none")));
        crate::log::progress("AMD chipset: fetching AMD X870 chipset page");
        let latest = fetch_latest()?;
        crate::log::progress(&format!(
            "AMD chipset: installed {} -> latest {}",
            installed.as_deref().unwrap_or("none"),
            latest.0
        ));
        crate::provider::note_app("AMD Chipset Software", installed.as_deref(), Some(&latest.0));
        Ok(build_candidate(installed, Some(latest)))
    }
}
/// Repair mode (--reinstall chipset): the latest package regardless of what is installed.
pub fn forced() -> Result<Vec<Candidate>, String> {
    let latest = fetch_latest()?;
    let installed = pick_installed(&registry_entries()).or(pnputil_version());
    if forced_is_noop(installed.as_deref(), &latest.0) {
        crate::log::progress("AMD chipset: already at latest; forced reinstall skipped (AMD's own second MSI pass is known to fail with code 1720)");
        return Ok(vec![]);
    }
    Ok(build_candidate(None, Some(latest)))
}
/// A same-version forced reinstall only triggers AMD's vendor MSI error 1720, so it is skipped.
pub fn forced_is_noop(installed: Option<&str>, latest: &str) -> bool {
    installed.map_or(false, |i| !crate::version::is_newer(latest, i))
}
pub fn provider() -> Box<dyn Provider> { Box::new(P) }

#[cfg(test)]
mod tests {
    use super::*;
    const HTML: &str = r#"<a href="https://drivers.amd.com/drivers/amd_chipset_software_8.09.28.1124.exe">x</a>
        <a href="https://drivers.amd.com/drivers/amd_npu.exe">n</a>"#;
    #[test]
    fn forced_noop_when_current() {
        assert!(forced_is_noop(Some("8.09.28.1124"), "8.09.28.1124"));
        assert!(!forced_is_noop(Some("8.01.00.0"), "8.09.28.1124"));
        assert!(!forced_is_noop(None, "8.09.28.1124"));
    }
    #[test]
    fn parses_latest() {
        let (v, u) = parse_latest(HTML).unwrap();
        assert_eq!(v, "8.09.28.1124");
        assert!(u.ends_with("8.09.28.1124.exe"));
        assert!(parse_latest("nothing").is_none());
    }
    #[test]
    fn matches_entries() {
        assert!(is_chipset_entry("AMD_Chipset_Drivers"));
        assert!(is_chipset_entry("AMD Chipset Software"));
        assert!(!is_chipset_entry("AMD Software"));
        let e = vec![
            ("AMD_Chipset_Drivers".to_string(), "8.09.28.1124".to_string()),
            ("AMD Software".into(), "26.10.1".into()),
        ];
        assert_eq!(pick_installed(&e).as_deref(), Some("8.09.28.1124"));
    }
    #[test]
    fn parses_pnputil() {
        let s = "Published Name:     oem12.inf
Original Name:      amdpsp.inf
Provider Name:     Advanced Micro Devices, Inc.
Class Name:        System devices
Driver Version:    03/05/2024 5.17.0.0

Published Name:     oem13.inf
Original Name:      amdgpio3.inf
Provider Name:     Advanced Micro Devices, Inc.
Driver Version:    01/01/2024 2.2.0.130

Published Name:     oem14.inf
Original Name:      amdppm.inf
Provider Name:     Advanced Micro Devices, Inc.
Driver Version:    05/01/2024 6.1.1.0

Published Name:     oem2.inf
Original Name:      netwtw.inf
Provider Name:     Intel
Driver Version:    01/01/2024 99.0.0.0
";
        assert_eq!(parse_pnputil(s).as_deref(), Some("6.1.1.0"));
        assert!(parse_pnputil("").is_none());
    }
    #[test]
    fn candidate_logic() {
        let l = parse_latest(HTML);
        assert!(build_candidate(Some("8.09.28.1124".into()), l.clone()).is_empty());
        let c = build_candidate(Some("8.01.00.0".into()), l.clone());
        assert_eq!(c[0].silent_args, vec!["-install"]);
        assert_eq!(build_candidate(None, l).len(), 1);
    }
    #[test]
    fn has_two_fallbacks() {
        assert_eq!(PAGE_URLS.len(), 3);
        assert_eq!(PAGE_URLS[0], PAGE_URL);
    }
    #[test]
    #[ignore]
    fn live_latest_version() {
        let (v, u) = fetch_latest().unwrap();
        println!("LATEST_CHIPSET_VERSION={v} {u}");
        assert!(!v.is_empty());
    }
    #[test]
    #[ignore]
    fn live() {
        let c = provider().check(&[]).unwrap();
        println!("{:?}", c);
    }
}

#[cfg(test)]
mod exit2_tests {
    use super::exit_ok_after_install;
    #[test]
    fn exit2_ok_only_when_version_present() {
        assert!(exit_ok_after_install(2, Some("8.09.28.1124"), "8.09.28.1124"));
        assert!(!exit_ok_after_install(2, Some("8.02"), "8.09.28.1124"));
        assert!(!exit_ok_after_install(2, None, "8.09.28.1124"));
        assert!(!exit_ok_after_install(1, Some("8.09.28.1124"), "8.09.28.1124"));
    }
}
