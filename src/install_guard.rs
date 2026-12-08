//! Run-with-timeout, reboot-pending detection, restore point, rollback helpers for installs.
#![allow(dead_code)]

use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(100);

/// Known-good switch sets for AMD/InstallShield installers (lowercase). Anything else is refused.
const AMD_CHIPSET_SETS: &[&[&str]] = &[&["-install"]];
const AMD_ADRENALIN_SETS: &[&[&str]] = &[&["-install", "-output", "screen"], &["-install", "-driveronly", "-output", "screen"]];
const AMD_RYZENMASTER_SETS: &[&[&str]] = &[&["/s"], &["/s", "/v/qn", "/v/norestart"]];

/// Pure: which AMD installer family an exe path is, if any.
pub fn amd_family(exe: &str) -> Option<&'static [&'static [&'static str]]> {
    let n = exe.rsplit(['\\', '/']).next().unwrap_or(exe).to_ascii_lowercase();
    if n.contains("ryzen") && n.contains("master") { Some(AMD_RYZENMASTER_SETS) }
    else if n.contains("atisetup") || n.contains("adrenalin") || n.starts_with("amd-software") || n.starts_with("amd_software") { Some(AMD_ADRENALIN_SETS) }
    else if n.contains("amd") && n.contains("chipset") { Some(AMD_CHIPSET_SETS) }
    else { None }
}

/// Refuses to launch an AMD/InstallShield exe with any switch set not on the allowlist (e.g. /extract_all).
pub fn check_amd_switches(exe: &str, args: &[String]) -> Result<(), String> {
    let Some(sets) = amd_family(exe) else { return Ok(()) };
    let got: Vec<String> = args.iter().map(|a| a.to_ascii_lowercase()).collect();
    if sets.iter().any(|s| s.len() == got.len() && s.iter().zip(&got).all(|(a, b)| a == b)) {
        Ok(())
    } else {
        Err(format!("refusing to launch {exe} with unsupported switches {args:?}: not on the AMD allowlist"))
    }
}

/// Runs `exe` with `args` (no shell), waits at most `secs` seconds and returns its exit code.
/// On timeout the whole process tree rooted at the child is killed (`taskkill /T /F`),
/// then the child itself is killed as a fallback, and an Err is returned.
/// Output streams are discarded so a chatty installer cannot block on a full pipe.
pub fn run_with_timeout(exe: &str, args: &[String], secs: u64) -> Result<i32, String> {
    run_with_heartbeat(exe, args, secs, None, |_| {})
}

/// Same as `run_with_timeout`, but calls `tick(elapsed)` about every `every` while the child runs
/// (`None` = never), so a silent installer wait can print a heartbeat line.
pub fn run_with_heartbeat(
    exe: &str,
    args: &[String],
    secs: u64,
    every: Option<Duration>,
    mut tick: impl FnMut(Duration),
) -> Result<i32, String> {
    if exe.trim().is_empty() {
        return Err("empty executable path".into());
    }
    check_amd_switches(exe, args)?;
    crate::preflight::preflight_paths(exe, args)?;
    let mut child = Command::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("failed to start {exe}: {e}"))?;

    let start = Instant::now();
    let deadline = start + Duration::from_secs(secs);
    let mut next_tick = every.map(|d| start + d);
    let mut last_sweep = Instant::now();
    loop {
        if let (Some(at), Some(d)) = (next_tick, every) {
            if Instant::now() >= at {
                tick(start.elapsed());
                next_tick = Some(Instant::now() + d);
            }
        }
        if last_sweep.elapsed() >= Duration::from_millis(500) {
            crate::dialog_guard::sweep_and_close(exe);
            last_sweep = Instant::now();
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                // A process killed by signal/ntstatus has no code; report it as failure.
                return status
                    .code()
                    .ok_or_else(|| format!("{exe} terminated without an exit code"));
            }
            Ok(None) => {}
            Err(e) => {
                kill_tree(child.id());
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("failed waiting for {exe}: {e}"));
            }
        }
        if Instant::now() >= deadline {
            kill_tree(child.id());
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{exe} timed out after {secs}s; process tree killed"));
        }
        thread::sleep(POLL);
    }
}

