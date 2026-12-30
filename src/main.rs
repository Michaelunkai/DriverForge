mod amd_app;
mod amd_chipset;
mod amd_ryzenmaster;
mod amd_guard;
// Retained for the 3D V-Cache driver plan (X3D CPUs): unit-tested, not yet wired into a provider
// check. The allow keeps the release build at zero warnings until it is wired in.
#[allow(dead_code)]
mod amd_vcache;
mod ryzen_pbo;
mod perf;
mod peripherals;
mod amd_gpu;
// Retained: detects AMD devices with a missing driver (CM_PROB 28/1). Unit-tested; the end-of-run
// coverage sweep already lists such devices, so this is kept for a future provider check.
#[allow(dead_code)]
mod amd_missing;
mod bios_guide;
mod catalog;
mod cleanup;
mod classreport;
mod gcc;
mod gcc_detect;
mod gcc_drivers;
mod gcc_install;
mod gcc_latest;
mod gcc_launch;
mod gcc_pkg;
mod gcc_sources;
mod bios;
mod install_guard;
mod dialog_guard;
mod cli;
mod comdisp;
mod elevate;
mod feedguard;
mod http;
mod installer;
mod log;
mod msi_guard;
mod nvapp;
mod nvidia;
mod nvmax;
mod oem;
mod preflight;
mod pnpinv;
mod driver_audit;
mod newhw;
mod provider;
#[allow(dead_code)]
mod radio;
mod reboot_marker;
mod ryzen_master;
mod report;
mod runtimes;
mod scan;
mod sha1;
mod types;
mod update_center;
mod version;
mod wupdater;
mod wupolicy;
mod finalreport;
mod staging;
mod usbfix;

use cli::Only;
use provider::Provider;
use report::Row;
use types::{Candidate, Outcome};

type Factory = fn() -> Box<dyn Provider>;

/// Hard ceiling for the whole run: if anything else stalls, the process still exits (Windows Update is re-paused first).
/// Real installs (NVIDIA driver download + setup, AMD chipset with its own waits) can exceed 10 min, so the
/// ceiling only guards against a true hang and never cuts a working install short.
const GLOBAL_CEILING_SECS: u64 = 3600;

fn factories(only: Only, no_gcc: bool, dry: bool) -> Vec<Factory> {
    let nv: [Factory; 2] = [nvidia::provider, nvapp::provider];
    let amd: [Factory; 3] = [amd_gpu::provider, amd_chipset::provider, amd_ryzenmaster::provider];
    // Scan/dry-run never uses the Windows Update provider: detection comes from the
    // Catalog and vendor providers only, so a scan cannot be blind to WU policy and
    // never waits on the WUA service. Real runs keep it (generic drivers need it).
    let win: Vec<Factory> = if dry {
        vec![catalog::provider, runtimes::provider, oem::provider, peripherals::provider]
    } else {
        vec![wupdater::provider, catalog::provider, runtimes::provider, oem::provider, peripherals::provider]
    };
    let gcc: Vec<Factory> = if no_gcc { Vec::new() } else { vec![gcc::provider] };
    match only {
        Only::Nvidia => nv.to_vec(),
        Only::Amd => amd.to_vec(),
        Only::Windows => win,
        Only::Gigabyte => gcc,
        Only::All => nv.iter().chain(&amd).chain(&win).copied().chain(gcc).collect(),
    }
}

/// Run every provider in parallel; return what is pending (newer than installed) and provider errors.
fn gather(only: Only, no_gcc: bool, devices: &[types::Device], dry: bool) -> (Vec<(String, Candidate)>, Vec<(String, String)>) {
    gather_with(factories(only, no_gcc, dry), devices)
}

/// Upper bound for one provider's check. A provider that overruns is reported as failed and abandoned
/// (its thread is left running; process::exit in main() ends it), so the run can never hang here.
const PROVIDER_TIMEOUT_SECS: u64 = 125;

/// Live progress line, shown unless --quiet or --json.
/// Full BIOS Q-Flash guide, printed once at the end of the run (not mid-run).
static BIOS_TAIL: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
static PROGRESS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

fn progress(line: &str) {
    if PROGRESS.load(std::sync::atomic::Ordering::Relaxed) {
        log::progress(line);
    }
}

/// Attempts per source before it is recorded as UNCHECKED.
const SOURCE_ATTEMPTS: u32 = 3;
/// Backoff base in ms (attempt n waits base * 2^(n-1)); tests lower it.
static RETRY_BASE_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(2000);

/// No-skip guarantee: an erroring or panicking source is retried 3x with backoff; only then is the error returned
/// (and later listed as UNCHECKED). A timeout is not retried here (the 180 s provider deadline is final).
fn check_with_retry(p: &dyn Provider, devs: &[types::Device]) -> Result<Vec<Candidate>, String> {
    let mut last = String::new();
    for attempt in 1..=SOURCE_ATTEMPTS {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| p.check(devs)))
            .unwrap_or_else(|_| Err("source panicked".to_string()));
        match r {
            Ok(v) => return Ok(v),
            Err(e) => {
                log::warn(&format!("source {} attempt {attempt}/{SOURCE_ATTEMPTS} failed: {e}", p.name()));
                // A timeout already used the source's full time budget: retrying only multiplies the wait
                // (3 x 120 s Windows Update searches pushed whole runs past the global ceiling).
                let timed_out = e.contains("timed out");
                last = e;
                if timed_out {
                    return Err(format!("{last} (timeout, not retried)"));
                }
            }
        }
        if attempt < SOURCE_ATTEMPTS {
            let ms = RETRY_BASE_MS.load(std::sync::atomic::Ordering::Relaxed) << (attempt - 1);
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
    }
    Err(format!("{last} (after {SOURCE_ATTEMPTS} attempts)"))
}

