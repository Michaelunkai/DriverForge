//! AMD Radeon / Adrenalin driver provider.
//!
//! Source of truth (verified with real fetches, browser UA required):
//!  1. AMD product page (Ryzen 9000 iGPU page) lists every WHQL Adrenalin exe on drivers.amd.com.
//!  2. Release notes RN-RAD-WIN-<yy>-<m>-<n> contain "Windows Driver Store Version 32.0.x.y",
//!     which maps AMD marketing version (26.10.2) to the Windows driver version.
use crate::provider::Provider;
use crate::types::{Candidate, Device, InstallKind};
use regex::Regex;
use std::cmp::Ordering;

const PRODUCT_PAGE: &str = "https://www.amd.com/en/support/downloads/drivers.html/processors/ryzen/ryzen-9000-series/amd-ryzen-7-9800x3d.html";
/// Fallback mirror: Radeon discrete product page (lists the same WHQL Adrenalin installer).
const MIRROR_PAGE: &str = "https://www.amd.com/en/support/downloads/drivers.html/graphics/radeon-rx/radeon-rx-9000-series/amd-radeon-rx-9070-xt.html";
const GENERIC_PAGE: &str = "https://www.amd.com/en/support/download/drivers.html";
const RN_BASE: &str = "https://www.amd.com/en/resources/support-articles/release-notes/RN-RAD-WIN-";

struct P;

/// True for AMD (VEN_1002) display adapters, including Ryzen iGPUs (e.g. DEV_13C0).
pub fn is_amd_gpu(d: &Device) -> bool {
    let amd = d.hardware_ids.iter().chain(d.compat_ids.iter()).any(|h| h.to_uppercase().contains("VEN_1002"));
    amd && (d.class.eq_ignore_ascii_case("Display") || d.class.is_empty())
}

fn nums(v: &str) -> Vec<u64> {
    v.split('.').map(|p| p.trim().parse::<u64>().unwrap_or(0)).collect()
}

fn cmp_ver(a: &str, b: &str) -> Ordering {
    let (x, y) = (nums(a), nums(b));
    for i in 0..x.len().max(y.len()) {
        let o = x.get(i).unwrap_or(&0).cmp(y.get(i).unwrap_or(&0));
        if o != Ordering::Equal {
            return o;
        }
    }
    Ordering::Equal
}


/// Installed AMD Software (Adrenalin) marketing version, e.g. "26.10.2", from the Uninstall keys.
pub fn installed_adrenalin() -> Option<String> {
    use winreg::enums::*;
    use winreg::RegKey;
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let mut best: Option<String> = None;
    for path in [
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
    ] {
        let Ok(k) = hklm.open_subkey(path) else { continue };
        for name in k.enum_keys().flatten() {
            let Ok(sk) = k.open_subkey(&name) else { continue };
            let dn: String = sk.get_value("DisplayName").unwrap_or_default();
            if dn.starts_with("AMD Software") {
                let v: String = sk.get_value("DisplayVersion").unwrap_or_default();
                if !v.is_empty() && best.as_deref().map_or(true, |b| cmp_ver(&v, b) == Ordering::Greater) {
                    best = Some(v);
                }
            }
        }
    }
    best
}

/// Parsed AMD Software (Adrenalin) marketing version, e.g. 26.10.2 -> {26,10,2}.
// Retained: structured Adrenalin version comparison for a future provider check.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct AdrenalinVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl AdrenalinVersion {
    /// Parse "26.10.2" (also "26.10", or text like "AMD Software 26.10.2 WHQL"). None if no X.Y found.
    #[allow(dead_code)]
    pub fn parse(s: &str) -> Option<Self> {
        let re = Regex::new(r"(\d{1,3})\.(\d{1,2})(?:\.(\d{1,3}))?").ok()?;
        let c = re.captures(s)?;
        let g = |i: usize| c.get(i).and_then(|m| m.as_str().parse::<u32>().ok());
        Some(Self { major: g(1)?, minor: g(2)?, patch: g(3).unwrap_or(0) })
    }
}

/// Installed Adrenalin version as a struct (None when AMD Software is not installed).
#[allow(dead_code)]
pub fn installed_adrenalin_version() -> Option<AdrenalinVersion> {
    installed_adrenalin().and_then(|v| AdrenalinVersion::parse(&v))
}

