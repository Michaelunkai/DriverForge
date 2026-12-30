//! OEM/vendor feeds beyond NVIDIA/AMD: a data-driven table. Each vendor row detects devices by hardware-ID
//! fragments and (optionally) fetches the latest version from the vendor's feed page.
//! Adding a vendor = adding one row to `VENDORS`; no code change.
use crate::provider::{self, Provider};
use crate::types::{Candidate, Device};

pub struct Vendor {
    pub name: &'static str,
    pub area: &'static str,
    /// Upper-case fragments searched in every hardware/compatible id.
    pub hwids: &'static [&'static str],
    /// Vendor page with the current version; None = vendor ships only through Windows Update/Catalog (sweeps cover it).
    pub feed: Option<&'static str>,
    /// Regex whose group 1 is the version number in the feed text.
    pub version_re: &'static str,
}

const V: &str = r"(?i)version[^0-9]{0,40}(\d+(?:\.\d+){1,3})";

/// Peripheral vendors (Logitech, Razer, Corsair, SteelSeries, GameSir...) get their app versions from winget in
/// `peripherals.rs`; their web pages are not scraped here (404s and wrong version matches).
pub const VENDORS: &[Vendor] = &[
    Vendor { name: "Intel Wi-Fi", area: "wifi", hwids: &["VEN_8086&DEV_2723", "VEN_8086&DEV_2725", "VEN_8086&DEV_51F", "VEN_8086&DEV_7A70", "VEN_8086&DEV_272B", "VEN_8086&DEV_2526", "VEN_8086&DEV_A0F0", "VEN_8086&DEV_43F0"], feed: Some("https://www.intel.com/content/www/us/en/download/19351/windows-10-and-windows-11-wi-fi-drivers-for-intel-wireless-adapters.html"), version_re: V },
    Vendor { name: "Intel Bluetooth", area: "bluetooth", hwids: &["VID_8087&PID_"], feed: Some("https://www.intel.com/content/www/us/en/download/18649/intel-wireless-bluetooth-drivers-for-windows-10-and-windows-11.html"), version_re: V },
    Vendor { name: "Intel LAN", area: "lan", hwids: &["VEN_8086&DEV_15F", "VEN_8086&DEV_125", "VEN_8086&DEV_15B", "VEN_8086&DEV_153"], feed: Some("https://www.intel.com/content/www/us/en/download/15084/intel-ethernet-adapter-complete-driver-pack.html"), version_re: V },
    Vendor { name: "Intel Graphics", area: "graphics", hwids: &["VEN_8086&DEV_A7", "VEN_8086&DEV_46", "VEN_8086&DEV_56", "VEN_8086&DEV_64", "VEN_8086&DEV_7D"], feed: Some("https://www.intel.com/content/www/us/en/download/785597/intel-arc-iris-xe-graphics-windows.html"), version_re: V },
    Vendor { name: "Intel Chipset", area: "chipset", hwids: &["VEN_8086&DEV_7A", "VEN_8086&DEV_51", "VEN_8086&DEV_43", "VEN_8086&DEV_A3"], feed: Some("https://www.intel.com/content/www/us/en/download/19347/chipset-inf-utility.html"), version_re: V },
    Vendor { name: "Realtek Audio", area: "audio", hwids: &["VEN_10EC&DEV_02", "VEN_10EC&DEV_08", "VEN_10EC&DEV_0B"], feed: None, version_re: V },
    Vendor { name: "Realtek LAN", area: "lan", hwids: &["VEN_10EC&DEV_8168", "VEN_10EC&DEV_8125", "VEN_10EC&DEV_8161", "VEN_10EC&DEV_8136", "VEN_10EC&DEV_8152"], feed: None, version_re: V },
    Vendor { name: "MediaTek Wi-Fi", area: "wifi", hwids: &["VEN_14C3&DEV_"], feed: None, version_re: V },
    Vendor { name: "Qualcomm Wi-Fi", area: "wifi", hwids: &["VEN_17CB&DEV_", "VEN_168C&DEV_"], feed: None, version_re: V },
    Vendor { name: "Logitech", area: "peripheral", hwids: &["VID_046D&PID_"], feed: None, version_re: V },
    Vendor { name: "Razer", area: "peripheral", hwids: &["VID_1532&PID_"], feed: None, version_re: V },
    Vendor { name: "Corsair", area: "peripheral", hwids: &["VID_1B1C&PID_"], feed: None, version_re: V },
    Vendor { name: "SteelSeries", area: "peripheral", hwids: &["VID_1038&PID_"], feed: None, version_re: V },
    Vendor { name: "Xbox gamepad", area: "gamepad", hwids: &["VID_045E&PID_028E", "VID_045E&PID_02", "VID_045E&PID_0B", "VID_045E&PID_0719", "XINPUT", "XBOX"], feed: None, version_re: V },
    Vendor { name: "PlayStation gamepad", area: "gamepad", hwids: &["VID_054C&PID_"], feed: None, version_re: V },
    Vendor { name: "GameSir gamepad", area: "gamepad", hwids: &["VID_3537&PID_"], feed: None, version_re: V },
    Vendor { name: "8BitDo gamepad", area: "gamepad", hwids: &["VID_2DC8&PID_"], feed: Some("https://support.8bitdo.com/firmware-updater.html"), version_re: V },
];