/// Final-summary block: one `UNCHECKED: <source> - <why>` line per source that never produced a result.
fn unchecked_summary(errors: &[(String, String)]) -> String {
    if errors.is_empty() {
        return String::new();
    }
    let mut o = String::from("
  Sources UNCHECKED (not confirmed up to date):
");
    for (n, e) in errors {
        o += &format!("    UNCHECKED: {n} - {}
", e.split_whitespace().collect::<Vec<_>>().join(" "));
    }
    o
}

fn gather_with(facs: Vec<Factory>, devices: &[types::Device]) -> (Vec<(String, Candidate)>, Vec<(String, String)>) {
    let names: Vec<String> = facs.iter().map(|f| f().name().to_string()).collect();
    let owned = std::sync::Arc::new(devices.to_vec());
    // Live progress: name every provider up front, so a silent provider is visible as running
    // (the heartbeat below lists whichever have not finished yet).
    progress(&format!("  checking {} provider(s): {}", names.len(), names.join(", ")));
    let (tx, rx) = std::sync::mpsc::channel::<(usize, Result<Vec<Candidate>, String>)>();
    for (i, f) in facs.into_iter().enumerate() {
        let tx = tx.clone();
        let devs = std::sync::Arc::clone(&owned);
        std::thread::spawn(move || {
            let p = f();
            let _ = tx.send((i, check_with_retry(p.as_ref(), &devs)));
        });
    }
    drop(tx);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(PROVIDER_TIMEOUT_SECS);
    let mut got: Vec<Option<Result<Vec<Candidate>, String>>> = names.iter().map(|_| None).collect();
    let mut done = 0usize;
    while got.iter().any(Option::is_none) {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            break;
        }
        match rx.recv_timeout(left.min(std::time::Duration::from_secs(10))) {
            Ok((i, res)) => {
                done += 1;
                progress(&format!("  [provider {done}/{}] {} finished", names.len(), names[i]));
                got[i] = Some(res);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                let running: Vec<&str> = names.iter().zip(&got).filter(|(_, g)| g.is_none()).map(|(n, _)| n.as_str()).collect();
                report::waiting_on(&running.join(", "));
            }
            // Every sender gone (all providers finished or panicked): stop waiting.
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let results: Vec<(String, Result<Vec<Candidate>, String>)> = names
        .into_iter()
        .zip(got)
        .map(|(name, res)| match res {
            Some(r) => (name, r),
            None => {
                let why = format!("provider did not finish within {PROVIDER_TIMEOUT_SECS} s or aborted");
                (name, Err(why))
            }
        })
        .collect();
    let mut pending = Vec::new();
    let mut errors = Vec::new();
    for (name, res) in results {
        match res {
            Err(e) => errors.push((name, e)),
            Ok(cands) => {
                for c in cands {
                    let newer = match &c.installed {
                        Some(i) => version::is_newer(&c.latest, i),
                        None => true,
                    };
                    if newer {
                        pending.push((name.clone(), c));
                    }
                }
            }
        }
    }
    (pending, errors)
}


/// Windows Update usage state for one run (Phase 6): WU is a last resort,
/// used only at the very end for gaps no other source can cover, and the
/// permanent pause is re-applied immediately after its last use.
struct WuState {
    guard: Option<wupolicy::Guard>,
    used: bool,
    reasons: Vec<String>,
    repaused_verified: bool,
}

impl WuState {
    fn new() -> Self {
        WuState { guard: None, used: false, reasons: Vec::new(), repaused_verified: false }
    }

    /// Arm the guard (lift the driver blockers) for a WU phase.
    fn arm(&mut self, reasons: &[String]) {
        if self.guard.is_none() {
            self.guard = Some(wupolicy::Guard::begin());
        }
        self.used = true;
        for r in reasons {
            if !self.reasons.iter().any(|x| x == r) {
                self.reasons.push(r.clone());
            }
        }
        log::info(&format!("windows update: using as last resort ({})", self.reasons.join("; ")));
    }

    /// Re-apply the permanent pause immediately and verify it. No-op when
    /// the guard was never armed. Safe to call repeatedly.
    fn close(&mut self, why: &str) {
        if self.guard.is_some() {
            let ok = wupolicy::finalize();
            let verified = wupolicy::is_paused();
            self.repaused_verified = ok && verified;
            if self.repaused_verified {
                log::info(&format!("windows update: re-paused permanently after {why} (verified paused until 2099)"));
            } else {
                log::err(&format!("windows update: re-pause could NOT be verified after {why}: {}", wupolicy::violations().join("; ")));
            }
            self.guard = None;
        }
    }
}

/// Why Windows Update is needed at all, as (kind, reason). Kinds: Problem,
/// Missing, ProviderError, InboxOnly. WU is the last resort: it runs only
/// when at least one reason exists, and only for All/Windows runs.
fn wu_reasons(only: Only, devices: &[types::Device], pending: &[(String, Candidate)], errors: &[(String, String)], wu_ran: bool) -> Vec<(String, String)> {
    if !matches!(only, Only::All | Only::Windows) {
        return Vec::new();
    }
    let mut out: Vec<(String, String)> = Vec::new();
    for d in scan::problem_devices(devices) {
        let covered = pending.iter().any(|(_, c)| candidate_matches_device(c, d));
        if !covered {
            out.push(("Problem".into(), format!("{} still reports problem code {} with no driver found", d.name, d.problem_code)));
        }
    }
    // Root/virtual nodes without a problem code have no driver by design: never a reason to open Windows Update.
    for d in devices.iter().filter(|d| d.driver_version.is_none() && !(d.problem_code == 0 && matches!(catalog::route(d), catalog::Route::NoHwid | catalog::Route::RootVirtual)) && !scan::is_dead_usb_port(d)) {
        let covered = pending.iter().any(|(_, c)| candidate_matches_device(c, d));
        if !covered {
            out.push(("Missing".into(), format!("{} has no driver installed", d.name)));
        }
    }
    for (n, e) in errors {
        out.push(("ProviderError".into(), format!("provider {n} failed: {e}")));
    }
    let inbox = devices.iter().filter(|d| matches!(catalog::route(d), catalog::Route::WindowsUpdateOnly)).count();
    if inbox > 0 {
        out.push(("InboxOnly".into(), format!("{inbox} healthy inbox device(s) can only be checked via Windows Update")));
    }
    if matches!(only, Only::Windows) && out.is_empty() {
        out.push(("InboxOnly".into(), "Windows Update provider explicitly requested".into()));
    }
    // A WU search already ran this run: inbox-only reasons alone do not
    // justify running it again (it already covered those devices).
    if wu_ran && out.iter().all(|(k, _)| k == "InboxOnly") {
        return Vec::new();
    }
    out
}

/// Heuristic match between a candidate and a device (same rule classreport
/// uses): the candidate names the device, or vice versa. Conservative: when
/// in doubt it says "not covered", so WU runs rather than a gap being missed.
fn candidate_matches_device(c: &Candidate, d: &types::Device) -> bool {
    if d.name.is_empty() {
        return false;
    }
    let cn = c.component.to_ascii_lowercase();
    let dn = d.name.to_ascii_lowercase();
    cn.contains(&dn) || dn.contains(&cn)
}

/// Two-phase gather (Phase 6): every non-WU provider first; Windows Update
/// only at the very end, only when `wu_reasons` says a gap remains that no
/// other source can cover. In dry/scan mode WU is never used (unchanged).
/// The WU phase is closed (re-paused, verified) immediately when its search
/// finds nothing; when it finds candidates the guard stays armed for their
/// installs and run() closes it after the install/fixpoint passes.
/// Returns (pending, errors, failed Catalog lookup keys).
fn gather_all(only: Only, no_gcc: bool, devices: &[types::Device], dry: bool, wu: &mut WuState) -> (Vec<(String, Candidate)>, Vec<(String, String)>, Vec<String>) {
    let (mut pending, mut errors) = gather(only, no_gcc, devices, true);
    let failed_keys = catalog::take_failed_lookup_keys();
    if dry {
        return (pending, errors, failed_keys);
    }
    let reasons = wu_reasons(only, devices, &pending, &errors, wu.used);
    if reasons.is_empty() {
        return (pending, errors, failed_keys);
    }
    let reason_texts: Vec<String> = reasons.iter().map(|(_, r)| r.clone()).collect();
    wu.arm(&reason_texts);
    let (wu_pending, wu_errors) = gather_with(vec![wupdater::provider], devices);
    let found = wu_pending.len();
    pending.extend(wu_pending);
    errors.extend(wu_errors);
    if found == 0 {
        wu.close("Windows Update search found no driver updates");
    }
    (pending, errors, failed_keys)
}

/// A provider error from a verification re-check: logged with its exact
/// reason, recorded as incomplete, and counted as a failure (a re-check that
/// cannot run must never look like "verified"). Deduped across passes.
fn record_gather_errors(errors: Vec<(String, String)>, failures: &mut usize, rows: &mut Vec<Row>, seen: &mut std::collections::HashSet<String>) {
    for (name, e) in errors {
        let key = format!("{name}|{e}");
        if !seen.insert(key) {
            continue;
        }
        log::warn(&format!("verify: provider {name} failed: {e}"));
        provider::note_incomplete(format!("verification re-check: provider {name} failed ({e})"));
        *failures += 1;
        rows.push(fail_row(name, e));
    }
}

/// Parse "installed FB2a | latest FB2e | UPDATE AVAILABLE" + the Q-Flash
/// guide tail ("File: X870EAORUSPRO11.FB2e  (prepared in ...)") into
/// (installed, latest, file). None when no BIOS update is pending or the
/// text does not match — the guide itself still prints as today.
fn parse_bios_pending(first_line: &str, tail: &str) -> Option<(String, String, String)> {
    if !first_line.contains("UPDATE AVAILABLE") {
        return None;
    }
    let installed = first_line.split("installed ").nth(1)?.split(" | ").next()?.trim().to_string();
    let latest = first_line.split("latest ").nth(1)?.split(" | ").next()?.trim().to_string();
    let file = tail.split("File: ").nth(1)?.split("  (prepared").next()?.trim().to_string();
    if installed.is_empty() || latest.is_empty() || file.is_empty() {
        return None;
    }
    Some((installed, latest, file))
}

fn fail_row(provider: String, why: String) -> Row {
    Row {
        provider,
        component: "-".into(),
        installed: "-".into(),
        latest: "-".into(),
        outcome: format!("Failed: {why}"),
    }
}

/// Reasons Windows says a restart is pending (empty = none). Resume-safe: read fresh on every run.
/// Exit code mapping: 1 failures, 2 reboot truly required, 5 scan found updates, 0 nothing needed.
fn exit_code_for(failures: usize, reboot: bool, updates_available: bool) -> i32 {
    if failures > 0 { 1 } else if reboot { 2 } else if updates_available { 5 } else { 0 }
}

/// INCOMPLETE notes that are warnings only (never a failed run): GIGABYTE sites answering 403,
/// a Windows Update search timeout (Catalog used instead), and the Windows Update driver-delivery
/// policy blocker reported in scan/dry-run (the exe lifts it only on a real elevated run).
const WARNING_ONLY_INCOMPLETE: &[&str] = &[
    "GIGABYTE",
    "Windows Update search did not complete",
    "Windows Update driver delivery is blocked by policy",
];

fn incomplete_is_failure(note: &str) -> bool {
    !WARNING_ONLY_INCOMPLETE.iter().any(|p| note.starts_with(p))
}

fn reboot_pending_reasons() -> Vec<&'static str> {
    let present: Vec<String> = reboot_pending_raw().into_iter().map(|s| s.to_string()).collect();
    reboot_marker::filter(present).into_iter().map(|s| &*Box::leak(s.into_boxed_str())).collect()
}

fn reboot_pending_raw() -> Vec<&'static str> {
    use winreg::enums::*;
    use winreg::RegKey;
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let mut r = Vec::new();
    if hklm.open_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired").is_ok() {
        r.push("Windows Update (RebootRequired)");
    }
    if hklm.open_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending").is_ok() {
        r.push("component servicing (RebootPending)");
    }
    if let Ok(k) = hklm.open_subkey(r"SYSTEM\CurrentControlSet\Control\Session Manager") {
        if let Ok(entries) = k.get_value::<Vec<String>, _>("PendingFileRenameOperations") {
            if install_guard::rename_entries_need_reboot(&entries) {
                let culprit = entries.iter().find(|e| install_guard::entry_blocks_drivers(e)).cloned().unwrap_or_default();
                r.push(Box::leak(format!("pending file rename operations ({})", culprit.trim_start_matches("*1").trim_start_matches("\\??\\")).into_boxed_str()));
            }
        }
    }
    r
}

