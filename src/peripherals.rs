//! Peripheral vendor apps (mouse, keyboard, gamepad). Detects devices by USB vendor id, then asks winget
//! (winget or Microsoft Store source) whether the vendor's app is installed and whether a newer version exists.
//! Pending updates/installs become `InstallKind::Winget` candidates, installed silently by `install()`.
//! Device *drivers* for these peripherals come from the Windows Update/Catalog sweeps; this covers the apps
//! that carry their firmware and driver packages (G HUB, Options+, iCUE, GameSir Nexus, ...).
use crate::provider::{self, Provider};
use crate::types::{Candidate, Device, InstallKind, Outcome};

pub struct App {
    pub name: &'static str,
    /// "winget" or "msstore".
    pub source: &'static str,
    pub id: &'static str,
}

pub struct Peripheral {
    pub vendor: &'static str,
    /// Upper-case fragments searched in hardware/compatible ids.
    pub hwids: &'static [&'static str],
    /// Vendor apps. The first is installed when none of them is present; installed ones are kept updated.
    pub apps: &'static [App],
}

const BOLT: &str = "Logitech Bolt";

pub const PERIPHERALS: &[Peripheral] = &[
    Peripheral {
        vendor: "GameSir",
        hwids: &["VID_3537&", "VID_05AC&PID_055B"],
        apps: &[
            App { name: "GameSir Nexus", source: "msstore", id: "9PMJKF5NSTDR" },
            App { name: "GameSir Connect", source: "winget", id: "GameSir.GameSirConnect" },
            App { name: "GameSir T4k App", source: "winget", id: "GameSir.GameSirT4kApp" },
        ],
    },
    // Bolt receiver (MX / Ergo / business mice and keyboards): G HUB does not manage it, only Options+ does.
    Peripheral {
        vendor: BOLT,
        hwids: &["VID_046D&PID_C548"],
        apps: &[
            App { name: "Logi Options+", source: "winget", id: "Logitech.OptionsPlus" },
            App { name: "Logitech G HUB", source: "winget", id: "Logitech.GHUB" },
        ],
    },
    Peripheral {
        vendor: "Logitech",
        hwids: &["VID_046D&"],
        apps: &[
            App { name: "Logitech G HUB", source: "winget", id: "Logitech.GHUB" },
            App { name: "Logi Options+", source: "winget", id: "Logitech.OptionsPlus" },
        ],
    },
    Peripheral { vendor: "Corsair", hwids: &["VID_1B1C&"], apps: &[App { name: "Corsair iCUE", source: "winget", id: "Corsair.iCUE.5" }] },
    Peripheral { vendor: "Razer", hwids: &["VID_1532&"], apps: &[App { name: "Razer Synapse", source: "winget", id: "RazerInc.RazerInstaller.Synapse4" }] },
    Peripheral { vendor: "SteelSeries", hwids: &["VID_1038&"], apps: &[App { name: "SteelSeries GG", source: "winget", id: "SteelSeries.GG" }] },
    Peripheral { vendor: "8BitDo", hwids: &["VID_2DC8&"], apps: &[App { name: "8BitDo Ultimate Software", source: "msstore", id: "9P5WHWP5V8VZ" }] },
];

pub fn detected<'a>(p: &Peripheral, devices: &'a [Device]) -> Vec<&'a Device> {
    devices
        .iter()
        .filter(|d| {
            d.hardware_ids.iter().chain(d.compat_ids.iter()).chain(std::iter::once(&d.pnp_id)).any(|h| {
                let u = h.to_uppercase();
                p.hwids.iter().any(|f| u.contains(f)) && (p.vendor == BOLT || !u.contains("VID_046D&PID_C548"))
            })
        })
        .collect()
}

fn winget_exe() -> std::path::PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_default();
    let p = base.join("Microsoft").join("WindowsApps").join("winget.exe");
    if p.exists() { p } else { "winget.exe".into() }
}

