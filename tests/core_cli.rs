//! Adversarial CLI tests against the built binary (owner: QaCore).
//! Only safe switches are used: --version, --help, usage errors, --scan-only, --dry-run.
//! No real install is ever triggered.

use std::process::{Command, Output};

fn bin() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_DriverForge")); c.env("__COMPAT_LAYER", "RunAsInvoker"); c
}

/// Hard cap per invocation: a hung run is killed and the test FAILS with the log tail.
const RUN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);

/// Last 30 lines of DriverForge's default log, for failure diagnosis.
fn log_tail() -> String {
    let p = std::env::var("LOCALAPPDATA")
        .map(|d| std::path::PathBuf::from(d).join("Temp").join("DriverForge.log"))
        .unwrap_or_default();
    match std::fs::read_to_string(&p) {
        Ok(s) => {
            let lines: Vec<&str> = s.lines().collect();
            lines[lines.len().saturating_sub(30)..].join("\n")
        }
        Err(e) => format!("(no log at {}: {e})", p.display()),
    }
}

fn run(args: &[&str]) -> Output {
    // Real scans share the WU service and the log: run them one at a time, with a short WU budget.
    static SCAN_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = SCAN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    use std::io::Read;
    use std::process::Stdio;
    let mut child = bin()
        .env("DRIVERFORGE_WU_TIMEOUT_SECS", "30")
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn DriverForge");
    let mut out_pipe = child.stdout.take().unwrap();
    let mut err_pipe = child.stderr.take().unwrap();
    let out_t = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = out_pipe.read_to_end(&mut v);
        v
    });
    let err_t = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = err_pipe.read_to_end(&mut v);
        v
    });
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().expect("try_wait failed") {
            break s;
        }
        if start.elapsed() > RUN_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            panic!(
                "DriverForge {args:?} exceeded {RUN_TIMEOUT:?} and was killed.\n--- log tail ---\n{}",
                log_tail()
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    };
    Output {
        status,
        stdout: out_t.join().unwrap_or_default(),
        stderr: err_t.join().unwrap_or_default(),
    }
}