/// True when Windows itself says a restart is pending (Windows Update / servicing).
/// A Windows Update search that could not run at all (timeout, or the Update service / WUA COM
/// unavailable) must degrade to a warning (exit code unaffected), never a failed run: the
/// Microsoft Update Catalog sweep is the fallback source, and the run must not claim "up to date"
/// for a search that never happened.
fn is_wu_timeout(provider: &str, err: &str) -> bool {
    provider.to_ascii_lowercase().contains("windows")
        && {
            let e = err.to_ascii_lowercase();
            e.contains("timed out")
                || e.contains("did not finish")
                || e.contains("service")
                || e.contains("0x80070422")
                || e.contains("0x80240022")
        }
}

/// A broken MSI registration that this run repaired is information; only an unrepaired one is a warning.
fn log_msi_guard(lines: &[String]) {
    for (l, w) in msi_guard_levels(lines) { if w { log::warn(l) } else { log::info(l) } }
}

fn msi_guard_levels(lines: &[String]) -> Vec<(&String, bool)> {
    let fixed: Vec<&str> = lines.iter().filter_map(|l| l.split("FIXED ").nth(1)?.split(": ").next()).collect();
    lines.iter().map(|l| (l, (l.contains("BROKEN") && !fixed.iter().any(|f| l.contains(f))) || l.contains("failed"))).collect()
}

/// Every vendor app window goes to the main screen. Returns how many are still elsewhere.
fn show_apps_on_main_screen() -> usize {
    dialog_guard::close_app_crash_boxes();
    gcc_launch::show_on_main_screen(&nvapp::app_exe(), "") + gcc_launch::show_gcc() + amd_app::show_amd_software() + amd_app::show_ryzen_master()
}

fn windows_reboot_pending() -> bool {
    !reboot_pending_reasons().is_empty()
}

