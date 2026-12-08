#!/usr/bin/env python3
"""Phase 6 patcher for DriverForge (runs ON the PC, in the source dir).
Applies exact-match replacements; aborts a file (no write) if any expected
count mismatches. Preserves the file's original CRLF/LF line endings.
Usage: python patch6.py
"""
import sys

def load(path):
    with open(path, 'rb') as f:
        data = f.read()
    crlf = b'\r\n' in data
    text = data.decode('utf-8')
    if crlf:
        text = text.replace('\r\n', '\n')
    return text, crlf

def save(path, text, crlf):
    if crlf:
        text = text.replace('\n', '\r\n')
    with open(path, 'wb') as f:
        f.write(text.encode('utf-8'))

def patch(path, pairs):
    text, crlf = load(path)
    for old, new, expected in pairs:
        n = text.count(old)
        if n != expected:
            print(f"ABORT {path}: expected {expected} occurrence(s), found {n} for:\n---\n{old[:300]}\n---")
            sys.exit(1)
        text = text.replace(old, new)
    save(path, text, crlf)
    print(f"OK {path} ({len(pairs)} replacements)")

# ---------------------------------------------------------------- main.rs
MAIN_NEW_FNS = r'''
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
    for d in devices.iter().filter(|d| d.driver_version.is_none()) {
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

'''

MAIN_FINAL_BUILD = r'''
    // Phase 6 final report: per-class coverage, staged updates, post-reboot
    // steps, Windows Update use, and the explicit reboot verdict. Built once
    // here so console and --json output agree.
    let wu_ok = wu.used && !wu_errored;
    let bios_tail = BIOS_TAIL.lock().map(|t| t.clone()).unwrap_or_default();
    let bios_update = parse_bios_pending(&bios_first_line, &bios_tail);
    let bios_versions = bios_update.as_ref().map(|(a, b, _)| (a.clone(), b.clone()));
    let installed_reboot: Vec<String> = rows.iter().filter(|r| r.outcome == "InstalledRebootNeeded").map(|r| report::clean_component(&r.component)).collect();
    let installed_no_reboot: Vec<String> = rows.iter().filter(|r| r.outcome == "Installed").map(|r| report::clean_component(&r.component)).collect();
    let reboot_reasons: Vec<String> = reboot_pending_reasons().iter().map(|s| s.to_string()).collect();
    let apps_deferred = !dry && !args.no_launch && reboot;
    let budget_note = incomplete.iter().find(|s| s.contains("Catalog check stopped")).cloned();
    let steps = finalreport::post_reboot_steps(&finalreport::PostRebootInput {
        staged: &staged,
        stage_failures: &stage_failures,
        installed_reboot: &installed_reboot,
        still_pending: verify_left,
        bios_update: bios_update.clone(),
        wu_used: wu.used,
        apps_deferred,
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

'''

