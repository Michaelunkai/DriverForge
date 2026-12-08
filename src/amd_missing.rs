//! Picks PnP devices that have a missing driver and an AMD vendor id (PCI/USB VEN/VID 1002 or 1022, ACPI AMD*).
use crate::types::Device;

/// True when any hardware/compat id carries an AMD vendor id.
pub fn is_amd_id(id: &str) -> bool {
    let u = id.to_uppercase();
    u.contains("VEN_1002") || u.contains("VEN_1022") || u.contains("VID_1002") || u.contains("VID_1022")
        || u.starts_with("ACPI\\AMD") || u.starts_with("ACPI\\AMDI")
}

/// Missing driver: Config Manager code 28 (no driver) or 1 (not configured), or no driver version at all.
pub fn is_missing_driver(d: &Device) -> bool {
    d.problem_code == 28 || d.problem_code == 1 || (d.driver_version.is_none() && d.problem_code != 0)
}

/// Devices with a missing driver whose ids match an AMD vendor id.
pub fn missing_amd(devs: &[Device]) -> Vec<&Device> {
    devs.iter()
        .filter(|d| is_missing_driver(d))
        .filter(|d| d.hardware_ids.iter().chain(d.compat_ids.iter()).chain(std::iter::once(&d.pnp_id)).any(|i| is_amd_id(i)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dev(n: &str, id: &str, code: u32, ver: Option<&str>) -> Device {
        Device { name: n.into(), hardware_ids: vec![id.into()], problem_code: code, driver_version: ver.map(|s| s.into()), ..Default::default() }
    }
    #[test]
    fn sample_list_picks_amd_ids() {
        let l = vec![
            dev("AMD PCI", r"PCI\VEN_1022&DEV_1480", 28, None),
            dev("AMD GPU", r"PCI\VEN_1002&DEV_13C0", 28, None),
            dev("AMD GPIO", r"ACPI\AMDI0030", 28, None),
            dev("AMD USB", r"USB\VID_1022&PID_0001", 1, None),
            dev("Intel", r"PCI\VEN_8086&DEV_1234", 28, None),
            dev("AMD ok", r"PCI\VEN_1022&DEV_1481", 0, Some("1.0")),
            dev("Realtek", r"PCI\VEN_10EC&DEV_8168", 28, None),
        ];
        let n: Vec<_> = missing_amd(&l).iter().map(|d| d.name.clone()).collect();
        assert_eq!(n, vec!["AMD PCI", "AMD GPU", "AMD GPIO", "AMD USB"]);
    }
}
