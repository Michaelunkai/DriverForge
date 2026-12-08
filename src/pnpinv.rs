//! Full PnP inventory straight from SetupAPI/CfgMgr32: every enumerated device node, including
//! hidden/phantom (not currently present) devices, unknown devices and any with a problem code.
//! Complements the WMI view (which only lists present devices).
use windows::core::PCWSTR;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::{DEVPKEY_Device_DriverDate, DEVPKEY_Device_DriverInfPath, DEVPKEY_Device_DriverProvider, DEVPKEY_Device_DriverVersion};
use windows::Win32::Devices::Properties::DEVPROPTYPE;
use windows::Win32::Foundation::DEVPROPKEY;

#[derive(Debug, Clone, Default)]
pub struct InvDevice {
    pub instance_id: String,
    pub name: String,
    pub class: String,
    pub manufacturer: String,
    pub present: bool,
    pub problem: u32,
    pub hardware_ids: Vec<String>,
    pub compat_ids: Vec<String>,
    pub provider: Option<String>,
    pub driver_version: Option<String>,
    pub driver_date: Option<String>,
    pub inf: Option<String>,
    pub signer: String,
}

fn utf16_to_string(b: &[u8]) -> String {
    let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..end])
}

fn multi_sz(b: &[u8]) -> Vec<String> {
    let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    w.split(|&c| c == 0)
        .filter(|s| !s.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

/// Reads a registry property; on ERROR_INSUFFICIENT_BUFFER retries once with the size SetupAPI reported.
unsafe fn reg_prop(h: HDEVINFO, d: &SP_DEVINFO_DATA, prop: SETUP_DI_REGISTRY_PROPERTY) -> Option<Vec<u8>> {
    let mut buf = vec![0u8; 4096];
    let mut need = 0u32;
    let mut ty = 0u32;
    if SetupDiGetDeviceRegistryPropertyW(h, d, prop, Some(&mut ty), Some(&mut buf), Some(&mut need)).is_err() {
        if need as usize <= buf.len() {
            return None;
        }
        buf = vec![0u8; need as usize];
        SetupDiGetDeviceRegistryPropertyW(h, d, prop, Some(&mut ty), Some(&mut buf), Some(&mut need)).ok()?;
    }
    buf.truncate(need as usize);
    Some(buf)
}

/// Reads a device property; on ERROR_INSUFFICIENT_BUFFER retries once with the size SetupAPI reported.
unsafe fn dev_prop(h: HDEVINFO, d: &SP_DEVINFO_DATA, key: &DEVPROPKEY) -> Option<(DEVPROPTYPE, Vec<u8>)> {
    let mut buf = vec![0u8; 2048];
    let mut need = 0u32;
    let mut ty = DEVPROPTYPE(0);
    if SetupDiGetDevicePropertyW(h, d, key, &mut ty, Some(&mut buf), Some(&mut need), 0).is_err() {
        if need as usize <= buf.len() {
            return None;
        }
        buf = vec![0u8; need as usize];
        SetupDiGetDevicePropertyW(h, d, key, &mut ty, Some(&mut buf), Some(&mut need), 0).ok()?;
    }
    buf.truncate(need as usize);
    Some((ty, buf))
}

fn filetime_date(b: &[u8]) -> Option<String> {
    if b.len() < 8 {
        return None;
    }
    let ft = u64::from_le_bytes(b[..8].try_into().ok()?);
    if ft == 0 {
        return None;
    }
    let secs = (ft / 10_000_000) as i64 - 11_644_473_600;
    chrono::DateTime::from_timestamp(secs, 0).map(|d| d.format("%Y-%m-%d").to_string())
}

/// Heuristic, not signature verification: "catalog:<provider>" when the INF text names a CatalogFile (checked in %SystemRoot%\INF), "inbox:Microsoft" for Microsoft-provided INFs without one, else "unsigned"/"n/a". Labels are not Authenticode results.
fn signer_of(inf: Option<&str>, provider: Option<&str>) -> String {
    let Some(inf) = inf else { return "n/a".into() };
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let path = format!(r"{root}\INF\{inf}");
    let Ok(b) = std::fs::read(&path) else { return "n/a".into() };
    let txt = if b.starts_with(&[0xFF, 0xFE]) {
        let w: Vec<u16> = b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&w)
    } else {
        String::from_utf8_lossy(&b).into_owned()
    };
    if txt.to_ascii_lowercase().contains("catalogfile") {
        format!("catalog:{}", provider.unwrap_or("?"))
    } else if provider.map(|p| p.eq_ignore_ascii_case("Microsoft")).unwrap_or(false) {
        "inbox:Microsoft".into()
    } else {
        "unsigned".into()
    }
}

/// Enumerate every device node known to the PnP manager (present or not).
pub fn inventory_all() -> Result<Vec<InvDevice>, String> {
    unsafe {
        let h = SetupDiGetClassDevsW(None, PCWSTR::null(), None, DIGCF_ALLCLASSES)
            .map_err(|e| format!("SetupDiGetClassDevs failed: {e}"))?;
        let mut out = Vec::new();
        let mut i = 0u32;
        loop {
            let mut d = SP_DEVINFO_DATA { cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInfo(h, i, &mut d).is_err() {
                break;
            }
            i += 1;
            let mut idbuf = [0u16; 512];
            let mut dev = InvDevice::default();
            if SetupDiGetDeviceInstanceIdW(h, &d, Some(&mut idbuf), None).is_ok() {
                let end = idbuf.iter().position(|&c| c == 0).unwrap_or(idbuf.len());
                dev.instance_id = String::from_utf16_lossy(&idbuf[..end]);
            }
            let s = |p| reg_prop(h, &d, p).map(|b| utf16_to_string(&b)).unwrap_or_default();
            dev.name = {
                let f = s(SPDRP_FRIENDLYNAME);
                if f.is_empty() { s(SPDRP_DEVICEDESC) } else { f }
            };
            dev.class = s(SPDRP_CLASS);
            dev.manufacturer = s(SPDRP_MFG);
            dev.hardware_ids = reg_prop(h, &d, SPDRP_HARDWAREID).map(|b| multi_sz(&b)).unwrap_or_default();
            dev.compat_ids = reg_prop(h, &d, SPDRP_COMPATIBLEIDS).map(|b| multi_sz(&b)).unwrap_or_default();
            let (mut st, mut pr) = (CM_DEVNODE_STATUS_FLAGS(0), CM_PROB(0));
            let cr = CM_Get_DevNode_Status(&mut st, &mut pr, d.DevInst, 0);
            dev.present = cr == CR_SUCCESS;
            dev.problem = if dev.present { pr.0 } else { 0 };
            let sp = |k: &DEVPROPKEY| dev_prop(h, &d, k).map(|(_, b)| utf16_to_string(&b)).filter(|x| !x.is_empty());
            dev.provider = sp(&DEVPKEY_Device_DriverProvider);
            dev.driver_version = sp(&DEVPKEY_Device_DriverVersion);
            dev.inf = sp(&DEVPKEY_Device_DriverInfPath);
            dev.driver_date = dev_prop(h, &d, &DEVPKEY_Device_DriverDate).and_then(|(_, b)| filetime_date(&b));
            dev.signer = signer_of(dev.inf.as_deref(), dev.provider.as_deref());
            out.push(dev);
        }
        let _ = SetupDiDestroyDeviceInfoList(h);
        Ok(out)
    }
}

/// Installed-vs-available: a pending candidate from a provider that matches this device (vendor in manufacturer/provider/name, or the component naming the device) -> "update <ver>", else "current".
fn available_for(d: &InvDevice, avail: &[(String, String, String)]) -> String {
    let hay = format!("{} {} {}", d.manufacturer, d.provider.clone().unwrap_or_default(), d.name).to_ascii_lowercase();
    for (vendor, comp, latest) in avail {
        let v = vendor.to_ascii_lowercase();
        let gpu = comp.to_ascii_lowercase().contains("graphics") || comp.to_ascii_lowercase().contains("radeon");
        let hit = (!v.is_empty() && hay.contains(&v) && (!gpu || d.class.eq_ignore_ascii_case("Display"))) || (!d.name.is_empty() && comp.to_ascii_lowercase().contains(&d.name.to_ascii_lowercase()));
        if hit { return format!("update {latest}"); }
    }
    if d.present { "current".into() } else { "n/a (not present)".into() }
}

/// One table row per device: class, name, provider, version, date, INF, signer, first HWID.
pub fn table(v: &[InvDevice], avail: &[(String, String, String)]) -> String {
    let mut s = String::new();
    s.push_str(&format!("  {:<4} {:<10} {:<38} {:<22} {:<16} {:<11} {:<14} {:<26} {:<60} {}
", "pres", "class", "device", "provider", "version", "date", "inf", "signer", "hardware id", "available"));
    for d in v {
        let c = |x: &str, n: usize| x.chars().take(n).collect::<String>();
        s.push_str(&format!("  {:<4} {:<10} {:<38} {:<22} {:<16} {:<11} {:<14} {:<26} {:<60} {}
", if d.present { "yes" } else { "no" }, c(&d.class, 10), c(&d.name, 38), c(d.provider.as_deref().unwrap_or("-"), 22), c(d.driver_version.as_deref().unwrap_or("-"), 16), d.driver_date.as_deref().unwrap_or("-"), c(d.inf.as_deref().unwrap_or("-"), 14), c(&d.signer, 26), d.hardware_ids.first().map(|x| c(x, 60)).unwrap_or_else(|| "-".into()), available_for(d, avail)));
    }
    let unknown = unknown_report(v);
    if !unknown.is_empty() {
        s.push_str(&format!("\n  Unknown-class devices ({}):\n", unknown.len()));
        for block in &unknown {
            for line in block.lines() {
                s.push_str("    ");
                s.push_str(line);
                s.push('\n');
            }
        }
    }
    s
}

pub struct Summary {
    pub total: usize,
    pub present: usize,
    pub phantom: usize,
    pub problems: usize,
    pub unknown: usize,
    pub missing_driver: usize,
}

pub fn summarize(v: &[InvDevice]) -> Summary {
    Summary {
        total: v.len(),
        present: v.iter().filter(|d| d.present).count(),
        phantom: v.iter().filter(|d| !d.present).count(),
        problems: v.iter().filter(|d| d.problem != 0).count(),
        unknown: v.iter().filter(|d| is_unknown_class(d)).count(),
        missing_driver: v.iter().filter(|d| d.present && (d.problem == 28 || d.problem == 1)).count(),
    }
}

/// Final driver-coverage sweep: one line per present device with a CM_PROB code
/// or Unknown class; or "0 problem devices". Problem devices and unknown-class
/// devices are counted separately: an unknown-class node with CM_PROB=0 (e.g.
/// the HTREE\ROOT\0 root enumerator, the USB4 virtual power coordination
/// device) is NOT a problem device, and must never be labelled as one.
pub fn coverage_sweep(v: &[InvDevice]) -> Vec<String> {
    let mut out = Vec::new();
    let mut problems = 0usize;
    let mut unknown = 0usize;
    for d in v.iter().filter(|d| d.present && (d.problem != 0 || is_unknown_class(d))) {
        let name = if d.name.is_empty() { "(no name)" } else { d.name.as_str() };
        let class = if d.class.is_empty() { "-" } else { d.class.as_str() };
        if d.problem != 0 {
            problems += 1;
            out.push(format!("problem device: {name} | class={class} | CM_PROB={} | {}", d.problem, d.instance_id));
        } else {
            unknown += 1;
            out.push(format!("unknown-class device (CM_PROB=0, no driver problem): {name} | class={class} | {}", d.instance_id));
        }
    }
    if out.is_empty() {
        out.push("driver coverage sweep: 0 problem devices".into());
    } else {
        out.insert(0, format!("driver coverage sweep: {problems} problem device(s), {unknown} unknown-class device(s)"));
    }
    out
}

/// Pure predicate shared by `summarize` and `unknown_devices`: no class, or class "Unknown".
fn is_unknown_class(d: &InvDevice) -> bool {
    d.class.is_empty() || d.class.eq_ignore_ascii_case("Unknown")
}

/// Itemised unknown-class devices (present or phantom): name, instance id, all hardware IDs.
pub fn unknown_devices(v: &[InvDevice]) -> Vec<&InvDevice> {
    v.iter().filter(|d| is_unknown_class(d)).collect()
}

/// One block per unknown-class device: name, present flag, instance id, then each hardware ID on its own line.
pub fn unknown_report(v: &[InvDevice]) -> Vec<String> {
    unknown_devices(v)
        .into_iter()
        .map(|d| {
            let name = if d.name.is_empty() { "(no name)" } else { d.name.as_str() };
            let mut s = format!("{name} [{}] {}", if d.present { "present" } else { "phantom" }, d.instance_id);
            if d.hardware_ids.is_empty() {
                s.push_str("\n    HWID: -");
            }
            for h in &d.hardware_ids {
                s.push_str("\n    HWID: ");
                s.push_str(h);
            }
            s
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dev(name: &str, class: &str, present: bool, hw: &[&str]) -> InvDevice {
        InvDevice {
            instance_id: format!("ROOT\\{name}\\0000"),
            name: name.into(),
            class: class.into(),
            present,
            hardware_ids: hw.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }
    #[test]
    fn coverage_sweep_lists_problems_or_zero() {
        assert_eq!(coverage_sweep(&[dev("C", "Display", true, &[])]), vec!["driver coverage sweep: 0 problem devices".to_string()]);
        let mut b = dev("B", "Net", true, &[]);
        b.problem = 28;
        let r = coverage_sweep(&[b]);
        assert!(r[0].contains("1 problem") && r[1].contains("CM_PROB=28"));
        // Unknown class with CM_PROB=0 is NOT a problem device.
        let u = dev("U", "", true, &[]);
        let r2 = coverage_sweep(&[u]);
        assert!(r2[0].contains("0 problem device(s)") && r2[0].contains("1 unknown-class device(s)"), "{}", r2[0]);
        assert!(r2[1].contains("unknown-class device (CM_PROB=0"), "{}", r2[1]);
    }
    #[test]
    fn unknown_devices_selects_empty_and_unknown_class_only() {
        let v = vec![
            dev("A", "", true, &["ACPI\\X"]),
            dev("B", "Unknown", false, &[]),
            dev("C", "Display", true, &["PCI\\VEN_10DE"]),
        ];
        let got: Vec<&str> = unknown_devices(&v).iter().map(|d| d.name.as_str()).collect();
        assert_eq!(got, vec!["A", "B"]);
        assert_eq!(summarize(&v).unknown, 2);
    }
    #[test]
    fn unknown_report_itemises_name_state_and_hwids() {
        let v = vec![
            dev("Phantom Thing", "", false, &["USB\\VID_1234&PID_5678", "USB\\VID_1234"]),
            dev("Empty", "Unknown", true, &[]),
        ];
        let lines = unknown_report(&v);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("Phantom Thing [phantom] ROOT\\Phantom Thing\\0000"));
        assert!(lines[0].contains("\n    HWID: USB\\VID_1234&PID_5678"));
        assert!(lines[0].contains("\n    HWID: USB\\VID_1234\n") || lines[0].ends_with("\n    HWID: USB\\VID_1234"));
        assert!(lines[1].contains("[present]") && lines[1].contains("HWID: -"));
    }
    #[test]
    fn unknown_report_unnamed_device() {
        let v = vec![dev("", "", true, &["X"])];
        assert!(unknown_report(&v)[0].starts_with("(no name) [present]"));
    }
    #[test]
    fn multi_sz_parses() {
        let w: Vec<u8> = "A\0BC\0\0".encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        assert_eq!(multi_sz(&w), vec!["A", "BC"]);
    }
    #[test]
    fn filetime_known() {
        // 2020-01-01T00:00:00Z
        let ft: u64 = (1_577_836_800u64 + 11_644_473_600) * 10_000_000;
        assert_eq!(filetime_date(&ft.to_le_bytes()).as_deref(), Some("2020-01-01"));
    }
    #[test]
    fn live_inventory_nonempty() {
        let v = inventory_all().unwrap();
        assert!(v.len() > 50);
    }
}
