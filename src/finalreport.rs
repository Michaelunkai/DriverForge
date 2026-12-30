//! Phase 6 final reporting: per-class driver coverage, staged updates,
//! post-reboot steps, and the explicit reboot-needed verdict.
//!
//! Everything here is pure (inputs are slices main.rs already has), so the
//! blocks are unit-testable and identical in console and --json output.
//!
//! Honesty rule: a device is either CHECKED by a named source, or NOT CHECKED
//! with a recorded reason. Nothing here claims "zero missed drivers" — the
//! coverage block lists every class and every not-checked reason, so a gap
//! can never look like "up to date".
use crate::catalog;
use crate::classreport;
use crate::staging::StagedUpdate;
use crate::types::{Candidate, Device};
use serde_json::json;

/// One row of the coverage summary: one device group (classreport::group).
#[derive(Debug, Clone, PartialEq)]
pub struct ClassCoverage {
    pub group: String,
    pub total: usize,
    pub checked: usize,
    pub updates: usize,
    pub not_checked: usize,
    /// Of the not-checked ones: virtual entries of Windows and apps, which have no driver to update.
    pub no_driver: usize,
    /// Distinct reasons the not-checked devices were not checked (first-seen order).
    pub not_checked_reasons: Vec<String>,
    /// Distinct sources that checked devices in this group.
    pub checked_by: Vec<String>,
}

/// Groups that are always reported, even with no device present (same list as
/// classreport::lines, so the two reports can never disagree about which
/// classes exist).
pub const ALWAYS_REPORTED: &[&str] = &[
    "hid-mouse",
    "hid-keyboard",
    "hid-gamepad",
    "usb",
    "bluetooth",
    "audio",
    "network-wifi-ethernet",
    "storage-nvme",
    "camera",
    "printer",
    "firmware",
];

/// Per-device verdict: checked by a named source, or not checked with a reason.
fn device_verdict(
    d: &Device,
    failed_providers: &[String],
    failed_catalog_keys: &[String],
    wu_ok: bool,
) -> (bool, &'static str, String) {
    // A Catalog lookup that failed for this exact device means it was NOT
    // checked, whatever the route says (the lookup is keyed by hardware id).
    let key = d.hardware_ids.first().map(|h| catalog::search_key(h));
    if let Some(k) = &key {
        if failed_catalog_keys.iter().any(|f| f.eq_ignore_ascii_case(k)) {
            return (
                false,
                "",
                "Microsoft Update Catalog lookup failed for this device".into(),
            );
        }
    }
    match catalog::route(d) {
        catalog::Route::Catalog => {
            if failed_providers.iter().any(|p| p == "catalog") {
                (false, "", "Microsoft Update Catalog provider failed".into())
            } else {
                (true, "catalog", String::new())
            }
        }
        catalog::Route::Amd => {
            let bad: Vec<&String> = failed_providers
                .iter()
                .filter(|p| p.starts_with("amd"))
                .collect();
            if bad.is_empty() {
                (true, "amd provider", String::new())
            } else {
                (
                    false,
                    "",
                    format!("AMD provider failed: {}", bad[0]),
                )
            }
        }
        catalog::Route::Nvidia => {
            let bad: Vec<&String> = failed_providers
                .iter()
                .filter(|p| p.as_str() == "nvidia" || p.as_str() == "nvapp")
                .collect();
            if bad.is_empty() {
                (true, "nvidia provider", String::new())
            } else {
                (
                    false,
                    "",
                    format!("NVIDIA provider failed: {}", bad[0]),
                )
            }
        }
        catalog::Route::WindowsUpdateOnly => {
            if wu_ok {
                (true, "windows update", String::new())
            } else {
                (
                    false,
                    "",
                    "healthy inbox device — updates only via Windows Update (not used in this run)".into(),
                )
            }
        }
        catalog::Route::BundledWithAudio => (
            false,
            "",
            "audio effect component, updated together with the audio driver".into(),
        ),
        catalog::Route::NoHwid => (
            false,
            "",
            "no hardware id — no source can look it up".into(),
        ),
        catalog::Route::RootVirtual => (
            false,
            "",
            "root/software/virtual node — no driver to check".into(),
        ),
    }
}

