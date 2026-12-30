use crate::types::Outcome;
use serde_json::json;

#[derive(Debug, Clone)]
pub struct Row {
    pub provider: String,
    pub component: String,
    pub installed: String,
    pub latest: String,
    pub outcome: String,
}

/// A skip or failure never prints an empty cause.
fn reason_or_default(r: &str, dflt: &str) -> String {
    if r.trim().is_empty() { dflt.to_string() } else { r.to_string() }
}

pub fn outcome_text(o: &Outcome) -> String {
    match o {
        Outcome::Installed => "Installed".into(),
        Outcome::InstalledRebootNeeded => "InstalledRebootNeeded".into(),
        Outcome::Skipped(r) => format!("Skipped: {}", reason_or_default(r, "no reason recorded by the installer (internal bug)")),
        Outcome::Failed(r) => format!("Failed: {}", reason_or_default(r, "cause not reported by the installer (internal bug)")),
        Outcome::DryRun => "DryRun (update available)".into(),
    }
}

#[allow(dead_code)]
pub fn table(rows: &[Row]) -> String {
    let h = ["Provider", "Component", "Installed", "Latest", "Result"];
    let cells: Vec<[&str; 5]> = rows
        .iter()
        .map(|r| [&*r.provider, &*r.component, &*r.installed, &*r.latest, &*r.outcome])
        .collect();
    let mut w = h.map(|s| s.chars().count());
    for c in &cells {
        for i in 0..5 {
            w[i] = w[i].max(c[i].chars().count());
        }
    }
    let line = |c: [&str; 5]| {
        let mut s = String::new();
        for i in 0..5 {
            s.push_str(&format!("{:<width$}  ", c[i], width = w[i]));
        }
        s.trim_end().to_string() + "
"
    };
    let mut out = line(h);
    out.push_str(&"-".repeat(w.iter().sum::<usize>() + 10));
    out.push('\n');
    for c in cells {
        out.push_str(&line(c));
    }
    out
}

// Retained: JSON report without the device list; json_full is the live path.
#[allow(dead_code)]
pub fn json(rows: &[Row], apps: &[(String, String, String)], detected: &[(String, String)], device_count: usize, problem_count: usize, exit_code: i32) -> String {
    json_full(rows, apps, detected, &[], device_count, problem_count, exit_code)
}

/// JSON report with every scanned device (name, class, driver, problem code, first hardware id) and a per-class count.
pub fn json_full(rows: &[Row], apps: &[(String, String, String)], detected: &[(String, String)], list: &[crate::types::Device], device_count: usize, problem_count: usize, exit_code: i32) -> String {
    let mut classes: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for d in list { *classes.entry(if d.class.is_empty() { "(unknown)".into() } else { d.class.clone() }).or_default() += 1; }
    let dl: Vec<_> = list.iter().map(|d| json!({"name": d.name, "class": d.class, "manufacturer": d.manufacturer, "driver_version": d.driver_version, "problem_code": d.problem_code, "hardware_id": d.hardware_ids.first()})).collect();
    let r: Vec<_> = rows
        .iter()
        .map(|r| {
            json!({"provider": r.provider, "component": r.component, "installed": r.installed,
                   "latest": r.latest, "result": r.outcome})
        })
        .collect();
    serde_json::to_string_pretty(&json!({
        "devices": device_count, "device_classes": classes, "device_list": dl,
        "detected_gpus": detected.iter().map(|(n, v)| json!({"name": n, "driver_version": v})).collect::<Vec<_>>(), "problem_devices": problem_count,
        "apps": apps.iter().map(|(n, i, l)| json!({"name": n, "installed": i, "latest": l})).collect::<Vec<_>>(), "results": r, "exit_code": exit_code}))
    .unwrap_or_else(|_| "{}".into())
}


// ---------------------------------------------------------------- pretty console output

