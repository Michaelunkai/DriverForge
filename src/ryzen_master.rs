//! Detect the installed AMD Ryzen Master version: Add/Remove Programs registry entry first, then the
//! exe's file version as fallback / cross-check. Pure parsing is separated so it is unit-testable.

const UNINSTALL: [&str; 2] = [
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
    r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
];
const EXE_CANDIDATES: [&str; 3] = [
    r"C:\Program Files\AMD\RyzenMaster\bin\AMD Ryzen Master.exe",
    r"C:\Program Files\AMD\RyzenMaster\AMD Ryzen Master.exe",
    r"C:\Program Files (x86)\AMD\RyzenMaster\bin\AMD Ryzen Master.exe",
];

#[derive(Debug, PartialEq, Clone)]
pub struct Detected { pub version: String, pub source: &'static str }

/// True for the Ryzen Master product entry (not the Ryzen "app" / chipset / other AMD entries).
pub fn is_ryzen_master(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.contains("ryzen master") || n.contains("ryzenmaster")
}

/// Pick the highest non-empty DisplayVersion among (DisplayName, DisplayVersion) registry rows.
pub fn from_registry_rows(rows: &[(String, String)]) -> Option<String> {
    rows.iter()
        .filter(|(n, v)| is_ryzen_master(n) && !v.trim().is_empty())
        .map(|(_, v)| v.trim().to_string())
        .max_by(|a, b| crate::version::cmp(a, b))
}

/// Normalise a file version such as "2, 14, 0, 2965" or "2.14.0.2965 " to dotted form; None if empty/zero.
pub fn normalize_file_version(raw: &str) -> Option<String> {
    let parts: Vec<&str> = raw.trim().split(|c: char| c == ',' || c == '.').map(|p| p.trim()).filter(|p| !p.is_empty()).collect();
    if parts.is_empty() || !parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit())) { return None; }
    if parts.iter().all(|p| *p == "0") { return None; }
    Some(parts.join("."))
}

/// Combine registry rows and a raw exe file version: registry wins, file version is the fallback.
pub fn combine(rows: &[(String, String)], file_version: Option<&str>) -> Option<Detected> {
    if let Some(v) = from_registry_rows(rows) { return Some(Detected { version: v, source: "registry" }); }
    file_version.and_then(normalize_file_version).map(|v| Detected { version: v, source: "file" })
}

fn registry_rows() -> Vec<(String, String)> {
    use winreg::{enums::*, RegKey};
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let mut out = Vec::new();
    for path in UNINSTALL {
        if let Ok(root) = hklm.open_subkey(path) {
            for k in root.enum_keys().flatten() {
                if let Ok(sk) = root.open_subkey(&k) {
                    if let Ok(n) = sk.get_value::<String, _>("DisplayName") {
                        let v = sk.get_value::<String, _>("DisplayVersion").unwrap_or_default();
                        out.push((n, v));
                    }
                }
            }
        }
    }
    out
}

/// AMD Ryzen Master.exe on this PC.
pub fn exe_path() -> Option<std::path::PathBuf> {
    EXE_CANDIDATES.iter().map(std::path::PathBuf::from).find(|p| p.is_file())
}

fn exe_file_version() -> Option<String> {
    let p = EXE_CANDIDATES.iter().find(|p| std::path::Path::new(p).exists())?;
    let cmd = format!("(Get-Item -LiteralPath '{}').VersionInfo.FileVersion", p);
    let o = std::process::Command::new("powershell.exe").args(["-NoProfile", "-Command", &cmd]).output().ok()?;
    Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// Installed Ryzen Master version on this PC, or None when not installed.
#[allow(dead_code)]
pub fn detect() -> Option<Detected> {
    let rows = registry_rows();
    if let Some(d) = combine(&rows, None) { return Some(d); }
    combine(&rows, exe_file_version().as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn r(n: &str, v: &str) -> (String, String) { (n.to_string(), v.to_string()) }

    #[test]
    fn registry_sample_picks_ryzen_master_only() {
        let rows = vec![r("AMD Chipset Software", "8.02"), r("AMD Ryzen Master", "2.13.0.2800"), r("AMD Ryzen Master", "2.14.0.2965"), r("AMD Software", "24.1")];
        assert_eq!(from_registry_rows(&rows), Some("2.14.0.2965".to_string()));
    }
    #[test]
    fn registry_empty_version_or_absent_is_none() {
        assert_eq!(from_registry_rows(&[r("AMD Ryzen Master", " ")]), None);
        assert_eq!(from_registry_rows(&[r("AMD Chipset Software", "8.02")]), None);
    }
    #[test]
    fn file_version_formats_normalised() {
        assert_eq!(normalize_file_version("2, 14, 0, 2965"), Some("2.14.0.2965".into()));
        assert_eq!(normalize_file_version(" 2.14.0.2965 "), Some("2.14.0.2965".into()));
        assert_eq!(normalize_file_version("0.0.0.0"), None);
        assert_eq!(normalize_file_version("abc"), None);
        assert_eq!(normalize_file_version(""), None);
    }
    #[test]
    fn registry_wins_file_is_fallback() {
        let rows = vec![r("AMD Ryzen Master", "2.14.0.2965")];
        assert_eq!(combine(&rows, Some("2.10.0.1")), Some(Detected { version: "2.14.0.2965".into(), source: "registry" }));
        assert_eq!(combine(&[], Some("2, 12, 0, 1")), Some(Detected { version: "2.12.0.1".into(), source: "file" }));
        assert_eq!(combine(&[], None), None);
    }
}
