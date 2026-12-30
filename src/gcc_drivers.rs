//! Every GIGABYTE-related driver/component for this board (Performance/Storage Library, A.I. Snatch, RGB, GIO/ACPI-WMI, chipset/audio/LAN/WiFi/BT) -> Candidates.
//! Pure matcher: installed GIGABYTE Uninstall entries vs. the verified latest table. Emits a Candidate only when latest is newer.
#![allow(dead_code)]
use crate::gcc_detect::{gigabyte_components, GigabyteComponent};
use crate::types::{Candidate, Device, InstallKind};
use crate::version::is_newer;

/// Verified latest release of one GIGABYTE component (filled from qa/gcc/RESEARCH-S4.md only).
#[derive(Debug, Clone)]
pub struct LatestComponent {
    /// Case-insensitive substring matched against the installed DisplayName.
    pub match_name: &'static str,
    pub component: &'static str,
    pub version: &'static str,
    pub url: &'static str,
    pub sha256: Option<&'static str>,
    pub size_bytes: Option<u64>,
    pub kind: InstallKind,
    pub silent_args: &'static [&'static str],
    pub needs_reboot_hint: bool,
}

/// Verified latest table. Empty until RESEARCH-S4.md confirms URLs, versions and silent switches.
pub const LATEST: &[LatestComponent] = &[];

/// Candidates for every table entry whose installed GIGABYTE component is older than the latest version.
/// Components not installed are skipped; GCC itself is skipped (gcc.rs handles it).
pub fn match_components(installed: &[GigabyteComponent], table: &[LatestComponent]) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = Vec::new();
    for entry in table {
        let needle = entry.match_name.to_ascii_lowercase();
        let Some(found) = installed.iter().find(|c| {
            let n = c.name.to_ascii_lowercase();
            n.contains(&needle) && !n.contains("control center")
        }) else {
            continue;
        };
        if !is_newer(entry.version, &found.version) {
            continue;
        }
        if out.iter().any(|c| c.component == entry.component) {
            continue;
        }
        out.push(Candidate {
            vendor: "GIGABYTE".into(),
            component: entry.component.into(),
            installed: Some(found.version.clone()),
            latest: entry.version.into(),
            url: entry.url.into(),
            sha256: entry.sha256.map(str::to_string),
            size_bytes: entry.size_bytes,
            kind: entry.kind.clone(),
            silent_args: entry.silent_args.iter().map(|s| s.to_string()).collect(),
            needs_reboot_hint: entry.needs_reboot_hint,
        });
    }
    out
}

/// GIGABYTE's update server folder that holds every Control Center module (`<ApName>/ver2.ini`, `<ApName>_<Ver>.exe`).
pub const MODULE_BASE: &str = "https://mb.download.gigabyte.com/FileList/Swhttp/LiveUpdate4/GCC/";

/// `ApName`, `DisplayName`, `Ver`, `Size` of a module's ver2.ini.
#[derive(Debug, Clone, PartialEq)]
pub struct Module { pub ap: String, pub display: String, pub version: String, pub size: Option<u64> }

/// The name goes into a URL and a folder path: letters, digits, `_` and `-` only.
fn safe_name(n: &str) -> bool {
    !n.is_empty() && n.len() < 64 && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn safe_version(v: &str) -> bool {
    v.split('.').count() == 4 && v.split('.').all(|p| !p.is_empty() && p.len() <= 4 && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Pure ini parser. None for the main program (gcc.rs handles it) and for anything malformed.
pub fn parse_module(txt: &str) -> Option<Module> {
    let field = |k: &str| txt.lines().find_map(|l| { let (a, b) = l.split_once('=')?; a.trim().eq_ignore_ascii_case(k).then(|| b.trim().to_string()) });
    let (ap, version) = (field("ApName")?, field("Ver")?);
    if !safe_name(&ap) || !safe_version(&version) { return None; }
    let display = field("DisplayName").filter(|d| !d.is_empty() && d.is_ascii()).unwrap_or_else(|| ap.clone());
    Some(Module { ap, display, version, size: field("Size").and_then(|s| s.parse().ok()) })
}

fn lib_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into())).join(r"GIGABYTE\Control Center\Lib")
}

