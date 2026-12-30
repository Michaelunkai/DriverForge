//! Control Center's "Update Center": the drivers and tools GIGABYTE offers for this exact PC, read live from
//! GIGABYTE's own library and installed silently. Everything it offers is installed, except Norton (never) and the
//! BIOS (only through `updatebios`, which checks it against the official page first) and device firmware (reported only).
use crate::installer;
use crate::types::{Candidate, InstallKind, Outcome};
use serde::Deserialize;
use std::os::windows::process::CommandExt;
use std::time::Duration;

/// GIGABYTE's download folder for Update Center packages.
const BASE: &str = "https://mb.download.gigabyte.com/FileList/Swhttp/DriverUpd/";
const SCRIPT: &str = include_str!("update_center.ps1");
const LIST_LIMIT: Duration = Duration::from_secs(60);
const INSTALL_LIMIT: Duration = Duration::from_secs(20 * 60);

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Item {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub link: String,
    #[serde(default)]
    pub new_version: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub require_restart: bool,
}

/// Why an offered item is not installed; None = install it.
pub fn skip_reason(i: &Item) -> Option<&'static str> {
    let t = format!("{} {}", i.name, i.link).to_ascii_lowercase();
    if ["norton", "antivirus", "/nis"].iter().any(|w| t.contains(w)) {
        return Some("Norton is never installed");
    }
    if t.contains("/bios/") || i.name.to_ascii_lowercase().contains("bios") {
        return Some("BIOS updates run only through updatebios");
    }
    // GIGABYTE names them "Firmware Update 5701_1", "Dongle FW Update 5702", ".../IteMonitorFw900/...".
    if t.contains("firmware") || t.contains("fw update") || t.contains("fwupdate") || t.contains("monitorfw") || t.contains("/fw") {
        return Some("firmware: a failed flash can break the device, so install it yourself in Control Center");
    }
    if !i.link.starts_with(BASE) || i.link.contains("..") {
        return Some("not on GIGABYTE's download server");
    }
    if installed(i).is_some_and(|v| !crate::version::is_newer(&i.new_version, &v)) {
        return Some("already installed");
    }
    None
}

fn installed(i: &Item) -> Option<String> {
    let v = i.version.trim();
    v.starts_with(|c: char| c.is_ascii_digit()).then(|| v.to_string())
}

/// Pure: every item of the script's "LIST <json>" lines, once.
pub fn parse(out: &str) -> Result<Vec<Item>, String> {
    let mut all: Vec<Item> = Vec::new();
    let mut seen = false;
    for l in out.lines().filter_map(|l| l.trim_start_matches('\u{feff}').strip_prefix("LIST ")) {
        seen = true;
        let items: Vec<Item> = serde_json::from_str(l.trim()).map_err(|e| format!("unreadable list: {e}"))?;
        for i in items {
            if !all.iter().any(|x| x.link == i.link) {
                all.push(i);
            }
        }
    }
    if seen { Ok(all) } else { Err("Control Center returned no list".into()) }
}

fn ready() -> bool {
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
    std::path::Path::new(&pf).join(r"GIGABYTE\Control Center\Lib\GBT_MB_Update\GBT_MB_Update.dll").is_file()
}