/// The device class must fit the vendor row: Intel ids overlap (a Thunderbolt USB controller, DEV_15F0, sits in the
/// Intel LAN id range). Unknown class = let the id decide.
fn class_fits(area: &str, class: &str) -> bool {
    let want = match area { "lan" | "wifi" => "net", "bluetooth" => "bluetooth", "graphics" => "display", _ => return true };
    class.is_empty() || class.eq_ignore_ascii_case(want)
}

/// Devices of vendor `v` (matched by hardware/compatible id fragment). Pure: the unit-tested detector.
pub fn devices_of<'a>(v: &Vendor, devices: &'a [Device]) -> Vec<&'a Device> {
    devices
        .iter()
        .filter(|d| class_fits(v.area, &d.class))
        .filter(|d| {
            d.hardware_ids.iter().chain(d.compat_ids.iter()).any(|h| {
                let u = h.to_uppercase();
                v.hwids.iter().any(|f| u.contains(f))
            })
        })
        .collect()
}

/// First version number in `text` per the vendor regex.
pub fn parse_version(re: &str, text: &str) -> Option<String> {
    regex::Regex::new(re).ok()?.captures(text).map(|c| c[1].to_string())
}

/// One line per vendor in the table, so the log lists every vendor checked.
pub fn vendor_lines(devices: &[Device]) -> Vec<String> {
    VENDORS
        .iter()
        .map(|v| {
            let n = devices_of(v, devices).len();
            format!("OEM vendor checked: {} [{}] detected_devices={} feed={}", v.name, v.area, n, v.feed.unwrap_or("none (Windows Update/Catalog sweep)"))
        })
        .collect()
}

struct P;
impl Provider for P {
    fn name(&self) -> &'static str {
        "oem"
    }
    fn check(&self, devices: &[Device]) -> Result<Vec<Candidate>, String> {
        crate::log::progress("  OEM: checking vendor pages ...");
        for l in vendor_lines(devices) {
            crate::log::info(&l);
        }
        for v in VENDORS {
            let devs = devices_of(v, devices);
            if devs.is_empty() {
                continue;
            }
            let installed = devs.iter().filter_map(|d| d.driver_version.clone()).max_by(|a, b| crate::version::cmp(a, b));
            let Some(url) = v.feed else {
                provider::note_app(v.name, installed.as_deref(), None);
                continue;
            };
            match crate::http::get_text(url) {
                Ok(t) => {
                    let latest = parse_version(v.version_re, &t);
                    provider::note_app(v.name, installed.as_deref(), latest.as_deref());
                    if latest.is_none() {
                        crate::log::warn(&format!("OEM {}: feed reachable, no version found", v.name));
                    }
                }
                Err(e) => {
                    crate::log::warn(&format!("OEM {}: feed unreachable: {e}", v.name));
                    provider::note_app(v.name, installed.as_deref(), None);
                }
            }
        }
        crate::log::progress("  OEM: finished, 0 candidate(s) (vendor installs come from Windows Update/Catalog)");
        // Vendor pages give no silent installer: installs for these devices come from the Windows Update/Catalog sweeps.
        Ok(Vec::new())
    }
}

