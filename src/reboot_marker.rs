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