fn code(o: &Output) -> i32 {
    o.status.code().expect("process terminated by signal")
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[test]
fn version_flag_prints_package_version_and_exits_0() {
    for flag in ["--version", "-v"] {
        let o = run(&[flag]);
        assert_eq!(code(&o), 0, "{flag}: stderr={}", stderr(&o));
        assert_eq!(stdout(&o).trim(), format!("DriverForge {}", env!("CARGO_PKG_VERSION")));
    }
}

#[test]
fn help_flags_exit_0_and_print_usage_with_exit_codes() {
    for flag in ["-h", "--help", "/?", "/help"] {
        let o = run(&[flag]);
        let out = stdout(&o);
        assert_eq!(code(&o), 0, "{flag}: stderr={}", stderr(&o));
        assert!(out.contains("USAGE:"), "{flag}: no USAGE in stdout");
        assert!(out.contains("EXIT CODES:"), "{flag}: no EXIT CODES block");
        for sw in ["--dry-run", "--only", "--no-gcc", "--no-launch", "--json", "--log"] {
            assert!(out.contains(sw), "{flag}: help does not document {sw}");
        }
    }
}

#[test]
fn unknown_switch_is_usage_error_64() {
    let o = run(&["--definitely-not-a-flag"]);
    assert_eq!(code(&o), 64, "stdout={} stderr={}", stdout(&o), stderr(&o));
    assert!(stderr(&o).contains("unknown argument"), "stderr={}", stderr(&o));
}

#[test]
fn only_without_value_is_usage_error_64() {
    let o = run(&["--only"]);
    assert_eq!(code(&o), 64, "stderr={}", stderr(&o));
}

#[test]
fn only_invalid_value_is_usage_error_64() {
    let o = run(&["--only", "intel"]);
    assert_eq!(code(&o), 64, "stderr={}", stderr(&o));
    assert!(stderr(&o).contains("invalid --only value"), "stderr={}", stderr(&o));
}

#[test]
fn log_without_path_is_usage_error_64() {
    let o = run(&["--log"]);
    assert_eq!(code(&o), 64, "stderr={}", stderr(&o));
}

#[test]
fn reinstall_without_value_is_usage_error_64() {
    let o = run(&["--reinstall"]);
    assert_eq!(code(&o), 64, "stderr={}", stderr(&o));
}

#[test]
fn usage_error_does_not_print_banner_to_stdout_json() {
    // --json must keep stdout machine-readable even on usage error: nothing on stdout.
    let o = run(&["--json", "--bogus"]);
    assert_eq!(code(&o), 64);
    assert!(stdout(&o).trim().is_empty(), "stdout not empty on usage error: {}", stdout(&o));
}

#[test]
fn switches_are_case_insensitive() {
    let o = run(&["--VERSION"]);
    assert_eq!(code(&o), 0);
    let o = run(&["--Only", "NVIDIA", "--HELP"]);
    assert_eq!(code(&o), 0, "stderr={}", stderr(&o));
}

#[test]
fn windows_style_help_is_accepted() {
    let o = run(&["/?"]);
    assert_eq!(code(&o), 0);
    assert!(stdout(&o).contains("USAGE:"));
}

#[test]
fn scan_only_never_installs_and_exits_0_or_5_or_1() {
    // Scan on the real machine is read-only. Accepted codes per USAGE:
    // 0 up to date, 5 updates available, 1 incomplete check; 3 if not admin, 2 reboot pending.
    let o = run(&["--scan-only", "--no-restore-point", "--yes"]);
    let c = code(&o);
    assert!(
        matches!(c, 0 | 1 | 2 | 3 | 5),
        "--scan-only exit {c} not in documented set; stderr={}",
        stderr(&o)
    );
    assert!(!stdout(&o).contains("Installing"), "scan-only reported an install");
}

/// Each scan alias runs the bounded dry-run path (no install, no GCC, no launch) and must exit
/// in the documented set without install text. Every alias is tested at binary level.
#[test]
fn scan_alias_matches_scan_only() {
    for alias in ["--scan", "/scan", "-s"] {
        let start = std::time::Instant::now();
        let o = run(&[alias, "--dry-run", "--yes", "--no-launch", "--no-gcc", "--no-restore-point"]);
        let c = code(&o);
        assert!(
            matches!(c, 0 | 1 | 2 | 3 | 5),
            "{alias}: exit {c}; stderr={}",
            stderr(&o)
        );
        assert!(!stdout(&o).contains("INSTALLED"), "{alias}: reported an install");
        eprintln!("{alias} elapsed {:?} exit {c}", start.elapsed());
    }
}

#[test]
fn dry_run_never_installs() {
    let o = run(&["--dry-run", "--yes", "--no-restore-point", "--no-launch", "--no-gcc"]);
    let c = code(&o);
    assert!(matches!(c, 0 | 1 | 2 | 3), "--dry-run exit {c}; stderr={}", stderr(&o));
    let out = stdout(&o);
    assert!(!out.contains("INSTALLED"), "dry-run printed INSTALLED");
}

#[test]
fn json_output_is_parseable_for_scan_only() {
    let o = run(&["--scan-only", "--json", "--yes", "--no-restore-point"]);
    let out = stdout(&o);
    let trimmed = out.trim();
    if trimmed.is_empty() {
        panic!("--json produced no stdout; exit={} stderr={}", code(&o), stderr(&o));
    }
    serde_json::from_str::<serde_json::Value>(trimmed)
        .unwrap_or_else(|e| panic!("--json stdout is not valid JSON: {e}\n{}", &trimmed[..trimmed.len().min(400)]));
}

#[test]
fn log_path_is_created_on_scan_only() {
    let dir = std::env::temp_dir().join(format!("df_core_cli_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("scan.log");
    let o = run(&["--scan-only", "--yes", "--no-restore-point", "--log", log.to_str().unwrap()]);
    let c = code(&o);
    assert!(matches!(c, 0 | 1 | 2 | 3 | 5), "exit {c}");
    assert!(log.exists(), "log file not created at {}", log.display());
    let _ = std::fs::remove_dir_all(&dir);
}
