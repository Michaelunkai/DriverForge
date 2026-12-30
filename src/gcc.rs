//! Provider wiring: GIGABYTE Control Center (install/update) + related components.
//!
//! `check` emits a Candidate for GCC itself (when missing or older than the latest release) plus
//! the GIGABYTE component candidates from `gcc_drivers`. GCC candidates are NOT run by the generic
//! installer: CoreMain calls `install(&candidate, dry_run)`, which does fetch + install_gcc.
use crate::gcc_detect;
use crate::installer;
use crate::gcc_drivers;
use crate::gcc_install;
use crate::gcc_latest::{self, GccRelease};
use crate::gcc_pkg;
use crate::gcc_sources;
use crate::provider::{note_app, note_incomplete, note_info, Provider};
use crate::types::{Candidate, Device, InstallKind, Outcome};
use crate::version::is_newer;
use std::path::PathBuf;

pub const GCC_COMPONENT: &str = "GIGABYTE Control Center";
const GCC_VENDOR: &str = "GIGABYTE";
const GCC_SILENT_ARGS: &[&str] = &["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-"];

struct Gcc;

/// Installed version, only when the program really is on disk. A registry entry without files (deleted or
/// offloaded folder) counts as not installed, so the run reinstalls it instead of reporting "up to date".
pub fn working_version() -> Option<String> {
    usable(gcc_detect::detect().map(|g| g.version), crate::gcc_launch::find_gcc_exe().is_some())
}

fn usable(registered: Option<String>, exe_found: bool) -> Option<String> {
    registered.filter(|_| exe_found)
}

impl Provider for Gcc {
    fn name(&self) -> &'static str {
        "gigabyte"
    }

    fn check(&self, devices: &[Device]) -> Result<Vec<Candidate>, String> {
        let gigabyte = gcc_sources::is_gigabyte();
        let mut out = Vec::new();
        if gigabyte {
            let installed = working_version();
            if let (None, Some(g)) = (&installed, gcc_detect::detect()) {
                crate::log::progress(&format!("GIGABYTE Control Center {} is registered but its program files are missing: it will be reinstalled", g.version));
            }
            match gcc_latest::latest() {
                Ok(rel) => {
                    crate::log::progress(&format!(
                        "GIGABYTE Control Center: installed {} -> latest {} (source: {})",
                        installed.as_deref().unwrap_or("none"),
                        rel.version,
                        rel.source
                    ));
                    note_app(GCC_COMPONENT, installed.as_deref(), Some(&rel.version));
                    out.extend(gcc_candidate(installed.as_deref(), &rel));
                }
                Err(e) => {
                    // Documented limitation: www.gigabyte.com (Akamai) answers HTTP 403 to every automated client,
                    // so the latest GCC cannot be read. Always say so explicitly in the plan instead of hiding GCC.
                    match classify_failure(&e, gcc_latest::fallback_version()) {
                        LatestOutcome::Fallback(v) => {
                            note_app(GCC_COMPONENT, installed.as_deref(), Some(&v));
                            let newer = installed.as_deref().map_or(true, |i| is_newer(&v, i));
                            if newer {
                                note_info(format!("GIGABYTE Control Center {} is available (installed {}). gigabyte.com blocks automated downloads: open GIGABYTE Control Center > Live Update (or the board's Utility page) to install it.", v, installed.as_deref().unwrap_or("none")));
                            }
                        }
                        LatestOutcome::Unverifiable(shown) => {
                            note_app(GCC_COMPONENT, installed.as_deref(), Some(&shown));
                            // Source blocked (HTTP 403) and no fallback page readable: shown as an info note, not INCOMPLETE.
                            note_info(format!("GIGABYTE Control Center latest could not be read ({e}). Open GIGABYTE Control Center > Live Update to check for a newer version."));
                        }
                    }
                }
            }
        }
        match gcc_drivers::check(devices) {
            Ok(mut c) => out.append(&mut c),
            Err(e) => note_incomplete(format!("GIGABYTE components: {e}")),
        }
        if !gigabyte {
            note_info("GIGABYTE board not detected: GIGABYTE Control Center skipped".into());
        }
        Ok(out)
    }
}

/// Result when the primary GCC source failed. Never Incomplete: an unreadable source is "unverifiable", not a failed check.
#[derive(Debug, PartialEq)]
enum LatestOutcome {
    Fallback(String),
    Unverifiable(String),
}

fn classify_failure(err: &str, fallback: Option<String>) -> LatestOutcome {
    match fallback {
        Some(v) => LatestOutcome::Fallback(v),
        None => LatestOutcome::Unverifiable(blocked_latest(err)),
    }
}

/// Plan text for the "latest" column when no GIGABYTE source could be read. Pure: testable offline.
fn blocked_latest(err: &str) -> String {
    if err.contains("403") {
        "BLOCKED (gigabyte.com HTTP 403) - check GCC Live Update".into()
    } else {
        "BLOCKED (GIGABYTE site unreachable) - check GCC Live Update".into()
    }
}

pub fn provider() -> Box<dyn Provider> {
    Box::new(Gcc)
}

/// True when the candidate is the GCC package (executed via `install`, never by the generic runner).
pub fn is_gcc(c: &Candidate) -> bool {
    c.vendor == GCC_VENDOR && (c.component == GCC_COMPONENT || gcc_drivers::module_of(c).is_some() || crate::update_center::is_ours(c))
}