MAIN_PAIRS = [
# M1: declare the two new modules.
(r"""mod wupolicy;
""",
 r"""mod wupolicy;
mod finalreport;
mod staging;
""", 1),
# M2: new helpers before fail_row.
(r"""fn fail_row(provider: String, why: String) -> Row {""",
 MAIN_NEW_FNS + r"""fn fail_row(provider: String, why: String) -> Row {""", 1),
# M3: WU guard is armed lazily by gather_all, not up front.
(r"""    // Real run only: lift the two WU switches that could hide drivers; the guard re-pauses Windows Update
    // on every way out of this function (and main() re-applies it after a panic).
    // Scan/dry-run never touches the registry: arming the guard would write HKLM policy values and
    // re-pause on exit, so a read-only scan must not arm it. When the driver blocker is active the
    // Windows Update search in this scan may return zero drivers: warn loudly and record it as
    // INCOMPLETE instead of letting the run claim "up to date".
    let _wu_pause = if dry {
        if wupolicy::driver_blockers_active() {
            let msg = "Windows Update driver delivery is blocked by policy (ExcludeWUDriversInQualityUpdate=1 and/or SearchOrderConfig=0): the Windows Update search in this scan may return no drivers. Run again elevated (not --scan-only / --dry-run) to lift the blocker for the search.";
            log::warn(msg);
            provider::note_incomplete(msg.to_string());
            if !args.json {
                println!("  {} {}", report::yellow("●"), msg);
            }
        }
        None
    } else {
        Some(wupolicy::Guard::begin())
    };
""",
 r"""    // Phase 6: Windows Update is a last resort, used only at the very end for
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
""", 1),
# M4: Phase 6 run state.
(r"""    let mut rows: Vec<Row> = Vec::new();
    let mut failures = 0usize;
    let mut reboot = false;
    let mut verify_left = 0usize;
""",
 r"""    let mut rows: Vec<Row> = Vec::new();
    let mut failures = 0usize;
    let mut reboot = false;
    let mut verify_left = 0usize;
    let mut staged: Vec<staging::StagedUpdate> = Vec::new();
    let mut stage_failures: Vec<(String, String, String)> = Vec::new();
    let mut verify_err_seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut wu_install_attempted = false;
    let mut bios_first_line = String::new();
""", 1),
# M5: capture the BIOS first line for the post-reboot steps.
(r"""let first = l.lines().next().unwrap_or("").to_string(); log::info(&first); println!("{first}");""",
 r"""let first = l.lines().next().unwrap_or("").to_string(); bios_first_line = first.clone(); log::info(&first); println!("{first}");""", 1),
# M6: a failed PnP inventory must be visible, never silently skipped.
(r"""            log::info(&format!("inventory total={} present={} phantom={} problems={}", s.total, s.present, s.phantom, s.problems));
        }
""",
 r"""            log::info(&format!("inventory total={} present={} phantom={} problems={}", s.total, s.present, s.phantom, s.problems));
        } else if let Err(e) = pnpinv::inventory_all() {
            // Phase 6: a failed inventory must be visible, never silently skipped.
            log::warn(&format!("PnP inventory could not be read: {e}"));
            provider::note_incomplete(format!("PnP inventory could not be read ({e}); the per-device table is unavailable"));
        }
""", 1),
# M7: main gather becomes two-phase (gather_all), 3-tuple.
(r"""    let (pending, errors) = if let Some(what) = &args.reinstall {
        match what.as_str() {
            "amd" => match amd_gpu::build(&devices, true) {
                Ok(c) => (c.into_iter().map(|c| ("amd_gpu".to_string(), c)).collect(), Vec::new()),
                Err(e) => (Vec::new(), vec![("amd_gpu".to_string(), e)]),
            },
            "chipset" => match amd_chipset::forced() {
                Ok(c) => (c.into_iter().map(|c| ("amd_chipset".to_string(), c)).collect(), Vec::new()),
                Err(e) => (Vec::new(), vec![("amd_chipset".to_string(), e)]),
            },
            other => {
                eprintln!("--reinstall supports: amd, chipset (got '{other}')");
                return 64;
            }
        }
    } else {
        gather(args.only, args.no_gcc, &devices, dry)
    };
""",
 r"""    let (mut pending, errors, mut failed_catalog_keys) = if let Some(what) = &args.reinstall {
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
""", 1),
# M8: capture failed provider names + WU error flag before errors is consumed.
(r"""    let mut incomplete = provider::take_incomplete();""",
 r"""    let failed_providers: Vec<String> = errors.iter().map(|(n, _)| n.clone()).collect();
    let wu_errored = errors.iter().any(|(n, _)| n == "windows-update");
    let mut incomplete = provider::take_incomplete();""", 1),
# M9: WU installs sort last; dry-run label now says staging.
(r"""    report::phase(3, 5, if dry { "Planning (nothing is changed)" } else { "Installing" });""",
 r"""    // Windows Update installs run last: every other source installs first; WU
    // is the final resort, and the pause is re-applied right after (see below).
    pending.sort_by_key(|(_, c)| matches!(c.kind, types::InstallKind::WindowsUpdate));
    report::phase(3, 5, if dry { "Planning (staging downloads only; nothing installed)" } else { "Installing" });""", 1),
# M10: dry-run stages genuine updates (download + verify, never install).
(r"""    if dry {
        if pending.is_empty() {
            log::info("would-install: none, nothing pending (all components up to date); dry-run changed nothing");
        }
        for (name, c) in &pending {
""",
 r"""    if dry {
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
""", 1),
# M11: track a Windows Update install attempt in the main loop.
(r"""            let o = if matches!(c.kind, types::InstallKind::WindowsUpdate) {
                match wupdater::install_updates(&[c.url.clone()]) {
""",
 r"""            let o = if matches!(c.kind, types::InstallKind::WindowsUpdate) {
                wu_install_attempted = true;
                match wupdater::install_updates(&[c.url.clone()]) {
""", 1),
# M12: verify re-check uses gather_all; its errors are recorded, not dropped.
(r"""        let devices2 = scan::scan_devices().unwrap_or_default();
        let (still, _) = gather(args.only, args.no_gcc, &devices2, dry);
        let _ = provider::take_incomplete();
""",
 r"""        let devices2 = match scan::scan_devices() {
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
""", 1),
# M13: fixpoint re-scan reports its own failure.
(r"""            let devs = scan::scan_devices().unwrap_or_default();""",
 r"""            let devs = match scan::scan_devices() {
                Ok(d) => d,
                Err(e) => {
                    log::warn(&format!("verify pass {pass}: device re-scan failed: {e}"));
                    provider::note_incomplete(format!("verification re-scan failed: {e}"));
                    Vec::new()
                }
            };""", 1),
# M14: fixpoint gather uses gather_all; its errors are recorded, not dropped.
(r"""                let (still, _) = gather(args.only, args.no_gcc, &devs, dry);
                let _ = provider::take_incomplete();
""",
 r"""                let (still, verrs, keys_v) = gather_all(args.only, args.no_gcc, &devs, dry, &mut wu);
                failed_catalog_keys.extend(keys_v);
                record_gather_errors(verrs, &mut failures, &mut rows, &mut verify_err_seen);
                incomplete.extend(provider::take_incomplete());
""", 1),
# M15: fixpoint installs are recorded like any other install.
(r"""                    let o = if matches!(c.kind, types::InstallKind::WindowsUpdate) {
                        match wupdater::install_updates(&[c.url.clone()]) { Ok(r) if r.installed > 0 || r.total == 0 => Outcome::Installed, Ok(r) => Outcome::Failed(r.message), Err(e) => Outcome::Failed(e) }
                    } else if gcc::is_gcc(c) { gcc::install(c, false) } else { installer::install(c, false) };
                    if matches!(o, Outcome::InstalledRebootNeeded) { reboot = true; }
                    if matches!(o, Outcome::Failed(_)) { log::warn(&format!("verify pass {pass}: install of {} failed", c.component)); }
""",
 r"""                    let o = if matches!(c.kind, types::InstallKind::WindowsUpdate) {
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
""", 1),
# M16: remaining take_incomplete discards (verify pre-phase-4 + fixpoint loop end)
# become extends. Runs AFTER M12/M14 consumed the other two occurrences.
(r"""let _ = provider::take_incomplete();""",
 r"""incomplete.extend(provider::take_incomplete());""", 2),
# M17: re-pause Windows Update right after the install/fixpoint passes.
(r"""        log::info(&format!("VERIFY fixpoint: passes={passes} final problem devices={final_problems}"));
    }
""",
 r"""        log::info(&format!("VERIFY fixpoint: passes={passes} final problem devices={final_problems}"));
    }
    // Windows Update was the last resort: re-pause immediately after its last
    // use (search + installs), verified — never left open to the end of the run.
    wu.close("the install and verification passes finished");
    if wu_install_attempted {
        log::info("windows update: at least one driver install was attempted through Windows Update");
    }
""", 1),
# M18: build the final report once; merge it into --json output.
(r"""    if args.json {
        println!("{}", report::json_full(&rows, &apps, &detected, &devices, devices.len(), problems, code));
        return code;
    }
""",
 MAIN_FINAL_BUILD + r"""    if args.json {
        let base = report::json_full(&rows, &apps, &detected, &devices, devices.len(), problems, code);
        println!("{}", finalreport::merge_json(&base, final_rep.to_json()));
        return code;
    }
""", 1),
# M19: coverage + staged + WU blocks after the coverage sweep.
(r"""        Err(e) => log::warn(&format!("driver coverage sweep failed: {e}")),
    }
""",
 r"""        Err(e) => log::warn(&format!("driver coverage sweep failed: {e}")),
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
""", 1),
# M20: post-reboot steps + explicit reboot verdict, the very last content.
(r"""    // BIOS flash guide (it mentions a restart) is kept for the very end, never printed mid-run.
    if !args.json { if let Ok(t) = BIOS_TAIL.lock() { if !t.trim().is_empty() { println!("\n{t}"); } } }
""",
 r"""    // BIOS flash guide (it mentions a restart) is kept for the very end, never printed mid-run.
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
""", 1),
# M21: unit test for parse_bios_pending, appended to the last test module.
(r"""        assert!(super::restart_notice(true, &[], "").is_some());
    }
}""",
 r"""        assert!(super::restart_notice(true, &[], "").is_some());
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
}""", 1),
]

