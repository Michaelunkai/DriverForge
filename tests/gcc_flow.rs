//! Binary-level GIGABYTE Control Center flow tests. Only --dry-run / --help / arg errors are used:
//! no install, no launch, no zip extraction. The crate is bin-only, so private gcc_* functions
//! are covered by their in-module unit tests, not here.

use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_DriverForge")); c.env("__COMPAT_LAYER", "RunAsInvoker"); c
        .args(args)
        .output()
        .expect("spawn DriverForge binary")
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn code(o: &Output) -> i32 {
    o.status.code().unwrap_or(-1)
}

#[test]
fn help_exits_zero_and_lists_gcc_switches() {
    let o = run(&["--help"]);
    let t = text(&o);
    assert_eq!(code(&o), 0, "{t}");
    assert!(t.contains("--only"), "{t}");
    assert!(t.contains("--no-gcc"), "{t}");
    assert!(t.contains("--no-launch"), "{t}");
}

#[test]
fn unknown_flag_is_argument_error_not_panic() {
    let o = run(&["--definitely-not-a-flag"]);
    let t = text(&o);
    assert_eq!(code(&o), 64, "{t}");
    assert!(!t.contains("panicked"), "{t}");
}

/// Runs the binary with piped stdout/stderr and records each line with its arrival time.
/// Fails if the process is silent for more than `max_gap` while still running.
fn run_streaming(args: &[&str], max_gap: std::time::Duration) -> (i32, Vec<String>) {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    use std::sync::mpsc;
    use std::thread;

    let mut child = Command::new(env!("CARGO_BIN_EXE_DriverForge")).env("__COMPAT_LAYER", "RunAsInvoker")
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn DriverForge binary");
    let (tx, rx) = mpsc::channel::<String>();
    for pipe in [
        child.stdout.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
        child.stderr.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
    ]
    .into_iter()
    .flatten()
    {
        let tx = tx.clone();
        thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
    }
    drop(tx);
    let mut lines = Vec::new();
    let started = std::time::Instant::now();
    loop {
        match rx.recv_timeout(max_gap) {
            Ok(line) => lines.push(line),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("silent for more than {:?} after {:?}; lines so far: {:?}", max_gap, started.elapsed(), lines);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let status = child.wait().expect("wait DriverForge");
    (status.code().unwrap_or(-1), lines)
}

#[test]
#[ignore = "hits online GCC/vendor checks; run with --ignored"]
fn gigabyte_dry_run_streams_numbered_phases_without_silence() {
    let (c, lines) = run_streaming(
        &["--only", "gigabyte", "--dry-run", "--no-launch"],
        std::time::Duration::from_secs(10),
    );
    assert!(matches!(c, 0 | 1 | 2 | 3 | 5), "unexpected exit {c}: {lines:?}");
    let headers: Vec<&String> = lines.iter().filter(|l| l.trim_start().starts_with('[')).collect();
    assert!(!headers.is_empty(), "no numbered phase headers: {lines:?}");
    assert!(headers.iter().any(|l| l.contains("/5] ")), "no [n/5] phase header: {lines:?}");
}

#[test]
fn gigabyte_dry_run_never_installs_or_launches() {
    let o = run(&["--only", "gigabyte", "--dry-run", "--no-launch"]);
    let t = text(&o);
    assert!(!t.contains("panicked"), "panic in dry-run:\n{t}");
    let c = code(&o);
    assert!(matches!(c, 0 | 1 | 2 | 3 | 5), "unexpected exit {c}:\n{t}");
    assert!(!t.to_ascii_lowercase().contains("installed gigabyte control center"), "dry-run claimed install:\n{t}");
    assert!(!t.contains("launched GIGABYTE"), "dry-run claimed launch:\n{t}");
}

#[test]
fn gigabyte_dry_run_is_idempotent_exit_code() {
    let a = run(&["--only", "gigabyte", "--dry-run", "--no-launch"]);
    let b = run(&["--only", "gigabyte", "--dry-run", "--no-launch"]);
    assert_eq!(code(&a), code(&b), "dry-run exit code not stable across runs");
}

#[test]
#[ignore = "full scan incl. Windows Update sweep, ~3 min; run with --ignored"]
fn no_gcc_flag_skips_gigabyte_flow() {
    let o = run(&["--dry-run", "--no-gcc", "--no-launch"]);
    let t = text(&o);
    assert!(!t.contains("panicked"), "{t}");
    assert!(!t.contains("GIGABYTE Control Center"), "--no-gcc still mentions GCC:\n{t}");
}