pub fn provider() -> Box<dyn Provider> {
    Box::new(P)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dev(id: &str) -> Device {
        Device { hardware_ids: vec![id.into()], driver_version: Some("1.0".into()), ..Default::default() }
    }

    #[test]
    fn table_is_well_formed() {
        assert!(VENDORS.len() >= 15);
        for v in VENDORS {
            assert!(!v.hwids.is_empty(), "{}", v.name);
            assert!(regex::Regex::new(v.version_re).is_ok());
            if let Some(f) = v.feed {
                assert!(f.starts_with("https://"), "{}", v.name);
            }
        }
        for n in ["Intel Wi-Fi", "Intel Bluetooth", "Intel LAN", "Intel Graphics", "Intel Chipset", "Realtek Audio", "Realtek LAN", "MediaTek Wi-Fi", "Qualcomm Wi-Fi", "Logitech", "Razer", "Corsair", "SteelSeries", "Xbox gamepad", "PlayStation gamepad", "8BitDo gamepad"] {
            assert!(VENDORS.iter().any(|v| v.name == n), "{n}");
        }
    }

    #[test]
    fn detects_by_hwid() {
        let ds = [dev(r"USB\VID_046D&PID_C52B"), dev(r"PCI\VEN_10EC&DEV_8125&SUBSYS_1"), dev(r"HID\VID_054C&PID_0CE6"), dev(r"USB\VID_2DC8&PID_3106")];
        let n = |name: &str| devices_of(VENDORS.iter().find(|v| v.name == name).unwrap(), &ds).len();
        assert_eq!((n("Logitech"), n("Realtek LAN"), n("PlayStation gamepad"), n("8BitDo gamepad"), n("Razer")), (1, 1, 1, 1, 0));
        assert_eq!(vendor_lines(&ds).len(), VENDORS.len());
        assert!(vendor_lines(&ds)[0].contains("OEM vendor checked: Intel Wi-Fi"));
    }

    #[test]
    fn thunderbolt_controller_is_not_an_intel_lan_card() {
        let mut d = dev(r"PCI\VEN_8086&DEV_15F0&SUBSYS_1"); d.class = "USB".into();
        let lan = VENDORS.iter().find(|v| v.name == "Intel LAN").unwrap();
        assert!(devices_of(lan, &[d.clone()]).is_empty());
        d.class = "Net".into();
        assert_eq!(devices_of(lan, &[d]).len(), 1);
    }

    #[test]
    fn parses_version() {
        assert_eq!(parse_version(V, "<b>Version: 23.60.1</b>").as_deref(), Some("23.60.1"));
        assert_eq!(parse_version(V, "nothing"), None);
    }

    #[test]
    fn provider_log_lists_every_vendor_checked() {
        let p = std::env::temp_dir().join("df-oem-test.log");
        let _ = std::fs::remove_file(&p);
        crate::log::init(&p);
        let r = P.check(&[]).unwrap();
        assert!(r.is_empty());
        let txt = std::fs::read_to_string(&p).unwrap_or_default();
        assert_eq!(txt.matches("OEM vendor checked:").count(), VENDORS.len(), "{txt}");
        assert!(txt.contains("OEM vendor checked: 8BitDo gamepad") && txt.contains("OEM vendor checked: Intel Chipset"));
    }
}