/// (marketing version, url) of the newest WHQL Adrenalin installer found in page HTML.
pub fn parse_latest_whql(html: &str) -> Option<(String, String)> {
    // Two WHQL URL forms are live: the legacy `whql-amd-software-adrenalin-edition-X-*.exe` and the
    // current `installer/<branch>/whql/amd-software-adrenalin-edition-X-minimalsetup-*_web.exe`.
    // Beta installers (`installer/<branch>/beta/`) are excluded.
    let re = Regex::new(r#"https://drivers\.amd\.com/drivers/(?:installer/[0-9.]+/whql/|whql-)amd-software-adrenalin-edition-(\d+\.\d+\.\d+)-[A-Za-z0-9._-]*\.exe"#).ok()?;
    let mut best: Option<(String, String)> = None;
    for c in re.captures_iter(html) {
        let (v, u) = (c[1].to_string(), c[0].to_string());
        // Newer version wins; at equal version the full offline package beats the `_web` stub
        // (the stub does not extract Bin64\ATISetup.exe, so the unattended route fails with 186).
        let better = best.as_ref().map_or(true, |(bv, bu)| match cmp_ver(&v, bv) {
            Ordering::Greater => true,
            Ordering::Equal => bu.contains("_web") && !u.contains("_web"),
            Ordering::Less => false,
        });
        if better {
            best = Some((v, u));
        }
    }
    best
}

/// Windows driver store version (32.0.x.y) from a release-notes page.
pub fn parse_store_version(html: &str) -> Option<String> {
    let re = Regex::new(r"Windows\s+Driver\s+Store\s+Version\s+(32\.0\.\d+\.\d+)").ok()?;
    re.captures(html).map(|c| c[1].to_string())
}

/// "26.10.2" -> "26-10-2" release-notes slug.
fn rn_url(marketing: &str) -> String {
    format!("{}{}.html", RN_BASE, marketing.replace('.', "-"))
}

impl Provider for P {
    fn name(&self) -> &'static str {
        "amd_gpu"
    }
    fn check(&self, devices: &[Device]) -> Result<Vec<Candidate>, String> {
        crate::log::progress("  AMD GPU: checking AMD Software: Adrenalin ...");
        let out = build(devices, false);
        match &out {
            Ok(c) => crate::log::progress(&format!("  AMD GPU: finished, {} candidate(s)", c.len())),
            Err(e) => crate::log::progress(&format!("  AMD GPU: failed ({e})")),
        }
        out
    }
}

/// `force` = produce the candidate even when the installed Adrenalin is already current (--reinstall amd).
/// True when the marketing version offered by AMD is newer than the installed Adrenalin (or forced).
pub fn needs_update(marketing: &str, installed: Option<&str>, force: bool) -> bool {
    force || installed.map_or(true, |i| cmp_ver(marketing, i) == Ordering::Greater)
}

/// Fetch an AMD page with browser-grade headers (AMD answers 403 to plain clients).
fn fetch_page(url: &str) -> Result<String, String> {
    crate::http::get_text_browser(url)
}

/// Try product page, then fallback mirror page, then generic page; first page with a WHQL link wins.
pub fn latest_whql_with_fallback<F: Fn(&str) -> Result<String, String>>(fetch: F) -> Option<(String, String)> {
    for (i, u) in [PRODUCT_PAGE, MIRROR_PAGE, GENERIC_PAGE].iter().enumerate() {
        if let Some(r) = fetch(u).ok().and_then(|h| parse_latest_whql(&h)) {
            if i > 0 { eprintln!("amd_gpu: primary page failed, fallback source #{} gave {}", i, r.0); }
            return Some(r);
        }
    }
    None
}

/// The `_web` minimalsetup stub fails with exit 186 ("Missing the file .../amdsafd.INF" in CIM Install.log):
/// it cannot fetch its own packages unattended. AMD serves the same release as a full offline package at
/// `https://drivers.amd.com/drivers/whql-amd-software-adrenalin-edition-<v>-win11-a.exe` (HEAD 200, ~1 GB).
pub fn full_package_url(url: &str, marketing: &str) -> String {
    if url.contains("_web") {
        format!("https://drivers.amd.com/drivers/whql-amd-software-adrenalin-edition-{}-win11-a.exe", marketing)
    } else {
        url.to_string()
    }
}

