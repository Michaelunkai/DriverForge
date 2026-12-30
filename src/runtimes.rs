//! Runtime / toolchain companions that drivers and GPU apps depend on.
//! - Microsoft Visual C++ 2015-2022 x64 Redistributable (installed when missing or older than the floor).
//! - GCC (MinGW-w64) presence is reported as an info line (no vendor-signed silent installer exists).
use crate::provider::Provider;
use crate::types::{Candidate, Device, InstallKind};
use crate::version;

/// Current permanent links (the old vs/17 link stops at the 14.4x line).
const VC_URL: &str = "https://aka.ms/vc14/vc_redist.x64.exe";
const VC_URL_X86: &str = "https://aka.ms/vc14/vc_redist.x86.exe";
/// Oldest VC++ runtime accepted as current; anything older is replaced by the latest redistributable.
const VC_FLOOR: &str = "14.40.33810";

struct P;

pub fn parse_vc_version(raw: &str) -> String {
    raw.trim().trim_start_matches(['v', 'V']).to_string()
}

const VC_MANIFESTS: &str = "https://api.github.com/repos/microsoft/winget-pkgs/contents/manifests/m/Microsoft/VCRedist/2015%2B/x64";

/// Newest VC++ redistributable version, looked up live from the winget manifest listing.
/// Falls back to the floor only when that lookup fails (offline), never overriding a live answer.
pub fn vc_latest_live() -> Option<String> {
    let v = match crate::http::get_json(VC_MANIFESTS) {
        Ok(v) => v,
        Err(e) => {
            crate::log::warn(&format!("runtimes: VC++ live lookup failed, using floor {VC_FLOOR}: {e}"));
            return None;
        }
    };
    let Some(items) = v.as_array() else {
        crate::log::warn(&format!("runtimes: VC++ live lookup returned no listing, using floor {VC_FLOOR}"));
        return None;
    };
    let mut best: Option<String> = None;
    for e in items {
        if let Some(n) = e.get("name").and_then(|n| n.as_str()) {
            if n.chars().next().map_or(false, |c| c.is_ascii_digit()) && best.as_deref().map_or(true, |b| version::is_newer(n, b)) {
                best = Some(n.to_string());
            }
        }
    }
    if best.is_none() {
        crate::log::warn(&format!("runtimes: VC++ live listing had no versioned entries, using floor {VC_FLOOR}"));
    }
    best
}

#[allow(dead_code)]
pub fn build_vc(installed: Option<String>) -> Option<Candidate> {
    build_vc_latest(installed, VC_FLOOR)
}

pub fn build_vc_latest(installed: Option<String>, latest: &str) -> Option<Candidate> {
    if let Some(i) = &installed {
        if !version::is_newer(latest, i) {
            return None;
        }
    }
    Some(Candidate {
        vendor: "Microsoft".into(),
        component: "Visual C++ 2015-2022 Redistributable (x64)".into(),
        installed,
        latest: latest.into(),
        url: VC_URL.into(),
        sha256: None,
        size_bytes: None,
        kind: InstallKind::ExeSilent,
        silent_args: vec!["/install".into(), "/quiet".into(), "/norestart".into()],
        needs_reboot_hint: false,
    })
}

/// Same release for 32-bit programs (many games and vendor tools are still x86).
pub fn build_vc_x86(installed: Option<String>, latest: &str) -> Option<Candidate> {
    build_vc_latest(installed, latest).map(|c| Candidate { component: "Visual C++ 2015-2022 Redistributable (x86)".into(), url: VC_URL_X86.into(), ..c })
}

#[cfg(windows)]
fn vc_x86_installed() -> Option<String> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY};
    let k = winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x86", KEY_READ | KEY_WOW64_32KEY)
        .ok()?;
    newest(k.get_value::<String, _>("Version").ok().map(|v| parse_vc_version(&v)), vc_bundle("(x86)"))
}

fn newest(a: Option<String>, b: Option<String>) -> Option<String> {
    match (a, b) { (Some(a), Some(b)) => Some(if version::is_newer(&b, &a) { b } else { a }), (a, b) => a.or(b) }
}