# ---------------------------------------------------------------- catalog.rs
CATALOG_NEW = r'''
/// Which source can check this device, or why no source can. Mirrors
/// `wanted`/`skip_reason` (see the `route_mirrors_wanted` test) — keep the
/// three in sync. A device is never "checked" by a source that cannot see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    /// The Catalog sweep will look it up.
    Catalog,
    /// Covered by an AMD provider (amd_gpu / amd_chipset / amd_ryzenmaster).
    Amd,
    /// Covered by an NVIDIA provider (nvidia / nvapp).
    Nvidia,
    /// Healthy inbox device: only Windows Update carries its updates.
    WindowsUpdateOnly,
    /// Healthy device in a class the Catalog sweep does not cover.
    UncoveredClass,
    /// No hardware id: no source can look it up.
    NoHwid,
    /// Root/software/virtual node: no driver to check.
    RootVirtual,
}

pub(crate) fn route(d: &Device) -> Route {
    if wanted(d) {
        return Route::Catalog;
    }
    match skip_reason(d) {
        Some("handled by the AMD/NVIDIA provider") => {
            let ids = d.hardware_ids.join(" ").to_uppercase();
            if ids.contains("VEN_1002") || ids.contains("VID_1002") {
                Route::Amd
            } else {
                Route::Nvidia
            }
        }
        Some("healthy Windows inbox device (updates via Windows Update)") => {
            Route::WindowsUpdateOnly
        }
        Some("healthy device in a class the Catalog sweep does not cover") => {
            Route::UncoveredClass
        }
        Some("no hardware id") => Route::NoHwid,
        Some("root/software/virtual device (no Catalog driver)") => Route::RootVirtual,
        // skip_reason mirrors wanted: unreachable when wanted() is false.
        _ => Route::Catalog,
    }
}

/// Hardware-id keys whose Catalog lookup failed in the current check, so the
/// final coverage report can mark exactly those devices not-checked instead
/// of claiming the sweep covered them.
static FAILED_LOOKUPS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn note_failed_lookup(key: &str) {
    if let Ok(mut v) = FAILED_LOOKUPS.lock() {
        if !v.iter().any(|x| x == key) {
            v.push(key.to_string());
        }
    }
}

pub(crate) fn take_failed_lookup_keys() -> Vec<String> {
    FAILED_LOOKUPS.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default()
}
'''