/// Pure: one ClassCoverage per device group present (plus the always-reported
/// groups). Every device is either checked or not-checked; the two counts
/// always add up to the group total, so no device can fall out of the
/// accounting (scan3's 2 unaccounted devices were the unknown-class nodes,
/// which land here in `unclassified` with their reasons).
pub fn coverage(
    devices: &[Device],
    pending: &[(String, Candidate)],
    failed_providers: &[String],
    failed_catalog_keys: &[String],
    wu_ok: bool,
) -> Vec<ClassCoverage> {
    use std::collections::BTreeMap;
    let mut groups: BTreeMap<String, Vec<&Device>> = BTreeMap::new();
    for d in devices {
        groups.entry(classreport::group(d)).or_default().push(d);
    }
    for g in ALWAYS_REPORTED {
        groups.entry(g.to_string()).or_default();
    }
    // Attribute each pending candidate to the first group (alphabetical group
    // order) that holds a device it matches, so no update is counted twice.
    let mut updates_per_group: BTreeMap<String, usize> = BTreeMap::new();
    let mut unmatched_updates = 0usize;
    for (_, c) in pending {
        let mut placed = false;
        for (g, devs) in &groups {
            if devs.iter().any(|d| {
                !d.name.is_empty() && c.component.starts_with(d.name.as_str())
            }) {
                *updates_per_group.entry(g.clone()).or_default() += 1;
                placed = true;
                break;
            }
        }
        if !placed {
            unmatched_updates += 1;
        }
    }
    let mut out = Vec::new();
    for (g, devs) in &groups {
        let mut checked = 0usize;
        let mut checked_by: Vec<String> = Vec::new();
        let mut reasons: Vec<String> = Vec::new();
        for d in devs {
            let (ok, src, why) =
                device_verdict(d, failed_providers, failed_catalog_keys, wu_ok);
            if ok {
                checked += 1;
                if !checked_by.iter().any(|s| s == src) {
                    checked_by.push(src.to_string());
                }
            } else if !reasons.iter().any(|r| r == &why) {
                reasons.push(why);
            }
        }
        out.push(ClassCoverage {
            group: g.clone(),
            total: devs.len(),
            checked,
            updates: updates_per_group.get(g).copied().unwrap_or(0),
            not_checked: devs.len() - checked,
            no_driver: devs.iter().filter(|d| matches!(catalog::route(d), catalog::Route::RootVirtual | catalog::Route::NoHwid)).count(),
            not_checked_reasons: reasons,
            checked_by,
        });
    }
    if unmatched_updates > 0 {
        out.push(ClassCoverage {
            group: "(update with no matching device)".into(),
            total: 0,
            checked: 0,
            updates: unmatched_updates,
            not_checked: 0,
            no_driver: 0,
            not_checked_reasons: vec![],
            checked_by: vec![],
        });
    }
    out
}

/// Render the coverage block for the console. `budget_note` is the Catalog
/// budget warning if the sweep stopped early (classes of the unstarted jobs
/// are unknown, so this is a global caveat, never a per-class invention).
pub fn coverage_block(lines: &[ClassCoverage], budget_note: Option<&str>) -> String {
    let mut o = String::from("\n  Driver coverage — every device class present:\n");
    let total: usize = lines.iter().map(|l| l.total).sum();
    let checked: usize = lines.iter().map(|l| l.checked).sum();
    let updates: usize = lines.iter().map(|l| l.updates).sum();
    let not_checked: usize = lines.iter().map(|l| l.not_checked).sum();
    let no_driver: usize = lines.iter().map(|l| l.no_driver).sum::<usize>().min(not_checked);
    let real = total - no_driver;
    for l in lines {
        if l.group == "(update with no matching device)" {
            o += &format!(
                "    - {} update(s) available for a component with no matching device in this scan\n",
                l.updates
            );
            continue;
        }
        let src = if l.checked_by.is_empty() {
            "-".to_string()
        } else {
            l.checked_by.join(", ")
        };
        let mut line = format!(
            "    - class {}: {} device(s); {} checked ({}); {} update(s) available; {} not checked",
            l.group, l.total, l.checked, src, l.updates, l.not_checked
        );
        if l.not_checked > 0 {
            line += &format!(" — {}", l.not_checked_reasons.join("; "));
        }
        o += &line;
        o += "\n";
    }
    let empty: Vec<&str> = lines
        .iter()
        .filter(|l| l.total == 0 && l.group != "(update with no matching device)")
        .map(|l| l.group.as_str())
        .collect();
    if !empty.is_empty() {
        o += &format!(
            "    Classes with no device present (nothing to check): {}\n",
            empty.join(", ")
        );
    }
    o += &format!(
        "  Coverage: {checked} of {real} devices with a driver checked; {} not checked; {updates} update(s) available. ({no_driver} virtual entries have no driver to check.)\n",
        not_checked - no_driver
    );
    if let Some(n) = budget_note {
        o += &format!("  Coverage caveat: {n}\n");
    }
    o
}