/// Restart automatically after a short delay (--auto-reboot).
fn auto_reboot() -> bool {
    std::process::Command::new("shutdown")
        .args(["/r", "/t", "30", "/c", "DriverForge: restarting to finish driver installation"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// The single end-of-run restart notice, or None when no restart is needed. Pure (testable):
/// shown only when a package asked for a restart or Windows reports one pending. Never asks anything.
fn restart_notice(pkg_reboot: bool, reasons: &[String], cause: &str) -> Option<String> {
    if !pkg_reboot && reasons.is_empty() {
        return None;
    }
    let mut o = String::from("\n");
    o += &format!("  {}\n", report::yellow("RESTART NEEDED: restart this PC when convenient to finish the driver installation."));
    o += cause;
    Some(o)
}

fn run() -> i32 {
    report::init_console();
    report::start_clock();
    let run_started = std::time::SystemTime::now();
    let args = match cli::parse(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}\n\n{}", cli::USAGE);
            return 64;
        }
    };
    if args.help {
        println!("{}", cli::USAGE);
        return 0;
    }
    if args.ryzenmaster_latest {
        return match amd_ryzenmaster::latest() {
            Ok((v, u, src)) => { println!("Ryzen Master latest version: {v}\nInstaller URL: {u}\nSource: {src}"); 0 }
            Err(e) => { eprintln!("Ryzen Master latest lookup failed: {e}"); 1 }
        };
    }
    if args.flash_bios && !installer::is_admin() {
        return match elevate::relaunch_as_admin() { Ok(()) => 0, Err(e) => { eprintln!("BIOS update needs Administrator: {e}"); 3 } };
    }
    if args.flash_bios {
        return bios::flash();
    }
    let scan_mode = args.scan_only;
    let dry = args.dry_run || scan_mode;
    if !dry && !installer::is_admin() {
        match elevate::relaunch_as_admin() {
            Ok(()) => { if !args.json { println!("Not elevated: relaunched as Administrator with the same arguments."); } return 0; }
            Err(e) => eprintln!("DriverForge must run as Administrator (or use /scan or --dry-run): {e}"),
        }
        return 3;
    }
    let logp = args.log.clone().unwrap_or_else(|| crate::log::state_dir().join("DriverForge.log"));
    log::init(&logp);
    if args.show_apps {
        let off = show_apps_on_main_screen();
        println!("{}", if off == 0 { "All open vendor apps are on the main screen.".to_string() } else { format!("{off} window(s) could not be moved to the main screen.") });
        return if off == 0 { 0 } else { 1 };
    }
    dialog_guard::close_app_crash_boxes();
    { let n = installer::purge_stale_work_dirs(!dry); if n > 0 { log::info(&format!("removed {n} stale DriverForge work folder(s) from C:")); } }
    // Phase 6: Windows Update is a last resort, used only at the very end for
    // gaps no other source can cover (see gather_all). The guard is therefore
    // armed lazily, only when a WU phase actually runs, and the permanent
    // pause is re-applied immediately after its last use; main() re-applies
    // it after a panic as a safety net. Scan/dry-run never touches the
    // registry: arming the guard would write HKLM policy values, so a
    // read-only scan must not arm it. When the driver blocker is active the
    // Windows Update search in this scan may return zero drivers: warn loudly
    // and record it as INCOMPLETE instead of letting the run claim "up to date".
    let mut wu = WuState::new();
    if dry && wupolicy::driver_blockers_active() {
        let msg = "Windows Update driver delivery is blocked by policy (ExcludeWUDriversInQualityUpdate=1 and/or SearchOrderConfig=0): the Windows Update search in this scan may return no drivers. Run again elevated (not --scan-only / --dry-run) to lift the blocker for the search.";
        log::warn(msg);
        provider::note_incomplete(msg.to_string());
        if !args.json {
            println!("  {} {}", report::yellow("●"), msg);
        }
    }

    // Max-performance profile: applied by the exe itself on every real run.
    if !dry || args.apply_performance {
        for l in perf::cleanup_boot_items().into_iter().chain(perf::apply()) {
            if l.starts_with("FAIL") { log::err(&l) } else { log::info(&l) }
        }
        if let Some(cpu) = amd_vcache::cpu_name() {
            let rm = ryzen_master::detect().is_some();
            for l in ryzen_pbo::run(&cpu, rm, &log::state_dir().join("PBO-BIOS-STEPS.txt")) {
                if l.starts_with("WARN") { log::warn(&l) } else { log::info(&l) }
            }
        }
        if !args.json { println!("  Max-performance profile applied (power plan, boost, core parking, Game Mode, GPU scheduling; nothing is set at boot/logon)."); }
        if args.apply_performance {
            return if apply_nvidia_max(args.json) { 0 } else { 1 };
        }
    }
    // AMD safety net: remember every installed AMD/Ryzen/Radeon package; compared again at the end.
    let amd_before = amd_guard::snapshot();
    let _ = amd_guard::save(&crate::log::state_dir().join("amd-before.json"), &amd_before);
    log::info(&format!("AMD snapshot before run: {} packages", amd_before.len()));
    if !dry && !amd_guard::ensure_ryzen_app(&amd_before) { log::warn("AMD Ryzen app still absent after winget/Store reinstall"); }
    log::info("RE-CHECK: AMD chipset, Radeon driver, Ryzen Master and Ryzen app are re-checked and re-installed if missing or older on EVERY run");
    for (n, v) in &amd_before { log::info(&format!("RE-CHECK AMD present: {n} {v}")); }
    // MSI source guard (every run, also dry-run reports only): no AMD MSI product may keep a dangling source.
    log_msi_guard(&msi_guard::preflight(!dry));
    if !dry { let _ = msi_guard::keep_permanent_copy("AMD_Chipset_Drivers.msi"); }
    let quiet = args.json;
    report::set_json_mode(args.json);
    let mut inv_keep: Option<Vec<pnpinv::InvDevice>> = None;
    if !quiet {
        print!("{}", report::banner(if scan_mode { "scan (nothing will be installed)" } else if dry { "dry run" } else { "scan + install" }));
        println!("  Scanning this PC and checking vendors online - this takes a minute...");
    }

    let mut rows: Vec<Row> = Vec::new();
    let mut failures = 0usize;
    let mut reboot = false;
    let mut verify_left = 0usize;
    let mut staged: Vec<staging::StagedUpdate> = Vec::new();
    let mut stage_failures: Vec<(String, String, String)> = Vec::new();
    let mut verify_err_seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut wu_install_attempted = false;
    let mut bios_first_line = String::new();

    let args_quiet = args.quiet || args.json;
    PROGRESS.store(!args_quiet, std::sync::atomic::Ordering::Relaxed);
    report::set_quiet(args_quiet);
    report::phase(1, 5, "Scanning devices");
    let devices = match scan::scan_devices() {
        Ok(d) => d,
        Err(e) => {
            log::err(&format!("device scan failed: {e}"));
            failures += 1;
            rows.push(fail_row("scan".into(), e));
            Vec::new()
        }
    };
    // A USB port whose device stopped answering is reset (that port only) before anything else is judged.
    let (devices, dead_ports) = if dry { (devices, Vec::new()) } else {
        let (lines, dead) = usbfix::repair(&devices);
        for l in &lines { log::info(l); if !quiet { println!("  {l}"); } }
        if lines.is_empty() { (devices, dead) } else { (scan::scan_devices().unwrap_or(devices), dead) }
    };
    let problems = scan::problem_devices(&devices).len();
    for (n, p) in radio::plan(&devices) { log::info(&format!("radio hwid match: {n} -> {p}")); }
    let detected: Vec<(String, String)> = devices
        .iter()
        .filter(|d| d.class.eq_ignore_ascii_case("DISPLAY"))
        .map(|d| (d.name.clone(), d.driver_version.clone().unwrap_or_else(|| "-".into())))
        .collect();
    // BIOS line is computed in every mode (console and --json): the final
    // report's post-reboot steps need it even when nothing is printed.
    { let l = bios::report_line(); if !l.is_empty() { let first = l.lines().next().unwrap_or("").to_string(); bios_first_line = first.clone(); log::info(&first); if !quiet { println!("{first}"); } let rest: String = l.lines().skip(1).collect::<Vec<_>>().join("\n"); if !rest.trim().is_empty() { if let Ok(mut t) = BIOS_TAIL.lock() { *t = rest; } } } }
    if !quiet {
        print!("{}", report::pc_summary(devices.len(), problems, &detected));
        if let Ok(inv) = pnpinv::inventory_all() {
            inv_keep = Some(inv.clone());
            if !dry {
                match driver_audit::save_before(&inv) { Ok(p) => log::info(&format!("per-device driver snapshot saved: {}", p.display())), Err(e) => log::warn(&format!("driver snapshot not saved: {e}")) }
            }
            for l in newhw::run(&inv, dry) { log::info(&l); println!("  {l}"); }
            let s = pnpinv::summarize(&inv);
            println!("  Full PnP inventory (SetupAPI): {} device nodes = {} present + {} hidden/phantom; {} with problem codes, {} unknown class, {} missing driver", s.total, s.present, s.phantom, s.problems, s.unknown, s.missing_driver);
            log::info(&format!("inventory total={} present={} phantom={} problems={}", s.total, s.present, s.phantom, s.problems));
        } else if let Err(e) = pnpinv::inventory_all() {
            // Phase 6: a failed inventory must be visible, never silently skipped.
            log::warn(&format!("PnP inventory could not be read: {e}"));
            provider::note_incomplete(format!("PnP inventory could not be read ({e}); the per-device table is unavailable"));
        }
    }

    report::phase(2, 5, "Checking providers");
    let (mut pending, errors, mut failed_catalog_keys) = if let Some(what) = &args.reinstall {
        match what.as_str() {
            "amd" => match amd_gpu::build(&devices, true) {
                Ok(c) => (c.into_iter().map(|c| ("amd_gpu".to_string(), c)).collect(), Vec::new(), Vec::new()),
                Err(e) => (Vec::new(), vec![("amd_gpu".to_string(), e)], Vec::new()),
            },
            "chipset" => match amd_chipset::forced() {
                Ok(c) => (c.into_iter().map(|c| ("amd_chipset".to_string(), c)).collect(), Vec::new(), Vec::new()),
                Err(e) => (Vec::new(), vec![("amd_chipset".to_string(), e)], Vec::new()),
            },
            other => {
                eprintln!("--reinstall supports: amd, chipset (got '{other}')");
                return 64;
            }
        }
    } else {
        gather_all(args.only, args.no_gcc, &devices, dry, &mut wu)
    };
    if scan_mode && !quiet {
        if let Some(inv) = &inv_keep {
            let avail: Vec<(String, String, String)> = pending.iter().map(|(_, c)| (c.vendor.clone(), c.component.clone(), c.latest.clone())).collect();
            print!("{}", pnpinv::table(inv, &avail));
            println!("  Table rows: {}", inv.len());
        }
    }
    if scan_mode && !quiet {
        // No Windows Update sweep in scan mode: the WU provider is excluded from
        // scan/dry-run gathers above, so the scan reports Catalog/vendor results only.
        println!("  Windows Update driver sweep skipped in scan mode (WU provider excluded from scan/dry-run; Catalog results used instead).");
    }
    let unchecked_block = unchecked_summary(&errors);
    if !unchecked_block.is_empty() {
        for l in unchecked_block.lines() { log::warn(l); }
        if !args.json { print!("{unchecked_block}"); }
    }
    let failed_providers: Vec<String> = errors.iter().map(|(n, _)| n.clone()).collect();
    let wu_errored = errors.iter().any(|(n, _)| n == "windows-update");
    let mut incomplete = provider::take_incomplete();
    let mut info = provider::take_info();
    for d in &dead_ports {
        let a = usbfix::advice(d, inv_keep.as_deref().unwrap_or(&[]));
        log::warn(&a);
        info.push(a);
    }
    for (name, e) in errors {
        // A Windows Update search timeout / unavailable service is a warning, never a failed run: the Microsoft Update Catalog sweep above is the fallback.
        if is_wu_timeout(&name, &e) {
            log::warn(&format!("windows update search did not complete ({e}); continuing with the Microsoft Update Catalog results"));
            // Never claim "up to date" for a search that did not finish: listed as INCOMPLETE (exempt from the failure count below).
            let hint = if windows_reboot_pending() { " A Windows restart is pending, which stalls Windows Update searches: restart, then run again." } else { " Run again later to re-check Windows Update." };
            incomplete.push(format!("Windows Update search did not complete ({e}); the Microsoft Update Catalog results were used instead.{hint}"));
            // The Microsoft Update Catalog sweep is the complete fallback source (480 s probes showed the WUA search hangs, longer waits do not help): shown as a note, not INCOMPLETE.
            continue;
        }
        failures += 1;
        rows.push(fail_row(name, e));
    }
    let apps = provider::take_apps();
    {
        let missing = pending.iter().filter(|(_, c)| c.installed.is_none()).count();
        let outdated = pending.len() - missing;
        log::info(&format!("driver scan finished: {missing} missing, {outdated} outdated, {} total pending ({} provider error(s) incl. Windows Update timeout, run continues)", pending.len(), failures));
        classreport::log_all(&devices, &pending);
    }
    // GIGABYTE sites answer HTTP 403 to automated clients: shown as an INCOMPLETE warning, never a failed run.
    if incomplete.iter().any(|s| incomplete_is_failure(s)) {
        failures += 1;
    }

    let mk_row = |name: &str, c: &Candidate, outcome: String| Row {
        provider: name.to_string(),
        component: report::clean_component(&if c.component.starts_with(&c.vendor) { c.component.clone() } else { format!("{} {}", c.vendor, c.component) }),
        installed: c.installed.clone().unwrap_or_else(|| "-".into()),
        latest: c.latest.clone(),
        outcome,
    };

    // Windows Update installs run last: every other source installs first; WU
    // is the final resort, and the pause is re-applied right after (see below).
    pending.sort_by_key(|(_, c)| matches!(c.kind, types::InstallKind::WindowsUpdate));
    report::phase(3, 5, if dry { "Planning (staging downloads only; nothing installed)" } else { "Installing" });
    // Install (or just list).
    if dry {
        if pending.is_empty() {
            log::info("would-install: none, nothing pending (all components up to date); dry-run staged nothing and installed nothing");
        }
        // Phase 6: prepare genuine updates so they are ready to install.
        // Staging downloads + verifies files to F: (.staging); it never installs.
        (staged, stage_failures) = staging::stage_pending(&pending);
        for (provider, component, reason) in &stage_failures {
            log::warn(&format!("staging failed: {provider} {component}: {reason}"));
            provider::note_incomplete(format!("update {component} could not be staged ({reason}); it is not ready to install"));
            failures += 1;
            rows.push(fail_row(provider.clone(), format!("staging {component} failed: {reason}")));
        }
        for (name, c) in &pending {
            log::info(&format!("would-install: {} {} -> {}", name, c.installed.clone().unwrap_or_else(|| "-".into()), c.latest));
            rows.push(mk_row(name, c, report::outcome_text(&Outcome::DryRun)));
        }
    } else if !pending.is_empty() {
        if !args.no_restore_point {
            if let Err(e) = installer::create_restore_point() {
                log::warn(&format!("restore point failed: {e}"));
            }
        }
        let n = pending.len();
        if !quiet {
            println!("\n  {} item(s) to install:\n", n);
        }
        for (i, (name, c)) in pending.iter().enumerate() {
            if !quiet {
                println!("  [{}/{}] Installing {} ...", i + 1, n, report::clean_component(&c.component));
            }
            let o = if matches!(c.kind, types::InstallKind::WindowsUpdate) {
                wu_install_attempted = true;
                match wupdater::install_updates(&[c.url.clone()]) {
                    Ok(r) if r.installed == 0 && r.total > 0 && r.message.contains("0x80240022") => {
                        // WUA cannot download it: fetch the same UpdateID from the Microsoft Update Catalog.
                        let title = report::clean_component(&c.component);
                        let fb = catalog::candidate_for_update_id(&title, &c.latest, c.installed.clone(), &c.url);
                        match fb {
                            Ok(Some(cc)) => {
                                log::info(&format!("wu fallback: installing {title} from the Microsoft Update Catalog"));
                                let o2 = installer::install(&cc, false);
                                if matches!(o2, Outcome::Installed | Outcome::InstalledRebootNeeded) {
                                    wupdater::unmark_undeliverable(&c.url);
                                } else {
                                    wupdater::mark_undeliverable(&c.url);
                                }
                                o2
                            }
                            other => {
                                wupdater::mark_undeliverable(&c.url);
                                let why = match other { Err(e) => e, _ => "no package in the Catalog".into() };
                                info.push(format!("{title} - neither Windows Update nor the Catalog can deliver it yet ({why}); retried weekly"));
                                Outcome::Skipped("Windows Update lists this update but no downloadable package exists anywhere yet".into())
                            }
                        }
                    }
                    Ok(r) if r.installed == 0 && r.total > 0 => Outcome::Failed(r.message),
                    Ok(r) if r.reboot_required => Outcome::InstalledRebootNeeded,
                    Ok(_) => Outcome::Installed,
                    Err(e) => Outcome::Failed(e),
                }
            } else {
                if gcc::is_gcc(c) { gcc::install(c, dry) } else if !dry && c.vendor == "AMD" { amd_guard::guarded_install(&mut amd_guard::snapshot, &mut || installer::install(c, false), &mut || installer::install(c, false)) } else { installer::install(c, dry) }
            };
            match &o {
                Outcome::Failed(_) => failures += 1,
                Outcome::InstalledRebootNeeded => reboot = true,
                _ => {}
            }
            let row = mk_row(name, c, report::outcome_text(&o));
            if !quiet {
                print!("{}", report::install_line(i + 1, n, &row));
            }
            rows.push(row);
        }
        if reboot || windows_reboot_pending() {
            reboot = true;
        }
        // Verify: re-scan and re-check, so "installed" is never taken on trust.
        if !quiet {
            println!("\n  Verifying - re-scanning this PC...");
        }
        incomplete.extend(provider::take_incomplete());
        report::phase(4, 5, "Verifying");
        let devices2 = match scan::scan_devices() {
            Ok(d) => d,
            Err(e) => {
                log::warn(&format!("verify: device re-scan failed: {e}"));
                provider::note_incomplete(format!("verification re-scan failed: {e}"));
                Vec::new()
            }
        };
        let (still, verrs, keys_v) = gather_all(args.only, args.no_gcc, &devices2, dry, &mut wu);
        failed_catalog_keys.extend(keys_v);
        record_gather_errors(verrs, &mut failures, &mut rows, &mut verify_err_seen);
        incomplete.extend(provider::take_incomplete());
        if !quiet {
            if still.is_empty() {
                println!("  {} {}", report::green("✔"), "Verified: nothing is outdated any more.");
            } else {
                println!("  {} {} item(s) still report an older version{}:", report::yellow("●"), still.len(), if reboot { " (a restart should apply them)" } else { "" });
                for (_, c) in &still {
                    println!("      - {}  {} → {}", report::clean_component(&c.component), c.installed.clone().unwrap_or_else(|| "-".into()), c.latest);
                }
            }
        }
        verify_left = still.len();
        // Completeness guarantee: a device that still has a driver problem after every provider ran
        // is never reported as success; list its hardware IDs and fail the run.
        for d in scan::problem_devices(&devices2) {
            failures += 1;
            let ids = d.hardware_ids.first().cloned().unwrap_or_default();
            log::err(&format!("unresolved device: {} [{}] code {}", d.name, ids, d.problem_code));
            rows.push(fail_row(
                "unresolved".into(),
                format!("{} ({}) still has problem code {} - no driver source found", d.name, ids, d.problem_code),
            ));
        }
        // A driver that installed fine but is not yet bound to its device is applied by a restart.
        let installed_ok: Vec<String> = rows
            .iter()
            .filter(|r| r.outcome.starts_with("Installed"))
            .map(|r| r.component.clone())
            .collect();
        // Only device drivers bind at a restart: a runtime or app that is still old after its install simply failed.
        let waiting = still.iter().filter(|(p, c)| {
            if matches!(p.as_str(), "runtimes" | "peripherals" | "gigabyte" | "nvapp" | "amd_ryzenmaster") { return false; }
            let name = report::clean_component(&c.component);
            installed_ok.iter().any(|i| i.contains(&name) || name.contains(i.as_str()))
        }).count();
        if waiting > 0 {
            reboot = true;
            if !quiet {
                println!("  {} {} driver(s) are installed and will take effect after a restart.", report::yellow("●"), waiting);
            }
        }
    }

    // Post-install fixpoint verification (max 5 passes): re-enumerate devices, re-run the search,
    // install anything new, stop when no new driver is found or nothing is pending.
    if !dry && args.reinstall.is_none() {
        let mut attempted: std::collections::HashSet<String> = pending.iter().map(|(n, c)| format!("{n}|{}|{}", c.component, c.latest)).collect();
        let mut passes = 0usize;
        let mut final_problems = 0usize;
        for pass in 1..=5usize {
            passes = pass;
            let devs = match scan::scan_devices() {
                Ok(d) => d,
                Err(e) => {
                    log::warn(&format!("verify pass {pass}: device re-scan failed: {e}"));
                    provider::note_incomplete(format!("verification re-scan failed: {e}"));
                    Vec::new()
                }
            };
            final_problems = scan::problem_devices(&devs).len();
            let do_search = !pending.is_empty() || final_problems > 0;
            let mut new_found = 0usize;
            if do_search {
                let (still, verrs, keys_v) = gather_all(args.only, args.no_gcc, &devs, dry, &mut wu);
                failed_catalog_keys.extend(keys_v);
                record_gather_errors(verrs, &mut failures, &mut rows, &mut verify_err_seen);
                incomplete.extend(provider::take_incomplete());
                let fresh: Vec<_> = still.iter().filter(|(n, c)| !attempted.contains(&format!("{n}|{}|{}", c.component, c.latest))).collect();
                for (name, c) in fresh {
                    attempted.insert(format!("{name}|{}|{}", c.component, c.latest));
                    new_found += 1;
                    log::info(&format!("verify pass {pass}: new driver found: {name} {} -> {}", c.component, c.latest));
                    let o = if matches!(c.kind, types::InstallKind::WindowsUpdate) {
                        wu_install_attempted = true;
                        match wupdater::install_updates(&[c.url.clone()]) { Ok(r) if r.installed > 0 || r.total == 0 => Outcome::Installed, Ok(r) => Outcome::Failed(r.message), Err(e) => Outcome::Failed(e) }
                    } else if gcc::is_gcc(c) { gcc::install(c, false) } else { installer::install(c, false) };
                    // Phase 6: a fixpoint install is recorded like any other —
                    // a failure is a failure row, never a silent retry.
                    match &o {
                        Outcome::Failed(why) => {
                            failures += 1;
                            log::warn(&format!("verify pass {pass}: install of {} failed: {why}", c.component));
                            rows.push(fail_row(name.to_string(), format!("verify pass {pass}: install of {} failed: {why}", c.component)));
                        }
                        Outcome::InstalledRebootNeeded => {
                            reboot = true;
                            rows.push(mk_row(name, c, report::outcome_text(&o)));
                        }
                        _ => {
                            rows.push(mk_row(name, c, report::outcome_text(&o)));
                        }
                    }
                }
                incomplete.extend(provider::take_incomplete());
            }
            log::info(&format!("verify pass {pass}: problem devices={final_problems} new drivers installed={new_found}"));
            if new_found == 0 { break; }
        }
        log::info(&format!("VERIFY fixpoint: passes={passes} final problem devices={final_problems}"));
    }
    // Windows Update was the last resort: re-pause immediately after its last
    // use (search + installs), verified — never left open to the end of the run.
    wu.close("the install and verification passes finished");
    if wu_install_attempted {
        log::info("windows update: at least one driver install was attempted through Windows Update");
    }
    // After the NVIDIA App/driver step (also when a restart is pending): NVIDIA Control Panel max-performance profile.
    if !dry && !apply_nvidia_max(quiet) {
        failures += 1;
    }

    report::phase(5, 5, "Opening apps");
    let mut apps_failed: Vec<String> = Vec::new();
    // Pending reboot is explicit in every mode (install, dry-run, scan): never reported as up to date, exit 2.
    if windows_reboot_pending() {
        reboot = true;
    }
    let updates_available = scan_mode && rows.iter().any(report::is_pending);

    // AMD installers add boot items (Run value, logon tasks): remove them again after the installs.
    if !dry {
        for l in perf::cleanup_boot_items() {
            if l.starts_with("FAIL") { log::warn(&l) } else { log::info(&format!("after installs: {l}")) }
        }
    }
    // Final step: open every vendor app, one after the other, also when a restart is pending (the installed
    // versions keep working until then).
    // Never on dry-run, scan-only or --no-launch; a launch failure is a warning, not an exit-code change.
    if !dry && !args.no_launch {
        let nv_res = match nvapp::launch_verified(false) {
            nvapp::LaunchOutcome::Running | nvapp::LaunchOutcome::DryRun => Ok(()),
            nvapp::LaunchOutcome::Failed(e) => Err(e),
        };
        for l in amd_app::apply_settings() {
            if l.starts_with("FAIL") { log::warn(&l) } else { log::info(&l) }
        }
        let mut nv_res = Some(nv_res);
        let steps: [(&str, &mut dyn FnMut() -> Result<(), String>); 4] = [
            ("NVIDIA App", &mut || nv_res.take().unwrap_or(Ok(()))),
            ("GIGABYTE Control Center", &mut gcc_launch::launch_gcc),
            ("AMD Software", &mut amd_app::launch),
            ("AMD Ryzen Master", &mut amd_app::launch_ryzen_master),
        ];
        for (app, open) in steps {
            let res = open();
            match &res {
                Ok(()) => {
                    let off = match app {
                        "NVIDIA App" => gcc_launch::show_on_main_screen(&nvapp::app_exe(), ""),
                        "GIGABYTE Control Center" => gcc_launch::show_gcc(),
                        "AMD Software" => amd_app::show_amd_software(),
                        _ => amd_app::show_ryzen_master(),
                    };
                    log::info(&format!("app open: {app}"));
                    if off > 0 { log::warn(&format!("{app}: {off} window(s) could not be moved to the main screen")); }
                }
                Err(e) => {
                    log::warn(&format!("could not open {app}: {e}"));
                    apps_failed.push(app.to_string());
                }
            }
            if !quiet {
                println!("  {}", report::launch_line(app, &res));
            }
            // Control Center has now matched its modules to this PC: install whatever is missing or older.
            if app == "GIGABYTE Control Center" && res.is_ok() && !args.no_gcc && matches!(args.only, Only::All | Only::Gigabyte) {
                let done: Vec<(String, String)> = rows.iter().map(|r| (r.component.clone(), r.latest.clone())).collect();
                for _ in 0..10 { if !gcc_drivers::module_names().is_empty() { break; } std::thread::sleep(std::time::Duration::from_secs(2)); }
                std::thread::sleep(std::time::Duration::from_secs(5));
                let found = gcc_drivers::check(&devices).unwrap_or_default();
                let todo: Vec<Candidate> = found.into_iter().filter(|c| !done.iter().any(|(n, l)| *l == c.latest && (n.contains(&c.component) || c.component.contains(n.as_str())))).collect();
                for (i, c) in todo.iter().enumerate() {
                    let o = gcc::install(c, false);
                    match &o { Outcome::Failed(_) => failures += 1, Outcome::InstalledRebootNeeded => reboot = true, _ => {} }
                    let row = mk_row("gigabyte", c, report::outcome_text(&o));
                    if !quiet { print!("{}", report::install_line(i + 1, todo.len(), &row)); }
                    rows.push(row);
                }
                if !todo.is_empty() {
                    // Restart it so the new modules are loaded, ready to use.
                    gcc_launch::stop_gcc();
                    if let Err(e) = gcc_launch::launch_gcc() { log::warn(&format!("GIGABYTE Control Center after module install: {e}")); apps_failed.push(app.to_string()); }
                    gcc_launch::show_gcc();
                }
                incomplete.extend(provider::take_incomplete());
            }
        }
        // The apps switch their own startup items back on when they open: off again now that they are open.
        for l in perf::cleanup_boot_items() {
            if l.starts_with("FAIL") { log::warn(&l) } else { log::info(&format!("after opening apps: {l}")) }
        }
        if !quiet { println!("  {} Windows startup kept lean: vendor apps start only when you open them.", report::green("✔")); }
        // Last look at all of them together: an app may have placed itself again after its own start.
        std::thread::sleep(std::time::Duration::from_secs(2));
        let off = show_apps_on_main_screen();
        if off > 0 { log::warn(&format!("{off} app window(s) are still not on the main screen")); }
        else if !quiet { println!("  {} All apps are on the main screen.", report::green("✔")); }
        if !apps_failed.iter().any(|a| a == "AMD Ryzen Master") && amd_app::ryzen_master_open() {
            report::step("AMD Ryzen Master: checking that it stays open");
            let second = || std::thread::sleep(std::time::Duration::from_secs(1));
            match amd_app::keep_open(40, &amd_app::ryzen_master_open, &|| amd_app::launch_ryzen_master().map(|()| { amd_app::show_ryzen_master(); }), &second) {
                Ok(n) => { log::info(&format!("AMD Ryzen Master stayed open ({n} restart(s) needed)")); if !quiet { println!("  {} AMD Ryzen Master stays open.", report::green("✔")); } }
                Err(e) => { log::warn(&format!("AMD Ryzen Master: {e}")); apps_failed.push("AMD Ryzen Master".into()); }
            }
        }
        // An app that did not open is a failed run, unless a pending restart explains it.
        if !apps_failed.is_empty() && !reboot { failures += 1; }
    } else if dry && !quiet {
        if args.no_launch {
            println!("  {} Planned end-of-run: NVIDIA App and GIGABYTE Control Center launch is off (--no-launch).", report::dim("–"));
        } else {
            println!("  {} Planned end-of-run: open NVIDIA App and GIGABYTE Control Center de-elevated, verify services Running and a real window (retry + repair on failure); not done in a dry-run.", report::dim("–"));
        }
    }


    let asked: Vec<String> = rows.iter().filter(|r| r.outcome == "InstalledRebootNeeded").map(|r| format!("{} {}", report::clean_component(&r.component), r.latest)).collect();
    let owed = if dry { Vec::new() } else { reboot_marker::owed(&asked) };
    reboot |= !owed.is_empty();
    let code = exit_code_for(failures, reboot, updates_available);
    // Phase 6 final report: per-class coverage, staged updates, post-reboot
    // steps, Windows Update use, and the explicit reboot verdict. Built once
    // here so console and --json output agree.
    let wu_ok = wu.used && !wu_errored;
    let bios_tail = BIOS_TAIL.lock().map(|t| t.clone()).unwrap_or_default();
    let bios_update = parse_bios_pending(&bios_first_line, &bios_tail);
    let bios_versions = bios_update.as_ref().map(|(a, b, _)| (a.clone(), b.clone()));
    let installed_reboot: Vec<String> = rows.iter().filter(|r| r.outcome == "InstalledRebootNeeded").map(|r| report::clean_component(&r.component)).collect();
    let installed_no_reboot: Vec<String> = rows.iter().filter(|r| r.outcome == "Installed").map(|r| report::clean_component(&r.component)).collect();
    let reboot_reasons: Vec<String> = reboot_pending_reasons().iter().map(|s| s.to_string()).chain(owed.iter().map(|o| format!("{o} was installed and takes full effect after a restart"))).collect();
    let budget_note = incomplete.iter().find(|s| s.contains("Catalog check stopped")).cloned();
    let steps = finalreport::post_reboot_steps(&finalreport::PostRebootInput {
        staged: &staged,
        stage_failures: &stage_failures,
        installed_reboot: &installed_reboot,
        still_pending: verify_left,
        bios_update: bios_update.clone(),
        wu_used: wu.used,
        apps_failed: &apps_failed,
    });
    let final_rep = finalreport::FinalReport {
        coverage: finalreport::coverage(&devices, &pending, &failed_providers, &failed_catalog_keys, wu_ok),
        budget_note,
        staged,
        stage_failures,
        steps,
        reboot_needed: reboot,
        reboot_reasons,
        reboot_no_reboot_drivers: installed_no_reboot,
        bios_pending: bios_update.is_some(),
        bios_versions,
        wu_used: wu.used,
        wu_reasons: wu.reasons.clone(),
        wu_repaused_verified: wu.repaused_verified,
    };

    if args.json {
        let base = report::json_full(&rows, &apps, &detected, &devices, devices.len(), problems, code);
        println!("{}", finalreport::merge_json(&base, final_rep.to_json()));
        return code;
    }
    if dry {
        print!("{}", report::scan_view(&rows, !incomplete.is_empty()));
        print!("{}", report::nvidia_section(&rows));
        print!("{}", report::gigabyte_section(&rows));
        print!("{}", report::apps_block(&apps));
        print!("{}", report::info_block(&info));
        print!("{}", report::incomplete_block(&incomplete));
        let reasons = reboot_pending_reasons();
        if !reasons.is_empty() {
            println!("  {} Restart pending on this PC: {} (exit code 2)", report::yellow("●"), reasons.join(", "));
        }
        if wupolicy::is_paused() {
            println!("  {} Windows Update is paused until 2099 (automatic updates + driver delivery off).", report::green("✔"));
        } else {
            println!("  {} Windows Update pause is not fully set: {}", report::yellow("●"), wupolicy::violations().join("; "));
        }
    } else {
        if !quiet {
            print!("{}", report::final_table(&rows));
        }
        let failed_rows: Vec<&Row> = rows.iter().filter(|r| r.outcome.starts_with("Failed")).collect();
        println!();
        if pending.is_empty() && failures == 0 {
            if incomplete.is_empty() {
                println!("  {} {}", report::green("✔"), report::bold("Everything is up to date. Nothing needed to be installed."));
            } else {
                println!("  {} {}", report::yellow("●"), report::bold("Nothing newer found for everything that could be checked. Some sources could not be read (listed below), so those items are NOT confirmed up to date."));
                print!("{}", report::incomplete_block(&incomplete));
            }
        } else if failed_rows.is_empty() && incomplete.is_empty() {
            let skipped: Vec<&Row> = rows.iter().filter(|r| r.outcome.starts_with("Skipped")).collect();
            if skipped.is_empty() && verify_left == 0 {
                println!("  {} {}", report::green("✔"), report::bold("All done - everything is installed and up to date."));
            } else if skipped.is_empty() {
                println!("  {} {}", report::green("✔"), report::bold("Install finished; the items listed above still report an older version."));
            } else {
                println!("  {} {}", report::green("✔"), report::bold("Everything that can be installed has been installed."));
                for r in &skipped {
                    println!("  {} not installed: {} - {}", report::yellow("–"), report::clean_component(&r.component), r.outcome.trim_start_matches("Skipped: "));
                }
            }
        } else {
            for r in &failed_rows {
                println!("  {} {} - {}", report::red("✘"), r.provider, r.outcome);
            }
            print!("{}", report::incomplete_block(&incomplete));
        }
        print!("{}", report::info_block(&info));
        print!("{}", report::gigabyte_section(&rows));
        print!("{}", report::nvidia_section(&rows));
        println!("  {}", report::summary_line(&rows, reboot));
    }
    // Installers can leave a dangling MSI source behind: heal it again before the run ends.
    log_msi_guard(&msi_guard::preflight(!dry));
    let gone = amd_guard::missing_after(&amd_before, &amd_guard::snapshot());
    {
        if gone.is_empty() {
            log::info("AMD check after run: every AMD package present before is still installed");
        } else {
            log::err(&format!("AMD check after run: REMOVED during run: {}", gone.join("; ")));
            if !args.json {
                println!("  {} AMD component(s) missing after this run: {}", report::red("✘"), gone.join("; "));
            }
        }
    }
    if !dry && !args.json {
        if wupolicy::finalize() {
            println!("  {} Windows Update is paused permanently (automatic updates + driver delivery off, paused until 2099).", report::green("✔"));
        } else {
            println!("  {} Could not confirm the Windows Update pause: {}", report::red("✘"), wupolicy::violations().join("; "));
        }
    }
    if !dry {
        install_guard::kill_strays_logged("after run");
        // Zero leftovers on C: move AMD repair sources to the F: cache, then drop extraction/log debris.
        for l in msi_guard::clean_c_leftovers() { log::info(&l); }
        let n = installer::purge_stale_work_dirs(true);
        let mut freed = cleanup::run(run_started, &gcc_sources::board().map(|b| b.bios_version).unwrap_or_default());
        freed.items += n;
        let l = format!("Cleaned up: {} leftover item(s) deleted, {:.1} MB freed.", freed.items, freed.bytes as f64 / 1_048_576.0);
        log::info(&l);
        if !args.json { println!("  {} {l}", report::green("✔")); }
    }
    {
        let block = report::end_summary(&rows, &gone);
        if !args.json {
            print!("{block}");
        }
        for l in block.lines() {
            log::info(l);
        }
    }
    match pnpinv::inventory_all() {
        Ok(inv) => {
            for l in pnpinv::coverage_sweep(&inv) { log::info(&l); if !args.json { println!("  {l}"); } }
            if !dry {
                if let Some(b) = &inv_keep { for l in driver_audit::diff_after(b, &inv) { log::info(&l); if !args.json { println!("  {l}"); } } }
            }
        }
        Err(e) => log::warn(&format!("driver coverage sweep failed: {e}")),
    }
    // Phase 6 final blocks: coverage, staged updates, Windows Update use.
    // Printed in console mode; the same content is merged into --json above.
    let cov_text = final_rep.coverage_text();
    let staged_text = final_rep.staged_text();
    let wu_text = final_rep.wu_text();
    if !args.json {
        print!("{cov_text}");
        print!("{staged_text}");
        print!("{wu_text}");
    }
    for l in cov_text.lines().chain(staged_text.lines()).chain(wu_text.lines()) {
        log::info(l);
    }
    log::info(&format!("visible installer windows: {}", dialog_guard::visible_installer_windows()));
    // The restart notice is printed ONCE, as the very last thing, and only when a package asked for a
    // restart or Windows itself reports one pending. Never a prompt: the run never waits for input.
    let reasons: Vec<String> = reboot_pending_reasons().iter().map(|s| s.to_string()).collect();
    let notice = restart_notice(reboot, &reasons, &report::reboot_cause(&rows, &reasons));
    if !args.json {
        if let Some(n) = &notice {
            print!("{n}");
        }
    }
    if let Some(n) = &notice {
        for l in n.lines() { log::info(l); }
        if !dry && args.auto_reboot {
            auto_reboot();
        }
    }
    // BIOS flash guide (it mentions a restart) is kept for the very end, never printed mid-run.
    if !args.json { if let Ok(t) = BIOS_TAIL.lock() { if !t.trim().is_empty() { println!("\n{t}"); } } }
    // Phase 6: post-reboot steps, then the explicit reboot verdict — the very
    // last content of the run (before the [done] line).
    let steps_text = final_rep.post_reboot_text();
    let reboot_text = final_rep.reboot_text();
    if !args.json {
        print!("{steps_text}");
        print!("{reboot_text}");
    }
    for l in steps_text.lines().chain(reboot_text.lines()) {
        log::info(l);
    }
    if !args.json { report::emit(&format!("{} [done 100%] run finished (total {:.1} s)", report::stamp(), report::elapsed_secs())); }
    let log_note = if logp.exists() { "" } else { " (not created - see WARN above)" };
    println!("\n  Log: {}{log_note}   Exit code {code}", logp.display());
    code
}

/// One-line, log-safe text of a panic: the cause, never a crash dialog.
/// Exit 1 (failure), never 2: code 2 means "reboot required", and a panic is not a reboot.
fn panic_text(raw: &str) -> String {
    format!("internal error (exit 1): {}", raw.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// nvmax-parity NVIDIA max-performance pass: apply, read back, log and print every row.
/// Returns false when any check failed; true when all passed or no NVIDIA driver is installed.
fn apply_nvidia_max(quiet: bool) -> bool {
    let rows = nvmax::apply();
    if rows.is_empty() {
        log::info("nvmax: no NVIDIA driver (nvapi64.dll) found; NVIDIA profile skipped");
        return true;
    }
    let bad = rows.iter().filter(|r| !r.0).count();
    if !quiet { println!("  NVIDIA max-performance profile ({} checks):", rows.len()); }
    for (ok, msg) in &rows {
        let line = format!("[{}] {msg}", if *ok { "OK" } else { "FAIL" });
        if *ok { log::info(&format!("nvmax: {line}")) } else { log::warn(&format!("nvmax: {line}")) }
        if !quiet { println!("    {line}"); }
    }
    let sum = format!("nvmax: {} checks, {bad} failed", rows.len());
    if bad == 0 { log::info(&sum) } else { log::warn(&sum) }
    if !quiet { println!("  ---- {} checks, {bad} failed ----", rows.len()); }
    bad == 0
}

fn main() {
    gcc_launch::quiet_crashes();
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(GLOBAL_CEILING_SECS));
        eprintln!("WARNING: run exceeded {GLOBAL_CEILING_SECS} s and was stopped.");
        let _ = wupolicy::finalize();
        std::process::exit(1);
    });
    std::panic::set_hook(Box::new(|i| {
        let m = panic_text(&i.to_string());
        log::err(&m);
        eprintln!("{m}");
    }));
    let code = std::panic::catch_unwind(run).unwrap_or(1);
    let paused = wupolicy::finalize();
    if !paused {
        eprintln!("WARNING: could not confirm that Windows Update is paused permanently (see log).");
    }
    std::process::exit(code);
}