CATALOG_PAIRS = [
# C1: Route enum + route() + failed-lookup tracking, after skip_reason.
(r"""    if d.problem_code == 0 && d.driver_version.is_some() {
        let m = d.manufacturer.to_lowercase();
        if m.contains("microsoft") || m.starts_with("(standard") {
            return Some("healthy Windows inbox device (updates via Windows Update)");
        }
        if !COMMON_CLASSES.contains(&d.class.to_lowercase().as_str()) {
            return Some("healthy device in a class the Catalog sweep does not cover");
        }
    }
    None
}
""",
 r"""    if d.problem_code == 0 && d.driver_version.is_some() {
        let m = d.manufacturer.to_lowercase();
        if m.contains("microsoft") || m.starts_with("(standard") {
            return Some("healthy Windows inbox device (updates via Windows Update)");
        }
        if !COMMON_CLASSES.contains(&d.class.to_lowercase().as_str()) {
            return Some("healthy device in a class the Catalog sweep does not cover");
        }
    }
    None
}
""" + CATALOG_NEW, 1),
# C2: fresh per-check failure accounting.
(r"""    fn check(&self, devices: &[Device]) -> Result<Vec<Candidate>, String> {
        for (c, t, q) in class_summary(devices) {
""",
 r"""    fn check(&self, devices: &[Device]) -> Result<Vec<Candidate>, String> {
        // Fresh per-device failure accounting for this check (Phase 6).
        let _ = take_failed_lookup_keys();
        for (c, t, q) in class_summary(devices) {
""", 1),
# C3: record the failed lookup key in the run_jobs error arm.
(r"""                    Err(e) => {
                        crate::log::warn(&format!("catalog: {e}"));
                        crate::provider::note_incomplete(format!("Microsoft Update Catalog lookup for \"{}\" failed ({e})", d.name));
                        "failed (see log)".to_string()
                    }
""",
 r"""                    Err(e) => {
                        note_failed_lookup(key);
                        crate::log::warn(&format!("catalog: {e}"));
                        crate::provider::note_incomplete(format!("Microsoft Update Catalog lookup for \"{}\" failed ({e})", d.name));
                        "failed (see log)".to_string()
                    }
""", 1),
# C4: route() agreement test, after skip_reason_mirrors_wanted.
(r"""        let root = mk("system", "Acme", r"ROOT\FOO\0000", Some("1.0"), 0);
        assert!(!wanted(&root) && skip_reason(&root).is_some());
    }
""",
 r"""        let root = mk("system", "Acme", r"ROOT\FOO\0000", Some("1.0"), 0);
        assert!(!wanted(&root) && skip_reason(&root).is_some());
    }

    #[test]
    fn route_mirrors_wanted() {
        // Every device gets exactly one route, and the route agrees with
        // wanted()/skip_reason(): Catalog exactly when wanted(), else the
        // reason for the skip.
        let mk = |class: &str, mfr: &str, hw: &str, ver: Option<&str>, prob: u32| Device {
            class: class.into(),
            manufacturer: mfr.into(),
            hardware_ids: vec![hw.into()],
            driver_version: ver.map(Into::into),
            problem_code: prob,
            ..Default::default()
        };
        let cases: Vec<(Device, Route)> = vec![
            (mk("media", "Acme", r"PCI\VEN_1234&DEV_5678", Some("1.0"), 0), Route::Catalog),
            (mk("media", "Acme", r"PCI\VEN_1234&DEV_5678", None, 0), Route::Catalog),
            (mk("volume", "Acme", r"PCI\VEN_1234&DEV_5678", Some("1.0"), 28), Route::Catalog),
            (mk("volume", "Acme", r"PCI\VEN_1234&DEV_5678", Some("1.0"), 0), Route::UncoveredClass),
            (mk("media", "Microsoft", r"PCI\VEN_1234&DEV_5678", Some("1.0"), 0), Route::WindowsUpdateOnly),
            (mk("display", "AMD", r"PCI\VEN_1002&DEV_1234", Some("1.0"), 0), Route::Amd),
            (mk("display", "NVIDIA", r"PCI\VEN_10DE&DEV_1234", Some("1.0"), 0), Route::Nvidia),
            (mk("system", "Acme", r"ROOT\FOO\0000", Some("1.0"), 0), Route::RootVirtual),
            (mk("media", "Acme", "", Some("1.0"), 0), Route::NoHwid),
        ];
        for (d, want) in cases {
            assert_eq!(route(&d), want, "device {:?} class {} mfr {}", d.hardware_ids, d.class, d.manufacturer);
            assert_eq!(wanted(&d), want == Route::Catalog, "wanted() disagrees with route for {:?}", d.hardware_ids);
        }
    }
""", 1),
]

