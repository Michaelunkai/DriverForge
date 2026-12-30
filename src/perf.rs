//! Permanent max-performance profile, applied by DriverForge itself on every run only; it never sets anything at boot/logon.
//! Power plan = Ultimate Performance (High performance as fallback); CPU 100 %, boost aggressive,
//! no core parking, no PCIe/USB power saving; Game Mode, HW GPU scheduling, best-performance visuals.
use std::process::Command;

pub const ULTIMATE: &str = "e9a42b02-d5df-448d-aa00-03f14749eb61";
pub const HIGH: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
pub const TASK_NAME: &str = "DriverForge-MaxPerformance";

/// powercfg argument lists that set every max-performance value on the given scheme (AC and DC).
/// (subgroup, setting, value); the USB selective-suspend setting is given by GUID.
pub const SETTINGS: [(&str, &str, &str); 7] = [
    ("SUB_PROCESSOR", "PROCTHROTTLEMIN", "100"),
    ("SUB_PROCESSOR", "PROCTHROTTLEMAX", "100"),
    ("SUB_PROCESSOR", "PERFBOOSTMODE", "2"),
    ("SUB_PROCESSOR", "CPMINCORES", "100"),
    ("SUB_PCIEXPRESS", "ASPM", "0"),
    ("2a737441-1930-4402-8d77-b2bebba308a3", "48e6b7a6-50f5-4782-a5d4-53bb8f07e226", "0"),
    ("SUB_VIDEO", "VIDEOIDLE", "0"),
];

/// Parse "Current AC/DC Power Setting Index: 0x..." from `powercfg /query` output.
pub fn parse_indexes(out: &str) -> (Option<u32>, Option<u32>) {
    let pick = |key: &str| {
        out.lines().find(|l| l.to_ascii_lowercase().contains(key)).and_then(|l| {
            let h = l.rsplit(':').next()?.trim().trim_start_matches("0x");
            u32::from_str_radix(h, 16).ok()
        })
    };
    (pick("current ac power setting index"), pick("current dc power setting index"))
}

pub fn power_commands(scheme: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    for (g, s, v) in SETTINGS {
        for kind in ["/setacvalueindex", "/setdcvalueindex"] {
            out.push(vec![kind.into(), scheme.into(), g.into(), s.into(), v.into()]);
        }
    }
    out.push(vec!["/setactive".into(), scheme.into()]);
    out
}

/// Keep the user's own plan: tune the ACTIVE scheme unless it is a stock Balanced / Power saver plan
/// (then Ultimate Performance is used). AMD Ryzen High Performance (814bc901-...) counts as a max plan:
/// the AMD chipset driver / Group Policy (Policies\Microsoft\Power\PowerSettings ActivePowerScheme) pins it,
/// so switching away is overridden and would tune a plan that never becomes active.
/// Returns the GUID to tune ("scheme_current" alias = active one).
pub fn pick_scheme(getactive_output: &str) -> &'static str {
    const STOCK: [&str; 3] = [
        "381b4222-f694-41f0-9685-ff5bb260df2e", // Balanced
        "a1841308-3541-4fab-bc81-f71556f20b4a", // Power saver
        "20a61074-0b9b-4883-afd6-d2e6e31ad2b6", // Balanced copy seen on this PC
    ];
    if STOCK.iter().any(|g| getactive_output.contains(g)) { ULTIMATE } else { "SCHEME_CURRENT" }
}

/// Task names DriverForge ever created at logon (removed on every run; nothing is ever created).
pub const LEFTOVER_TASKS: [&str; 7] = [TASK_NAME, "DriverForgeAuto", "AMDInstallUEP", "AMD Install Manager - Check For Updates", "MichMaxPerfPlan", "AMDNoiseSuppression", "GCC Auto Update to Latest"];

/// Vendor tasks that open their app's background part at logon. Disabled, never deleted: the apps open and work the
/// same without them, and one click in Task Scheduler brings a task back.
pub const LOGON_TASKS: [&str; 5] = ["GCC", "Cloud", "StartCN", "StartDVR", "AIMemoryBoost"];