/// Modules that belong to this PC: Control Center matches its catalogue against the hardware and leaves one
/// `Lib\Download\<class>_ver2.ini` per match; modules already installed under `Lib` are added.
pub fn module_names() -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for e in std::fs::read_dir(lib_dir().join("Download")).into_iter().flatten().flatten() {
        if !e.file_name().to_string_lossy().ends_with("_ver2.ini") { continue; }
        if let Some(m) = std::fs::read(e.path()).ok().and_then(|b| parse_module(&String::from_utf8_lossy(&b))) { v.push(m.ap); }
    }
    v.extend(gigabyte_components().into_iter().map(|c| c.key).filter(|k| safe_name(k) && lib_dir().join(k).is_dir()));
    v.sort();
    v.dedup();
    v
}

/// Installed version of a module: registered AND its files exist.
pub fn module_version(ap: &str) -> Option<String> {
    if !lib_dir().join(ap).is_dir() { return None; }
    gigabyte_components().into_iter().find(|c| c.key.eq_ignore_ascii_case(ap)).map(|c| c.version).filter(|v| !v.is_empty())
}

pub fn module_candidate(m: &Module, installed: Option<String>) -> Option<Candidate> {
    if installed.as_deref().map_or(false, |i| !is_newer(&m.version, i)) { return None; }
    Some(Candidate {
        vendor: "GIGABYTE".into(),
        component: if m.display.contains(&m.ap) { m.display.clone() } else { format!("{} ({})", m.display, m.ap) },
        installed,
        latest: m.version.clone(),
        url: format!("{MODULE_BASE}{0}/{0}_{1}.exe", m.ap, m.version),
        sha256: None,
        size_bytes: m.size,
        kind: InstallKind::ZipThenSetup,
        silent_args: vec!["/S".into()],
        needs_reboot_hint: false,
    })
}

/// Module name of a candidate built by `module_candidate`; None for every other candidate.
pub fn module_of(c: &Candidate) -> Option<String> {
    let ap = c.url.strip_prefix(MODULE_BASE)?.split('/').next()?.to_string();
    (c.vendor == "GIGABYTE" && safe_name(&ap)).then_some(ap)
}