/// Version of the registered "Visual C++ ... Redistributable (arch)" package. The Runtimes key can keep an old
/// number after an update, and the installer then refuses with 1638 on every run.
#[cfg(windows)]
fn vc_bundle(arch: &str) -> Option<String> {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let root = winreg::RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall").ok()?;
    let rows: Vec<(String, String)> = root.enum_keys().flatten().filter_map(|k| root.open_subkey(k).ok())
        .map(|k| (k.get_value("DisplayName").unwrap_or_default(), k.get_value("DisplayVersion").unwrap_or_default())).collect();
    pick_vc_bundle(&rows, arch)
}

fn pick_vc_bundle(rows: &[(String, String)], arch: &str) -> Option<String> {
    rows.iter().filter(|(n, v)| n.starts_with("Microsoft Visual C++") && n.contains("Redistributable") && n.contains(arch) && v.starts_with("14."))
        .map(|(_, v)| v.clone()).max_by(|a, b| version::cmp(a, b))
}
#[cfg(not(windows))]
fn vc_x86_installed() -> Option<String> {
    None
}

#[cfg(windows)]
fn vc_installed() -> Option<String> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY};
    use winreg::RegKey;
    let k = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64", KEY_READ | KEY_WOW64_64KEY)
        .ok()?;
    let v: String = k.get_value("Version").ok()?;
    Some(parse_vc_version(&v))
}
#[cfg(not(windows))]
fn vc_installed() -> Option<String> {
    None
}

// ---------------------------------------------------------------- .NET Desktop Runtime
const DOTNET_INDEX: &str = "https://builds.dotnet.microsoft.com/dotnet/release-metadata/releases-index.json";

