//! Silent Inno Setup run of the GCC installer, wait, verify registry version afterwards.
#![allow(dead_code)]
use std::path::{Path, PathBuf};

use crate::gcc_pkg::verify_gigabyte_signer;
use crate::install_guard::{reboot_pending, run_with_timeout};
use crate::types::Outcome;

/// Exact Authenticode signer name of GIGABYTE (matches gcc_pkg's trust gate).
const GIGABYTE_SIGNER: &str = "GIGABYTE TECHNOLOGY Co., Ltd.";
/// Exact Authenticode signer names GIGABYTE uses (current installers are signed "GIGA-BYTE TECHNOLOGY CO., LTD.").
/// Exact match only: no prefix/substring matching, so lookalike signers are refused.
pub const GIGABYTE_SIGNERS: &[&str] = &[GIGABYTE_SIGNER, "GIGA-BYTE TECHNOLOGY CO., LTD.", "GIGA-BYTE TECHNOLOGY CO.,LTD.", "GIGA-BYTE Technology Co., Ltd."];
/// Generous: the GCC package is ~860 MB and Inno may stop services and copy many drivers.
const INSTALL_TIMEOUT_SECS: u64 = 30 * 60;
/// Inno Setup silent switches (verified research: qa/gcc/RESEARCH-S2.md, Inno Setup 5.5.6 build).
const INNO_ARGS: [&str; 4] = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-"];
/// ERROR_SUCCESS_REBOOT_REQUIRED and ERROR_SUCCESS_RESTART_REQUIRED.
const REBOOT_CODES: [i32; 2] = [3010, 1641];
const LOG_TAIL_LINES: usize = 15;
const HEARTBEAT: std::time::Duration = std::time::Duration::from_secs(10);

/// Silent install of `setup` (Inno Setup), then checks the registry reports `expected_version`.
/// `dry_run` returns `Outcome::DryRun` without touching the installer.
pub fn install_gcc(setup: &Path, expected_version: &str, dry_run: bool) -> Outcome {
    if dry_run {
        return Outcome::DryRun;
    }
    if !setup.is_file() {
        return Outcome::Failed(format!("installer not found: {}", setup.display()));
    }
    let log = log_path(setup);
    let _ = std::fs::remove_file(&log);
    let mut args: Vec<String> = INNO_ARGS.iter().map(|s| s.to_string()).collect();
    args.push(format!("/LOG={}", log.display()));
    // Current GCC packages (LiveUpdate 26.11.x) are NSIS, whose only silent switch is /S; Inno ignores it.
    args.push("/S".into());
    repair_dangling_install_root();
    // Re-verify right before execution: the path is on disk and writable until run_with_timeout.
    if let Err(e) = check_signer(setup, &verify_gigabyte_signer) {
        return Outcome::Failed(format!("GCC installer refused: {e}"));
    }
    crate::log::progress(&format!("Installing GCC {expected_version} ... running (silent installer, up to 30 min)"));
    let outcome = with_heartbeat("Installing GCC", || {
        install_inner(
            setup,
            &args,
            Some(&log),
            expected_version,
            INSTALL_TIMEOUT_SECS,
            &|| crate::gcc::working_version(),
            &reboot_pending,
        )
    });
    crate::log::progress(&match &outcome {
        Outcome::Installed => format!("Installing GCC {expected_version} ... done, registry version verified"),
        Outcome::InstalledRebootNeeded => format!("Installing GCC {expected_version} ... done, reboot needed"),
        Outcome::Failed(m) => format!("Installing GCC {expected_version} ... failed: {m}"),
        Outcome::DryRun => format!("Installing GCC {expected_version} ... dry run, not executed"),
        Outcome::Skipped(m) => format!("Installing GCC {expected_version} ... skipped: {m}"),
    });
    outcome
}