#[cfg(test)]
mod robustness_tests {
    use super::*;
    use crate::types::{Candidate, InstallKind};

    struct Offline;
    impl Provider for Offline {
        fn name(&self) -> &'static str { "offline" }
        fn check(&self, _: &[types::Device]) -> Result<Vec<Candidate>, String> { Err("network unreachable".into()) }
    }
    struct Panics;
    impl Provider for Panics {
        fn name(&self) -> &'static str { "panics" }
        fn check(&self, _: &[types::Device]) -> Result<Vec<Candidate>, String> { panic!("boom") }
    }
    struct Good;
    impl Provider for Good {
        fn name(&self) -> &'static str { "good" }
        fn check(&self, _: &[types::Device]) -> Result<Vec<Candidate>, String> {
            Ok(vec![Candidate { vendor: "v".into(), component: "c".into(), installed: Some("1.0".into()), latest: "2.0".into(),
                url: "https://x".into(), sha256: None, size_bytes: None, kind: InstallKind::ExeSilent, silent_args: vec![], needs_reboot_hint: false }])
        }
    }
    fn off() -> Box<dyn Provider> { Box::new(Offline) }
    fn pan() -> Box<dyn Provider> { Box::new(Panics) }
    fn good() -> Box<dyn Provider> { Box::new(Good) }