/// Stable channels from the live releases index: (channel, latest-runtime, is_lts), newest first.
pub fn parse_dotnet_index(j: &serde_json::Value) -> Vec<(String, String, bool)> {
    let mut v: Vec<(String, String, bool)> = j["releases-index"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|c| {
                    let phase = c["support-phase"].as_str()?;
                    let rt = c["latest-runtime"].as_str()?;
                    if !(phase == "active" || phase == "maintenance") || rt.contains('-') {
                        return None;
                    }
                    Some((c["channel-version"].as_str()?.to_string(), rt.to_string(), c["release-type"].as_str() == Some("lts")))
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort_by(|a, b| version::cmp(&b.1, &a.1));
    v
}

fn dotnet_candidate(installed: Option<String>, channel: &str, latest: &str) -> Candidate {
    Candidate {
        vendor: "Microsoft".into(),
        component: format!(".NET Desktop Runtime {channel} (x64)"),
        installed,
        latest: latest.into(),
        url: format!("https://builds.dotnet.microsoft.com/dotnet/WindowsDesktop/{latest}/windowsdesktop-runtime-{latest}-win-x64.exe"),
        sha256: None,
        size_bytes: None,
        kind: InstallKind::ExeSilent,
        silent_args: vec!["/install".into(), "/quiet".into(), "/norestart".into()],
        needs_reboot_hint: false,
    }
}

/// Every supported channel is kept installed and current: outdated ones are updated, missing ones installed.
pub fn build_dotnet(channels: &[(String, String, bool)], installed: &[String]) -> Vec<Candidate> {
    let mut out = Vec::new();
    for (ch, latest, _) in channels {
        let best = installed
            .iter()
            .filter(|v| v.starts_with(&format!("{ch}.")))
            .max_by(|a, b| version::cmp(a, b))
            .cloned();
        if best.as_deref().map_or(true, |b| version::is_newer(latest, b)) {
            out.push(dotnet_candidate(best, ch, latest));
        }
    }
    out
}

/// One shared framework of one architecture: what Windows Installer registered and what is really on disk.
pub struct Framework { pub aspnet: bool, pub arch: &'static str, pub registered: Vec<String>, pub on_disk: Vec<String> }

fn channel_of(v: &str) -> Option<(u32, String)> {
    let mut p = v.split('.');
    let (a, b) = (p.next()?.parse::<u32>().ok()?, p.next()?.parse::<u32>().ok()?);
    Some((a, format!("{a}.{b}")))
}

/// Channels (.NET 8 and newer) that are registered as installed while no version of them exists on disk: programs
/// built for them do not start, and a normal install does nothing because the package counts as present.
/// Returns (channel, newest registered version).
pub fn broken_channels(registered: &[String], on_disk: &[String]) -> Vec<(String, String)> {
    let mut best: std::collections::BTreeMap<String, String> = Default::default();
    for v in registered.iter().filter(|v| !v.contains('-')) {
        let Some((major, ch)) = channel_of(v) else { continue };
        if major < 8 || on_disk.iter().any(|d| !d.contains('-') && channel_of(d).map_or(false, |x| x.1 == ch)) { continue; }
        let e = best.entry(ch).or_insert_with(|| v.clone());
        if version::is_newer(v, e) { *e = v.clone(); }
    }
    best.into_iter().collect()
}

/// Repair the registered package, or install the channel's newer release when there is one (new files either way).
pub fn build_dotnet_repairs(frameworks: &[Framework], index: &serde_json::Value) -> Vec<Candidate> {
    let mut out = Vec::new();
    for f in frameworks {
        for (ch, reg) in broken_channels(&f.registered, &f.on_disk) {
            let live = index["releases-index"].as_array().into_iter().flatten()
                .find(|c| c["channel-version"].as_str() == Some(ch.as_str())).and_then(|c| c["latest-runtime"].as_str())
                .filter(|v| !v.contains('-') && version::is_newer(v, &reg)).map(str::to_string);
            let (ver, verb) = match live { Some(v) => (v, "/install"), None => (reg, "/repair") };
            let (name, folder, file) = if f.aspnet { ("ASP.NET Core Runtime", "aspnetcore/Runtime", "aspnetcore-runtime") } else { (".NET Desktop Runtime", "WindowsDesktop", "windowsdesktop-runtime") };
            let mut c = dotnet_candidate(None, &ch, &ver);
            c.component = format!("{name} {ch} ({}) files missing", f.arch);
            c.url = format!("https://builds.dotnet.microsoft.com/dotnet/{folder}/{ver}/{file}-{ver}-win-{}.exe", f.arch);
            c.silent_args[0] = verb.into();
            out.push(c);
        }
    }
    out
}

#[cfg(windows)]
fn frameworks() -> Vec<Framework> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY};
    let hklm = winreg::RegKey::predef(HKEY_LOCAL_MACHINE);
    let mut out = Vec::new();
    for (arch, root) in [("x64", r"C:\Program Files\dotnet"), ("x86", r"C:\Program Files (x86)\dotnet")] {
        for (aspnet, name) in [(false, "Microsoft.WindowsDesktop.App"), (true, "Microsoft.AspNetCore.App")] {
            let registered = hklm.open_subkey_with_flags(format!(r"SOFTWARE\dotnet\Setup\InstalledVersions\{arch}\sharedfx\{name}"), KEY_READ | KEY_WOW64_32KEY)
                .map(|k| k.enum_values().flatten().map(|(n, _)| n).collect()).unwrap_or_default();
            let on_disk = std::fs::read_dir(std::path::Path::new(root).join("shared").join(name))
                .map(|r| r.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().to_string()).collect()).unwrap_or_default();
            out.push(Framework { aspnet, arch, registered, on_disk });
        }
    }
    out
}
#[cfg(not(windows))]
fn frameworks() -> Vec<Framework> { Vec::new() }

/// Extract WindowsDesktop.App versions from `dotnet --list-runtimes` output. Not called at runtime
/// (the probe was removed); kept as the offline parser that the provider fixtures exercise.
#[allow(dead_code)]
pub fn parse_list_runtimes(out: &str) -> Vec<String> {
    out.lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            (it.next() == Some("Microsoft.WindowsDesktop.App")).then(|| it.next().map(String::from)).flatten()
        })
        .collect()
}