/// Candidate only when GCC is missing or older than `rel`. Pure: decision testable offline.
fn gcc_candidate(installed: Option<&str>, rel: &GccRelease) -> Option<Candidate> {
    if let Some(v) = installed {
        if !is_newer(&rel.version, v) {
            return None;
        }
    }
    Some(Candidate {
        vendor: GCC_VENDOR.into(),
        component: GCC_COMPONENT.into(),
        installed: installed.map(str::to_owned),
        latest: rel.version.clone(),
        url: rel.url.clone(),
        sha256: rel.sha256.clone(),
        size_bytes: rel.size_bytes,
        kind: InstallKind::ZipThenSetup,
        silent_args: GCC_SILENT_ARGS.iter().map(|s| s.to_string()).collect(),
        needs_reboot_hint: false,
    })
}

/// Executes a GCC candidate: dry-run reports only; otherwise fetch (download, verify, extract)
/// then silent install with post-verify. Never touches the network in dry-run.
pub fn install(c: &Candidate, dry_run: bool) -> Outcome {
    if dry_run {
        return Outcome::DryRun;
    }
    let rel = GccRelease {
        version: c.latest.clone(),
        url: c.url.clone(),
        sha256: c.sha256.clone(),
        size_bytes: c.size_bytes,
        source: GCC_COMPONENT.into(),
    };
    let work: PathBuf = match installer::secure_run_dir(GCC_VENDOR) {
        Ok(d) => d,
        Err(e) => return Outcome::Failed(format!("GIGABYTE Control Center: protected work dir: {e}")),
    };
    crate::log::progress(&format!("Downloading {} {} ...", c.component, c.latest));
    let out = match gcc_pkg::fetch(&rel, &work) {
        Ok(setup) => {
            crate::log::progress(&format!("Installing {} {} ... running", c.component, c.latest));
            if crate::update_center::is_ours(c) { crate::update_center::install(&setup, c) } else { match gcc_drivers::module_of(c) {
                Some(ap) => gcc_install::install_module(&setup, &ap, &c.latest),
                None => gcc_install::install_gcc(&setup, &c.latest, false),
            } }
        }
        Err(e) => Outcome::Failed(format!("{} download: {e}", c.component)),
    };
    let _ = std::fs::remove_dir_all(work.parent().unwrap_or(&work)); // whole DriverForge-<pid>-<nanos> root
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(version: &str) -> GccRelease {
        GccRelease {
            version: version.into(),
            url: "https://example.invalid/gcc.zip".into(),
            sha256: None,
            size_bytes: Some(1234),
            source: "fake".into(),
        }
    }

    #[test]
    fn registered_without_files_counts_as_missing() {
        assert_eq!(usable(Some("26.11.17.01".into()), false), None);
        assert_eq!(usable(Some("26.11.17.01".into()), true).as_deref(), Some("26.11.17.01"));
        assert!(gcc_candidate(usable(Some("26.11.17.01".into()), false).as_deref(), &rel("26.11.17.01")).is_some());
    }

    #[test]
    fn missing_gcc_yields_candidate() {
        let c = gcc_candidate(None, &rel("26.11.05.01")).expect("candidate");
        assert!(is_gcc(&c));
        assert_eq!(c.installed, None);
        assert_eq!(c.latest, "26.11.05.01");
        assert_eq!(c.size_bytes, Some(1234));
        assert!(matches!(c.kind, InstallKind::ZipThenSetup));
        assert_eq!(c.silent_args.len(), 4);
    }

    #[test]
    fn older_gcc_yields_candidate() {
        let c = gcc_candidate(Some("26.10.21.01"), &rel("26.11.05.01")).expect("candidate");
        assert_eq!(c.installed.as_deref(), Some("26.10.21.01"));
    }

    #[test]
    fn current_gcc_is_idempotent() {
        assert!(gcc_candidate(Some("26.11.05.01"), &rel("26.11.05.01")).is_none());
        assert!(gcc_candidate(Some("26.12.01.01"), &rel("26.11.05.01")).is_none());
    }

    #[test]
    fn dry_run_never_fetches() {
        let c = gcc_candidate(None, &rel("26.11.05.01")).unwrap();
        assert_eq!(install(&c, true), Outcome::DryRun);
    }

    #[test]
    fn non_gcc_candidate_not_gcc() {
        let mut c = gcc_candidate(None, &rel("26.11.05.01")).unwrap();
        c.component = "GIGABYTE RGB Fusion".into();
        assert!(!is_gcc(&c));
    }

    #[test]
    fn all_sources_fail_is_unverifiable_not_incomplete() {
        let o = classify_failure("HTTP 403 for https://www.gigabyte.com/x", None);
        assert!(matches!(&o, LatestOutcome::Unverifiable(s) if s.starts_with("BLOCKED")));
        assert_eq!(classify_failure("x", Some("25.1.1.1".into())), LatestOutcome::Fallback("25.1.1.1".into()));
    }

    #[test]
    fn blocked_latest_is_explicit() {
        assert!(blocked_latest("HTTP 403 for https://www.gigabyte.com/x").contains("HTTP 403"));
        assert!(blocked_latest("timeout").starts_with("BLOCKED"));
    }
}