# ---------------------------------------------------------------- pnpinv.rs
PNPINV_PAIRS = [
# P1: coverage_sweep separates problem devices from unknown-class devices.
(r"""/// Final driver-coverage sweep: one line per present device with a CM_PROB code, Unknown class or missing driver; or "0 problem devices".
pub fn coverage_sweep(v: &[InvDevice]) -> Vec<String> {
    let mut out = Vec::new();
    for d in v.iter().filter(|d| d.present && (d.problem != 0 || is_unknown_class(d))) {
        let name = if d.name.is_empty() { "(no name)" } else { d.name.as_str() };
        out.push(format!("problem device: {name} | class={} | CM_PROB={} | {}", if d.class.is_empty() { "-" } else { d.class.as_str() }, d.problem, d.instance_id));
    }
    if out.is_empty() { out.push("driver coverage sweep: 0 problem devices".into()); }
    else { out.insert(0, format!("driver coverage sweep: {} problem device(s)", out.len())); }
    out
}
""",
 r"""/// Final driver-coverage sweep: one line per present device with a CM_PROB code
/// or Unknown class; or "0 problem devices". Problem devices and unknown-class
/// devices are counted separately: an unknown-class node with CM_PROB=0 (e.g.
/// the HTREE\ROOT\0 root enumerator, the USB4 virtual power coordination
/// device) is NOT a problem device, and must never be labelled as one.
pub fn coverage_sweep(v: &[InvDevice]) -> Vec<String> {
    let mut out = Vec::new();
    let mut problems = 0usize;
    let mut unknown = 0usize;
    for d in v.iter().filter(|d| d.present && (d.problem != 0 || is_unknown_class(d))) {
        let name = if d.name.is_empty() { "(no name)" } else { d.name.as_str() };
        let class = if d.class.is_empty() { "-" } else { d.class.as_str() };
        if d.problem != 0 {
            problems += 1;
            out.push(format!("problem device: {name} | class={class} | CM_PROB={} | {}", d.problem, d.instance_id));
        } else {
            unknown += 1;
            out.push(format!("unknown-class device (CM_PROB=0, no driver problem): {name} | class={class} | {}", d.instance_id));
        }
    }
    if out.is_empty() {
        out.push("driver coverage sweep: 0 problem devices".into());
    } else {
        out.insert(0, format!("driver coverage sweep: {problems} problem device(s), {unknown} unknown-class device(s)"));
    }
    out
}
""", 1),
# P2: test the split counts.
(r"""        let r = coverage_sweep(&[b]);
        assert!(r[0].contains("1 problem") && r[1].contains("CM_PROB=28"));
    }
""",
 r"""        let r = coverage_sweep(&[b]);
        assert!(r[0].contains("1 problem") && r[1].contains("CM_PROB=28"));
        // Unknown class with CM_PROB=0 is NOT a problem device.
        let u = dev("U", "", true, &[]);
        let r2 = coverage_sweep(&[u]);
        assert!(r2[0].contains("0 problem device(s)") && r2[0].contains("1 unknown-class device(s)"), "{}", r2[0]);
        assert!(r2[1].contains("unknown-class device (CM_PROB=0"), "{}", r2[1]);
    }
""", 1),
]