    #[test]
    fn one_offline_or_panicking_provider_does_not_abort_others() {
        let (pending, errors) = gather_with(vec![off, pan, good], &[]);
        assert_eq!(pending.len(), 1, "good provider's update must survive");
        assert_eq!(errors.len(), 2, "both failures reported, not swallowed");
        assert!(errors.iter().any(|(n, e)| n == "offline" && e.contains("network")));
    }

    #[test]
    fn failing_source_is_retried_then_unchecked_and_exit_nonzero() {
        use std::sync::atomic::{AtomicU32, Ordering};
        static CALLS: AtomicU32 = AtomicU32::new(0);
        struct Counting;
        impl Provider for Counting {
            fn name(&self) -> &'static str { "flaky-src" }
            fn check(&self, _: &[types::Device]) -> Result<Vec<Candidate>, String> { CALLS.fetch_add(1, Ordering::SeqCst); Err("HTTP 500".into()) }
        }
        RETRY_BASE_MS.store(1, Ordering::Relaxed);
        let r = check_with_retry(&Counting, &[]);
        assert_eq!(CALLS.load(Ordering::SeqCst), 3, "3 attempts");
        let errors = vec![("flaky-src".to_string(), r.unwrap_err())];
        let s = unchecked_summary(&errors);
        assert!(s.contains("UNCHECKED: flaky-src - HTTP 500"), "{s}");
        assert_ne!(exit_code_for(errors.len(), false, false), 0);
        assert_eq!(unchecked_summary(&[]), "");
    }