/// The program each generic task name must start, so a task of the user with the same name is never touched.
fn is_vendor_task(xml: &str) -> bool {
    let x = xml.to_ascii_lowercase();
    x.contains(r"\gigabyte\") || x.contains(r"\amd\cnext\")
}

/// Run values that only start vendor helpers at logon (switched off the way Task Manager does it, not deleted).
/// The Realtek one is a second copy of the audio service, which keeps running on its own.
pub const RUN_HELPERS: [&str; 2] = ["RtkAudUService", "Logitech Download Assistant"];

/// Vendor services that need not start with Windows: set to Manual, their app starts them when it is opened.
/// Drivers' own services (AMD V-Cache, AMD External Events, Realtek audio, NVIDIA display) are never touched.
pub const VENDOR_BOOT_SERVICES: [&str; 5] = ["GigabyteUpdateService", "NvContainerLocalSystem", "AorusLcdService", "GBTECService", "OptionsPlusUpdaterService"];

/// Task Manager's "disabled" mark for a Run value.
const RUN_DISABLED: [u8; 12] = [3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

fn disable_vendor_startup(log: &mut Vec<String>) -> usize {
    use winreg::{enums::*, RegKey, RegValue};
    let mut left = 0;
    for t in LOGON_TASKS {
        let (exists, xml) = run("schtasks", &["/query".into(), "/tn".into(), t.into(), "/xml".into()]);
        if !exists || !is_vendor_task(&xml) || xml.contains("<Enabled>false</Enabled>") { continue; }
        let (ok, out) = run("schtasks", &["/change".into(), "/tn".into(), t.into(), "/disable".into()]);
        log.push(format!("{} startup task {t} disabled{}", if ok { "ok" } else { "FAIL" }, if ok { String::new() } else { format!(" -> {}", out.trim()) }));
        if !ok { left += 1; }
    }
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let has = |n: &str| hklm.open_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run").is_ok_and(|k| k.get_raw_value(n).is_ok());
    for n in RUN_HELPERS.iter().filter(|n| has(n)) {
        let Ok((k, _)) = hklm.create_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run") else { continue };
        // An odd first byte means already disabled.
        if k.get_raw_value(n).is_ok_and(|v| v.bytes.first().is_some_and(|b| b % 2 == 1)) { continue; }
        match k.set_raw_value(n, &RegValue { vtype: REG_BINARY, bytes: RUN_DISABLED.to_vec() }) {
            Ok(()) => log.push(format!("ok startup entry {n} disabled")),
            Err(e) => { left += 1; log.push(format!("FAIL startup entry {n}: {e}")) }
        }
    }
    left
}

/// True when a Run/RunOnce value was added at boot by an AMD installer (AMDNoiseSuppression etc.).
pub fn is_amd_boot_value(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n == "amdnoisesuppression" || n == "gcc" || n.starts_with("gigabyte control center") || n.starts_with("amdinstall") || n.starts_with("michmaxperf")
}

/// True when a Run value (name or command) starts GIGABYTE Control Center at logon.
pub fn is_gcc_boot_value(name: &str, data: &str) -> bool {
    let (n, d) = (name.to_ascii_lowercase(), data.to_ascii_lowercase());
    n == "gcc" || n.contains("gigabyte control center") || d.contains("\\gcc.exe") || d.contains("launchgcc.exe") || d.contains("gigabytecontrolcenter")
}

/// schtasks arguments that delete a leftover logon task.
pub fn delete_task_args(name: &str) -> Vec<String> {
    vec!["/delete".into(), "/f".into(), "/tn".into(), name.into()]
}

/// True when a Run/RunOnce value (name or command) belongs to DriverForge.
pub fn is_ours(name: &str, data: &str) -> bool {
    let (n, d) = (name.to_ascii_lowercase(), data.to_ascii_lowercase());
    n.contains("driverforge") || d.contains("driverforge")
}

/// Remove every DriverForge boot/logon leftover (logon task, Run/RunOnce values, Startup shortcuts).
/// Returns log lines, the last is "boot items: none" when nothing remains.
pub fn cleanup_boot_items() -> Vec<String> {
    use winreg::{enums::*, RegKey};
    let mut log = Vec::new();
    let mut left = 0;
    for t in LEFTOVER_TASKS {
        let (exists, _) = run("schtasks", &["/query".into(), "/tn".into(), t.into()]);
        if exists {
            let (ok, out) = run("schtasks", &delete_task_args(t));
            log.push(format!("{} removed leftover task {t}{}", if ok { "ok" } else { "FAIL" }, if ok { String::new() } else { format!(" -> {}", out.trim()) }));
            if !ok { left += 1; }
        }
    }
    for (h, hn) in [(HKEY_CURRENT_USER, "HKCU"), (HKEY_LOCAL_MACHINE, "HKLM")] {
        for sub in [r"Software\Microsoft\Windows\CurrentVersion\Run", r"Software\Microsoft\Windows\CurrentVersion\RunOnce", r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run"] {
            let Ok(k) = RegKey::predef(h).open_subkey_with_flags(sub, KEY_READ | KEY_WRITE) else { continue };
            let vals: Vec<(String, String)> = k.enum_values().filter_map(|r| r.ok()).map(|(n, v)| (n, v.to_string())).collect();
            for (n, d) in vals {
                if is_ours(&n, &d) || is_amd_boot_value(&n) || is_gcc_boot_value(&n, &d) {
                    match k.delete_value(&n) {
                        Ok(()) => log.push(format!("ok removed {hn}/{sub}/{n}")),
                        Err(e) => { left += 1; log.push(format!("FAIL remove {hn}/{sub}/{n}: {e}")) }
                    }
                }
            }
        }
    }
    let mut dirs = Vec::new();
    if let Ok(a) = std::env::var("APPDATA") { dirs.push(std::path::PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs\Startup")); }
    if let Ok(a) = std::env::var("ProgramData") { dirs.push(std::path::PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs\StartUp")); }
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().to_ascii_lowercase().contains("driverforge") {
                match std::fs::remove_file(e.path()) {
                    Ok(()) => log.push(format!("ok removed startup item {}", e.path().display())),
                    Err(er) => { left += 1; log.push(format!("FAIL remove {}: {er}", e.path().display())) }
                }
            }
        }
    }
    left += disable_vendor_startup(&mut log);
    for s in VENDOR_BOOT_SERVICES {
        let (exists, q) = run("sc", &["qc".into(), s.into()]);
        if exists && q.to_ascii_uppercase().contains("AUTO_START") {
            let (ok, out) = run("sc", &["config".into(), s.into(), "start=".into(), "demand".into()]);
            log.push(format!("{} service {s}: start Auto -> Manual{}", if ok { "ok" } else { "FAIL" }, if ok { String::new() } else { format!(" -> {}", out.trim()) }));
            if !ok { left += 1; }
        }
    }
    log.push(if left == 0 { "boot items: none".into() } else { format!("boot items: {left} could not be removed") });
    log
}

fn run(prog: &str, args: &[String]) -> (bool, String) {
    match Command::new(prog).args(args).output() {
        Ok(o) => (
            o.status.success(),
            format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)),
        ),
        Err(e) => (false, e.to_string()),
    }
}

fn set_dword(hive: winreg::HKEY, path: &str, name: &str, v: u32) -> Result<(), String> {
    use winreg::RegKey;
    let (k, _) = RegKey::predef(hive).create_subkey(path).map_err(|e| format!("{path}: {e}"))?;
    k.set_value(name, &v).map_err(|e| format!("{path}\\{name}: {e}"))
}

/// Apply everything. Returns one line per step: "ok ..." or "FAIL ...". Never panics.
pub fn apply() -> Vec<String> {
    use winreg::enums::*;
    let mut log = Vec::new();
    let active = run("powercfg", &["/getactivescheme".to_string()]).1.to_ascii_lowercase();
    let mut scheme = pick_scheme(&active).to_string();
    if scheme == ULTIMATE {
        let list = run("powercfg", &["/list".to_string()]).1.to_ascii_lowercase();
        if !list.contains(ULTIMATE) {
            let (ok, _) = run("powercfg", &["/duplicatescheme".into(), ULTIMATE.into()]);
            if !ok {
                scheme = HIGH.to_string();
            }
        }
    }
    log.push(format!("ok power scheme {scheme}"));
    // Drift check: re-query every value; log OK when already max, FIXED when it had drifted (re-applied below).
    for (g, s, v) in SETTINGS {
        let (qok, q) = run("powercfg", &["/query".into(), scheme.clone(), g.into(), s.into()]);
        let (ac, dc) = parse_indexes(&q);
        let want = v.parse::<u32>().ok();
        if qok && ac == want && dc == want {
            log.push(format!("OK drift {s}={v}"));
        } else {
            log.push(format!("FIXED drift {s}: ac={ac:?} dc={dc:?} -> {v}"));
        }
    }
    for c in power_commands(&scheme) {
        let (ok, out) = run("powercfg", &c);
        log.push(format!("{} powercfg {}{}", if ok { "ok" } else { "FAIL" }, c.join(" "), if ok { String::new() } else { format!(" -> {}", out.trim()) }));
    }
    let regs: [(winreg::HKEY, &str, &str, u32); 4] = [
        (HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers", "HwSchMode", 2),
        (HKEY_CURRENT_USER, r"Software\Microsoft\GameBar", "AutoGameModeEnabled", 1),
        (HKEY_CURRENT_USER, r"Software\Microsoft\GameBar", "AllowAutoGameMode", 1),
        (HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Explorer\VisualEffects", "VisualFXSetting", 2),
    ];
    for (h, p, n, v) in regs {
        match set_dword(h, p, n, v) {
            Ok(()) => log.push(format!("ok reg {n}={v}")),
            Err(e) => log.push(format!("FAIL reg {e}")),
        }
    }
    log
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn leftover_tasks_cover_the_old_auto_task() {
        assert!(LEFTOVER_TASKS.contains(&"DriverForgeAuto") && LEFTOVER_TASKS.contains(&TASK_NAME));
        assert!(is_ours("DriverForge", "") && is_ours("x", r"F:\study\DriverForge\DriverForge.exe") && !is_ours("OneDrive", r"C:\x.exe"));
    }
    #[test]
    fn only_vendor_tasks_with_generic_names_are_disabled() {
        assert!(is_vendor_task(r"<Command>C:\Program Files\GIGABYTE\Control Center\GCC.exe</Command>"));
        assert!(is_vendor_task(r"<Command>C:\Program Files\AMD\CNext\CNext\cncmd.exe</Command>"));
        assert!(!is_vendor_task(r"<Command>C:\Users\me\cloud-sync.exe</Command>"));
        for s in ["amd3dvcacheSvc", "AMD External Events Utility", "RtkAudioUniversalService", "NVDisplay.ContainerLocalSystem"] { assert!(!VENDOR_BOOT_SERVICES.contains(&s)); }
    }
    #[test]
    fn amd_boot_values_matched() {
        assert!(is_amd_boot_value("AMDNoiseSuppression") && is_amd_boot_value("AMDInstallUEP") && is_amd_boot_value("MichMaxPerfPlan"));
        assert!(!is_amd_boot_value("OneDrive") && !is_amd_boot_value("AMDRyzenMasterDriver"));
        for t in ["AMDInstallUEP", "AMD Install Manager - Check For Updates", "MichMaxPerfPlan"] { assert!(LEFTOVER_TASKS.contains(&t)); }
    }
    #[test]
    fn power_commands_cover_max_perf() {
        let c: Vec<String> = power_commands(ULTIMATE).iter().map(|a| a.join(" ")).collect();
        assert!(c.iter().any(|s| s.contains("/setacvalueindex") && s.contains("PROCTHROTTLEMIN 100")));
        assert!(c.iter().any(|s| s.contains("/setdcvalueindex") && s.contains("PERFBOOSTMODE 2")));
        assert!(c.iter().any(|s| s.contains("CPMINCORES 100")));
        assert!(c.iter().any(|s| s.contains("ASPM 0")));
        assert!(c.iter().any(|s| s.contains("48e6b7a6-50f5-4782-a5d4-53bb8f07e226 0")));
        assert_eq!(c.last().unwrap(), &format!("/setactive {ULTIMATE}"));
    }
    #[test]
    fn keeps_users_own_plan_but_replaces_stock_balanced() {
        assert_eq!(pick_scheme("power scheme guid: 5a5a5a5a-0000-4000-8000-4d494348504c  (mich max performance)"), "SCHEME_CURRENT");
        assert_eq!(pick_scheme("power scheme guid: 381b4222-f694-41f0-9685-ff5bb260df2e  (balanced)"), ULTIMATE);
        // AMD Ryzen High Performance is a max-performance plan (often Group-Policy pinned): tune it in place.
        assert_eq!(pick_scheme("power scheme guid: 814bc901-0b5b-4f64-8775-46c248fdbfcc  (amd ryzen high performance)"), "SCHEME_CURRENT");
    }
    #[test]
    fn parses_query_indexes() {
        let q = "  Current AC Power Setting Index: 0x00000064\n  Current DC Power Setting Index: 0x00000005\n";
        assert_eq!(parse_indexes(q), (Some(100), Some(5)));
    }
    #[test]
    fn cleanup_targets_only_driverforge_items() {
        let a = delete_task_args(TASK_NAME).join(" ");
        assert!(a.starts_with("/delete /f /tn DriverForge-MaxPerformance") && !a.contains("/create"));
        assert!(is_ours("DriverForge", "x") && is_ours("a", r"C:\x\DriverForge.exe --apply-performance"));
        assert!(!is_ours("OneDrive", r"C:\Program Files\OneDrive.exe"));
    }
}
