//! Per-device driver audit: a small before-run snapshot (overwritten each run, no history growth) and a
//! before/after diff that names every device whose driver changed. Read-only; writes only <exe>\.state\driver-before.json.
use crate::pnpinv::InvDevice;
use std::collections::HashMap;

pub fn save_before(inv: &[InvDevice]) -> Result<std::path::PathBuf, String> {
    let rows: Vec<serde_json::Value> = inv
        .iter()
        .map(|d| {
            serde_json::json!({
                "instance_id": d.instance_id, "name": d.name, "class": d.class,
                "provider": d.provider, "driver_version": d.driver_version,
                "driver_date": d.driver_date, "inf": d.inf, "present": d.present
            })
        })
        .collect();
    let dir = crate::log::state_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let p = dir.join("driver-before.json");
    let body = serde_json::to_string_pretty(&rows).map_err(|e| e.to_string())?;
    std::fs::write(&p, body).map_err(|e| format!("{}: {e}", p.display()))?;
    Ok(p)
}

pub fn diff_after(before: &[InvDevice], after: &[InvDevice]) -> Vec<String> {
    let b: HashMap<&str, &InvDevice> = before.iter().map(|d| (d.instance_id.as_str(), d)).collect();
    let mut out = Vec::new();
    let mut changed = 0usize;
    for a in after {
        if let Some(o) = b.get(a.instance_id.as_str()) {
            if o.driver_version != a.driver_version || o.inf != a.inf {
                changed += 1;
                out.push(format!(
                    "driver changed: {} [{}] {} -> {} (inf {} -> {})",
                    a.name,
                    a.instance_id,
                    o.driver_version.as_deref().unwrap_or("none"),
                    a.driver_version.as_deref().unwrap_or("none"),
                    o.inf.as_deref().unwrap_or("none"),
                    a.inf.as_deref().unwrap_or("none")
                ));
            }
        }
    }
    out.push(format!("per-device driver diff: {changed} device(s) changed this run (before snapshot: .state\\driver-before.json)"));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dev(id: &str, v: &str, inf: &str) -> InvDevice {
        InvDevice { instance_id: id.into(), name: format!("dev {id}"), driver_version: Some(v.into()), inf: Some(inf.into()), ..Default::default() }
    }
    #[test]
    fn diff_names_only_changed_devices() {
        let before = vec![dev("A", "1.0", "oem1.inf"), dev("B", "2.0", "oem2.inf")];
        let after = vec![dev("A", "1.1", "oem9.inf"), dev("B", "2.0", "oem2.inf")];
        let d = diff_after(&before, &after);
        assert_eq!(d.len(), 2);
        assert!(d[0].contains("dev A") && d[0].contains("1.0 -> 1.1"));
        assert!(d[1].contains("1 device(s) changed"));
    }
    #[test]
    fn no_change_reports_zero() {
        let v = vec![dev("A", "1.0", "oem1.inf")];
        let d = diff_after(&v, &v);
        assert_eq!(d.len(), 1);
        assert!(d[0].contains("0 device(s)"));
    }
}
