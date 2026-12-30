//! Repair of USB ports whose device stopped answering ("Device Descriptor Request Failed", code 43, VID_0000).
//! There is no driver for such a node. Resetting that single port makes Windows ask the device again; on this PC
//! it brought the board's RGB controller (VID_048D&PID_5711) back at once. The hub and its other ports are never
//! touched, so disks, keyboard, mouse and network stay connected.
use crate::pnpinv::InvDevice;
use crate::scan::is_dead_usb_port;
use crate::types::Device;

const TRIES: u32 = 3;

/// Port part of an instance id: `USB\VID_0000&PID_0002\8&1FB63BB6&0&13` -> `8&1FB63BB6&0&13`.
fn port_of(id: &str) -> Option<&str> {
    let mut p = id.split('\\');
    match (p.next(), p.next(), p.next()) {
        (Some(bus), Some(_), Some(port)) if bus.eq_ignore_ascii_case("USB") && port.contains('&') => Some(port),
        _ => None,
    }
}

/// `VID_xxxx&PID_yyyy` of the real device last seen on the same port (disconnected entry in the inventory).
pub fn last_on_port(dead_id: &str, inv: &[InvDevice]) -> Option<String> {
    let port = port_of(dead_id)?;
    inv.iter()
        .filter(|d| !d.instance_id.to_ascii_uppercase().contains("VID_0000&"))
        .find(|d| port_of(&d.instance_id).map_or(false, |p| p.eq_ignore_ascii_case(port)))
        .and_then(|d| d.instance_id.split('\\').nth(1).map(str::to_string))
}

/// Instance ids are passed as one argument to pnputil; refuse anything that is not a dead USB node.
fn restart_port(id: &str) -> Result<(), String> {
    let mut c = std::process::Command::new(crate::installer::sys32("pnputil.exe"));
    c.args(["/restart-device", id]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let o = c.output().map_err(|e| format!("pnputil: {e}"))?;
    if o.status.success() { Ok(()) } else { Err(format!("pnputil exit {}", o.status.code().unwrap_or(-1))) }
}

fn dead(devices: &[Device]) -> Vec<Device> {
    devices.iter().filter(|d| is_dead_usb_port(d)).cloned().collect()
}

/// Reset every dead port, up to `TRIES` times. Returns (log lines, ports still dead). `rescan`, `reset`, `wait` are
/// injected so the logic is testable offline.
fn repair_with(first: Vec<Device>, reset: &dyn Fn(&str) -> Result<(), String>, rescan: &dyn Fn() -> Vec<Device>, wait: &dyn Fn()) -> (Vec<String>, Vec<Device>) {
    let mut lines = Vec::new();
    let mut left = first;
    for t in 1..=TRIES {
        if left.is_empty() { break; }
        for d in &left {
            lines.push(match reset(&d.pnp_id) {
                Ok(()) => format!("USB port reset (try {t} of {TRIES}): {}", d.pnp_id),
                Err(e) => format!("USB port reset failed (try {t} of {TRIES}): {} ({e})", d.pnp_id),
            });
        }
        wait();
        let still = dead(&rescan());
        for d in left.iter().filter(|d| !still.iter().any(|s| s.pnp_id == d.pnp_id)) {
            lines.push(format!("USB port repaired: {} answers again", d.pnp_id));
        }
        left = still;
    }
    (lines, left)
}

pub fn repair(devices: &[Device]) -> (Vec<String>, Vec<Device>) {
    repair_with(dead(devices), &restart_port, &|| crate::scan::scan_devices().unwrap_or_default(), &|| std::thread::sleep(std::time::Duration::from_secs(4)))
}

/// Plain advice for a port that stays dead after the resets.
pub fn advice(d: &Device, inv: &[InvDevice]) -> String {
    let who = last_on_port(&d.pnp_id, inv).map(|v| if v.to_ascii_uppercase().starts_with("VID_048D") { format!("the motherboard's RGB controller ({v})") } else { format!("device {v}") })
        .unwrap_or_else(|| "an unidentified device".into());
    format!("USB port {}: {who} does not answer (no driver can fix this). Shut down, switch the power supply off for 30 seconds, switch it on again; if it is an external device, replug it.", port_of(&d.pnp_id).unwrap_or(&d.pnp_id))
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: &str = r"USB\VID_0000&PID_0002\8&1FB63BB6&0&13";
    fn bad() -> Device { Device { pnp_id: ID.into(), problem_code: 43, ..Default::default() } }

    #[test]
    fn repaired_after_one_reset_touches_only_the_dead_port() {
        let ids = std::cell::RefCell::new(Vec::new());
        let healthy = Device { pnp_id: r"USB\VID_090C&PID_2320\DISK".into(), ..Default::default() };
        let (l, left) = repair_with(dead(&[bad(), healthy.clone()]), &|i| { ids.borrow_mut().push(i.to_string()); Ok(()) }, &|| vec![healthy.clone()], &|| ());
        assert!(left.is_empty() && l.iter().any(|x| x.contains("repaired")), "{l:?}");
        assert_eq!(*ids.borrow(), vec![ID.to_string()]);
    }
    #[test]
    fn stays_dead_after_all_tries_is_reported() {
        let (l, left) = repair_with(vec![bad()], &|_| Err("x".into()), &|| vec![bad()], &|| ());
        assert_eq!((l.len(), left.len()), (TRIES as usize, 1));
    }
    #[test]
    fn names_the_previous_device_of_the_port() {
        let inv = [InvDevice { instance_id: r"USB\VID_048D&PID_5711\8&1fb63bb6&0&13".into(), ..Default::default() }, InvDevice { instance_id: ID.into(), ..Default::default() }];
        assert_eq!(last_on_port(ID, &inv).as_deref(), Some("VID_048D&PID_5711"));
        assert!(advice(&bad(), &inv).contains("RGB controller"));
        assert_eq!(last_on_port(ID, &[]), None);
    }
}