/// Installed Microsoft.WindowsDesktop.App versions. Registry plus shared-framework folders only:
/// no child process is spawned, so nothing can hang or be hijacked through PATH in an elevated run.
#[cfg(windows)]
fn dotnet_installed() -> Vec<String> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY};
    use winreg::RegKey;
    let v: Vec<String> = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"SOFTWARE\dotnet\Setup\InstalledVersions\x64\sharedfx\Microsoft.WindowsDesktop.App", KEY_READ | KEY_WOW64_64KEY)
        .map(|k| k.enum_values().flatten().map(|(n, _)| n).collect())
        .unwrap_or_default();
    // The registry is not always populated (e.g. after a bundle install): also scan the
    // shared-framework folders.
    let mut roots: Vec<std::path::PathBuf> = Vec::new();
    for var in ["ProgramFiles", "DOTNET_ROOT"] {
        if let Ok(p) = std::env::var(var) {
            let base = std::path::PathBuf::from(p);
            roots.push(if var == "ProgramFiles" { base.join("dotnet") } else { base });
        }
    }
    roots.push(std::path::PathBuf::from(r"C:\Program Files\dotnet"));
    let mut folders: Vec<String> = Vec::new();
    for r in roots {
        if let Ok(rd) = std::fs::read_dir(r.join("shared").join("Microsoft.WindowsDesktop.App")) {
            for e in rd.flatten() {
                if e.path().is_dir() {
                    folders.push(e.file_name().to_string_lossy().to_string());
                }
            }
        }
    }
    merge_dotnet_versions(v, folders)
}

/// Pure merge of registry and folder version names: sorted, deduplicated, empty names dropped.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn merge_dotnet_versions(registry: Vec<String>, folders: Vec<String>) -> Vec<String> {
    let mut v: Vec<String> = registry.into_iter().chain(folders).filter(|s| !s.trim().is_empty()).collect();
    v.sort();
    v.dedup();
    v
}
#[cfg(not(windows))]
fn dotnet_installed() -> Vec<String> {
    vec![]
}

// ---------------------------------------------------------------- DirectX End-User Runtime
const DX_URL: &str = "https://download.microsoft.com/download/1/7/1/1718CCC4-6315-4D8E-9543-8E28A4E18C4C/dxwebsetup.exe";
/// Legacy D3DX DLLs that games and GPU apps import. The June 2010 redist is frozen, so presence
/// of these files (not a version) is the correct "is it installed" signal.
const DX_MARKERS: [&str; 3] = ["d3dx9_43.dll", "d3dx10_43.dll", "d3dcompiler_43.dll"];

pub fn build_directx(missing: &[String]) -> Option<Candidate> {
    if missing.is_empty() {
        return None;
    }
    Some(Candidate {
        vendor: "Microsoft".into(),
        component: "DirectX End-User Runtime (legacy D3DX)".into(),
        installed: None,
        latest: "9.29.1974".into(),
        url: DX_URL.into(),
        sha256: None,
        size_bytes: None,
        kind: InstallKind::ExeSilent,
        silent_args: vec!["/Q".into()],
        needs_reboot_hint: false,
    })
}

fn dx_missing() -> Vec<String> {
    let root = std::env::var_os("SystemRoot").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into());
    DX_MARKERS.iter().filter(|m| !root.join("System32").join(m).is_file()).map(|s| s.to_string()).collect()
}

fn gcc_present() -> bool {
    let on_path = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).any(|d| d.join("gcc.exe").is_file())).unwrap_or(false);
    // Toolchains used through their own variables (Rust linker, cc) or a scoop install are present too.
    let by_var = ["CC", "CC_x86_64_pc_windows_gnu", "CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER"].iter()
        .filter_map(|v| std::env::var_os(v)).any(|p| { let p = std::path::PathBuf::from(p); p.is_absolute() && p.is_file() });
    on_path || by_var
}

