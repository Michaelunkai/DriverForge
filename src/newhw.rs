//! New-hardware detection: diff the PnP inventory against the previous run's snapshot
//! (keyed by VID/PID or other hardware ID) and force a driver search for new devices.
use crate::pnpinv::InvDevice;
use std::collections::BTreeSet;

/// Stable key of a present device: instance id plus first hardware id (VID_xxxx&PID_xxxx for USB/HID).
pub fn key_of(d: &InvDevice) -> String {
    format!("{}|{}", d.instance_id.to_uppercase(), d.hardware_ids.first().map(|s| s.to_uppercase()).unwrap_or_default())
}

pub fn snapshot_keys(v: &[InvDevice]) -> BTreeSet<String> {
    v.iter().filter(|d| d.present).map(key_of).collect()
}

/// Devices present now whose key is not in the previous snapshot. `None` = first run (no baseline): nothing is "new".
pub fn new_devices<'a>(prev: Option<&BTreeSet<String>>, now: &'a [InvDevice]) -> Vec<&'a InvDevice> {
    match prev {
        None => Vec::new(),
        Some(p) => now.iter().filter(|d| d.present && !p.contains(&key_of(d))).collect(),
    }
}

/// Extract "VID_xxxx&PID_xxxx" from a hardware id, if any.
pub fn vid_pid(d: &InvDevice) -> Option<String> {
    d.hardware_ids.iter().find_map(|h| {
        let u = h.to_uppercase();
        let i = u.find("VID_")?;
        let rest = &u[i..];
        let j = rest.find("PID_")?;
        Some(rest[..(j + 8).min(rest.len())].to_string())
    })
}

pub fn snapshot_path() -> std::path::PathBuf {
    crate::log::state_dir().join("pnp-snapshot.json")
}

pub fn load(path: &std::path::Path) -> Option<BTreeSet<String>> {
    let s = std::fs::read_to_string(path).ok()?;
    serde_json::from_str::<Vec<String>>(&s).ok().map(|v| v.into_iter().collect())
}

pub fn save(path: &std::path::Path, keys: &BTreeSet<String>) -> Result<(), String> {
    if let Some(p) = path.parent() { let _ = std::fs::create_dir_all(p); }
    let v: Vec<&String> = keys.iter().collect();
    std::fs::write(path, serde_json::to_string(&v).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// Diff against the stored snapshot, log new devices, store the new snapshot, and (unless dry)
/// force a driver search with `pnputil /scan-devices`. Returns the log lines.
pub fn run(inv: &[InvDevice], dry: bool) -> Vec<String> {
    let path = snapshot_path();
    let prev = load(&path);
    let new = new_devices(prev.as_ref(), inv);
    let mut out = Vec::new();
    if prev.is_none() { out.push("new-hardware: no previous snapshot, baseline stored".to_string()); }
    for d in &new {
        out.push(format!("new-hardware: {} [{}] {}", if d.name.is_empty() { "(unnamed)" } else { &d.name }, vid_pid(d).unwrap_or_else(|| d.instance_id.clone()), d.class));
    }
    if !new.is_empty() {
        if dry { out.push(format!("new-hardware: {} new device(s), would force driver search (dry-run)", new.len())); }
        else {
            let r = std::process::Command::new("pnputil").arg("/scan-devices").output();
            out.push(format!("new-hardware: {} new device(s), forced driver search (pnputil /scan-devices): {}", new.len(), match r { Ok(o) => format!("exit {:?}", o.status.code()), Err(e) => format!("failed: {e}") }));
        }
    }
    if !dry { if let Err(e) = save(&path, &snapshot_keys(inv)) { out.push(format!("new-hardware: snapshot save failed: {e}")); } }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dev(id: &str, hw: &str, present: bool) -> InvDevice {
        InvDevice { instance_id: id.into(), name: "x".into(), class: "HIDClass".into(), present, hardware_ids: vec![hw.into()], ..Default::default() }
    }
    #[test]
    fn two_snapshots_give_new_device_list() {
        let old = vec![dev(r"USB\VID_046D&PID_C52B\1", r"USB\VID_046D&PID_C52B", true)];
        let prev = snapshot_keys(&old);
        let now = vec![
            dev(r"USB\VID_046D&PID_C52B\1", r"USB\VID_046D&PID_C52B", true),
            dev(r"USB\VID_045E&PID_028E\2", r"USB\VID_045E&PID_028E", true),
            dev(r"USB\VID_1234&PID_0001\3", r"USB\VID_1234&PID_0001", false),
        ];
        let n = new_devices(Some(&prev), &now);
        assert_eq!(n.len(), 1);
        assert_eq!(vid_pid(n[0]).as_deref(), Some("VID_045E&PID_028E"));
        assert!(new_devices(None, &now).is_empty());
    }
}
