//! Reboot-done marker: a reason we already asked about, that still shows after a reboot, is never asked again.
use std::path::PathBuf;

#[derive(Default, Debug, Clone, PartialEq)]
pub struct Marker {
    pub boot: i64,          // boot time (unix secs) of the last run
    pub asked: Vec<String>, // reasons flagged during boot `boot`
    pub done: Vec<String>,  // reasons that survived a reboot: suppressed
}

pub fn same_boot(a: i64, b: i64) -> bool { (a - b).abs() < 120 }

/// Returns (reasons to flag now, updated marker).
pub fn apply(prev: Option<Marker>, present: &[String], boot: i64) -> (Vec<String>, Marker) {
    let mut m = prev.unwrap_or_default();
    if m.boot != 0 && !same_boot(m.boot, boot) {
        // new boot: what we asked before and is still present was not cleared by rebooting -> done
        for a in std::mem::take(&mut m.asked) {
            if present.contains(&a) && !m.done.contains(&a) { m.done.push(a); }
        }
        m.done.retain(|d| present.contains(d));
    }
    m.boot = boot;
    let flag: Vec<String> = present.iter().filter(|r| !m.done.contains(r)).cloned().collect();
    for f in &flag { if !m.asked.contains(f) { m.asked.push(f.clone()); } }
    (flag, m)
}

pub fn boot_time() -> i64 {
    let up = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } / 1000;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    now as i64 - up as i64
}

fn path() -> PathBuf {
    crate::log::state_dir().join("reboot_marker.txt")
}

/// Packages that asked for a restart, remembered until the PC really restarts: a second run in the same Windows
/// session must not say "no reboot needed". Text form: `boot=<secs>` then one name per line.
pub fn merge_owed(prev: &str, new: &[String], boot: i64) -> Vec<String> {
    let mut l = prev.lines();
    let same = l.next().and_then(|b| b.strip_prefix("boot=")).and_then(|b| b.trim().parse().ok()).map_or(false, |b: i64| same_boot(b, boot));
    let mut v: Vec<String> = if same { l.filter(|x| !x.trim().is_empty()).map(str::to_string).collect() } else { Vec::new() };
    for n in new { if !v.contains(n) { v.push(n.clone()); } }
    v
}

/// Add `new` to the remembered list and return everything still waiting for a restart.
pub fn owed(new: &[String]) -> Vec<String> {
    let p = crate::log::state_dir().join("reboot_owed.txt");
    let boot = boot_time();
    let v = merge_owed(&std::fs::read_to_string(&p).unwrap_or_default(), new, boot);
    if v.is_empty() { let _ = std::fs::remove_file(&p); } else {
        let _ = std::fs::create_dir_all(crate::log::state_dir());
        let _ = std::fs::write(&p, format!("boot={boot}\n{}\n", v.join("\n")));
    }
    v
}

fn ser(m: &Marker) -> String {
    let mut s = format!("boot={}\n", m.boot);
    for a in &m.asked { s += &format!("asked={a}\n"); }
    for d in &m.done { s += &format!("done={d}\n"); }
    s
}
fn de(t: &str) -> Marker {
    let mut m = Marker::default();
    for l in t.lines() {
        if let Some(v) = l.strip_prefix("boot=") { m.boot = v.trim().parse().unwrap_or(0); }
        else if let Some(v) = l.strip_prefix("asked=") { m.asked.push(v.to_string()); }
        else if let Some(v) = l.strip_prefix("done=") { m.done.push(v.to_string()); }
    }
    m
}

pub fn filter(present: Vec<String>) -> Vec<String> {
    let p = path();
    let prev = std::fs::read_to_string(&p).ok().map(|t| de(&t));
    let (flag, m) = apply(prev, &present, boot_time());
    if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
    let _ = std::fs::write(&p, ser(&m));
    flag
}

#[cfg(test)]
mod tests {
    use super::*;
    fn v(s: &[&str]) -> Vec<String> { s.iter().map(|x| x.to_string()).collect() }
    #[test]
    fn restart_request_survives_later_runs_but_not_a_restart() {
        let a = "AMD Radeon 26.12.1".to_string();
        assert_eq!(merge_owed("", &[a.clone()], 1000), vec![a.clone()]);
        assert_eq!(merge_owed("boot=1000\nAMD Radeon 26.12.1\n", &[], 1010), vec![a.clone()], "same Windows session");
        assert_eq!(merge_owed("boot=1000\nAMD Radeon 26.12.1\n", &[a.clone()], 1010).len(), 1);
        assert!(merge_owed("boot=1000\nAMD Radeon 26.12.1\n", &[], 90000).is_empty(), "restarted");
    }
    #[test]
    fn same_boot_marker_suppresses_and_new_boot_clears() {
        let r = v(&["pending file rename operations (x)"]);
        let (f1, m1) = apply(None, &r, 1000);
        assert_eq!(f1, r); // first time: ask
        let (f2, m2) = apply(Some(m1.clone()), &r, 1005);
        assert_eq!(f2, r); // same boot, not rebooted yet: still asks
        let (f3, m3) = apply(Some(m2), &r, 90000); // rebooted, reason persists -> never again
        assert!(f3.is_empty() && m3.done == r);
        let (f4, _) = apply(Some(m3.clone()), &r, 90030); // same new boot: suppressed
        assert!(f4.is_empty());
        let (f5, m5) = apply(Some(m3), &v(&[]), 200000); // newer boot, reason gone: marker cleared
        assert!(f5.is_empty() && m5.done.is_empty());
        let (f6, _) = apply(Some(m5), &r, 200100); // reason comes back genuinely: ask again
        assert_eq!(f6, r);
    }
    #[test]
    fn roundtrip() {
        let m = Marker { boot: 5, asked: v(&["a"]), done: v(&["b"]) };
        assert_eq!(de(&ser(&m)), m);
    }
}