#[cfg(windows)]
extern "system" {
    fn GetStdHandle(n: u32) -> isize;
    fn GetConsoleMode(h: isize, m: *mut u32) -> i32;
    fn SetConsoleMode(h: isize, m: u32) -> i32;
    fn SetConsoleOutputCP(cp: u32) -> i32;
}

static COLOR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// UTF-8 output + ANSI colours when stdout is a real console.
pub fn init_console() {
    #[cfg(windows)]
    unsafe {
        SetConsoleOutputCP(65001);
        let h = GetStdHandle(0xFFFF_FFF5); // STD_OUTPUT_HANDLE
        let mut m = 0u32;
        if h != 0 && h != -1 && GetConsoleMode(h, &mut m) != 0 && SetConsoleMode(h, m | 0x4) != 0 {
            COLOR.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

fn c(code: &str, t: &str) -> String {
    if COLOR.load(std::sync::atomic::Ordering::Relaxed) {
        format!("\x1b[{code}m{t}\x1b[0m")
    } else {
        t.to_string()
    }
}
pub fn green(t: &str) -> String { c("32", t) }
pub fn yellow(t: &str) -> String { c("33", t) }
pub fn red(t: &str) -> String { c("31;1", t) }
pub fn cyan(t: &str) -> String { c("36", t) }
pub fn bold(t: &str) -> String { c("1", t) }
pub fn dim(t: &str) -> String { c("2", t) }

/// Remove internal bookkeeping (SHA-1 note) from a component label.
pub fn clean_component(s: &str) -> String {
    match s.find(" sha1b64=") {
        Some(i) => s[..i].to_string(),
        None => s.to_string(),
    }
}

pub fn provider_label(id: &str) -> &'static str {
    match id {
        "nvidia" => "NVIDIA graphics driver",
        "nvapp" => "NVIDIA App",
        "amd_gpu" => "AMD Radeon graphics driver",
        "amd_chipset" => "AMD chipset / Ryzen platform",
        "windows-update" => "Windows Update drivers",
        "catalog" => "Microsoft Update Catalog",
        "peripherals" => "Mouse / gamepad / keyboard apps",
        "scan" => "Device scan",
        _ => "Other",
    }
}

fn trunc(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let t: String = s.chars().take(n - 1).collect();
        format!("{t}…")
    }
}

pub fn banner(title: &str) -> String {
    let bar = "═".repeat(78);
    format!("{}
  {}  {}
{}
", cyan(&bar), bold("DriverForge"), dim(&format!("· {title}")), cyan(&bar))
}

pub fn pc_summary(devices: usize, problems: usize, gpus: &[(String, String)]) -> String {
    let mut o = format!("  {} {} devices inspected", bold("This PC:"), devices);
    if problems > 0 {
        o += &format!(", {}", yellow(&format!("{problems} with driver problems")));
    }
    o.push('\n');
    for (n, v) in gpus {
        o += &format!("    • {}  {}
", n, dim(&format!("(driver {v})")));
    }
    o
}

/// Rows that describe a real, pending update/installation (not "up to date", not a check failure).
pub fn is_pending(r: &Row) -> bool {
    r.outcome.starts_with("DryRun")
}

/// Provider-level failures (the check itself could not complete).
pub fn is_check_failure(r: &Row) -> bool {
    r.component == "-" && r.outcome.starts_with("Failed")
}

fn update_table(rows: &[&Row]) -> String {
    let mut o = String::new();
    for (i, r) in rows.iter().enumerate() {
        let name = clean_component(&r.component)
            .trim_start_matches("Microsoft Update Catalog ")
            .trim_start_matches("Microsoft Corporation ")
            .to_string();
        let inst = if r.installed == "-" { "not installed".to_string() } else { r.installed.clone() };
        o += &format!("  {:>2}. {}
", i + 1, bold(&trunc(&name, 100)));
        o += &format!("      {}  {}  {}   {}
", yellow(&inst), dim("→"), green(&r.latest), dim(&format!("[{}]", provider_label(&r.provider))));
    }
    o
}

/// The /scan view: only what would be installed or updated, or a clear "nothing to do".
pub fn scan_view(rows: &[Row], incomplete: bool) -> String {
    let pending: Vec<&Row> = rows.iter().filter(|r| is_pending(r)).collect();
    let failed: Vec<&Row> = rows.iter().filter(|r| is_check_failure(r)).collect();
    let mut o = String::new();
    o.push('\n');
    if pending.is_empty() && failed.is_empty() && !incomplete {
        o += &format!("  {} {}
", green("✔"), bold("Everything is up to date. Nothing needs to be installed or updated."));
    } else if pending.is_empty() {
        o += &format!("  {}
", bold("No updates were found in the checks that completed."));
    } else {
        o += &format!("  {} {}

", yellow("●"), bold(&format!("{} item(s) would be installed or updated:", pending.len())));
        o += &update_table(&pending);
        o += &format!("
  {}
", dim("Run DriverForge.exe without /scan to install these."));
    }
    o += "
  Checked:
";
    for id in ["nvidia", "nvapp", "amd_gpu", "amd_chipset", "windows-update", "catalog", "peripherals"] {
        let bad = failed.iter().find(|r| r.provider == id);
        let n = pending.iter().filter(|r| r.provider == id).count();
        match bad {
            Some(r) => o += &format!("    {} {:<32} {}
", red("✘"), provider_label(id), red(&format!("could not be checked: {}", r.outcome.trim_start_matches("Failed: ")))),
            None if n > 0 => o += &format!("    {} {:<32} {}
", yellow("●"), provider_label(id), yellow(&format!("{n} update(s)"))),
            None if incomplete && id == "windows-update" => o += &format!("    {} {:<32} {}
", yellow("●"), provider_label(id), yellow("not fully checked (see INCOMPLETE below)")),
            None => o += &format!("    {} {:<32} {}
", green("✔"), provider_label(id), dim("up to date")),
        }
    }
    o
}

/// One plain-English line: what changed, what failed, what still needs a restart.
pub fn summary_line(rows: &[Row], reboot: bool) -> String {
    let installed = rows.iter().filter(|r| r.outcome == "Installed" || r.outcome == "InstalledRebootNeeded").count();
    let failed = rows.iter().filter(|r| r.outcome.starts_with("Failed")).count();
    let skipped = rows.iter().filter(|r| r.outcome.starts_with("Skipped")).count();
    let mut parts = vec![format!("{installed} installed"), format!("{failed} failed"), format!("{skipped} skipped")];
    if reboot {
        parts.push("restart needed".into());
    }
    format!("Summary: {}", parts.join(", "))
}

/// End-of-run summary block: installed, updated, skipped-with-reason, AMD status.
pub fn end_summary(rows: &[Row], amd_gone: &[String]) -> String {
    let mut installed = Vec::new();
    let mut updated = Vec::new();
    let mut skipped = Vec::new();
    for r in rows {
        let name = clean_component(&r.component);
        if r.outcome == "Installed" || r.outcome == "InstalledRebootNeeded" {
            if r.installed == "-" || r.installed.is_empty() {
                installed.push(format!("{name} -> {}", r.latest));
            } else {
                updated.push(format!("{name}: {} -> {}", r.installed, r.latest));
            }
        } else if let Some(why) = r.outcome.strip_prefix("Skipped") {
            let why = why.trim_start_matches(':').trim();
            let why = if why.is_empty() { "reason not given" } else { why };
            skipped.push(format!("{name}: {why}"));
        }
    }
    let amd: Vec<&Row> = rows.iter().filter(|r| r.provider.starts_with("amd")).collect();
    let amd_txt = if !amd_gone.is_empty() {
        format!("FAILED - removed during run: {}", amd_gone.join("; "))
    } else if amd.is_empty() {
        "OK - no AMD component needed work, none removed".to_string()
    } else {
        let v: Vec<String> = amd.iter().map(|r| format!("{} {} ({})", clean_component(&r.component), r.installed, r.outcome)).collect();
        format!("OK - none removed; {}", v.join("; "))
    };
    let list = |t: &str, v: &[String]| -> String {
        if v.is_empty() {
            format!("  {t} (0): none
")
        } else {
            let mut o = format!("  {t} ({}):
", v.len());
            for x in v {
                o += &format!("    - {x}
");
            }
            o
        }
    };
    let mut o = String::from("===== DriverForge run summary =====
");
    o += &list("Installed", &installed);
    o += &list("Updated", &updated);
    o += &list("Skipped", &skipped);
    o += &format!("  AMD status: {amd_txt}
");
    o += "===== end of summary =====
";
    o
}

/// Is this row about a GIGABYTE component (GCC, MBEasyTune, AISnatch, chipset/audio/LAN from GIGABYTE)?
pub fn is_gigabyte(r: &Row) -> bool {
    r.provider == "gigabyte" || r.component.to_ascii_lowercase().contains("gigabyte")
}

/// Is this row about an NVIDIA component (GPU driver, HD Audio, PhysX, NVIDIA App, Control Panel, NvContainer)?
pub fn is_nvidia(r: &Row) -> bool {
    r.provider == "nvidia" || r.provider == "nvapp" || r.component.to_ascii_lowercase().contains("nvidia")
}

/// GIGABYTE section: each component as "installed -> latest  result".
pub fn gigabyte_section(rows: &[Row]) -> String {
    vendor_section(rows, is_gigabyte, "GIGABYTE components (installed -> latest):")
}

/// NVIDIA section: GPU driver, HD Audio, PhysX, NVIDIA App and related components, installed -> latest.
pub fn nvidia_section(rows: &[Row]) -> String {
    vendor_section(rows, is_nvidia, "NVIDIA components (installed -> latest):")
}

fn vendor_section(rows: &[Row], pick: fn(&Row) -> bool, title: &str) -> String {
    let gb: Vec<&Row> = rows.iter().filter(|r| pick(r)).collect();
    if gb.is_empty() {
        return String::new();
    }
    let mut o = format!("\n  {}\n", bold(title));
    for r in gb {
        let name = clean_component(&r.component);
        let inst = if r.installed == "-" { "not installed".to_string() } else { r.installed.clone() };
        o += &format!("    - {:<40} {:<20} -> {:<20} {}\n", trunc(&name, 40), inst, r.latest, r.outcome);
    }
    o
}

/// Plain-English result of opening an app at the end of the run. `Ok` means a real window appeared.
/// `Err` text is printed as-is after the app name, so pass a short reason.
pub fn launch_line(app: &str, result: &Result<(), String>) -> String {
    match result {
        Ok(()) => format!("  {} {} is open and ready to use.\n", green("✔"), app),
        Err(e) => format!("  {} {} did not open: {}\n", red("✘"), app, trunc(e, 140)),
    }
}

/// Informational block: offers that exist but cannot be installed right now (not errors).
pub fn apps_block(apps: &[(String, String, String)]) -> String {
    if apps.is_empty() {
        return String::new();
    }
    let mut o = String::from("
  Related apps (installed -> latest):
");
    for (n, i, l) in apps {
        o += &format!("    - {:<44} {:<20} -> {}
", n, i, l);
    }
    o
}

pub fn info_block(items: &[String]) -> String {
    if items.is_empty() {
        return String::new();
    }
    let mut o = format!("\n  {} {}\n", yellow("–"), bold("Not installable right now:"));
    for i in items {
        o += &format!("    - {}\n", trunc(i, 120));
    }
    o
}

/// Warning block shown whenever a check could not be completed, so "up to date" is never claimed falsely.
pub fn incomplete_block(items: &[String]) -> String {
    if items.is_empty() {
        return String::new();
    }
    let mut o = format!("
  {} {}
", red("⚠ INCOMPLETE:"), bold("some checks could not finish, so this list may be missing items."));
    for i in items {
        o += &format!("    - {}
", trunc(i, 110));
    }
    o += &format!("  {}
", dim("Check your internet connection and run again."));
    o
}

pub fn install_line(i: usize, n: usize, r: &Row) -> String {
    let (mark, txt) = if r.outcome.starts_with("Failed") {
        (red("✘"), red(&r.outcome))
    } else if r.outcome.starts_with("Skipped") {
        (yellow("–"), yellow(&r.outcome))
    } else if r.outcome == "UpToDate" {
        (green("✔"), dim("already current"))
    } else {
        (green("✔"), green(&r.outcome))
    };
    format!("  [{i}/{n}] {mark} {}  {}
", trunc(&clean_component(&r.component), 64), txt)
}

/// Plain-English meaning of the final exit code, so a restart-pending run is never reported as "up to date".
#[allow(dead_code)]
pub fn status_line(code: i32) -> String {
    match code {
        0 => "Everything is up to date.".into(),
        1 => "Finished with failures. See the lines marked failed above; run again to retry.".into(),
        2 => "Done. A restart is required to finish. Restart the PC, then run again to confirm.".into(),
        3 => "Not run as administrator. Start DriverForge as administrator.".into(),
        5 => "Updates are available. Run without /scan to install them.".into(),
        64 => "Wrong command-line usage. See --help.".into(),
        other => format!("Finished with exit code {other}."),
    }
}

/// Exact cause of a restart request: every package whose install asked for it, plus every registry reason.
/// Empty when nothing needs a restart.
pub fn reboot_cause(rows: &[Row], reasons: &[String]) -> String {
    let pk: Vec<&Row> = rows.iter().filter(|r| r.outcome == "InstalledRebootNeeded").collect();
    if pk.is_empty() && reasons.is_empty() {
        return String::new();
    }
    let mut o = String::from("  Restart requested because:
");
    for r in pk {
        o += &format!("    - package {} / {} ({} -> {}) installed and asked for a restart
", r.provider, r.component, r.installed, r.latest);
    }
    for r in reasons {
        o += &format!("    - Windows reports: {}
", r);
    }
    o
}

/// Block listing why a restart is pending (registry reasons). Empty when none.
#[allow(dead_code)]
pub fn reboot_block(reasons: &[String]) -> String {
    if reasons.is_empty() {
        return String::new();
    }
    let mut o = format!("\n  {} {}\n", yellow("●"), bold("A restart is pending on this PC:"));
    for r in reasons {
        o += &format!("    - {}\n", trunc(r, 120));
    }
    o += &format!("  {}\n", dim("Nothing was reported as up to date while a restart is pending."));
    o
}

// ---------------------------------------------------------------- live progress (shared helper)

static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

fn started() -> std::time::Instant {
    *START.get_or_init(std::time::Instant::now)
}

/// Start the run clock. Call once at the top of run(); later calls keep the first value.
pub fn start_clock() {
    let _ = started();
    mark_emit();
    // Live heartbeat: whenever nothing was printed for HEARTBEAT_SECS, print what is still running,
    // so the console shows progress from start to end and never looks frozen.
    std::thread::spawn(|| loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        if QUIET.load(std::sync::atomic::Ordering::Relaxed) {
            continue;
        }
        if now_ms().saturating_sub(LAST_EMIT_MS.load(std::sync::atomic::Ordering::Relaxed)) >= HEARTBEAT_SECS * 1000 {
            let label = CURRENT.lock().map(|s| s.clone()).unwrap_or_default();
            emit(&heartbeat(if label.is_empty() { "working" } else { &label }));
        }
    });
}

/// Seconds of silence after which the heartbeat thread prints a "still working" line.
pub const HEARTBEAT_SECS: u64 = 8;
static LAST_EMIT_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static QUIET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static CURRENT: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// --quiet: the heartbeat thread stays silent too.
pub fn set_quiet(on: bool) {
    QUIET.store(on, std::sync::atomic::Ordering::Relaxed);
}
fn now_ms() -> u64 {
    started().elapsed().as_millis() as u64
}
fn mark_emit() {
    LAST_EMIT_MS.store(now_ms(), std::sync::atomic::Ordering::Relaxed);
}

/// "[  12.3s]" elapsed since the run started.
pub fn stamp() -> String {
    format!("[{:>6.1}s]", started().elapsed().as_secs_f64())
}

/// Total seconds since start_clock() (0.0 before it is called).
pub fn elapsed_secs() -> f64 {
    started().elapsed().as_secs_f64()
}

/// Print one line now and flush, so progress is never held in a buffer.
static JSON_MODE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// In --json mode stdout carries only the JSON document: progress lines go to stderr.
pub fn set_json_mode(on: bool) {
    JSON_MODE.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn emit(line: &str) {
    use std::io::Write;
    mark_emit();
    if JSON_MODE.load(std::sync::atomic::Ordering::Relaxed) {
        let mut e = std::io::stderr().lock();
        let _ = writeln!(e, "{line}");
        let _ = e.flush();
        return;
    }
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

/// Numbered phase header, e.g. "[3/7] Scanning devices".
pub fn phase(i: usize, n: usize, title: &str) {
    if let Ok(mut c) = CURRENT.lock() {
        *c = format!("phase {i}/{n} {title}");
    }
    emit(&phase_line(i, n, title));
}

/// "[ 1.2s] [3/7  28%] Scanning devices" - phase number, total and overall percent.
pub fn phase_line(i: usize, n: usize, title: &str) -> String {
    let pct = if n == 0 { 0 } else { (i.saturating_sub(1) * 100 / n).min(100) };
    format!("{} {} {}", stamp(), bold(&format!("[{i}/{n} {pct:>3}%]")), title)
}

/// A timed step line: "[ 4.2s]   NVIDIA driver: checking ...".
pub fn step(text: &str) {
    if let Ok(mut c) = CURRENT.lock() {
        let head = c.split(" | ").next().unwrap_or("").to_string();
        *c = format!("{head} | {}", text.chars().take(80).collect::<String>());
    }
    emit(&format!("{}   {}", stamp(), text));
}

/// What the run is waiting for right now; the heartbeat thread shows it, so the line always names the real work.
pub fn waiting_on(what: &str) {
    if let Ok(mut c) = CURRENT.lock() {
        let head = c.split(" | ").next().unwrap_or("").to_string();
        *c = format!("{head} | waiting on {what}");
    }
}

/// Heartbeat for a silent wait, so the console never looks frozen.
pub fn heartbeat(label: &str) -> String {
    format!("{} still working: {label}", stamp())
}

/// Plain-English action for one final-table row.
pub fn action_text(outcome: &str) -> &'static str {
    if outcome.starts_with("Failed") {
        "failed"
    } else if outcome.starts_with("Skipped") {
        "skipped"
    } else if outcome.starts_with("DryRun") {
        "would install"
    } else if outcome == "InstalledRebootNeeded" {
        "installed, restart needed"
    } else if outcome == "Installed" {
        "installed"
    } else {
        "up to date"
    }
}

/// Final summary table: Component | Installed | Latest | Action | Result.
pub fn final_table(rows: &[Row]) -> String {
    let h = ["Component", "Installed", "Latest", "Action", "Result"];
    let cells: Vec<[String; 5]> = rows
        .iter()
        .map(|r| {
            let inst = if r.installed == "-" { "not installed".to_string() } else { r.installed.clone() };
            [
                trunc(&clean_component(&r.component), 48),
                inst,
                r.latest.clone(),
                action_text(&r.outcome).to_string(),
                trunc(&r.outcome, 60),
            ]
        })
        .collect();
    let mut w = h.map(|s| s.chars().count());
    for c in &cells {
        for i in 0..5 {
            w[i] = w[i].max(c[i].chars().count());
        }
    }
    let line = |c: [&str; 5]| -> String {
        let mut s = String::new();
        for i in 0..5 {
            s.push_str(&format!("{:<width$}  ", c[i], width = w[i]));
        }
        s.trim_end().to_string() + "\n"
    };
    let mut out = line(h);
    out.push_str(&"-".repeat(w.iter().sum::<usize>() + 8));
    out.push('\n');
    for c in &cells {
        out.push_str(&line([&c[0], &c[1], &c[2], &c[3], &c[4]]));
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn no_skip_without_reason_string() {
        for o in [Outcome::Skipped(String::new()), Outcome::Skipped("   ".into()), Outcome::Failed(String::new())] {
            let t = outcome_text(&o);
            let why = t.split_once(": ").map(|x| x.1).unwrap_or("");
            assert!(!why.trim().is_empty(), "empty cause in {t:?}");
        }
        assert_eq!(outcome_text(&Outcome::Skipped("same version".into())), "Skipped: same version");
    }

    use super::*;
    #[test]
    fn renders() {
        let rows = vec![Row {
            provider: "nvidia".into(),
            component: "GPU".into(),
            installed: "621.14".into(),
            latest: "621.14".into(),
            outcome: "UpToDate".into(),
        }];
        assert!(table(&rows).contains("621.14"));
        assert!(json(&rows, &[], &[], 3, 1, 0).contains("\"problem_devices\": 1"));
        let kb = crate::types::Device { name: "HID Keyboard Device".into(), class: "Keyboard".into(), ..Default::default() };
        let j = json_full(&rows, &[], &[], &[kb], 1, 0, 0);
        assert!(j.contains("\"Keyboard\": 1") && j.contains("HID Keyboard Device"), "{j}");
    }

    fn row(provider: &str, component: &str, installed: &str, latest: &str, outcome: &str) -> Row {
        Row {
            provider: provider.into(),
            component: component.into(),
            installed: installed.into(),
            latest: latest.into(),
            outcome: outcome.into(),
        }
    }

    #[test]
    fn end_summary_block() {
        let rows = vec![
            row("nvidia", "GPU", "-", "2", "Installed"),
            row("amd_gpu", "Radeon", "1", "2", "Installed"),
            row("gigabyte", "BIOS", "1", "1", "Skipped: same version"),
        ];
        let s = end_summary(&rows, &[]);
        assert!(s.contains("Installed (1)") && s.contains("Updated (1)") && s.contains("Skipped (1)"));
        assert!(s.contains("same version") && s.contains("AMD status: OK"));
        assert!(end_summary(&rows, &["x".into()]).contains("AMD status: FAILED"));
    }

    #[test]
    fn summary_counts() {
        let rows = vec![
            row("nvidia", "GPU", "1", "2", "Installed"),
            row("amd_gpu", "Radeon", "1", "2", "InstalledRebootNeeded"),
            row("catalog", "LAN", "1", "2", "Failed: hash"),
            row("catalog", "BT", "1", "2", "Skipped: later"),
        ];
        let s = summary_line(&rows, true);
        assert_eq!(s, "Summary: 2 installed, 1 failed, 1 skipped, restart needed");
        assert_eq!(summary_line(&[], false), "Summary: 0 installed, 0 failed, 0 skipped");
    }

    #[test]
    fn status_line_names_each_exit_meaning() {
        assert!(status_line(0).contains("up to date"));
        assert!(status_line(2).contains("restart is required"));
        assert!(status_line(1).contains("failures"));
        assert!(status_line(3).contains("administrator"));
        assert!(status_line(5).contains("Updates are available"));
        assert!(status_line(64).contains("--help"));
        assert!(!status_line(2).contains("up to date"));
    }

    #[test]
    fn reboot_cause_names_package_and_entry() {
        assert_eq!(reboot_cause(&[], &[]), "");
        let rows = vec![row("amd_gpu", "Radeon", "1", "2", "InstalledRebootNeeded"), row("nvidia", "GPU", "1", "1", "Installed")];
        let t = reboot_cause(&rows, &[r"pending file rename operations (C:\Windows\x.sys)".to_string()]);
        assert!(t.contains("package amd_gpu / Radeon") && !t.contains("nvidia"), "{t}");
        assert!(t.contains(r"C:\Windows\x.sys"), "{t}");
    }

    #[test]
    fn reboot_block_empty_or_lists_reasons() {
        assert_eq!(reboot_block(&[]), "");
        let b = reboot_block(&["pending file rename operations".into()]);
        assert!(b.contains("pending file rename operations") && b.contains("restart is pending"), "{b}");
    }

    #[test]
    fn action_text_is_plain() {
        assert_eq!(action_text("Installed"), "installed");
        assert_eq!(action_text("InstalledRebootNeeded"), "installed, restart needed");
        assert_eq!(action_text("Failed: x"), "failed");
        assert_eq!(action_text("Skipped: y"), "skipped");
        assert_eq!(action_text("DryRun (update available)"), "would install");
        assert_eq!(action_text("UpToDate"), "up to date");
    }

    #[test]
    fn final_table_has_all_columns_and_rows() {
        let rows = vec![row("gigabyte", "GIGABYTE Control Center", "26.10.21.01", "26.11.05.01", "Installed")];
        let t = final_table(&rows);
        for col in ["Component", "Installed", "Latest", "Action", "Result"] {
            assert!(t.contains(col), "{t}");
        }
        assert!(t.contains("26.11.05.01") && t.contains("installed"), "{t}");
    }

    #[test]
    fn launch_line_states_result_plainly() {
        let ok = launch_line("NVIDIA App", &Ok(()));
        assert!(ok.contains("NVIDIA App is open and ready to use."));
        let bad = launch_line("GIGABYTE Control Center", &Err("window not found after relaunch".into()));
        assert!(bad.contains("GIGABYTE Control Center did not open: window not found after relaunch"));
    }

    #[test]
    fn gigabyte_section_lists_only_gigabyte() {
        let rows = vec![
            row("gigabyte", "GIGABYTE Control Center", "26.10.21.01", "26.11.05.01", "Installed"),
            row("nvidia", "GPU", "621.14", "621.14", "UpToDate"),
            row("catalog", "GIGABYTE Performance Library", "-", "1.0", "Failed: x"),
        ];
        let s = gigabyte_section(&rows);
        assert!(s.contains("26.10.21.01") && s.contains("26.11.05.01"));
        assert!(s.contains("not installed"));
        assert!(!s.contains("621.14"));
        assert_eq!(gigabyte_section(&rows[1..2]), "");
        let nv = vec![row("nvidia", "NVIDIA GeForce driver", "621.14", "622.01", "DryRun (update available)")];
        assert!(nvidia_section(&nv).contains("621.14") && nvidia_section(&nv).contains("622.01"));
        assert_eq!(nvidia_section(&rows[0..1]), "");
    }
}

#[cfg(test)]
mod live_progress_tests {
    #[test]
    fn phase_line_has_number_total_and_percent() {
        let l = super::phase_line(3, 4, "Scanning devices");
        assert!(l.contains("3/4") && l.contains("50%") && l.contains("Scanning devices"), "{l}");
        assert!(super::phase_line(1, 7, "x").contains("0%"));
    }
    #[test]
    fn heartbeat_interval_is_under_ten_seconds() {
        assert!(super::HEARTBEAT_SECS < 10);
        assert!(super::heartbeat("phase 2/7").contains("still working: phase 2/7"));
    }
}