    #[test]
    fn wu_timeout_is_a_warning_not_a_failure() {
        assert!(is_wu_timeout("windows-update", "Windows Update search timed out after 180s"));
        assert!(is_wu_timeout("windows-update", "provider did not finish within 180 s or aborted"));
        assert!(is_wu_timeout("windows-update", "the Windows Update service is not running (0x80070422)"));
        assert!(is_wu_timeout("windows-update", "search failed: 0x80240022"));
        assert!(is_wu_timeout("windows-update", "the service cannot be started"));
        assert!(!is_wu_timeout("nvidia", "timed out"));
        assert!(!is_wu_timeout("windows-update", "access denied"));
    }

    #[test]
    fn incomplete_warning_notes_do_not_fail_the_run() {
        assert!(!incomplete_is_failure("GIGABYTE site answered 403"));
        assert!(!incomplete_is_failure("Windows Update search did not complete (timeout)"));
        assert!(!incomplete_is_failure("Windows Update driver delivery is blocked by policy (ExcludeWUDriversInQualityUpdate=1 and/or SearchOrderConfig=0): x"));
        assert!(incomplete_is_failure("update X could not be staged (hash mismatch); it is not ready to install"));
        assert!(incomplete_is_failure("NVIDIA lookup failed"));
    }

    #[test]
    fn repaired_msi_registration_is_not_a_warning() {
        let l: Vec<String> = ["MSI guard: BROKEN AMD Install Manager (x): source missing", "MSI guard: FIXED AMD Install Manager: source set", "MSI guard: BROKEN AMD Other (y): z"].map(String::from).to_vec();
        assert_eq!(msi_guard_levels(&l).iter().map(|x| x.1).collect::<Vec<_>>(), vec![false, false, true]);
    }

