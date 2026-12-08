//! Bluetooth / WiFi radio drivers: map a hardware id to the expected vendor driver package.

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Radio {
    Wifi,
    Bluetooth,
}

/// (vendor id, Intel/Realtek/MediaTek/Qualcomm/Broadcom/...) -> package family name.
fn vendor_package(vid: &str, radio: Radio) -> Option<&'static str> {
    Some(match (vid, radio) {
        ("8086", Radio::Wifi) => "Intel Wireless WiFi Driver",
        ("8086", Radio::Bluetooth) | ("8087", Radio::Bluetooth) => "Intel Wireless Bluetooth Driver",
        ("10EC", Radio::Wifi) | ("0BDA", Radio::Wifi) => "Realtek WLAN Driver",
        ("10EC", Radio::Bluetooth) | ("0BDA", Radio::Bluetooth) => "Realtek Bluetooth Driver",
        ("14C3", Radio::Wifi) | ("0E8D", Radio::Wifi) => "MediaTek WiFi Driver",
        ("14C3", Radio::Bluetooth) | ("0E8D", Radio::Bluetooth) => "MediaTek Bluetooth Driver",
        ("17CB", Radio::Wifi) => "Qualcomm Atheros WLAN Driver",
        ("168C", Radio::Wifi) | ("0CF3", Radio::Wifi) => "Qualcomm Atheros WLAN Driver",
        ("168C", Radio::Bluetooth) | ("0CF3", Radio::Bluetooth) | ("0489", Radio::Bluetooth) => "Qualcomm Atheros Bluetooth Driver",
        ("14E4", Radio::Wifi) => "Broadcom WLAN Driver",
        ("0A5C", Radio::Bluetooth) | ("14E4", Radio::Bluetooth) => "Broadcom Bluetooth Driver",
        _ => return None,
    })
}

fn vid_of(hwid: &str) -> Option<String> {
    let u = hwid.to_uppercase();
    for tag in ["VEN_", "VID_"] {
        if let Some(i) = u.find(tag) {
            let v: String = u[i + 4..].chars().take(4).collect();
            if v.len() == 4 {
                return Some(v);
            }
        }
    }
    None
}

/// Classify a device by PnP class name (case-insensitive).
pub fn radio_of_class(class: &str) -> Option<Radio> {
    match class.to_lowercase().as_str() {
        "bluetooth" => Some(Radio::Bluetooth),
        "wifi" => Some(Radio::Wifi),
        _ => None,
    }
}

/// Expected vendor package for a radio hardware id (None = unknown vendor, fall back to Catalog sweep).
pub fn package_for(hwid: &str, radio: Radio) -> Option<&'static str> {
    vendor_package(&vid_of(hwid)?, radio)
}

/// Plan for every WiFi/Bluetooth device: (device name, expected package or catalog-sweep fallback).
pub fn plan(devs: &[crate::types::Device]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for d in devs {
        let radio = radio_of_class(&d.class).or_else(|| {
            let n = d.name.to_lowercase();
            if n.contains("bluetooth") { Some(Radio::Bluetooth) } else if n.contains("wi-fi") || n.contains("wifi") || n.contains("wireless") { Some(Radio::Wifi) } else { None }
        });
        let Some(r) = radio else { continue };
        let pkg = d.hardware_ids.iter().chain(d.compat_ids.iter()).find_map(|h| package_for(h, r));
        out.push((d.name.clone(), pkg.map(String::from).unwrap_or_else(|| "unknown vendor: Catalog hwid sweep".into())));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sample_hwid_maps_to_expected_package() {
        assert_eq!(package_for("PCI\\VEN_8086&DEV_2723&SUBSYS_00748086&REV_1A", Radio::Wifi), Some("Intel Wireless WiFi Driver"));
        assert_eq!(package_for("USB\\VID_8087&PID_0026&REV_0002", Radio::Bluetooth), Some("Intel Wireless Bluetooth Driver"));
        assert_eq!(package_for("USB\\VID_0BDA&PID_B00A", Radio::Bluetooth), Some("Realtek Bluetooth Driver"));
        assert_eq!(package_for("PCI\\VEN_10EC&DEV_8852", Radio::Wifi), Some("Realtek WLAN Driver"));
        assert_eq!(package_for("PCI\\VEN_14C3&DEV_0616", Radio::Wifi), Some("MediaTek WiFi Driver"));
        assert_eq!(package_for("PCI\\VEN_FFFF&DEV_0001", Radio::Wifi), None);
        assert_eq!(radio_of_class("Bluetooth"), Some(Radio::Bluetooth));
        let d = crate::types::Device { name: "Intel(R) Wi-Fi 6 AX200".into(), class: "Net".into(), hardware_ids: vec![r"PCI\VEN_8086&DEV_2723".into()], ..Default::default() };
        assert_eq!(plan(&[d])[0].1, "Intel Wireless WiFi Driver");
    }
}
