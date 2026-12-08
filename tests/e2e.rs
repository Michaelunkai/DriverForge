//! End-to-end tests: run the real exe with --scan-only --dry-run (never installs) and check fixtures.
use std::process::Command;

fn run(args: &[&str]) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_DriverForge")).env("__COMPAT_LAYER", "RunAsInvoker").args(args).output().expect("spawn exe");
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into())
}

#[test]
fn scan_only_dry_run_json() {
    let (code, out, err) = run(&["--scan-only", "--dry-run", "--json", "--no-restore-point"]);
    // Documented codes only: 0 ok, 1 failures found, 2 reboot needed, 3 not admin, 5 incomplete.
    // Exit 143 (SIGTERM) / -1 means the exe was killed from outside, e.g. by a shell `timeout`: a real scan takes ~100-210 s, run these tests with no timeout.
    assert!(matches!(code, 0 | 1 | 2 | 3 | 5), "undocumented exit {code} (143/-1 = killed from outside, not a product bug)\n{err}");
    assert!(!err.contains("panicked") && !out.contains("panicked"), "panic: {err}");
    // NVIDIA 621.14 is current: provider "nvidia" must report UpToDate (installed version is not
    // printed by report.rs for up-to-date rows; tracked as QA bug #1 in qa/RESULTS.md).
    let v: serde_json::Value = serde_json::from_str(&out[out.find('{').expect("json")..]).expect("valid json");
    // Up-to-date providers produce no pending row; NVIDIA 621.14 is current, so no pending nvidia row.
    let pending_nv = v["results"].as_array().unwrap().iter().any(|r| r["provider"] == "nvidia" && r["result"].as_str().unwrap_or("").starts_with("DryRun"));
    assert!(!pending_nv, "nvidia unexpectedly pending: {out}");
    assert!(v["devices"].as_u64().unwrap() > 50);
    let gpus = v["detected_gpus"].to_string();
    // Versions drift with live driver updates, so match the device names and a version shape, not exact numbers.
    let ver = regex::Regex::new(r"\d+\.\d+\.\d+\.\d+").unwrap();
    let gpu = |name: &str| v["detected_gpus"].as_array().unwrap().iter()
        .find(|g| g["name"].as_str().unwrap_or("").contains(name))
        .map(|g| g["driver_version"].as_str().unwrap_or("").to_string());
    let nv = gpu("NVIDIA GeForce RTX 5080").unwrap_or_else(|| panic!("RTX 5080 not detected: {gpus}"));
    assert!(ver.is_match(&nv), "bad NVIDIA version {nv}");
    let amd = gpu("AMD Radeon").unwrap_or_else(|| panic!("AMD Radeon not detected: {gpus}"));
    assert!(ver.is_match(&amd), "bad AMD version {amd}");
    assert!(out.contains(&amd), "AMD Radeon version not in report:\n{out}");
}

#[test]
fn slash_scan_prints_report_and_installs_nothing() {
    let (code, out, err) = run(&["/scan"]);
    // 2 = reboot pending (documented), a scan on a machine with a pending restart must still pass.
    assert!(matches!(code, 0 | 1 | 2 | 5), "exit {code}
{err}");
    assert!(out.contains("Checked:"), "no checked list:
{out}");
    assert!(out.contains("Everything is up to date") || out.contains("would be installed or updated") || out.contains("INCOMPLETE"), "{out}");
    assert!(!out.contains("Installing"), "scan must never install:
{out}");
}

#[test]
fn unknown_flag_does_not_panic() {
    let (_c, o, e) = run(&["--definitely-not-a-flag", "--scan-only", "--dry-run"]);
    assert!(!o.contains("panicked") && !e.contains("panicked"));
}

#[test]
fn fixture_nvidia_lookup() {
    let s = std::fs::read_to_string("tests/fixtures/nvidia_lookup_5080.json").unwrap();
    let v: serde_json::Value = serde_json::from_str(&s).expect("valid json");
    assert_eq!(v["Success"], "1");
    assert!(s.contains("621.14"));
}

#[test]
fn fixture_amd_page_has_exe_link() {
    let s = std::fs::read_to_string("tests/fixtures/amd_am5_x670.html").unwrap();
    let re = regex::Regex::new(r#"https://drivers\.amd\.com[^"]*\.exe"#).unwrap();
    assert!(re.find(&s).is_some());
}