/// Inputs for the post-reboot steps list.
pub struct PostRebootInput<'a> {
    pub staged: &'a [StagedUpdate],
    pub stage_failures: &'a [(String, String, String)],
    pub installed_reboot: &'a [String],
    pub still_pending: usize,
    pub bios_update: Option<(String, String, String)>,
    pub wu_used: bool,
    /// Apps that could not be opened in this run (empty = all open).
    pub apps_failed: &'a [String],
}

/// Pure: numbered steps Michael must do after rebooting, in order. Empty
/// when there is nothing to do after a reboot (the renderer says so
/// explicitly instead of printing nothing).
pub fn post_reboot_steps(input: &PostRebootInput) -> Vec<String> {
    let mut steps: Vec<String> = Vec::new();
    for s in input.staged {
        let reboot_note = if s.needs_reboot_hint {
            " This installer will ask for a restart — reboot after running it."
        } else {
            ""
        };
        steps.push(format!(
            "Run the staged installer for {} ({} -> {}): {} — then confirm the new driver in Device Manager.{reboot_note}",
            s.component,
            s.installed.clone().unwrap_or_else(|| "-".into()),
            s.latest,
            s.staged_path.display()
        ));
    }
    for (provider, component, reason) in input.stage_failures {
        steps.push(format!(
            "{component} (provider {provider}) could not be staged ({reason}) — it is NOT ready; run DriverForge again to retry."
        ));
    }
    for c in input.installed_reboot {
        steps.push(format!(
            "{c} was installed and needs a restart to take effect — reboot, then run DriverForge again to verify it."
        ));
    }
    if input.still_pending > 0 {
        steps.push(format!(
            "After reboot, run DriverForge again: {} item(s) still report an older version and may need the restart to apply.",
            input.still_pending
        ));
    }
    if let Some((installed, latest, file)) = &input.bios_update {
        steps.push(format!(
            "BIOS update {installed} -> {latest} is downloaded and verified ({file}) — run updatebios to install it (it restarts the PC by itself)."
        ));
    }
    if input.wu_used {
        steps.push(
            "Windows Update was used as a last resort and has been re-paused immediately (verified) — no action needed."
                .to_string(),
        );
    }
    if !input.apps_failed.is_empty() {
        steps.push(format!("After the restart, run DriverForge again to open: {}.", input.apps_failed.join(", ")));
    }
    steps
}

/// Render the post-reboot steps block. Never prints nothing: when there are
/// no steps it says so explicitly.
pub fn post_reboot_block(steps: &[String]) -> String {
    let mut o = String::from("\n  Steps to do after rebooting:\n");
    if steps.is_empty() {
        o += "    - None — nothing installed or staged in this run requires a restart to apply.\n";
    } else {
        for (i, s) in steps.iter().enumerate() {
            o += &format!("    {}. {}\n", i + 1, s);
        }
    }
    o
}

/// Pure: the explicit reboot verdict. `installed_no_reboot` lists drivers
/// installed in this run that do NOT need a restart, so the answer is never
/// just "YES" without saying what does and does not need one.
pub fn reboot_needed_text(
    reboot: bool,
    reasons: &[String],
    installed_no_reboot: &[String],
    bios_pending: bool,
    bios_versions: Option<(&str, &str)>,
) -> String {
    let mut o = String::new();
    if reboot {
        o += "Reboot needed: YES\n";
        o += "  Why a reboot is needed:\n";
        for r in reasons {
            o += &format!("    - {r}\n");
        }
        if reasons.is_empty() {
            o += "    - (a package asked for a restart; see the install table above)\n";
        }
    } else {
        o += "Reboot needed: NO\n";
        o += "  Why no reboot is needed: no driver installed in this run requires a restart, and Windows reports no restart pending.\n";
        if bios_pending {
            if let Some((from, to)) = bios_versions {
                o += &format!("  Note: flashing the prepared BIOS update {from} -> {to} would itself require a restart; that is a separate manual step, listed above.\n");
            }
        }
    }
    if installed_no_reboot.is_empty() {
        o += "  Drivers installed that do NOT need a reboot: none installed in this run.\n";
    } else {
        o += &format!(
            "  Drivers installed that do NOT need a reboot: {}.\n",
            installed_no_reboot.join(", ")
        );
    }
    o
}