pub fn build(devices: &[Device], force: bool) -> Result<Vec<Candidate>, String> {
    let gpus: Vec<&Device> = devices.iter().filter(|d| is_amd_gpu(d)).collect();
    if gpus.is_empty() {
        return Ok(vec![]);
    }
    let (marketing, url) = latest_whql_with_fallback(fetch_page)
        .ok_or("amd_gpu: no WHQL Adrenalin link found on AMD pages (product and generic pages failed or 403)")?;
    let url = full_package_url(&url, &marketing);
    let inst_app = installed_adrenalin();
    crate::provider::note_app("AMD Radeon Software Adrenalin", inst_app.as_deref(), Some(&marketing));
    // Compare marketing versions first: the release notes list the Driver Store version of the
    // flagship Radeon cards, which differs from the one bundled for iGPUs (32.0.21045.x for
    // Ryzen), so comparing Windows driver versions alone gives false "updates".
    if inst_app.is_some() {
        // A registered Adrenalin without RadeonSoftware.exe on disk is a hollow install (only branding files):
        // treat it as missing so the full package is installed and the app can be opened.
        let hollow = crate::amd_app::find_exe().is_none();
        if hollow { crate::log::warn("AMD Software is registered but RadeonSoftware.exe is missing: reinstalling the full package"); }
        if !needs_update(&marketing, inst_app.as_deref(), force || hollow) {
            return Ok(vec![]);
        }
        // One package updates every AMD GPU.
        let Some(g) = gpus.first() else { return Ok(vec![]) };
        return Ok(vec![Candidate {
            vendor: "AMD".into(),
            component: format!("AMD Radeon Software Adrenalin {} ({})", marketing, g.name),
            // Hollow install counts as missing, else the pending filter drops an equal-version candidate.
            installed: if hollow { None } else { inst_app },
            latest: marketing.clone(),
            url: url.clone(),
            sha256: None,
            size_bytes: None,
            kind: InstallKind::ExeSilent,
            silent_args: gpu_silent_args(),
            needs_reboot_hint: true,
        }]);
    }
    let store = match fetch_page(&rn_url(&marketing)).ok().and_then(|rn| parse_store_version(&rn)) {
        Some(s) => s,
        None => {
            crate::provider::note_incomplete(format!("amd_gpu: release notes for {} unavailable or lack Driver Store Version; AMD GPU driver not checked", marketing));
            return Ok(vec![]);
        }
    };
    let mut out = Vec::new();
    for g in gpus {
        let installed = g.driver_version.clone();
        let newer = installed.as_deref().map_or(true, |i| cmp_ver(&store, i) == Ordering::Greater);
        if newer {
            out.push(Candidate {
                vendor: "AMD".into(),
                component: format!("AMD Radeon Software Adrenalin {} ({})", marketing, g.name),
                installed,
                latest: store.clone(),
                url: url.clone(),
                sha256: None,
                size_bytes: None,
                kind: InstallKind::ExeSilent,
                // AMD installer silent switches (unverified on this PC: installs are forbidden for agents).
                silent_args: gpu_silent_args(),
                needs_reboot_hint: true,
            });
        }
    }
    Ok(out)
}

/// AMD installer switches: plain install only (keeps Ryzen app + chipset); never clean/uninstall/reset.
pub fn gpu_silent_args() -> Vec<String> {
    vec!["-INSTALL".into(), "-OUTPUT".into(), "SCREEN".into()]
}

