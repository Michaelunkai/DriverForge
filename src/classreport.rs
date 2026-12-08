//! One log line per device class: installed vs latest driver version (box 76).
use crate::types::{Candidate, Device};
use std::collections::BTreeMap;

fn has(s: &str, words: &[&str]) -> bool {
    let l = s.to_lowercase();
    words.iter().any(|w| l.contains(w))
}

/// Report group of a device: HID split into mouse / keyboard / gamepad, others by purpose.
pub fn group(d: &Device) -> String {
    let c = d.class.to_lowercase();
    let n = d.name.as_str();
    let hid = matches!(c.as_str(), "hidclass" | "hid" | "mouse" | "keyboard" | "xboxcomposite" | "xnacomposite");
    if hid || has(n, &["game controller", "gamepad", "xbox", "dualsense", "dualshock", "joystick"]) {
        if has(n, &["game controller", "gamepad", "xbox", "dualsense", "dualshock", "joystick", "controller"]) {
            return "hid-gamepad".into();
        }
        if c == "mouse" || has(n, &["mouse", "pointing"]) {
            return "hid-mouse".into();
        }
        if c == "keyboard" || has(n, &["keyboard"]) {
            return "hid-keyboard".into();
        }
        return "hid-other".into();
    }
    match c.as_str() {
        "media" | "audioendpoint" => "audio",
        "net" | "wifi" => "network-wifi-ethernet",
        "diskdrive" | "scsiadapter" | "hdc" | "storagecontroller" => "storage-nvme",
        "camera" | "image" => "camera",
        "printer" | "printqueue" => "printer",
        "firmware" => "firmware",
        "usb" => "usb",
        "bluetooth" => "bluetooth",
        "" => "unclassified",
        o => return o.to_string(),
    }
    .to_string()
}

/// "VID_xxxx&PID_yyyy" of a USB/HID hardware id, if any.
pub fn vidpid(d: &Device) -> Option<String> {
    for h in &d.hardware_ids {
        let u = h.to_uppercase();
        if let Some(i) = u.find("VID_") {
            let r = &u[i..];
            if let Some(j) = r.find("PID_") {
                if j >= 4 && r.len() >= j + 8 {
                    return Some(format!("{}&{}", r[..j].trim_end_matches('&'), &r[j..j + 8]));
                }
            }
        }
    }
    None
}

/// Pure: one line per group present: "class X: N device(s); installed A, B; latest ...".
pub fn lines(devices: &[Device], pending: &[(String, Candidate)]) -> Vec<String> {
    let mut m: BTreeMap<String, Vec<&Device>> = BTreeMap::new();
    for d in devices {
        m.entry(group(d)).or_default().push(d);
    }
    // Classes always reported, even with no device.
    for g in ["hid-mouse", "hid-keyboard", "hid-gamepad", "usb", "bluetooth", "audio", "network-wifi-ethernet", "storage-nvme", "camera", "printer", "firmware"] {
        m.entry(g.to_string()).or_default();
    }
    let mut out = Vec::new();
    for (g, devs) in &m {
        let mut inst: Vec<String> = devs.iter().filter_map(|d| d.driver_version.clone()).collect();
        inst.sort();
        inst.dedup();
        let mut latest: Vec<String> = Vec::new();
        for d in devs {
            let hit = pending.iter().find(|(_, c)| !d.name.is_empty() && c.component.starts_with(&d.name));
            if let Some((_, c)) = hit {
                latest.push(c.latest.clone());
            }
        }
        latest.sort();
        latest.dedup();
        let latest_txt = if latest.is_empty() {
            if devs.is_empty() { "n/a".to_string() } else { "no newer driver found (installed is latest)".to_string() }
        } else {
            latest.join(", ")
        };
        let ids = if g == "hid-gamepad" {
            let v: Vec<String> = devs.iter().filter_map(|d| vidpid(d).map(|x| format!("{} [{}]", d.name, x))).collect();
            if v.is_empty() { String::new() } else { format!("; devices {}", v.join(" | ")) }
        } else {
            String::new()
        };
        let inst_txt = if inst.is_empty() { if devs.is_empty() { "none".to_string() } else { "unknown".to_string() } } else { inst.join(", ") };
        out.push(format!("device class {g}: {} device(s); installed {inst_txt}; latest {latest_txt}{ids}", devs.len()));
    }
    out
}

pub fn log_all(devices: &[Device], pending: &[(String, Candidate)]) {
    for l in lines(devices, pending) {
        crate::log::info(&l);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dev(name: &str, class: &str, ids: &[&str], v: &str) -> Device {
        Device { name: name.into(), class: class.into(), hardware_ids: ids.iter().map(|s| s.to_string()).collect(), driver_version: Some(v.into()), ..Default::default() }
    }
    #[test]
    fn one_line_per_class_with_installed_and_latest() {
        let ds = vec![
            dev("HID-compliant mouse", "HIDClass", &[r"HID\VID_046D&PID_C077"], "10.0.1"),
            dev("HID Keyboard Device", "Keyboard", &[], "10.0.2"),
            dev("Xbox Wireless Game Controller", "HIDClass", &[r"HID\VID_045E&PID_0B13"], "1.2.3"),
            dev("Realtek Audio", "MEDIA", &[], "6.0.9"),
            dev("Intel Wi-Fi 6", "Net", &[], "22.1"),
            dev("NVMe SSD", "DiskDrive", &[], "10.0.26100.1"),
        ];
        let c = Candidate { vendor: "x".into(), component: "Realtek Audio [t]".into(), installed: Some("6.0.9".into()), latest: "6.0.10".into(), url: String::new(), sha256: None, size_bytes: None, kind: crate::types::InstallKind::ZipThenSetup, silent_args: vec![], needs_reboot_hint: false };
        let l = lines(&ds, &[("catalog".into(), c)]);
        for g in ["hid-mouse", "hid-keyboard", "hid-gamepad", "usb", "bluetooth", "audio", "network-wifi-ethernet", "storage-nvme", "camera", "printer", "firmware"] {
            assert_eq!(l.iter().filter(|x| x.starts_with(&format!("device class {g}:"))).count(), 1, "{g}");
        }
        assert!(l.iter().any(|x| x.contains("class audio") && x.contains("installed 6.0.9") && x.contains("latest 6.0.10")));
        assert!(l.iter().any(|x| x.contains("hid-gamepad") && x.contains("VID_045E&PID_0B13")));
        for x in &l { println!("{x}"); }
    }
}