/// Kills `pid` and all of its descendants via the system `taskkill` tool.
/// Failure is ignored here: the caller kills the direct child as a fallback.
fn kill_tree(pid: u32) {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let _ = Command::new(format!("{root}\\System32\\taskkill.exe"))
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Image names of AMD installer leftovers that a failed run can leave behind (exact names only;
/// generic setup.exe / msiexec.exe are never touched).
pub const STRAY_IMAGES: [&str; 5] = [
    "AMD_Chipset_Drivers.exe",
    "ATISetup.exe",
    "AMDSoftwareInstaller.exe",
    "InstallManagerApp.exe",
    "AMDSplashScreen.exe",
];

/// Pure: parse `tasklist /FO CSV /NH` output into (image, pid) pairs.
pub fn parse_tasklist_csv(text: &str) -> Vec<(String, u32)> {
    let mut v = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split("\",\"").collect();
        if f.len() < 2 {
            continue;
        }
        let name = f[0].trim_start_matches('"').to_string();
        if let Ok(pid) = f[1].trim_matches('"').trim().parse::<u32>() {
            v.push((name, pid));
        }
    }
    v
}

/// Pure: the stray installer processes among `procs`, never `own_pid`.
pub fn pick_strays(procs: &[(String, u32)], own_pid: u32) -> Vec<(String, u32)> {
    procs
        .iter()
        .filter(|(n, p)| *p != own_pid && STRAY_IMAGES.iter().any(|s| s.eq_ignore_ascii_case(n)))
        .cloned()
        .collect()
}

fn list_strays() -> Vec<(String, u32)> {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let out = Command::new(format!("{root}\\System32\\tasklist.exe"))
        .args(["/FO", "CSV", "/NH"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    match out {
        Ok(o) => pick_strays(&parse_tasklist_csv(&String::from_utf8_lossy(&o.stdout)), std::process::id()),
        Err(_) => Vec::new(),
    }
}

/// Kills every stray AMD installer process (whole tree), returns (killed, still_left).
pub fn kill_stray_installers() -> (usize, usize) {
    let first = list_strays();
    for (_, pid) in &first {
        kill_tree(*pid);
    }
    if !first.is_empty() {
        thread::sleep(Duration::from_millis(700));
    }
    (first.len(), list_strays().len())
}

/// Kills strays and logs the box-68 line. `when` = "before install" / "after run".
pub fn kill_strays_logged(when: &str) -> (usize, usize) {
    let (n, left) = kill_stray_installers();
    if left == 0 {
        crate::log::info(&format!("stray installers killed: {n}, none left {when}"));
    } else {
        crate::log::warn(&format!("stray installers killed: {n}, {left} still left {when}"));
    }
    (n, left)
}

/// PendingFileRenameOperations is a list of (source, destination) pairs. A pair with an empty
/// destination is a delete-at-boot; leftover installer temp files (...\Temp\INS_*.TMP) are harmless
/// and must not count as a pending restart. Anything else (renames, deletes elsewhere) does.
pub fn rename_entries_need_reboot(entries: &[String]) -> bool {
    // REG_MULTI_SZ cannot hold the empty "delete" destination reliably (readers drop it), so pairs
    // can misalign. Judge every non-empty path on its own instead of by pair position.
    entries.iter().any(|e| entry_blocks_drivers(e))
}

/// A single PendingFileRenameOperations path that really could hold back a driver install.
/// Ignored: per-user Temp leftovers, the Windows crash-dump placeholder C:\DedicatedDump.sys
/// (re-created by Windows every boot, never a driver), and anything outside Windows/driver/program paths.
pub fn entry_blocks_drivers(raw: &str) -> bool {
    let p = raw.trim().trim_start_matches('!').trim_start_matches("*1").to_ascii_lowercase();
    if p.is_empty() {
        return false;
    }
    if p.contains("\\temp\\") || p.contains("\\appdata\\local\\") || p.ends_with("\\dedicateddump.sys") || p.ends_with(".node")
        || p.contains("\\google\\chrome\\") || p.contains("\\microsoft\\edge\\") || p.contains("\\mozilla firefox\\") {
        return false;
    }
    // Windows Installer queues its own stale cached package (C:\Windows\Installer\xxxx.msi/.msp) for deletion
    // after a repair/reinstall; that delete never holds back a driver install.
    if p.contains("\\windows\\installer\\") && (p.ends_with(".msi") || p.ends_with(".msp")) {
        return false;
    }
    // Queued data/log files (installer bootstrappers, caches) never hold back a driver install;
    // only binaries (.sys/.dll/.exe/.cat/.inf ...) can.
    const DATA_EXT: [&str; 9] = [".json", ".log", ".txt", ".xml", ".tmp", ".etl", ".dat.old", ".ini", ".bak"];
    if DATA_EXT.iter().any(|e| p.ends_with(e)) || p.contains("\\visualstudio\\packages\\") {
        return false;
    }
    p.contains("\\windows\\") || p.contains("\\driverstore\\") || p.contains("\\program files") || p.contains("\\programdata\\")
}

/// Pure decision: pending only from a real signal (CBS RebootPending, WU RebootRequired, or a
/// PendingFileRenameOperations entry that really blocks drivers). Nothing else counts.
pub fn pending_from_signals(cbs: bool, wu: bool, renames: &[String]) -> bool {
    cbs || wu || rename_entries_need_reboot(renames)
}

/// True when Windows has a pending reboot: pending file renames, CBS RebootPending,
/// or Windows Update RebootRequired.
pub fn reboot_pending() -> bool {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;

    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let mut renames: Vec<String> = Vec::new();
    if let Ok(sm) = hklm.open_subkey("SYSTEM\\CurrentControlSet\\Control\\Session Manager") {
        for value in ["PendingFileRenameOperations", "PendingFileRenameOperations2"] {
            if let Ok(entries) = sm.get_value::<Vec<String>, _>(value) {
                renames.extend(entries);
            }
        }
    }
    let cbs = hklm.open_subkey("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Component Based Servicing\\RebootPending").is_ok();
    let wu = hklm.open_subkey("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\WindowsUpdate\\Auto Update\\RebootRequired").is_ok();
    pending_from_signals(cbs, wu, &renames)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amd_switch_allowlist() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(check_amd_switches(r"C:\x\AMD_Chipset_Software.exe", &v(&["-install"])).is_ok());
        assert!(check_amd_switches(r"C:\AMD\Bin64\ATISetup.exe", &v(&["-INSTALL", "-OUTPUT", "SCREEN"])).is_ok());
        assert!(check_amd_switches(r"C:\x\AMD-Ryzen-Master.exe", &v(&["/S"])).is_ok());
        assert!(check_amd_switches(r"C:\x\AMD_Chipset_Drivers.exe", &v(&["/extract_all"])).is_err());
        assert!(check_amd_switches(r"C:\x\AMD_Chipset_Software.exe", &v(&["/S"])).is_err());
        assert!(check_amd_switches(r"C:\AMD\ATISetup.exe", &v(&["-foo"])).is_err());
        assert!(check_amd_switches(r"C:\x\AMD-Ryzen-Master.exe", &v(&["/extract_all"])).is_err());
        assert!(check_amd_switches(r"C:\x\other.exe", &v(&["/extract_all"])).is_ok());
    }

    #[test]
    fn signal_none_is_not_pending() {
        assert!(!pending_from_signals(false, false, &[]));
        assert!(!pending_from_signals(false, false, &["\\??\\C:\\Users\\a\\AppData\\Local\\Temp\\INS_1.TMP".to_string()]));
    }
    #[test]
    fn signal_cbs_reboot_pending_alone() {
        assert!(pending_from_signals(true, false, &[]));
    }
    #[test]
    fn signal_wu_reboot_required_alone() {
        assert!(pending_from_signals(false, true, &[]));
    }
    #[test]
    fn signal_pending_file_rename_alone() {
        assert!(pending_from_signals(false, false, &[r"\??\C:\Windows\System32\drivers\x.sys".to_string()]));
    }
    use std::time::Instant;

    fn cmd(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn stale_installer_msi_delete_does_not_need_reboot() {
        let e: Vec<String> = [r"*1\??\C:\Windows\Installer\f682c.msi", ""].iter().map(|s| s.to_string()).collect();
        assert!(!rename_entries_need_reboot(&e));
        assert!(rename_entries_need_reboot(&[r"\??\C:\Windows\System32\drivers\x.sys".to_string()]));
    }

    #[test]
    fn temp_file_deletes_do_not_need_reboot() {
        let e: Vec<String> = ["*1\\??\\C:\\Temp\\INS_65e8fc.TMP", "", "*1\\??\\C:\\Temp\\INS_1e7a.TMP", ""]
            .iter().map(|s| s.to_string()).collect();
        assert!(!rename_entries_need_reboot(&e));
    }

    #[test]
    fn real_registry_sample_after_reboot_is_not_pending() {
        // Exact values read from this PC after a reboot: foreign temp .node files + DedicatedDump.sys.
        let e: Vec<String> = [
            "*1\\??\\C:\\Users\\Admin\\AppData\\Local\\Temp\\.feefafdfbb5ffffe-00000001.node", "",
            "\\??\\C:\\DedicatedDump.sys",
            "*1\\??\\C:\\Users\\Admin\\AppData\\Local\\Temp\\.feefafcbbff7f7fe-00000001.node", "",
        ].iter().map(|s| s.to_string()).collect();
        assert!(!rename_entries_need_reboot(&e));
    }

    #[test]
    fn reboot_asked_once_then_never_again_after_reboot() {
        let real: Vec<String> = [r#"\??\C:\Windows\a.dll.new"#, r#"\??\C:\Windows\a.dll"#].iter().map(|s| s.to_string()).collect();
        let stale: Vec<String> = [
            r#"*1\??\C:\Users\Admin\AppData\Local\Temp\.feefafdfbb5ffffe-00000001.node"#, "",
            r#"\??\C:\DedicatedDump.sys"#,
        ].iter().map(|s| s.to_string()).collect();
        assert!(rename_entries_need_reboot(&real));
        assert!(!rename_entries_need_reboot(&stale));
        let reason = vec![format!("pending file rename operations ({})", real[0])];
        let (f1, m1) = crate::reboot_marker::apply(None, &reason, 1000);
        assert_eq!(f1, reason);
        let (f2, _) = crate::reboot_marker::apply(Some(m1.clone()), &reason, 90000);
        assert!(f2.is_empty());
        let (f3, _) = crate::reboot_marker::apply(Some(m1), &[], 90000);
        assert!(f3.is_empty());
    }

    #[test]
    fn real_rename_or_system_delete_needs_reboot() {
        let r: Vec<String> = ["\\??\\C:\\Windows\\a.dll.new", "\\??\\C:\\Windows\\a.dll"].iter().map(|s| s.to_string()).collect();
        assert!(rename_entries_need_reboot(&r));
        let d: Vec<String> = ["\\??\\C:\\Windows\\System32\\x.sys", ""].iter().map(|s| s.to_string()).collect();
        assert!(rename_entries_need_reboot(&d));
    }

    #[test]
    fn data_file_deletes_do_not_need_reboot() {
        assert!(!entry_blocks_drivers("*1\\??\\C:\\ProgramData\\Microsoft\\VisualStudio\\Packages\\_bootstrapper\\vs_setup_bootstrapper_1.json"));
        assert!(!entry_blocks_drivers("\\??\\C:\\Program Files\\Vendor\\setup.log"));
        assert!(entry_blocks_drivers("\\??\\C:\\Program Files\\Vendor\\driver.sys"));
    }

    /// LIVE check on this PC (read-only): whatever Windows has queued, only real driver/system binaries may
    /// ask for a restart; data files (logs, json, tmp, pagefile) never do. Independent of whether a genuine
    /// restart is pending right now (e.g. right after a real driver install).
    #[test]
    #[cfg(windows)]
    fn live_registry_flags_only_driver_binaries() {
        use winreg::enums::HKEY_LOCAL_MACHINE;
        use winreg::RegKey;
        let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
        let sm = hklm.open_subkey("SYSTEM\\CurrentControlSet\\Control\\Session Manager").unwrap();
        for value in ["PendingFileRenameOperations", "PendingFileRenameOperations2"] {
            if let Ok(entries) = sm.get_value::<Vec<String>, _>(value) {
                let mut any = false;
                for e in &entries {
                    let blocks = entry_blocks_drivers(e);
                    println!("LIVE {value} entry: {e:?} blocks_drivers={blocks}");
                    if blocks {
                        any = true;
                        let l = e.to_ascii_lowercase();
                        assert!(
                            [".sys", ".dll", ".exe", ".cat", ".inf", ".mui", ".ocx", ".ax", ".drv", ".cpl", ".efi", ".bin", ".msi", ".msp"].iter().any(|x| l.ends_with(x)),
                            "data-file entry would wrongly ask for a restart: {e}"
                        );
                    }
                }
                assert_eq!(rename_entries_need_reboot(&entries), any, "{value}: restart verdict must match its driver entries");
            }
        }
    }

    #[test]
    fn browser_component_rename_does_not_block_drivers() {
        assert!(!entry_blocks_drivers("*1\\??\\C:\\Program Files\\Google\\Chrome\\Application\\x\\1.0\\a.dll"));
    }

    #[test]
    fn returns_exit_code_of_quick_process() {
        let code = run_with_timeout("cmd.exe", &cmd(&["/C", "exit 3"]), 30).unwrap();
        assert_eq!(code, 3);
    }

    #[test]
    fn returns_zero_for_success() {
        assert_eq!(run_with_timeout("cmd.exe", &cmd(&["/C", "exit 0"]), 30).unwrap(), 0);
    }

    #[test]
    fn times_out_and_kills_long_process() {
        let start = Instant::now();
        // ping -n 60 runs about a minute; the 1 s timeout must fire first.
        let err = run_with_timeout("ping.exe", &cmd(&["-n", "60", "127.0.0.1"]), 1).unwrap_err();
        assert!(err.contains("timed out after 1s"), "{err}");
        assert!(start.elapsed() < Duration::from_secs(15), "took {:?}", start.elapsed());
    }

    #[test]
    fn timeout_kills_child_tree() {
        // cmd.exe spawns a long ping as a grandchild; the tree kill must end both.
        let start = Instant::now();
        let err = run_with_timeout(
            "cmd.exe",
            &cmd(&["/C", "ping -n 60 127.0.0.1 >nul"]),
            1,
        )
        .unwrap_err();
        assert!(err.contains("timed out"), "{err}");
        assert!(start.elapsed() < Duration::from_secs(15));
    }

    #[test]
    fn heartbeat_ticks_during_long_wait() {
        let mut ticks = 0u32;
        let r = run_with_heartbeat(
            "ping.exe",
            &cmd(&["-n", "4", "127.0.0.1"]),
            30,
            Some(Duration::from_millis(500)),
            |_| ticks += 1,
        );
        assert_eq!(r.unwrap(), 0);
        assert!(ticks >= 2, "ticks={ticks}");
    }

    #[test]
    fn missing_executable_is_error() {
        let err = run_with_timeout("Z:\\no\\such\\tool.exe", &[], 5).unwrap_err();
        assert!((err.contains("failed to start") || err.contains("EXE_MISSING")), "{err}");
    }

    #[test]
    fn empty_executable_is_error() {
        assert!(run_with_timeout("  ", &[], 5).is_err());
    }

    #[test]
    fn reboot_pending_does_not_panic() {
        let _ = reboot_pending();
    }

    #[test]
    fn stray_pick_matches_amd_images_only_and_skips_own_pid() {
        let csv = "\"AMD_Chipset_Drivers.exe\",\"4242\",\"Console\",\"1\",\"9,000 K\"\r\n\"setup.exe\",\"5\",\"Console\",\"1\",\"1 K\"\r\n\"atisetup.exe\",\"77\",\"Console\",\"1\",\"1 K\"\r\n";
        let procs = parse_tasklist_csv(csv);
        assert_eq!(procs.len(), 3);
        let s = pick_strays(&procs, 77);
        assert_eq!(s, vec![("AMD_Chipset_Drivers.exe".to_string(), 4242)]);
        assert_eq!(pick_strays(&procs, 1).len(), 2);
    }

    /// LIVE: a copy of ping.exe named AMD_Chipset_Drivers.exe is killed and none is left.
    #[test]
    #[cfg(windows)]
    fn live_stray_installer_is_killed_and_none_left() {
        // A real AMD installer of a concurrent DriverForge run must never be killed by this test.
        if !list_strays().is_empty() {
            eprintln!("skip: a real AMD installer is running on this PC");
            return;
        }
        let dir = std::env::temp_dir().join("df_stray_test");
        let _ = std::fs::create_dir_all(&dir);
        let fake = dir.join("AMD_Chipset_Drivers.exe");
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        std::fs::copy(format!("{root}\\System32\\PING.EXE"), &fake).unwrap();
        let mut child = Command::new(&fake)
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        thread::sleep(Duration::from_millis(500));
        let (n, left) = kill_stray_installers();
        // another parallel test may have killed it first: then n can be 0 but the child is gone
        let gone = child.try_wait().map(|s| s.is_some()).unwrap_or(false);
        let _ = child.kill();
        let _ = child.wait();
        assert!(n >= 1 || gone, "killed={n} gone={gone}");
        assert_eq!(left, 0);
        assert_eq!(kill_stray_installers(), (0, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