fn winget(args: &[&str]) -> Result<String, String> {
    let mut cmd = std::process::Command::new(winget_exe());
    cmd.args(args).args(["--accept-source-agreements", "--disable-interactivity"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().map_err(|e| format!("winget not runnable: {e}"))?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Parse `winget list --id <id> -e` output: (installed, available-if-newer). Pure, unit-tested.
pub fn parse_list(text: &str, id: &str) -> Option<(String, Option<String>)> {
    let has_avail = text.lines().any(|l| l.contains("Available") && l.contains("Version"));
    let line = text.lines().find(|l| l.split_whitespace().any(|t| t.eq_ignore_ascii_case(id)))?;
    let toks: Vec<&str> = line.split_whitespace().collect();
    let i = toks.iter().position(|t| t.eq_ignore_ascii_case(id))?;
    let installed = toks.get(i + 1)?.to_string();
    let available = if has_avail { toks.get(i + 2).filter(|t| !matches!(**t, "winget" | "msstore")).map(|s| s.to_string()) } else { None };
    Some((installed, available))
}

/// `Version:` from `winget show` output.
pub fn parse_show_version(text: &str) -> Option<String> {
    text.lines().find_map(|l| l.trim().strip_prefix("Version:").map(|v| v.trim().to_string())).filter(|v| !v.is_empty())
}

fn candidate(vendor: &str, app: &App, installed: Option<String>, latest: String) -> Candidate {
    Candidate {
        vendor: vendor.into(),
        component: app.name.into(),
        installed,
        latest,
        url: format!("winget:{}:{}", app.source, app.id),
        sha256: None,
        size_bytes: None,
        kind: InstallKind::Winget,
        silent_args: Vec::new(),
        needs_reboot_hint: false,
    }
}

struct P;
impl Provider for P {
    fn name(&self) -> &'static str {
        "peripherals"
    }
    fn check(&self, devices: &[Device]) -> Result<Vec<Candidate>, String> {
        crate::log::progress("  Peripherals: checking vendor apps ...");
        let mut out = Vec::new();
        for p in PERIPHERALS {
            let n = detected(p, devices).len();
            crate::log::info(&format!("peripheral vendor checked: {} detected_devices={n}", p.vendor));
            if n == 0 {
                continue;
            }
            let mut any_installed = false;
            for (i, app) in p.apps.iter().enumerate() {
                let t = match winget(&["list", "--id", app.id, "-e", "--source", app.source]) {
                    Ok(t) => t,
                    Err(e) => {
                        provider::note_incomplete(format!("{}: {e}", app.name));
                        continue;
                    }
                };
                if let Some((inst, avail)) = parse_list(&t, app.id) {
                    // Any app of the vendor is enough, except for Bolt: only its own app (the first) counts.
                    any_installed |= p.vendor != BOLT || i == 0;
                    provider::note_app(app.name, Some(&inst), Some(avail.as_deref().unwrap_or(&inst)));
                    if let Some(a) = avail {
                        out.push(candidate(p.vendor, app, Some(inst), a));
                    }
                }
            }
            if !any_installed {
                let app = &p.apps[0];
                let latest = winget(&["show", "--id", app.id, "-e", "--source", app.source]).ok().and_then(|t| parse_show_version(&t)).unwrap_or_else(|| "latest".into());
                provider::note_app(app.name, None, Some(&latest));
                out.push(candidate(p.vendor, app, None, latest));
            }
        }
        crate::log::progress(&format!("  Peripherals: finished, {} candidate(s)", out.len()));
        Ok(out)
    }
}

pub fn provider() -> Box<dyn Provider> {
    Box::new(P)
}

/// Install or upgrade a `winget:<source>:<id>` candidate silently.
pub fn install(c: &Candidate, dry_run: bool) -> Outcome {
    if dry_run {
        return Outcome::DryRun;
    }
    let mut parts = c.url.splitn(3, ':');
    let (Some("winget"), Some(source), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
        return Outcome::Failed(format!("bad winget candidate url: {}", c.url));
    };
    let verb = if c.installed.is_some() { "upgrade" } else { "install" };
    let args = [verb, "--id", id, "-e", "--source", source, "--silent", "--accept-package-agreements", "--force"];
    crate::log::info(&format!("winget {}", args.join(" ")));
    match winget(&args) {
        Ok(t) if t.contains("Successfully installed") || t.contains("No newer package") || t.contains("No available upgrade") => Outcome::Installed,
        Ok(t) => Outcome::Failed(t.lines().filter(|l| !l.trim().is_empty()).last().unwrap_or("winget failed").trim().to_string()),
        Err(e) => Outcome::Failed(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_gamesir_and_logitech_bolt() {
        let d = |id: &str| Device { hardware_ids: vec![id.into()], ..Default::default() };
        let ds = [d(r"USB\VID_3537&PID_109C&REV_0100"), d(r"HID\VID_046D&PID_C548&MI_00")];
        let n = |v: &str| detected(PERIPHERALS.iter().find(|p| p.vendor == v).unwrap(), &ds).len();
        assert_eq!((n("GameSir"), n(BOLT), n("Logitech"), n("Corsair")), (1, 1, 0, 0));
        assert_eq!(PERIPHERALS.iter().find(|p| p.vendor == BOLT).unwrap().apps[0].id, "Logitech.OptionsPlus");
    }

    #[test]
    fn parses_list_with_and_without_upgrade() {
        let up = "Name           Id            Version        Available      Source\n---\nLogitech G HUB Logitech.GHUB 2026.7.1011216 2026.8.1 winget\n";
        assert_eq!(parse_list(up, "Logitech.GHUB"), Some(("2026.7.1011216".into(), Some("2026.8.1".into()))));
        let cur = "Name          Id           Version  Source\n---\nGameSir Nexus 9PMJKF5NSTDR 2.5.26.0 msstore\n";
        assert_eq!(parse_list(cur, "9PMJKF5NSTDR"), Some(("2.5.26.0".into(), None)));
        assert_eq!(parse_list("No installed package found matching input criteria.", "Logitech.OptionsPlus"), None);
    }

    #[test]
    fn parses_show_version() {
        assert_eq!(parse_show_version("Found GameSir Connect [GameSir.GameSirConnect]\nVersion: 1.6.8\n").as_deref(), Some("1.6.8"));
        assert_eq!(parse_show_version("Version: \n"), None);
    }
}