/// One Candidate per Control Center module that is missing or older than on GIGABYTE's server.
pub fn check(_devices: &[Device]) -> Result<Vec<Candidate>, String> {
    crate::log::progress("  GIGABYTE components: checking Control Center modules for this PC ...");
    if !crate::gcc_sources::is_gigabyte() {
        crate::log::progress("  GIGABYTE components: finished, 0 candidate(s) (not a GIGABYTE board)");
        return Ok(Vec::new());
    }
    let mut out = match_components(&gigabyte_components(), LATEST);
    let mut errs = Vec::new();
    for ap in module_names() {
        match crate::http::get_text(&format!("{MODULE_BASE}{ap}/ver2.ini")) {
            Ok(t) => match parse_module(&t).filter(|m| m.ap == ap) {
                Some(m) => {
                    let inst = module_version(&ap);
                    crate::log::progress(&format!("    {}: installed {} -> latest {}", m.display, inst.as_deref().unwrap_or("none"), m.version));
                    crate::provider::note_app(&format!("GIGABYTE {}", m.display), inst.as_deref(), Some(&m.version));
                    out.extend(module_candidate(&m, inst));
                }
                None => crate::log::info(&format!("GIGABYTE module {ap}: no usable version on the update server")),
            },
            Err(e) => errs.push(format!("{ap}: {e}")),
        }
    }
    out.extend(crate::update_center::check());
    crate::log::progress(&format!("  GIGABYTE components: finished, {} candidate(s)", out.len()));
    if !errs.is_empty() { crate::provider::note_incomplete(format!("GIGABYTE modules not checked: {}", errs.join("; "))); }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_ini_gives_candidate_with_official_url() {
        let m = parse_module("[Info]\r\nApName=MBEasyTune\r\nDisplayName=GIGABYTE Performance Library\r\nVer=26.11.10.01\r\nSize=68265712\r\n").unwrap();
        let c = module_candidate(&m, None).unwrap();
        assert_eq!(c.url, "https://mb.download.gigabyte.com/FileList/Swhttp/LiveUpdate4/GCC/MBEasyTune/MBEasyTune_26.11.10.01.exe");
        assert_eq!((c.size_bytes, module_of(&c).as_deref()), (Some(68265712), Some("MBEasyTune")));
        assert!(module_candidate(&m, Some("26.11.10.01".into())).is_none());
        assert!(module_candidate(&m, Some("26.10.1.01".into())).is_some());
        assert!(crate::http::host_ok(&c.url));
    }

    #[test]
    fn module_ini_rejects_path_tricks_and_main_program() {
        assert!(parse_module("ApName=../../x\nVer=1.1.1.1").is_none());
        assert!(parse_module("ApName=A\nVer=1.1.1.1/../b").is_none());
        assert!(parse_module("ApName=GIGABYTE Control Center\nVer=26.11.17.01").is_none());
        assert!(parse_module("<html>404</html>").is_none());
    }

    const ARGS: &[&str] = &["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-"];

    fn comp(name: &str, version: &str) -> GigabyteComponent {
        GigabyteComponent { name: name.into(), version: version.into(), key: name.into() }
    }

    fn entry(match_name: &'static str, component: &'static str, version: &'static str) -> LatestComponent {
        LatestComponent {
            match_name,
            component,
            version,
            url: "https://example.invalid/pkg.exe",
            sha256: None,
            size_bytes: Some(1024),
            kind: InstallKind::ExeSilent,
            silent_args: ARGS,
            needs_reboot_hint: false,
        }
    }

    #[test]
    fn newer_latest_yields_candidate() {
        let inst = [comp("GIGABYTE Performance Library", "26.10.08.01")];
        let table = [entry("Performance Library", "Performance Library", "26.11.05.01")];
        let got = match_components(&inst, &table);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].installed.as_deref(), Some("26.10.08.01"));
        assert_eq!(got[0].latest, "26.11.05.01");
        assert_eq!(got[0].silent_args, ARGS.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(got[0].vendor, "GIGABYTE");
    }

    #[test]
    fn same_or_older_latest_yields_nothing() {
        let inst = [comp("GIGABYTE Storage Library", "26.09.22.01")];
        assert!(match_components(&inst, &[entry("Storage Library", "Storage Library", "26.09.22.01")]).is_empty());
        assert!(match_components(&inst, &[entry("Storage Library", "Storage Library", "26.01.01.01")]).is_empty());
    }

    #[test]
    fn not_installed_component_is_skipped() {
        let inst = [comp("GIGABYTE Performance Library", "26.10.08.01")];
        assert!(match_components(&inst, &[entry("A.I. Snatch", "A.I. Snatch", "99.0")]).is_empty());
    }

    #[test]
    fn control_center_is_never_emitted_here() {
        let inst = [comp("GIGABYTE Control Center 26.10.21.01", "26.10.21.01")];
        assert!(match_components(&inst, &[entry("GIGABYTE", "GCC", "99.0")]).is_empty());
    }

    #[test]
    fn duplicate_component_emitted_once() {
        let inst = [comp("GIGABYTE A.I. Snatch", "24.11.19.01")];
        let table = [
            entry("A.I. Snatch", "A.I. Snatch", "25.01.01.01"),
            entry("A.I. Snatch", "A.I. Snatch", "25.01.01.01"),
        ];
        assert_eq!(match_components(&inst, &table).len(), 1);
    }

    #[test]
    fn empty_table_yields_nothing() {
        let inst = [comp("GIGABYTE Performance Library", "26.10.08.01")];
        assert!(match_components(&inst, LATEST).is_empty());
    }

    #[test]
    fn check_does_not_panic_on_this_machine() {
        assert!(check(&[]).is_ok());
    }
}
