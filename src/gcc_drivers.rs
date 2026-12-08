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

/// One Candidate per GIGABYTE component newer than installed. Non-GIGABYTE boards yield nothing.
/// Devices are not used: GIGABYTE components are identified from the Uninstall registry.
pub fn check(_devices: &[Device]) -> Result<Vec<Candidate>, String> {
    crate::log::progress("  GIGABYTE components: checking installed components ...");
    if !crate::gcc_sources::is_gigabyte() {
        crate::log::progress("  GIGABYTE components: finished, 0 candidate(s) (not a GIGABYTE board)");
        return Ok(Vec::new());
    }
    let out = match_components(&gigabyte_components(), LATEST);
    crate::log::progress(&format!("  GIGABYTE components: finished, {} candidate(s)", out.len()));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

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