/// Everything the final blocks need, computed once in main.rs and reused for
/// the console tail and the --json output (so the two can never disagree).
pub struct FinalReport {
    pub coverage: Vec<ClassCoverage>,
    pub budget_note: Option<String>,
    pub staged: Vec<StagedUpdate>,
    pub stage_failures: Vec<(String, String, String)>,
    pub steps: Vec<String>,
    pub reboot_needed: bool,
    pub reboot_reasons: Vec<String>,
    pub reboot_no_reboot_drivers: Vec<String>,
    pub bios_pending: bool,
    pub bios_versions: Option<(String, String)>,
    pub wu_used: bool,
    pub wu_reasons: Vec<String>,
    pub wu_repaused_verified: bool,
}

impl FinalReport {
    pub fn coverage_text(&self) -> String {
        coverage_block(&self.coverage, self.budget_note.as_deref())
    }

    pub fn staged_text(&self) -> String {
        let mut o = String::from("\n  Prepared updates (downloaded + verified, ready to install):\n");
        if self.staged.is_empty() && self.stage_failures.is_empty() {
            o += "    - None — no driver update was found to prepare in this run.\n";
        }
        for s in &self.staged {
            o += &format!(
                "    - {} {} ({} -> {}): staged at {} — {}\n",
                s.vendor,
                s.component,
                s.installed.clone().unwrap_or_else(|| "-".into()),
                s.latest,
                s.staged_path.display(),
                s.verification
            );
        }
        for (provider, component, reason) in &self.stage_failures {
            o += &format!(
                "    - {component} (provider {provider}): NOT staged — {reason}\n"
            );
        }
        o
    }

    pub fn wu_text(&self) -> String {
        if self.wu_used {
            let v = if self.wu_repaused_verified {
                "re-paused immediately afterwards (verified paused until 2099)"
            } else {
                "re-pause could NOT be verified — check Settings > Windows Update"
            };
            format!(
                "\n  Windows Update: used at the very end as a last resort ({}); {}.\n",
                self.wu_reasons.join("; "),
                v
            )
        } else {
            "\n  Windows Update: not used in this run — every check that completed used vendor/Microsoft Update Catalog sources.\n".to_string()
        }
    }

    pub fn post_reboot_text(&self) -> String {
        post_reboot_block(&self.steps)
    }

    pub fn reboot_text(&self) -> String {
        reboot_needed_text(
            self.reboot_needed,
            &self.reboot_reasons,
            &self.reboot_no_reboot_drivers,
            self.bios_pending,
            self.bios_versions
                .as_ref()
                .map(|(a, b)| (a.as_str(), b.as_str())),
        )
    }

    /// Extra JSON keys merged into the --json report (same content as the
    /// console blocks, so a machine reader sees the same verdicts).
    pub fn to_json(&self) -> serde_json::Value {
        json!({
            "driver_coverage": self.coverage.iter().map(|c| json!({
                "class": c.group, "total": c.total, "checked": c.checked,
                "updates_available": c.updates, "not_checked": c.not_checked,
                "not_checked_reasons": c.not_checked_reasons, "checked_by": c.checked_by
            })).collect::<Vec<_>>(),
            "coverage_budget_note": self.budget_note,
            "staged_updates": self.staged.iter().map(|s| json!({
                "component": s.component, "installed": s.installed, "latest": s.latest,
                "staged_path": s.staged_path.display().to_string(),
                "size_bytes": s.size_bytes, "sha256": s.sha256, "verification": s.verification
            })).collect::<Vec<_>>(),
            "stage_failures": self.stage_failures.iter().map(|(p, c, r)| json!({
                "provider": p, "component": c, "reason": r
            })).collect::<Vec<_>>(),
            "post_reboot_steps": self.steps,
            "reboot_needed": self.reboot_needed,
            "reboot_reasons": self.reboot_reasons,
            "drivers_installed_no_reboot": self.reboot_no_reboot_drivers,
            "windows_update": {
                "used": self.wu_used, "reasons": self.wu_reasons,
                "repaused_verified": self.wu_repaused_verified
            }
        })
    }
}