# ---------------------------------------------------------------- gcc_latest.rs
GCC_PAIRS = [
# G1: unified allowlist (matches http.rs: download + mb.download + dlcdnets).
(r"""const GCC_HOSTS: &[&str] = &["download.gigabyte.com"];""",
 r"""const GCC_HOSTS: &[&str] = &["download.gigabyte.com", "mb.download.gigabyte.com", "dlcdnets.gigabyte.com"];""", 1),
# G2: test asserts the allowed hosts (Phase 2 fix that never landed on this file).
(r"""        assert!(host_allowed("https://download.gigabyte.com:443/a.exe"));
        assert!(!host_allowed("https://dlcdnets.gigabyte.com/a.exe"));
        assert!(!host_allowed("https://www.gigabyte.com/a.exe"));
""",
 r"""        assert!(host_allowed("https://download.gigabyte.com:443/a.exe"));
        assert!(host_allowed("https://mb.download.gigabyte.com/a.exe"));
        assert!(host_allowed("https://dlcdnets.gigabyte.com/a.exe"));
        assert!(!host_allowed("https://www.gigabyte.com/a.exe"));
""", 1),
# G3: drift guard — every GCC host must pass the generic downloader allowlist.
(r"""        assert!(!host_allowed("https://GIGABYTE.com.evil/a.exe"));
    }
""",
 r"""        assert!(!host_allowed("https://GIGABYTE.com.evil/a.exe"));
    }

    /// Drift guard (Phase 6): every GCC host must also pass the generic
    /// downloader allowlist, so the two lists can never disagree again.
    #[test]
    fn gcc_hosts_are_allowed_by_http_downloader() {
        for h in super::GCC_HOSTS {
            assert!(
                crate::http::host_ok(&format!("https://{h}/a.exe")),
                "GCC host {h} is not in http::ALLOWED_HOSTS"
            );
        }
    }
""", 1),
]

# ---------------------------------------------------------------- installer.rs
INSTALLER_PAIRS = [
# I1: expose the verifier so the staging module can reuse it.
(r"""fn verify_signed_allowed(path: &Path) -> Result<(), String> {""",
 r"""pub(crate) fn verify_signed_allowed(path: &Path) -> Result<(), String> {""", 1),
]

if __name__ == "__main__":
    patch("main.rs", MAIN_PAIRS)
    patch("catalog.rs", CATALOG_PAIRS)
    patch("pnpinv.rs", PNPINV_PAIRS)
    patch("gcc_latest.rs", GCC_PAIRS)
    patch("installer.rs", INSTALLER_PAIRS)
    print("ALL PATCHES APPLIED")