/// Silent install (NSIS `/S`) of one Control Center module; success = its registered version is the expected one.
pub fn install_module(setup: &Path, ap: &str, expected: &str) -> Outcome {
    if let Err(e) = check_signer(setup, &verify_gigabyte_signer) {
        return Outcome::Failed(format!("GIGABYTE module refused: {e}"));
    }
    let args = vec!["/S".to_string()];
    // A restart that was already pending before is not caused by the module.
    let before = reboot_pending();
    with_heartbeat(&format!("Installing {ap}"), || {
        install_inner(setup, &args, None, expected, 10 * 60, &|| crate::gcc_drivers::module_version(ap), &|| !before && reboot_pending())
    })
}

/// `C:\Program Files\GIGABYTE` may be a junction (disk offload) whose target folder was removed:
/// then the installer exits 0, writes the registry, and installs no file. The offload folder has vanished more than
/// once, so the dead link is replaced by a real folder (only the link is removed; it points at nothing).
fn repair_dangling_install_root() {
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
    let root = Path::new(&pf).join("GIGABYTE");
    if let Some(target) = dangling_link_target(&root) {
        match std::fs::remove_dir(&root).and_then(|()| std::fs::create_dir_all(&root)) {
            Ok(()) => crate::log::progress(&format!(
                "GCC install folder {} pointed to missing {}: replaced the dead link by a real folder",
                root.display(),
                target.display()
            )),
            Err(e) => crate::log::progress(&format!("GCC install folder {} is a dead link and could not be replaced: {e}", root.display())),
        }
    }
}

/// Target of a junction/symlink at `p` when that target does not exist.
fn dangling_link_target(p: &Path) -> Option<std::path::PathBuf> {
    let target = std::fs::read_link(p).ok()?;
    let t = target.to_string_lossy();
    let t = t.strip_prefix(r"\??\").or_else(|| t.strip_prefix(r"\\?\")).unwrap_or(&t).to_string();
    let target = std::path::PathBuf::from(t);
    if target.exists() { None } else { Some(target) }
}

/// Runs `f` while a thread prints "still running" every HEARTBEAT, so the console never goes silent.
fn with_heartbeat<T>(label: &str, f: impl FnOnce() -> T) -> T {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let start = std::time::Instant::now();
    let label = label.to_string();
    let handle = std::thread::spawn(move || loop {
        match rx.recv_timeout(HEARTBEAT) {
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => crate::log::progress(&format!(
                "  {label}: still running, {}s elapsed",
                start.elapsed().as_secs()
            )),
            _ => break,
        }
    });
    let out = f();
    let _ = tx.send(());
    let _ = handle.join();
    out
}

/// Ok only when `verify` returns exactly the GIGABYTE signer name.
fn check_signer(setup: &Path, verify: &dyn Fn(&Path) -> Result<String, String>) -> Result<(), String> {
    let signer = verify(setup)?;
    if GIGABYTE_SIGNERS.contains(&signer.as_str()) {
        Ok(())
    } else {
        Err(format!("signer is not GIGABYTE: {signer:?}"))
    }
}

/// Runs the installer and maps its exit code, registry version and reboot state to an Outcome.
/// `probe` returns the installed version after the run; `reboot` reports a pending reboot.
fn install_inner(
    setup: &Path,
    args: &[String],
    log: Option<&Path>,
    expected: &str,
    secs: u64,
    probe: &dyn Fn() -> Option<String>,
    reboot: &dyn Fn() -> bool,
) -> Outcome {
    let exe = setup.to_string_lossy().into_owned();
    let code = match run_with_timeout(&exe, args, secs) {
        Ok(c) => c,
        Err(e) => return Outcome::Failed(format!("GCC installer: {e}{}", log_tail(log))),
    };
    let reboot_code = REBOOT_CODES.contains(&code);
    if code != 0 && !reboot_code {
        return Outcome::Failed(format!(
            "GCC installer exit code {code}{}",
            log_tail(log)
        ));
    }
    let installed = probe();
    match installed {
        Some(v) if v.trim() == expected.trim() => {
            if reboot_code || reboot() {
                Outcome::InstalledRebootNeeded
            } else {
                Outcome::Installed
            }
        }
        // Registry may not reflect the new version until after a reboot.
        _ if reboot_code || reboot() => Outcome::InstalledRebootNeeded,
        other => Outcome::Failed(format!(
            "GCC version after install is {}, expected {expected}{}",
            other.unwrap_or_else(|| "not found in registry".into()),
            log_tail(log)
        )),
    }
}

fn log_path(setup: &Path) -> PathBuf {
    let stem = setup.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "gcc".into());
    setup.with_file_name(format!("{stem}-install.log"))
}