impl Provider for P {
    fn name(&self) -> &'static str {
        "runtimes"
    }
    fn check(&self, _devices: &[Device]) -> Result<Vec<Candidate>, String> {
        crate::log::progress("  Runtimes: checking VC++/DirectX/.NET ...");
        if !gcc_present() {
            // A compiler is a developer tool, not something a driver needs: recorded, never reported as a problem.
            crate::log::info("runtimes: GCC (MinGW-w64) not present (developer tool, not needed by any driver)");
        }
        let vc_inst = vc_installed();
        let (vc_latest, vc_live) = match vc_latest_live() {
            Some(v) => (v, true),
            None => (VC_FLOOR.to_string(), false),
        };
        crate::log::info(&format!("runtimes: vc++ installed={:?} latest={} live={}", vc_inst, vc_latest, vc_live));
        let vc_label = if vc_live { "Visual C++ 2015-2022 Redistributable (x64)" } else { "Visual C++ 2015-2022 Redistributable (x64) [floor, no live lookup]" };
        crate::provider::note_app(vc_label, vc_inst.as_deref(), Some(&vc_latest));
        let mut out: Vec<Candidate> = build_vc_latest(vc_inst, &vc_latest).into_iter().collect();
        let vc86 = vc_x86_installed();
        crate::provider::note_app("Visual C++ 2015-2022 Redistributable (x86)", vc86.as_deref(), Some(&vc_latest));
        out.extend(build_vc_x86(vc86, &vc_latest));
        let mut errs = Vec::new();

        let dx = dx_missing();
        crate::log::info(&format!("runtimes: directx missing markers={:?}", dx));
        crate::provider::note_app("DirectX End-User Runtime", if dx.is_empty() { Some("present") } else { None }, Some("current"));
        out.extend(build_directx(&dx));
        crate::provider::note_app("GCC (MinGW-w64)", if gcc_present() { Some("on PATH") } else { None }, None);

        let dn = dotnet_installed();
        crate::log::info(&format!("runtimes: .net desktop installed={:?}", dn));
        match crate::http::get_json(DOTNET_INDEX) {
            Ok(j) => {
                let ch = parse_dotnet_index(&j);
                if ch.is_empty() {
                    errs.push("no supported .NET channel in releases index".to_string());
                }
                for (c, l, _) in &ch {
                    let inst = dn.iter().find(|v| v.starts_with(&format!("{c}.")));
                    crate::provider::note_app(&format!(".NET Desktop Runtime {c}"), inst.map(|s| s.as_str()), Some(l));
                }
                let repairs = build_dotnet_repairs(&frameworks(), &j);
                for r in &repairs { crate::log::progress(&format!("    {}: registered but not on disk, will be repaired ({})", r.component, r.latest)); }
                // A repaired channel is not installed a second time.
                out.extend(build_dotnet(&ch, &dn).into_iter().filter(|c| c.installed.is_some() || !repairs.iter().any(|r| r.url == c.url)));
                out.extend(repairs);
            }
            Err(e) => errs.push(format!(".NET releases index: {e}")),
        }
        // A failed sub-lookup must not hide the others (VC++/DirectX still returned).
        for e in errs {
            crate::provider::note_incomplete(format!("runtimes: {e}"));
        }
        crate::log::progress(&format!("  Runtimes: finished, {} candidate(s)", out.len()));
        Ok(out)
    }
}

