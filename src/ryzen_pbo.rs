//! Ryzen Precision Boost Overdrive (PBO) Advanced step.
//! PBO is a firmware (AGESA/BIOS) setting: Windows has no supported API to write it, and Ryzen Master
//! has no command line. So the exe (1) detects a Ryzen CPU, (2) applies the OS side of max performance
//! (perf.rs: Ultimate plan, boost aggressive, no core parking), (3) confirms Ryzen Master is present to
//! read PBO back, and (4) writes + logs the exact one-time BIOS values. Once set in BIOS they persist.
use std::path::Path;

/// True for AMD Ryzen CPUs ("AMD Ryzen 9 9950X 16-Core Processor").
pub fn is_ryzen(cpu_name: &str) -> bool {
    let n = cpu_name.to_ascii_uppercase();
    n.contains("AMD") && n.contains("RYZEN")
}

/// (BIOS item, value) pairs for PBO Advanced at maximum performance on a GIGABYTE AM5 board.
pub const BIOS_SETTINGS: [(&str, &str); 5] = [
    ("Tweaker > Advanced CPU Settings > Precision Boost Overdrive", "Advanced"),
    ("PBO Limits", "Motherboard"),
    ("PBO Scalar", "Auto"),
    ("Curve Optimizer", "All Cores, Negative 15"),
    ("Max CPU Boost Clock Override", "+200MHz"),
];

pub fn bios_steps(cpu_name: &str) -> String {
    let mut s = format!("PBO Advanced for {}: set once in BIOS (persists across Windows, drivers, reboots)\n", cpu_name.trim());
    s.push_str("1. Restart, press DEL at the logo to enter BIOS.\n");
    for (i, (item, val)) in BIOS_SETTINGS.iter().enumerate() {
        s.push_str(&format!("{}. {} = {}\n", i + 2, item, val));
    }
    s.push_str(&format!("{}. F10, Save & Exit. Verify: AMD Ryzen Master > Precision Boost Overdrive shows Advanced.\n", BIOS_SETTINGS.len() + 2));
    s
}

/// Run the step: returns log lines. Skips cleanly on non-Ryzen CPUs. Writes the BIOS steps file.
pub fn run(cpu_name: &str, ryzen_master_present: bool, steps_file: &Path) -> Vec<String> {
    if !is_ryzen(cpu_name) {
        return vec![format!("skip PBO: CPU '{}' is not AMD Ryzen", cpu_name.trim())];
    }
    let mut out = vec![format!("ok PBO: Ryzen detected ({}); OS max-performance profile applied by perf step", cpu_name.trim())];
    out.push(if ryzen_master_present {
        "ok PBO: Ryzen Master present (shows PBO state)".into()
    } else {
        "WARN PBO: Ryzen Master absent; amd_ryzenmaster provider installs it".into()
    });
    match std::fs::write(steps_file, bios_steps(cpu_name)) {
        Ok(()) => out.push(format!("ok PBO: BIOS steps written to {}", steps_file.display())),
        Err(e) => out.push(format!("WARN PBO: could not write {}: {e}", steps_file.display())),
    }
    out.extend(bios_steps(cpu_name).lines().map(|l| format!("PBO-BIOS {l}")));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detects_ryzen_only() {
        assert!(is_ryzen("AMD Ryzen 9 9950X 16-Core Processor"));
        assert!(!is_ryzen("Intel(R) Core(TM) i9-14900K") && !is_ryzen(""));
    }
    #[test]
    fn steps_name_pbo_advanced_and_max_values() {
        let s = bios_steps("AMD Ryzen 9 9950X");
        for w in ["Precision Boost Overdrive = Advanced", "Motherboard", "Negative 15", "+200MHz", "F10"] { assert!(s.contains(w), "{w}"); }
    }
    #[test]
    fn run_skips_non_ryzen_and_writes_file_for_ryzen() {
        let f = std::env::temp_dir().join("df-pbo-test.txt");
        let _ = std::fs::remove_file(&f);
        assert!(run("Intel i9", true, &f)[0].starts_with("skip"));
        assert!(!f.exists());
        let l = run("AMD Ryzen 9 9950X", false, &f);
        assert!(l.iter().any(|x| x.starts_with("WARN PBO: Ryzen Master absent")));
        assert!(std::fs::read_to_string(&f).unwrap().contains("Advanced"));
        let _ = std::fs::remove_file(&f);
    }
}