pub fn provider() -> Box<dyn Provider> {
    Box::new(P)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gpu_command_line_has_no_uninstall_or_factory_reset_switch() {
        let a = gpu_silent_args().join(" ").to_uppercase();
        for bad in ["UNINSTALL", "-REMOVE", "FACTORY", "RESET", "CLEAN", "-DELETE", "-PURGE", "DDU"] {
            assert!(!a.contains(bad), "forbidden switch {bad} in {a}");
        }
        assert!(a.contains("-INSTALL"));
    }
    const PAGE: &str = r#"<a href="https://drivers.amd.com/drivers/whql-amd-software-adrenalin-edition-26.10.1-win11-a.exe">x</a>
<a href="https://drivers.amd.com/drivers/installer/26.20/beta/amd-software-adrenalin-edition-26.10.2-minimalsetup-261029_web.exe">m</a>
<a href="https://drivers.amd.com/drivers/whql-amd-software-adrenalin-edition-26.10.2-win11-a.exe">y</a>
<a href="https://drivers.amd.com/drivers/whql-amd-software-adrenalin-edition-26.9.10-win11-a.exe">old</a>"#;
    const RN: &str = "<li>AMD Software: Adrenalin Edition 26.10.2 Driver Version 26.20.15.12 for Windows (Windows Driver Store Version 32.0.32015.12012).</li>";

    #[test]
    fn latest_whql_picks_highest() {
        let (v, u) = parse_latest_whql(PAGE).unwrap();
        assert_eq!(v, "26.10.2");
        assert!(u.ends_with("26.10.2-win11-a.exe"));
    }
    #[test]
    fn full_package_beats_web_stub_at_same_version() {
        let html = r#"<a href="https://drivers.amd.com/drivers/installer/26.20/whql/amd-software-adrenalin-edition-26.11.2-minimalsetup-261118_web.exe">w</a>
<a href="https://drivers.amd.com/drivers/whql-amd-software-adrenalin-edition-26.11.2-win11-a.exe">f</a>"#;
        let (v, u) = parse_latest_whql(html).unwrap();
        assert_eq!(v, "26.11.2");
        assert!(u.ends_with("win11-a.exe"), "{u}");
    }
    #[test]
    fn web_stub_is_replaced_by_full_offline_package() {
        let w = "https://drivers.amd.com/drivers/installer/26.20/whql/amd-software-adrenalin-edition-26.11.2-minimalsetup-261118_web.exe";
        assert_eq!(full_package_url(w, "26.11.2"), "https://drivers.amd.com/drivers/whql-amd-software-adrenalin-edition-26.11.2-win11-a.exe");
        let f = "https://drivers.amd.com/drivers/whql-amd-software-adrenalin-edition-26.10.2-win11-a.exe";
        assert_eq!(full_package_url(f, "26.10.2"), f);
    }

    #[test]
    fn latest_whql_live_installer_form() {
        // Form served by amd.com today (captured in qa/fixtures/amd-support-radeon.html).
        let html = r#"<a href="https://drivers.amd.com/drivers/installer/26.20/whql/amd-software-adrenalin-edition-26.11.2-minimalsetup-261118_web.exe">dl</a>"#;
        let (v, u) = parse_latest_whql(html).unwrap();
        assert_eq!(v, "26.11.2");
        assert!(u.ends_with("261118_web.exe"));
    }
    #[test]
    fn beta_installer_is_ignored() {
        let html = r#"<a href="https://drivers.amd.com/drivers/installer/26.20/beta/amd-software-adrenalin-edition-27.1.1-minimalsetup-270101_web.exe">b</a>"#;
        assert!(parse_latest_whql(html).is_none());
    }
    #[test]
    fn store_version() {
        assert_eq!(parse_store_version(RN).unwrap(), "32.0.32015.12012");
        assert!(parse_store_version("nothing").is_none());
    }
    #[test]
    fn adrenalin_version_parses_to_struct() {
        assert_eq!(AdrenalinVersion::parse("26.10.2"), Some(AdrenalinVersion { major: 26, minor: 10, patch: 2 }));
        assert_eq!(AdrenalinVersion::parse("AMD Software 25.9 WHQL"), Some(AdrenalinVersion { major: 25, minor: 9, patch: 0 }));
        assert!(AdrenalinVersion::parse("garbage").is_none());
        assert!(AdrenalinVersion::parse("26.10.2") > AdrenalinVersion::parse("26.9.10"));
    }
    #[test]
    fn compare() {
        assert_eq!(cmp_ver("32.0.32015.12012", "32.0.21045.20006"), Ordering::Greater);
        assert_eq!(cmp_ver("26.10.2", "26.9.10"), Ordering::Greater);
        assert_eq!(cmp_ver("32.0.21045.20006", "32.0.21045.20006"), Ordering::Equal);
    }
    #[test]
    fn detects_igpu() {
        let d = Device { name: "AMD Radeon(TM) Graphics".into(), hardware_ids: vec!["PCI\\VEN_1002&DEV_13C0&SUBSYS_1".into()], class: "Display".into(), ..Default::default() };
        assert!(is_amd_gpu(&d));
        let n = Device { hardware_ids: vec!["PCI\\VEN_10DE&DEV_2C02".into()], class: "Display".into(), ..Default::default() };
        assert!(!is_amd_gpu(&n));
    }
    #[test]
    fn update_decision() {
        // Installed 26.11.2 (this PC) vs AMD offering 26.10.2: no update.
        assert!(!needs_update("26.10.2", Some("26.11.2"), false));
        // Newer marketing version: update.
        assert!(needs_update("26.11.3", Some("26.11.2"), false));
        // Same version: no update, unless forced.
        assert!(!needs_update("26.11.2", Some("26.11.2"), false));
        assert!(needs_update("26.11.2", Some("26.11.2"), true));
        // Nothing installed: update.
        assert!(needs_update("26.10.2", None, false));
    }
    #[test]
    fn whql_page_without_links_is_none() {
        assert!(parse_latest_whql("<html>403 Forbidden</html>").is_none());
    }
    #[test]
    fn rn_slug() {
        assert!(rn_url("26.10.2").ends_with("RN-RAD-WIN-26-10-2.html"));
    }
    #[test]
    fn fallback_used_when_primary_fails() {
        let r = latest_whql_with_fallback(|u| if u == PRODUCT_PAGE { Err("403".into()) } else { Ok(PAGE.to_string()) });
        assert_eq!(r.map(|x| x.0), Some("26.10.2".into()));
        assert!(latest_whql_with_fallback(|_| Err("x".into())).is_none());
    }
    #[test]
    #[ignore]
    fn live_check() {
        let (v, _) = latest_whql_with_fallback(fetch_page).expect("no version");
        println!("LIVE latest_version={}", v);
        assert!(!v.is_empty());
        let d = Device { name: "AMD Radeon(TM) Graphics".into(), hardware_ids: vec!["PCI\\VEN_1002&DEV_13C0".into()], class: "Display".into(), driver_version: Some("32.0.21045.20006".into()), ..Default::default() };
        for c in provider().check(&[d]).unwrap() {
            println!("LIVE installed={:?} latest={} url={}", c.installed, c.latest, c.url);
        }
    }
}