pub fn provider() -> Box<dyn Provider> {
    Box::new(P)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_version() {
        assert_eq!(parse_vc_version("v14.44.35211.00"), "14.44.35211.00");
    }
    fn idx() -> serde_json::Value {
        serde_json::json!({"releases-index":[
            {"channel-version":"11.0","latest-runtime":"11.0.0-rc.3.1","support-phase":"go-live","release-type":"sts"},
            {"channel-version":"10.0","latest-runtime":"10.0.14","support-phase":"active","release-type":"lts"},
            {"channel-version":"8.0","latest-runtime":"8.0.33","support-phase":"maintenance","release-type":"lts"},
            {"channel-version":"6.0","latest-runtime":"6.0.36","support-phase":"eol","release-type":"lts"}]})
    }
    #[test]
    fn dotnet_merge_dedupes_and_sorts() {
        let m = merge_dotnet_versions(
            vec!["10.0.15".into(), "8.0.10".into()],
            vec!["10.0.15".into(), "".into(), " ".into(), "10.0.2".into()],
        );
        assert_eq!(m, vec!["10.0.15".to_string(), "10.0.2".to_string(), "8.0.10".to_string()]);
    }
    #[test]
    fn list_runtimes_parsed() {
        let o = "Microsoft.AspNetCore.App 10.0.14 [x]\r\nMicrosoft.WindowsDesktop.App 10.0.14 [C:/dotnet]\n";
        assert_eq!(parse_list_runtimes(o), vec!["10.0.14".to_string()]);
    }
    #[test]
    fn dotnet_index_filters_preview_and_eol() {
        let c = parse_dotnet_index(&idx());
        assert_eq!(c.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), vec!["10.0", "8.0"]);
    }
    #[test]
    fn dotnet_updates_outdated_and_installs_missing_channels() {
        let c = parse_dotnet_index(&idx());
        let u = build_dotnet(&c, &["8.0.10".into(), "8.0.2".into()]);
        assert_eq!(u.len(), 2);
        assert_eq!((u[0].latest.as_str(), u[0].installed.as_deref()), ("10.0.14", None));
        assert_eq!((u[1].latest.as_str(), u[1].installed.as_deref()), ("8.0.33", Some("8.0.10")));
        assert!(build_dotnet(&c, &["8.0.33".into(), "10.0.14".into()]).is_empty());
        let n = build_dotnet(&c, &[]);
        assert_eq!(n.len(), 2);
        assert_eq!(n[0].latest, "10.0.14");
        assert!(n[0].url.ends_with("windowsdesktop-runtime-10.0.14-win-x64.exe"));
    }
    #[test]
    fn registered_runtime_without_files_is_repaired() {
        // Real case 2026-12-30: 8.0, 9.0 and 10.0 registered, only 11.0.1 on disk.
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let reg = s(&["6.0.36", "8.0.33", "8.0.34", "9.0.23", "10.0.16", "11.0.0-rc.1.2", "11.0.1"]);
        assert_eq!(broken_channels(&reg, &s(&["11.0.1"])), vec![("10.0".into(), "10.0.16".into()), ("8.0".into(), "8.0.34".into()), ("9.0".into(), "9.0.23".into())]);
        assert!(broken_channels(&reg, &s(&["8.0.25", "9.0.1", "10.0.2", "11.0.1"])).is_empty());
        let f = |aspnet, reg: &[&str]| Framework { aspnet, arch: "x64", registered: s(reg), on_disk: vec![] };
        let c = build_dotnet_repairs(&[f(false, &["10.0.14"]), f(true, &["9.0.23"]), f(false, &["8.0.20"])], &idx());
        assert_eq!((c[0].silent_args[0].as_str(), c[0].latest.as_str()), ("/repair", "10.0.14"));
        assert!(c[0].url.ends_with("WindowsDesktop/10.0.14/windowsdesktop-runtime-10.0.14-win-x64.exe"));
        assert!(c[1].url.ends_with("aspnetcore/Runtime/9.0.23/aspnetcore-runtime-9.0.23-win-x64.exe"));
        assert_eq!((c[2].silent_args[0].as_str(), c[2].latest.as_str()), ("/install", "8.0.33"));
    }
    #[test]
    fn vc_version_comes_from_the_newest_registration() {
        let rows = [("Microsoft Visual C++ v14 Redistributable (x86) - 14.52.37029".to_string(), "14.52.37029.0".to_string()), ("Microsoft Visual C++ 2022 X86 Debug Runtime - 14.44.35211".to_string(), "14.44.35211".to_string())];
        assert_eq!(pick_vc_bundle(&rows, "(x86)").as_deref(), Some("14.52.37029.0"));
        assert_eq!(pick_vc_bundle(&rows, "(x64)"), None);
        assert_eq!(newest(Some("14.44.35211.00".into()), Some("14.52.37029.0".into())).as_deref(), Some("14.52.37029.0"));
    }
    #[test]
    fn directx_only_when_markers_missing() {
        assert!(build_directx(&[]).is_none());
        assert!(build_directx(&["d3dx9_43.dll".into()]).is_some());
    }
    #[test]
    fn candidate_rules() {
        assert!(build_vc(None).is_some());
        assert!(build_vc(Some("14.30.1.0".into())).is_some());
        assert!(build_vc(Some("14.44.35211.0".into())).is_none());
        let x86 = build_vc_x86(Some("14.44.35211.00".into()), "14.52.37029.0").unwrap();
        assert!(x86.url.ends_with("vc_redist.x86.exe") && x86.component.contains("(x86)"));
        assert!(build_vc_x86(Some("14.52.37029.00".into()), "14.52.37029.0").is_none(), "14.52.37029.00 equals 14.52.37029.0");
    }
}