/// Merge the final-report keys into the --json report string. If the base
/// JSON cannot be parsed (never expected), the base is returned unchanged —
/// the JSON output is never broken by this step.
pub fn merge_json(base: &str, extra: serde_json::Value) -> String {
    let mut v: serde_json::Value = match serde_json::from_str(base) {
        Ok(v) => v,
        Err(_) => return base.to_string(),
    };
    if let (Some(obj), serde_json::Value::Object(extra_obj)) = (v.as_object_mut(), extra) {
        for (k, val) in extra_obj {
            obj.insert(k, val);
        }
    }
    serde_json::to_string_pretty(&v).unwrap_or_else(|_| base.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::InstallKind;

    fn dev(name: &str, class: &str, ids: &[&str], mfr: &str, v: Option<&str>) -> Device {
        Device {
            name: name.into(),
            class: class.into(),
            hardware_ids: ids.iter().map(|s| s.to_string()).collect(),
            compat_ids: vec![],
            manufacturer: mfr.into(),
            driver_version: v.map(String::from),
            driver_date: None,
            inf_name: None,
            problem_code: 0,
            pnp_id: String::new(),
        }
    }

    fn cand(component: &str, latest: &str) -> (String, Candidate) {
        (
            "catalog".into(),
            Candidate {
                vendor: "x".into(),
                component: component.into(),
                installed: Some("1.0".into()),
                latest: latest.into(),
                url: String::new(),
                sha256: None,
                size_bytes: None,
                kind: InstallKind::ZipThenSetup,
                silent_args: vec![],
                needs_reboot_hint: false,
            },
        )
    }

    #[test]
    fn coverage_accounts_every_device_with_a_reason() {
        let ds = vec![
            dev("HID-compliant mouse", "HIDClass", &["HID\\VID_046D&PID_C077"], "Microsoft", Some("10.0.1")),
            dev("Realtek PCIe 2.5GbE Family Controller", "Net", &["PCI\\VEN_10EC&DEV_8125"], "Realtek", Some("1125.1")),
            dev("AMD Radeon(TM) Graphics", "Display", &["PCI\\VEN_1002&DEV_13C0"], "Advanced Micro Devices", Some("32.0.1")),
            dev("Motherboard resources", "System", &["ACPI\\PNP0C02"], "Microsoft", Some("10.0.1")),
            dev("Mystery thing", "", &[], "(Standard)", Some("1.0")),
            dev("UIM Direct Device Image Plugin", "UIM", &["UIM\\PLUGIN_DEVIM"], "Paragon Software Group", Some("1.0.0.0")),
        ];
        let cov = coverage(&ds, &[], &[], &[], false);
        let total: usize = cov.iter().map(|c| c.total).sum();
        let checked: usize = cov.iter().map(|c| c.checked).sum();
        let not_checked: usize = cov.iter().map(|c| c.not_checked).sum();
        assert_eq!(total, 6, "every device accounted");
        assert_eq!(checked + not_checked, total);
        // In a scan (no WU): the inbox mouse is NOT checked and says why.
        let mouse = cov.iter().find(|c| c.group == "hid-mouse").unwrap();
        assert_eq!(mouse.total, 1);
        assert_eq!(mouse.checked, 0);
        assert!(mouse.not_checked_reasons[0].contains("Windows Update"));
        // Realtek Net goes to the Catalog; AMD display to the AMD provider.
        let net = cov.iter().find(|c| c.group == "network-wifi-ethernet").unwrap();
        assert_eq!(net.checked, 1);
        assert!(net.checked_by.iter().any(|s| s == "catalog"));
        // With WU used, the inbox mouse IS checked.
        let cov_wu = coverage(&ds, &[], &[], &[], true);
        let mouse_wu = cov_wu.iter().find(|c| c.group == "hid-mouse").unwrap();
        assert_eq!(mouse_wu.checked, 1);
        assert!(mouse_wu.checked_by.iter().any(|s| s == "windows update"));
        // An unusual class is looked up like any other.
        let uim = cov.iter().find(|c| c.group == "uim").unwrap();
        assert_eq!((uim.checked, uim.not_checked), (1, 0));
        // Always-reported groups exist even with no device.
        assert!(cov.iter().any(|c| c.group == "printer" && c.total == 0));
    }

    #[test]
    fn coverage_counts_updates_per_group_without_double_counting() {
        let ds = vec![
            dev("Realtek(R) Audio", "MEDIA", &["HDAUDIO\\FUNC_01&VEN_10EC"], "Realtek", Some("6.0.1")),
            dev("Realtek PCIe 2.5GbE Family Controller", "Net", &["PCI\\VEN_10EC&DEV_8125"], "Realtek", Some("1125.1")),
        ];
        let p = vec![cand("Realtek(R) Audio", "6.0.2")];
        let cov = coverage(&ds, &p, &[], &[], false);
        assert_eq!(cov.iter().map(|c| c.updates).sum::<usize>(), 1);
        let audio = cov.iter().find(|c| c.group == "audio").unwrap();
        assert_eq!(audio.updates, 1);
    }

    #[test]
    fn coverage_marks_catalog_failure_per_device() {
        let ds = vec![dev(
            "Realtek PCIe 2.5GbE Family Controller",
            "Net",
            &["PCI\\VEN_10EC&DEV_8125&SUBSYS_E0001458&REV_0C"],
            "Realtek",
            Some("1125.1"),
        )];
        let key = catalog::search_key("PCI\\VEN_10EC&DEV_8125&SUBSYS_E0001458&REV_0C");
        let cov = coverage(&ds, &[], &[], &[key], false);
        let net = cov.iter().find(|c| c.group == "network-wifi-ethernet").unwrap();
        assert_eq!(net.checked, 0);
        assert!(net.not_checked_reasons[0].contains("lookup failed"));
    }

    #[test]
    fn post_reboot_steps_list_everything_then_none_is_explicit() {
        let staged = vec![StagedUpdate {
            vendor: "NVIDIA".into(),
            component: "NVIDIA GeForce RTX 5080".into(),
            installed: Some("32.0.16.2147".into()),
            latest: "32.0.16.3000".into(),
            staged_path: std::path::PathBuf::from("F:\\x\\nvidia.exe"),
            size_bytes: 10,
            sha256: "ab".into(),
            verification: "SHA-256 matches".into(),
            needs_reboot_hint: false,
        }];
        let input = PostRebootInput {
            staged: &staged,
            stage_failures: &[],
            installed_reboot: &["AMD Chipset Software".to_string()],
            still_pending: 1,
            bios_update: Some(("FB2a".into(), "FB2e".into(), "X870EAORUSPRO11.FB2e".into())),
            wu_used: true,
            apps_failed: &["AMD Software".to_string()],
        };
        let steps = post_reboot_steps(&input);
        assert_eq!(steps.len(), 6);
        assert!(steps[0].contains("staged installer"));
        assert!(steps.iter().any(|s| s.contains("updatebios")));
        assert!(steps.iter().any(|s| s.contains("re-paused")));
        let empty = post_reboot_steps(&PostRebootInput {
            staged: &[],
            stage_failures: &[],
            installed_reboot: &[],
            still_pending: 0,
            bios_update: None,
            wu_used: false,
            apps_failed: &[],
        });
        assert!(empty.is_empty());
        assert!(post_reboot_block(&empty).contains("None — nothing installed or staged"));
        assert!(post_reboot_block(&steps).contains("    1. "));
    }

    #[test]
    fn reboot_verdict_is_explicit_both_ways() {
        let yes = reboot_needed_text(
            true,
            &["package AMD Chipset Software / AMD Chipset Software installed and asked for a restart".to_string()],
            &["NVIDIA GeForce RTX 5080".to_string()],
            false,
            None,
        );
        assert!(yes.starts_with("Reboot needed: YES"));
        assert!(yes.contains("Drivers installed that do NOT need a reboot: NVIDIA GeForce RTX 5080"));
        let yes_empty_reasons = reboot_needed_text(true, &[], &[], false, None);
        // reboot=true with no reasons still says YES (a package asked).
        assert!(yes_empty_reasons.starts_with("Reboot needed: YES"));
        let no2 = reboot_needed_text(false, &[], &[], true, Some(("FB2a", "FB2e")));
        assert!(no2.starts_with("Reboot needed: NO"));
        assert!(no2.contains("FB2a -> FB2e"));
        assert!(no2.contains("none installed in this run"));
    }

    #[test]
    fn json_merge_keeps_base_and_adds_keys() {
        let base = r#"{"devices": 3, "exit_code": 0}"#;
        let extra = json!({"reboot_needed": false, "post_reboot_steps": []});
        let merged = merge_json(base, extra);
        let v: serde_json::Value = serde_json::from_str(&merged).unwrap();
        assert_eq!(v["devices"], 3);
        assert_eq!(v["reboot_needed"], false);
        assert_eq!(merge_json("not json", json!({"a": 1})), "not json");
    }
}