/// Last lines of the Inno log, formatted for the failure message; empty when unreadable.
fn log_tail(log: Option<&Path>) -> String {
    let Some(p) = log else { return String::new() };
    let Ok(bytes) = std::fs::read(p) else { return String::new() };
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.is_empty() {
        return String::new();
    }
    let start = lines.len().saturating_sub(LOG_TAIL_LINES);
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    format!("; log {name}: {}", lines[start..].join(" | "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// Copies cmd.exe to a fresh temp dir as `fake_setup.exe`: a harmless stand-in for the installer.
    /// The args given to `install_inner` drive its behaviour (`/C exit N`, `/C ping ...`).
    fn fake_setup(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gcc-install-test-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("fake_setup.exe");
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        std::fs::copy(format!("{root}\\System32\\cmd.exe"), &exe).unwrap();
        exe
    }

    fn no_reboot() -> bool { false }
    fn yes_reboot() -> bool { true }

    #[test]
    fn dry_run_never_executes_and_needs_no_file() {
        let missing = Path::new("Z:\\no\\such\\setup.exe");
        assert!(matches!(install_gcc(missing, "26.11.05.01", true), Outcome::DryRun));
    }

    #[test]
    fn missing_installer_fails_without_running() {
        let missing = Path::new("Z:\\no\\such\\setup.exe");
        match install_gcc(missing, "26.11.05.01", false) {
            Outcome::Failed(m) => assert!(m.contains("installer not found"), "{m}"),
            o => panic!("expected Failed, got {o:?}"),
        }
    }

    #[test]
    fn exit_zero_and_version_match_is_installed() {
        let exe = fake_setup("ok");
        let o = install_inner(&exe, &args(&["/C", "exit 0"]), None, "26.11.05.01", 60,
            &|| Some("26.11.05.01".into()), &no_reboot);
        assert!(matches!(o, Outcome::Installed), "{o:?}");
    }

    #[test]
    fn exit_zero_and_version_match_with_pending_reboot_is_reboot_needed() {
        let exe = fake_setup("reboot-pending");
        let o = install_inner(&exe, &args(&["/C", "exit 0"]), None, "26.11.05.01", 60,
            &|| Some("26.11.05.01".into()), &yes_reboot);
        assert!(matches!(o, Outcome::InstalledRebootNeeded), "{o:?}");
    }

    #[test]
    fn reboot_exit_code_maps_to_reboot_needed() {
        let exe = fake_setup("code3010");
        let o = install_inner(&exe, &args(&["/C", "exit 3010"]), None, "26.11.05.01", 60,
            &|| Some("26.11.05.01".into()), &no_reboot);
        assert!(matches!(o, Outcome::InstalledRebootNeeded), "{o:?}");
    }

    #[test]
    fn nonzero_exit_is_failed_and_probe_not_needed() {
        let exe = fake_setup("code5");
        let called = Cell::new(false);
        let o = install_inner(&exe, &args(&["/C", "exit 5"]), None, "26.11.05.01", 60,
            &|| { called.set(true); Some("26.11.05.01".into()) }, &no_reboot);
        match o {
            Outcome::Failed(m) => assert!(m.contains("exit code 5"), "{m}"),
            o => panic!("expected Failed, got {o:?}"),
        }
        assert!(!called.get(), "probe must not run after a failed exit code");
    }

    #[test]
    fn version_mismatch_without_reboot_is_failed() {
        let exe = fake_setup("mismatch");
        let o = install_inner(&exe, &args(&["/C", "exit 0"]), None, "26.11.05.01", 60,
            &|| Some("26.10.21.01".into()), &no_reboot);
        match o {
            Outcome::Failed(m) => {
                assert!(m.contains("26.10.21.01") && m.contains("26.11.05.01"), "{m}")
            }
            o => panic!("expected Failed, got {o:?}"),
        }
    }

    #[test]
    fn missing_registry_entry_is_failed() {
        let exe = fake_setup("absent");
        let o = install_inner(&exe, &args(&["/C", "exit 0"]), None, "26.11.05.01", 60,
            &|| None, &no_reboot);
        match o {
            Outcome::Failed(m) => assert!(m.contains("not found in registry"), "{m}"),
            o => panic!("expected Failed, got {o:?}"),
        }
    }

    #[test]
    fn timeout_is_failed_and_does_not_hang() {
        let exe = fake_setup("timeout");
        let start = std::time::Instant::now();
        let o = install_inner(&exe, &args(&["/C", "ping -n 60 127.0.0.1 >nul"]), None,
            "26.11.05.01", 1, &|| Some("26.11.05.01".into()), &no_reboot);
        assert!(start.elapsed() < std::time::Duration::from_secs(15));
        match o {
            Outcome::Failed(m) => assert!(m.contains("timed out"), "{m}"),
            o => panic!("expected Failed, got {o:?}"),
        }
    }

    #[test]
    fn log_path_sits_beside_installer() {
        let p = log_path(Path::new("C:\\work\\GCC setup.exe"));
        assert_eq!(p, PathBuf::from("C:\\work\\GCC setup-install.log"));
    }

    #[test]
    fn log_tail_includes_last_lines_only() {
        let dir = std::env::temp_dir().join(format!("gcc-log-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("i.log");
        let text: String = (0..40).map(|i| format!("line {i}\n")).collect();
        std::fs::write(&log, text).unwrap();
        let tail = log_tail(Some(&log));
        assert!(tail.contains("line 39") && !tail.contains("line 10 |"), "{tail}");
        assert_eq!(log_tail(None), "");
    }

    #[test]
    fn signer_must_be_exactly_gigabyte() {
        let p = Path::new("C:\\work\\setup.exe");
        assert!(check_signer(p, &|_| Err("signature invalid".into())).is_err());
        let wrong = check_signer(p, &|_| Ok("GIGABYTE TECHNOLOGY Co., Ltd. Evil".into())).unwrap_err();
        assert!(wrong.contains("not GIGABYTE"), "{wrong}");
        assert!(check_signer(p, &|_| Ok(GIGABYTE_SIGNER.into())).is_ok());
        assert!(check_signer(p, &|_| Ok("GIGA-BYTE TECHNOLOGY CO., LTD.".into())).is_ok());
        assert!(check_signer(p, &|_| Ok("GIGA-BYTE TECHNOLOGY CO.,LTD.".into())).is_ok());
        for bad in ["GIGA-BYTE TECHNOLOGY CO., LTD. Evil", "giga-byte technology co., ltd.", "GIGA-BYTE TECHNOLOGY", " GIGA-BYTE TECHNOLOGY CO., LTD."] {
            assert!(check_signer(p, &|_| Ok(bad.into())).is_err(), "{bad}");
        }
    }

    #[test]
    fn unsigned_installer_is_refused_and_not_run() {
        // cmd.exe is Microsoft-signed, not GIGABYTE: must be refused before execution.
        let exe = fake_setup("unsigned");
        match install_gcc(&exe, "26.11.05.01", false) {
            Outcome::Failed(m) => assert!(m.contains("refused"), "{m}"),
            o => panic!("expected Failed, got {o:?}"),
        }
    }

    #[test]
    fn inno_args_are_silent_and_no_restart() {
        for a in ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-"] {
            assert!(INNO_ARGS.contains(&a));
        }
    }
}