    #[test]
    fn exit_code_mapping() {
        assert_eq!(exit_code_for(0, false, false), 0, "nothing needed -> 0");
        assert_eq!(exit_code_for(0, true, false), 2, "reboot required -> 2");
        assert_eq!(exit_code_for(0, true, true), 2);
        assert_eq!(exit_code_for(0, false, true), 5);
        assert_eq!(exit_code_for(1, true, false), 1, "failure beats reboot");
        assert_ne!(exit_code_for(0, false, false), 2, "never 2 without reboot");
    }

    #[test]
    fn reboot_reasons_are_labelled() {
        let r = reboot_pending_reasons();
        println!("pending reboot reasons: {:?}", r);
        assert_eq!(windows_reboot_pending(), !r.is_empty());
    }
}

#[cfg(test)]
mod panic_hook_tests {
    #[test]
    fn panic_text_is_one_line_with_cause() {
        let t = super::panic_text("panicked at src/x.rs:1:2:\nboom\n  here");
        assert!(!t.contains('\n'));
        assert!(t.starts_with("internal error (exit 1): panicked at src/x.rs:1:2: boom here"));
    }
}

#[cfg(test)]
mod restart_notice_tests {
    #[test]
    fn no_notice_when_nothing_needs_restart() {
        assert!(super::restart_notice(false, &[], "").is_none());
    }
    #[test]
    fn single_notice_when_windows_or_package_needs_restart() {
        let n = super::restart_notice(false, &["Windows Update".to_string()], "  Restart requested because:\n").unwrap();
        assert_eq!(n.matches("RESTART NEEDED").count(), 1);
        assert!(!n.contains("[N]ow") && !n.to_lowercase().contains("press"));
        assert!(super::restart_notice(true, &[], "").is_some());
    }
}

#[cfg(test)]
mod bios_pending_tests {
    #[test]
    fn parses_bios_update_line_and_qflash_tail() {
        let first = "  BIOS (X870E AORUS PRO): installed FB2a | latest FB2e | UPDATE AVAILABLE";
        let tail = "  How to flash it (Q-Flash, USB stick, no Windows):\n  File: X870EAORUSPRO11.FB2e  (prepared in .targets/release/x86_64-pc-windows-gnu/release/bios/USB_READY_FB2e)";
        let (i, l, f) = super::parse_bios_pending(first, tail).expect("pending BIOS parsed");
        assert_eq!(i, "FB2a");
        assert_eq!(l, "FB2e");
        assert_eq!(f, "X870EAORUSPRO11.FB2e");
        assert!(super::parse_bios_pending("  BIOS (X870E AORUS PRO): installed FB2e | latest FB2e | up to date", tail).is_none());
    }
}