/// The live list (about 3 seconds). Tried twice: the first call after an install may hit a file still in use.
pub fn list() -> Result<Vec<Item>, String> {
    let mut last = String::new();
    for _ in 0..2 {
        match query() {
            Ok(v) => return Ok(v),
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn query() -> Result<Vec<Item>, String> {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    let ps = format!("{}\\System32\\WindowsPowerShell\\v1.0\\powershell.exe", std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()));
    // The script goes in through stdin: no file is written anywhere.
    let mut c = Command::new(ps)
        .args(["-NoProfile", "-NonInteractive", "-STA", "-ExecutionPolicy", "Bypass", "-Command", "Invoke-Expression ([Console]::In.ReadToEnd())"])
        .env_remove("LIB").env_remove("INCLUDE")
        .creation_flags(0x0800_0000)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().map_err(|e| e.to_string())?;
    if let Some(mut i) = c.stdin.take() { i.write_all(SCRIPT.as_bytes()).map_err(|e| e.to_string())?; }
    let mut so = c.stdout.take().ok_or("no output")?;
    let mut se = c.stderr.take().ok_or("no output")?;
    let a = std::thread::spawn(move || { let mut b = Vec::new(); let _ = so.read_to_end(&mut b); b });
    let b = std::thread::spawn(move || { let mut b = Vec::new(); let _ = se.read_to_end(&mut b); b });
    let end = std::time::Instant::now() + LIST_LIMIT;
    loop {
        match c.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < end => std::thread::sleep(Duration::from_millis(100)),
            _ => { let _ = c.kill(); let _ = c.wait(); return Err(format!("no answer within {} s", LIST_LIMIT.as_secs())); }
        }
    }
    let out = String::from_utf8_lossy(&a.join().unwrap_or_default()).to_string();
    let err = String::from_utf8_lossy(&b.join().unwrap_or_default()).trim().to_string();
    parse(&out).map_err(|e| if err.is_empty() { e } else { format!("{e}: {}", err.lines().next().unwrap_or("")) })
}

fn candidate(i: &Item) -> Candidate {
    Candidate {
        vendor: "GIGABYTE".into(),
        component: i.name.split_whitespace().collect::<Vec<_>>().join(" "),
        installed: installed(i),
        latest: i.new_version.clone(),
        url: i.link.clone(),
        sha256: None,
        size_bytes: None,
        kind: InstallKind::ZipThenSetup,
        silent_args: vec!["-s".into()],
        needs_reboot_hint: i.require_restart,
    }
}

/// True for a candidate made here.
pub fn is_ours(c: &Candidate) -> bool {
    c.vendor == "GIGABYTE" && c.url.starts_with(BASE)
}

/// Everything Update Center offers for this PC right now, minus what is never installed.
pub fn check() -> Vec<Candidate> {
    if !ready() || !installer::is_admin() {
        return Vec::new();
    }
    let items = match list() {
        Ok(v) => v,
        Err(e) => {
            crate::provider::note_incomplete(format!("GIGABYTE Update Center could not be read: {e}"));
            return Vec::new();
        }
    };
    crate::log::progress(&format!("  GIGABYTE Update Center: {} item(s) offered for this PC", items.len()));
    let mut out = Vec::new();
    for i in &items {
        let c = candidate(i);
        let have = c.installed.as_deref().unwrap_or("none").to_string();
        match skip_reason(i) {
            Some(why) => crate::log::progress(&format!("    {}: skipped ({why})", c.component)),
            None => {
                crate::log::progress(&format!("    {}: installed {have} -> latest {}", c.component, c.latest));
                out.push(c);
            }
        }
    }
    out
}

/// Install one verified package the way Update Center does (`-s`), then ask the list again: it must be gone.
pub fn install(setup: &std::path::Path, c: &Candidate) -> Outcome {
    let code = match installer::run_with_timeout(setup, &c.silent_args, INSTALL_LIMIT) {
        Ok(v) => v,
        Err(e) => return Outcome::Failed(format!("{}: {e}", c.component)),
    };
    let still = match list() {
        Ok(v) => v.iter().any(|i| i.link == c.url && skip_reason(i).is_none()),
        Err(_) => !matches!(code, 0 | 1641 | 3010),
    };
    let restart = matches!(code, 1641 | 3010) || c.needs_reboot_hint;
    match (still, restart) {
        (false, true) => Outcome::InstalledRebootNeeded,
        (false, false) => Outcome::Installed,
        // A driver in use is replaced at the next restart; until then the old version is still reported.
        (true, true) => Outcome::InstalledRebootNeeded,
        (true, false) => Outcome::Failed(format!("{}: installer ended with code {code}, but Update Center still offers it", c.component)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Real list of this PC (2026-12-30), shortened.
    const REAL: &str = r#"LIST [{"FileSize":"837MB","GroupName":0,"ItemType":1,"Link":"https:\/\/mb.download.gigabyte.com\/FileList\/Swhttp\/DriverUpd\/ANTIVIRUS\/NORTON\/378_25.9_SETUP.EXE","Name":"Norton Internet Security(NIS)","NewVersion":"25.9","RequireRestart":false,"Version":"N\/A"},{"FileSize":"166MB","GroupName":0,"ItemType":0,"Link":"https:\/\/mb.download.gigabyte.com\/FileList\/Swhttp\/DriverUpd\/AUDIO\/REALTEKDCH\/612_6.0.9971.1_SETUP.EXE","Name":"Realtek  High Definition Audio Driver(DCH)","NewVersion":"6.0.9971.1","RequireRestart":false,"Version":"6.0.9927.1"}]"#;

    #[test]
    fn everything_but_norton_is_installed() {
        let v = parse(REAL).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(skip_reason(&v[0]), Some("Norton is never installed"));
        assert_eq!(skip_reason(&v[1]), None);
        let c = candidate(&v[1]);
        assert_eq!((c.component.as_str(), c.installed.as_deref(), c.latest.as_str()), ("Realtek High Definition Audio Driver(DCH)", Some("6.0.9927.1"), "6.0.9971.1"));
        assert!(is_ours(&c) && crate::gcc::is_gcc(&c) && crate::http::host_ok(&c.url));
    }

    #[test]
    fn bios_foreign_links_and_older_versions_are_not_installed() {
        let i = |name: &str, link: &str, v: &str| Item { name: name.into(), link: link.into(), new_version: "2.0".into(), version: v.into(), require_restart: false };
        assert!(skip_reason(&i("MB BIOS", "https://mb.download.gigabyte.com/FileList/BIOS/x.zip", "1.0")).is_some());
        assert!(skip_reason(&i("Tool", "https://evil.example/x.exe", "N/A")).is_some());
        assert!(skip_reason(&i("Tool", &format!("{BASE}../x.exe"), "N/A")).is_some());
        for (n, l) in [("Firmware Update 5701_1", "a.exe"), ("Dongle FW Update 5702", "b.exe"), ("ITE Monitor", "Utility/Gigabyte/IteMonitorFw900/c.exe")] {
            assert!(skip_reason(&i(n, &format!("{BASE}{l}"), "N/A")).is_some_and(|r| r.starts_with("firmware")), "{n}");
        }
        assert_eq!(skip_reason(&i("Tool", &format!("{BASE}x.exe"), "2.1")), Some("already installed"));
        assert_eq!(skip_reason(&i("Tool", &format!("{BASE}x.exe"), "N/A")), None);
    }

    #[test]
    fn empty_list_is_fine_but_no_list_is_an_error() {
        assert_eq!(parse("LIST []").unwrap(), Vec::new());
        assert!(parse("").is_err() && parse("LIST {oops").is_err());
    }
}

#[cfg(test)]
mod live {
    use super::*;

    /// Real download, signature check and silent install of the audio package this PC already runs (same version).
    #[test]
    #[ignore = "reinstalls the audio driver on this PC"]
    fn live_package_installs_silently() {
        let i = Item { name: "Realtek High Definition Audio Driver(DCH)".into(), link: format!("{BASE}AUDIO/REALTEKDCH/612_6.0.9971.1_SETUP.EXE"), new_version: "6.0.9971.1".into(), version: "N/A".into(), require_restart: false };
        let t = std::time::Instant::now();
        let o = crate::gcc::install(&candidate(&i), false);
        println!("{o:?} in {:?}; offered now: {:?}", t.elapsed(), list().map(|v| v.iter().map(|i| (i.name.clone(), skip_reason(i))).collect::<Vec<_>>()));
        assert!(matches!(o, Outcome::Installed | Outcome::InstalledRebootNeeded), "{o:?}");
    }
}
