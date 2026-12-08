//! Installed GIGABYTE Control Center + related GIGABYTE component detection (registry/files/services).
//! Read-only: registry Uninstall hives (64-bit and WOW6432Node) and the file system. Never installs or changes anything.
#![allow(dead_code)]
use std::path::{Path, PathBuf};

const UNINSTALL_PATHS: [&str; 2] = [
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
    r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
];
const APP_PATHS: [&str; 2] = [
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths",
    r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\App Paths",
];
/// Read-only Uninstall locations: machine-wide (both views) and per-user.
const UNINSTALL_HIVES: [(&str, &str); 3] = [
    ("HKLM", r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
    ("HKLM", r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"),
    ("HKCU", r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
];

/// GIGABYTE install roots under the 64-bit and 32-bit Program Files folders (env vars, not hardcoded drive).
fn gigabyte_roots() -> Vec<PathBuf> {
    ["ProgramFiles", "ProgramFiles(x86)"].iter()
        .filter_map(|v| std::env::var_os(v))
        .map(|base| PathBuf::from(base).join("GIGABYTE"))
        .collect()
}

#[derive(Debug, Clone, Default)] pub struct GigabyteComponent { pub name:String, pub version:String, pub key:String }
#[derive(Debug, Clone, Default)] pub struct GccInstalled { pub version:String, pub exe:Option<PathBuf>, pub install_dir:Option<PathBuf> }

/// One Uninstall entry: registry subkey name plus the values we use.
#[derive(Debug, Clone, Default)]
struct UninstallEntry { key:String, display_name:String, display_version:String, publisher:String, install_location:String }

/// Version embedded in a display name, e.g. "GIGABYTE Control Center 26.10.21.01" -> "26.10.21.01".
fn version_from_name(name: &str) -> Option<String> {
    name.split_whitespace().rev().find(|t| {
        let parts: Vec<&str> = t.split('.').collect();
        parts.len() >= 2 && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    }).map(str::to_string)
}

fn is_gigabyte_entry(e: &UninstallEntry) -> bool {
    let up = |s: &str| s.to_ascii_uppercase();
    up(&e.display_name).contains("GIGABYTE") || up(&e.publisher).contains("GIGABYTE")
}

fn is_gcc_entry(e: &UninstallEntry) -> bool {
    let n = e.display_name.to_ascii_uppercase();
    n.contains("GIGABYTE CONTROL CENTER") || n.starts_with("GCC ")
}

/// Reads every Uninstall subkey from both hives. Missing hives or unreadable keys are skipped.
fn uninstall_entries() -> Vec<UninstallEntry> {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    let mut out = Vec::new();
    for (hive, path) in UNINSTALL_HIVES {
        let root = if hive == "HKCU" { RegKey::predef(HKEY_CURRENT_USER) } else { RegKey::predef(HKEY_LOCAL_MACHINE) };
        let Ok(k) = root.open_subkey(path) else { continue };
        for key in k.enum_keys().flatten() {
            let Ok(sk) = k.open_subkey(&key) else { continue };
            out.push(UninstallEntry {
                key,
                display_name: sk.get_value("DisplayName").unwrap_or_default(),
                display_version: sk.get_value("DisplayVersion").unwrap_or_default(),
                publisher: sk.get_value("Publisher").unwrap_or_default(),
                install_location: sk.get_value("InstallLocation").unwrap_or_default(),
            });
        }
    }
    out
}

/// Version of an entry: DisplayVersion when set, else the version number inside DisplayName.
fn entry_version(e: &UninstallEntry) -> String {
    let v = e.display_version.trim();
    if !v.is_empty() { v.to_string() } else { version_from_name(&e.display_name).unwrap_or_default() }
}

/// True when a file name is the GCC executable (not an uninstaller, setup, updater or crash reporter).
fn is_gcc_exe_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    if !n.ends_with(".exe") { return false; }
    if n.contains("unins") || n.contains("setup") || n.contains("update") || n.contains("crash") { return false; }
    n.starts_with("gcc") || (n.contains("control") && n.contains("center"))
}

/// Executable of a GCC install: first a GCC executable (see `is_gcc_exe_name`) at depth <= 2 under `dir`.
fn find_gcc_exe(dir: &Path) -> Option<PathBuf> {
    let mut stack = vec![(dir.to_path_buf(), 0u8)];
    while let Some((d, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for ent in rd.flatten() {
            let p = ent.path();
            if p.is_dir() {
                if depth < 2 { stack.push((p, depth + 1)); }
                continue;
            }
            if is_gcc_exe_name(&ent.file_name().to_string_lossy()) {
                return Some(p);
            }
        }
    }
    None
}

/// Install dir + exe from the App Paths key (default value = exe path) for GCC.
fn app_path_exe() -> Option<PathBuf> {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    use winreg::RegKey;
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    for path in APP_PATHS {
        let Ok(k) = hklm.open_subkey(path) else { continue };
        for sub in k.enum_keys().flatten() {
            if !(sub.to_ascii_uppercase().contains("GCC") || sub.to_ascii_uppercase().contains("GIGABYTE")) { continue }
            let Ok(sk) = k.open_subkey(&sub) else { continue };
            let def: String = sk.get_value("").unwrap_or_default();
            let p = PathBuf::from(def.trim_matches('"'));
            if p.is_file() { return Some(p); }
        }
    }
    None
}

/// Installed GCC: version from the Uninstall hives (HKLM 64/32-bit and HKCU). `exe` and `install_dir` are
/// file-scan or App Paths results, not registry values: GCC's InstallLocation and UninstallString are empty
/// on the reference PC. None when GCC is not in the Uninstall hives.
pub fn detect() -> Option<GccInstalled> {
    let gcc = uninstall_entries().into_iter().filter(is_gcc_entry)
        .max_by(|a, b| version_cmp(&entry_version(a), &entry_version(b)))?;
    let version = entry_version(&gcc);
    let mut install_dir = None;
    let mut exe = None;
    let loc = gcc.install_location.trim().trim_matches('"');
    if !loc.is_empty() && Path::new(loc).is_dir() {
        install_dir = Some(PathBuf::from(loc));
        exe = find_gcc_exe(Path::new(loc));
    }
    if exe.is_none() {
        exe = app_path_exe();
    }
    if exe.is_none() {
        for r in gigabyte_roots() {
            if r.is_dir() {
                if let Some(p) = find_gcc_exe(&r) {
                    exe = Some(p);
                    break;
                }
            }
        }
    }
    if install_dir.is_none() {
        install_dir = exe.as_ref().and_then(|p| p.parent().map(Path::to_path_buf));
    }
    Some(GccInstalled { version, exe, install_dir })
}

/// Every GIGABYTE-published Uninstall entry (Control Center, Performance Library, Storage Library, A.I. Snatch, ...).
/// Entries present in both hives with the same key and version are reported once.
pub fn gigabyte_components() -> Vec<GigabyteComponent> {
    let mut out: Vec<GigabyteComponent> = Vec::new();
    for e in uninstall_entries().into_iter().filter(is_gigabyte_entry) {
        let version = entry_version(&e);
        if out.iter().any(|c| c.key == e.key && c.version == version) { continue }
        out.push(GigabyteComponent { name: e.display_name.trim().to_string(), version, key: e.key });
    }
    out
}

/// Numeric dotted-version compare (missing parts count as 0; non-numeric parts compare as 0).
fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |s: &str| -> Vec<u64> { s.split('.').map(|p| p.trim().parse().unwrap_or(0)).collect() };
    let (x, y) = (parse(a), parse(b));
    let n = x.len().max(y.len());
    for i in 0..n {
        let (p, q) = (x.get(i).copied().unwrap_or(0), y.get(i).copied().unwrap_or(0));
        match p.cmp(&q) {
            std::cmp::Ordering::Equal => continue,
            o => return o,
        }
    }
    std::cmp::Ordering::Equal
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, ver: &str, publisher: &str) -> UninstallEntry {
        UninstallEntry { key: "k".into(), display_name: name.into(), display_version: ver.into(), publisher: publisher.into(), install_location: String::new() }
    }

    #[test]
    fn version_from_name_takes_last_dotted_number() {
        assert_eq!(version_from_name("GIGABYTE Control Center 26.10.21.01").as_deref(), Some("26.10.21.01"));
        assert_eq!(version_from_name("GIGABYTE Control Center"), None);
        assert_eq!(version_from_name("Tool v2 3.4"), Some("3.4".into()));
    }

    #[test]
    fn display_version_preferred_over_name() {
        let e = entry("GIGABYTE Control Center 26.10.21.01", "26.11.05.01", "GIGABYTE");
        assert_eq!(entry_version(&e), "26.11.05.01");
        let e = entry("GIGABYTE Control Center 26.10.21.01", "", "");
        assert_eq!(entry_version(&e), "26.10.21.01");
    }

    #[test]
    fn gigabyte_and_gcc_matching() {
        assert!(is_gigabyte_entry(&entry("GIGABYTE Performance Library", "26.10.08.01", "")));
        assert!(is_gigabyte_entry(&entry("A.I. Snatch", "1", "GIGABYTE TECHNOLOGY Co., Ltd.")));
        assert!(!is_gigabyte_entry(&entry("NVIDIA Graphics Driver", "621.0", "NVIDIA Corporation")));
        assert!(is_gcc_entry(&entry("GIGABYTE Control Center 26.10.21.01", "", "")));
        assert!(!is_gcc_entry(&entry("GIGABYTE Performance Library", "", "")));
    }

    #[test]
    fn version_compare_is_numeric() {
        use std::cmp::Ordering::*;
        assert_eq!(version_cmp("26.11.05.01", "26.10.21.01"), Greater);
        assert_eq!(version_cmp("26.9.1", "26.10.0"), Less);
        assert_eq!(version_cmp("1.0", "1.0.0.0"), Equal);
    }

    #[test]
    fn find_gcc_exe_missing_dir_is_none() {
        assert!(find_gcc_exe(Path::new(r"Z:\definitely\not\here")).is_none());
    }

    #[test]
    fn detect_and_components_do_not_panic() {
        if let Some(g) = detect() {
            assert!(!g.version.is_empty());
        }
        for c in gigabyte_components() {
            assert!(!c.name.is_empty());
        }
    }
}
