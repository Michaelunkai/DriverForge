//! Thread-safe logger: console + file. Never panics.
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

static SINK: OnceLock<Mutex<Option<File>>> = OnceLock::new();

fn sink() -> &'static Mutex<Option<File>> {
    SINK.get_or_init(|| Mutex::new(None))
}

/// Folder for every file DriverForge keeps between runs (logs, snapshots, markers, caches):
/// `<exe folder>\.state`. Never on C: when the exe is not on C: - DriverForge leaves nothing on C:.
pub fn state_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())).unwrap_or_else(std::env::temp_dir).join(".state")
}

/// Default log path: <exe folder>/.state/logs/run-<timestamp>.log
#[allow(dead_code)]
pub fn default_path() -> PathBuf {
    state_dir().join("logs")
        .join(format!("run-{}.log", chrono::Local::now().format("%Y%m%d-%H%M%S")))
}

fn is_reparse_point(p: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    std::fs::symlink_metadata(p)
        .map(|m| m.file_attributes() & 0x400 != 0)
        .unwrap_or(false)
}

/// Log size at which it is cut, and how much of its newest part stays.
const LOG_MAX: u64 = 2 * 1024 * 1024;
const LOG_KEEP: usize = 512 * 1024;

/// Keep the log from growing for ever: only its newest part stays (whole lines).
fn trim(path: &Path) {
    if std::fs::metadata(path).map(|m| m.len()).unwrap_or(0) <= LOG_MAX { return; }
    let Ok(all) = std::fs::read(path) else { return };
    let from = all.len().saturating_sub(LOG_KEEP);
    let from = all[from..].iter().position(|b| *b == b'\n').map_or(from, |i| from + i + 1);
    let _ = std::fs::write(path, &all[from..]);
}

/// Open (append) the log file, creating parent dirs. Failure is reported on the console only.
pub fn init(path: &Path) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
        // Refuse to log through a junction/symlink planted in the log dir or its parent.
        if dir.ancestors().take(2).any(is_reparse_point) {
            eprintln!("WARN log directory {} is a reparse point; file logging disabled", dir.display());
            return;
        }
    }
    trim(path);
    match OpenOptions::new().create(true).append(true).open(path) {
        Ok(f) => {
            let mut g = sink().lock().unwrap_or_else(|e| e.into_inner());
            *g = Some(f);
        }
        Err(e) => eprintln!("WARN cannot open log file {}: {e}", path.display()),
    }
}

fn write(level: &str, m: &str) {
    let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    let line = format!("{ts} {level:<5} {m}{SOURCE_TAG}");
    let mut g = sink().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(f) = g.as_mut() {
        let _ = writeln!(f, "{line}");
        let _ = f.flush();
    }
    // Console output goes to stderr only (stdout is reserved for the report/JSON),
    // under the same lock so lines never interleave; ignore broken pipes.
    if level == "INFO" {
        // file only: keep the console clean for the report
    } else {
        let _ = writeln!(std::io::stderr(), "{level} {m}");
    }
}

/// Live progress line: written to the file and to stderr immediately (no buffering), under one lock.
pub fn progress(m: &str) {
    let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    let line = format!("{ts} INFO  {m}{SOURCE_TAG}");
    let mut g = sink().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(f) = g.as_mut() {
        let _ = writeln!(f, "{line}");
        let _ = f.flush();
    }
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "{m}");
    let _ = err.flush();
}

/// Suffix the exe puts on every line it writes to the log file (audit proof of origin).
pub const SOURCE_TAG: &str = " source=exe";

/// Audit: every log line that mentions AMD must end with `source=exe`.
/// Returns the offending lines (empty = all AMD action lines were written by the exe).
#[allow(dead_code)]
pub fn audit_amd_lines(text: &str) -> Vec<String> {
    text.lines()
        .filter(|l| l.starts_with("20") && l.len() > 20 && l.as_bytes()[4] == b'-') // timestamped log lines only (console banner is not a log line)
        .filter(|l| l.to_ascii_lowercase().contains("amd"))
        .filter(|l| !l.trim_end().ends_with("source=exe"))
        .map(|l| l.to_string())
        .collect()
}

pub fn info(m: &str) { write("INFO", m); }
pub fn warn(m: &str) { write("WARN", m); }
pub fn err(m: &str) { write("ERR", m); }

#[cfg(test)]
mod tests {
    use super::*;

    /// The sink is process-global; tests that call `init` must not interleave.
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn writes_file_and_threads() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("df-log-test-{}", std::process::id()));
        let p = dir.join("nested").join("t.log");
        init(&p);
        let hs: Vec<_> = (0..8).map(|i| std::thread::spawn(move || {
            for j in 0..20 { info(&format!("t{i} m{j}")); }
        })).collect();
        for h in hs { h.join().unwrap(); }
        warn("w"); err("e");
        let s = std::fs::read_to_string(&p).unwrap();
        assert_eq!(s.lines().filter(|l| l.contains("INFO  t")).count(), 160);
        assert!(s.contains("WARN  w") && s.contains("ERR   e"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bad_path_no_panic() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        init(Path::new("Z:/nonexistent-\0/x.log"));
        info("still ok");
        warn("still ok warn");
        err("still ok err");
    }

    #[test]
    fn audit_amd_lines_flags_untagged() {
        let good = "2026-11-23 18:00:00 INFO  AMD chipset: installed 1 -> latest 2 source=exe\n\
                    2026-11-23 18:00:01 INFO  unrelated line source=exe\n";
        assert!(audit_amd_lines(good).is_empty());
        let bad = "2026-11-23 18:00:00 INFO  AMD chipset: install ok\n";
        assert_eq!(audit_amd_lines(bad).len(), 1);
    }

    #[test]
    fn exe_logger_tags_every_amd_action_line() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("df-audit-test-{}", std::process::id()));
        let p = dir.join("a.log");
        init(&p);
        info("AMD chipset: installing 8.09");
        warn("AMD GPU: skipped");
        progress("AMD Ryzen Master: installed 2.14");
        err("amd ppm plan failed");
        let s = std::fs::read_to_string(&p).unwrap();
        assert_eq!(s.lines().filter(|l| l.to_ascii_lowercase().contains("amd")).count(), 4);
        assert!(audit_amd_lines(&s).is_empty(), "untagged: {:?}", audit_amd_lines(&s));
        assert_eq!(s.lines().filter(|l| l.ends_with("source=exe")).count(), 4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Live audit of the log of a real exe run:
    /// DF_LIVE_LOG=C:\Temp\DriverForge.log cargo test --release live_log_amd_lines_source_exe -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_log_amd_lines_source_exe() {
        let p = std::env::var("DF_LIVE_LOG").unwrap_or_else(|_| "C:/Temp/DriverForge.log".into());
        let s = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {p}: {e}"));
        let amd = s.lines().filter(|l| l.to_ascii_lowercase().contains("amd")).count();
        assert!(amd > 0, "no AMD lines in {p}");
        let bad = audit_amd_lines(&s);
        assert!(bad.is_empty(), "{} AMD lines not source=exe, first: {:?}", bad.len(), bad.first());
        println!("AUDIT OK: {amd} AMD lines, all source=exe");
    }

    #[test]
    fn default_path_shape() {
        let p = default_path();
        assert!(p.to_string_lossy().contains("run-") && p.extension().unwrap() == "log");
    }
}
