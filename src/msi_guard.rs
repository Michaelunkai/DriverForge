//! Windows Installer source guard: AMD MSI products registered with a missing cached package or a
//! missing source folder make Windows pop up "The feature you are trying to use is on a network
//! resource that is unavailable". This module finds such products, keeps a permanent copy of their msi
//! in a stable folder, registers it as the source and repairs in place (REINSTALL=ALL, nothing removed).
//! Every msiexec call is silent (/qn) so no installer dialog can ever appear.
use std::path::{Path, PathBuf};

/// Permanent MSI source copies live in <exe folder>\.state\msi-cache (never on C:).
pub fn cache_dir() -> String { crate::log::state_dir().join("msi-cache").to_string_lossy().into_owned() }
fn backup_dir() -> String { crate::log::state_dir().join("msi-backup").to_string_lossy().into_owned() }

#[derive(Debug, Clone, PartialEq)]
pub struct MsiReg {
    pub key: String,
    pub name: String,
    pub package_name: String,
    pub local_package: Option<String>,
    pub last_source: Option<String>,
}

/// "n;1;C:\dir\" -> "C:\dir\"
pub fn source_path(last_used: &str) -> String {
    let mut parts = last_used.splitn(3, ';');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(_), Some(_), Some(p)) => p.to_string(),
        _ => last_used.to_string(),
    }
}

/// Packed registry product key (32 hex) -> ProductCode GUID.
pub fn product_code(key: &str) -> String {
    let k: Vec<char> = key.chars().collect();
    if k.len() != 32 { return format!("(unknown, odd key {key})"); }
    let rev = |a: usize, b: usize| k[a..b].iter().rev().collect::<String>();
    let sw = |a: usize, b: usize| k[a..b].chunks(2).map(|c| format!("{}{}", c[1], c[0])).collect::<String>();
    format!("{{{}-{}-{}-{}-{}}}", rev(0, 8), rev(8, 12), rev(12, 16), sw(16, 20), sw(20, 32))
}

/// One-line registration detail for the log: ProductCode, LocalPackage, SourceList.
pub fn registration_detail(r: &MsiReg) -> String {
    format!(
        "ProductCode={} LocalPackage={} SourceList={}",
        product_code(&r.key),
        r.local_package.as_deref().unwrap_or("(none)"),
        r.last_source.as_deref().unwrap_or("(none)")
    )
}

/// Reason string when the registration is broken, None when healthy.
pub fn diagnose(r: &MsiReg, exists: &dyn Fn(&str) -> bool) -> Option<String> {
    let mut why = vec![];
    match &r.local_package {
        Some(p) if exists(p) => {}
        Some(p) => why.push(format!("cached package missing: {p}")),
        None => why.push("no cached package registered".to_string()),
    }
    if let Some(s) = &r.last_source {
        let dir = source_path(s);
        let file = format!("{}{}", dir, r.package_name);
        if !exists(&file) {
            why.push(format!("source missing: {file}"));
        }
    }
    if why.is_empty() { None } else { Some(why.join("; ")) }
}

const QUIET: [&str; 3] = ["/qn", "/norestart", "REBOOT=ReallySuppress"];

/// Silent install args: never any UI.
pub fn install_args(msi: &str) -> Vec<String> {
    let mut a = vec!["/i".to_string(), msi.to_string()];
    a.extend(QUIET.iter().map(|s| s.to_string()));
    a
}

/// In-place repair from the given msi: reinstalls all features, removes nothing.
pub fn repair_args(msi: &str) -> Vec<String> {
    let mut a = vec!["/i".to_string(), msi.to_string(), "REINSTALL=ALL".to_string(), "REINSTALLMODE=vomus".to_string()];
    a.extend(QUIET.iter().map(|s| s.to_string()));
    a
}

/// True when every argument set keeps msiexec fully silent.
// Retained: silent-args check for MSI install paths; unit-tested.
#[allow(dead_code)]
pub fn is_silent(args: &[String]) -> bool {
    args.iter().any(|a| a.eq_ignore_ascii_case("/qn")) && !args.iter().any(|a| a.eq_ignore_ascii_case("/qb") || a.eq_ignore_ascii_case("/passive"))
}

fn cached_copy(package_name: &str) -> PathBuf {
    Path::new(&cache_dir()).join(package_name)
}

/// Look for a usable copy of the msi: the permanent cache first, then below C:\AMD (depth-limited).
fn find_msi(package_name: &str) -> Option<PathBuf> {
    let c = cached_copy(package_name);
    if c.is_file() { return Some(c); }
    fn walk(d: &Path, name: &str, depth: u32) -> Option<PathBuf> {
        if depth == 0 { return None; }
        for e in std::fs::read_dir(d).ok()?.flatten() {
            let p = e.path();
            if p.is_dir() {
                if let Some(f) = walk(&p, name, depth - 1) { return Some(f); }
            } else if p.file_name().map(|n| n.to_string_lossy().eq_ignore_ascii_case(name)).unwrap_or(false) {
                return Some(p);
            }
        }
        None
    }
    // C:\AMD plus the per-user folder the AMD installer really extracts to:
    // %APPDATA%\AMD\Chipset_Software\{GUID}\ (also every other profile and the SYSTEM profile).
    msi_search_roots().iter().find_map(|r| walk(r, package_name, 8))
}

/// Folders where the AMD installer leaves its extracted msi.
pub fn msi_search_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = vec![PathBuf::from(r"C:\AMD")];
    if let Some(a) = std::env::var_os("APPDATA") { roots.push(Path::new(&a).join("AMD")); }
    if let Ok(rd) = std::fs::read_dir(r"C:\Users") {
        for e in rd.flatten() { roots.push(e.path().join(r"AppData\Roaming\AMD")); }
    }
    roots.push(PathBuf::from(r"C:\Windows\System32\config\systemprofile\AppData\Roaming\AMD"));
    roots.push(PathBuf::from(r"C:\Temp\DriverForge-staging"));
    roots
}

/// Copy `src` into `dir` (the permanent cache) and verify the bytes match. Returns the cached path.
pub fn cache_copy_into(src: &Path, dir: &Path) -> Result<PathBuf, String> {
    let name = src.file_name().ok_or("source has no file name")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let dst = dir.join(name);
    if dst != src {
        std::fs::copy(src, &dst).map_err(|e| format!("copy {} -> {}: {e}", src.display(), dst.display()))?;
    }
    let (a, b) = (std::fs::read(src).map_err(|e| e.to_string())?, std::fs::read(&dst).map_err(|e| e.to_string())?);
    if a != b { return Err(format!("hash mismatch after copy to {}", dst.display())); }
    Ok(dst)
}

/// Keep a permanent verified copy of `package_name` in the cache: from the cache itself, or from the
/// AMD installer's extraction folder (C:\AMD). Returns the cached path when a source was found.
pub fn keep_permanent_copy(package_name: &str) -> Option<PathBuf> {
    let src = find_msi(package_name)?;
    match cache_copy_into(&src, Path::new(&cache_dir())) {
        Ok(p) => { crate::log::info(&format!("msi-cache: permanent copy {} ({} bytes)", p.display(), std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0))); Some(p) }
        Err(e) => { crate::log::warn(&format!("msi-cache: cannot keep copy of {package_name}: {e}")); None }
    }
}

/// Run-end cleanup of what the AMD installers leave on C: (installed products in C:\AMD\...\Binaries stay).
/// First every registered AMD msi gets a verified copy in the F: cache and its SourceList is pointed there,
/// so repairs never need C:\AMD again; then the extraction folder and installer logs are removed
/// (logs moved to the state folder). Returns log lines.
pub fn clean_c_leftovers() -> Vec<String> {
    let mut lines = vec![];
    let dir = format!("{}\\", cache_dir());
    for r in scan() {
        if r.package_name.is_empty() { continue; }
        if keep_permanent_copy(&r.package_name).is_some() {
            match set_source(&r.key, &dir) {
                Ok(()) => lines.push(format!("C: cleanup: {} repair source -> {dir}", r.name)),
                Err(e) => lines.push(format!("C: cleanup: source of {} not moved: {e}", r.name)),
            }
        }
    }
    let logs = crate::log::state_dir().join("amd-logs");
    let _ = std::fs::create_dir_all(&logs);
    for d in [r"C:\AMD\Chipset_Software\Logs", r"C:\AMD\Chipset_Software_Backup\Logs"] {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        for e in rd.flatten() {
            let to = logs.join(format!("{}-{}", if d.contains("Backup") { "backup" } else { "main" }, e.file_name().to_string_lossy()));
            let _ = std::fs::copy(e.path(), &to);
        }
    }
    for d in [r"C:\AMD\Chipset_Software\Packages", r"C:\AMD\Chipset_Software\Logs", r"C:\AMD\Chipset_Software_Backup", r"C:\Temp\DriverForge-staging"] {
        if Path::new(d).exists() {
            match std::fs::remove_dir_all(d) {
                Ok(()) => lines.push(format!("C: cleanup: removed {d}")),
                Err(e) => lines.push(format!("C: cleanup: {d} not removed: {e}")),
            }
        }
    }
    // Empty parents only (an installed product under Binaries keeps them).
    let _ = std::fs::remove_dir(r"C:\AMD\Chipset_Software");
    let _ = std::fs::remove_dir(r"C:\AMD");
    lines
}

/// All AMD-named MSI products registered on this PC.
pub fn scan() -> Vec<MsiReg> {
    use winreg::{enums::*, RegKey};
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let mut out = vec![];
    let Ok(products) = hklm.open_subkey(r"SOFTWARE\Classes\Installer\Products") else { return out };
    for key in products.enum_keys().flatten() {
        let Ok(pk) = products.open_subkey(&key) else { continue };
        let name: String = pk.get_value("ProductName").unwrap_or_default();
        if !name.to_ascii_lowercase().contains("amd") { continue; }
        let sl = pk.open_subkey("SourceList").ok();
        let package_name: String = sl.as_ref().and_then(|s| s.get_value("PackageName").ok()).unwrap_or_default();
        let last_source: Option<String> = sl.as_ref().and_then(|s| s.get_value("LastUsedSource").ok());
        let local_package: Option<String> = hklm
            .open_subkey(format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Installer\UserData\S-1-5-18\Products\{key}\InstallProperties"))
            .ok()
            .and_then(|k| k.get_value("LocalPackage").ok());
        out.push(MsiReg { key, name, package_name, local_package, last_source });
    }
    out
}

/// Point the product's SourceList at `dir` (with trailing backslash) so repairs find the msi.
fn set_source(key: &str, dir: &str) -> Result<(), String> {
    use winreg::{enums::*, RegKey};
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let sl = hklm
        .open_subkey_with_flags(format!(r"SOFTWARE\Classes\Installer\Products\{key}\SourceList"), KEY_ALL_ACCESS)
        .map_err(|e| format!("open SourceList: {e}"))?;
    sl.set_value("LastUsedSource", &format!("n;1;{dir}")).map_err(|e| format!("LastUsedSource: {e}"))?;
    let (net, _) = sl.create_subkey("Net").map_err(|e| format!("Net: {e}"))?;
    net.set_value("1", &dir.to_string()).map_err(|e| format!("Net\\1: {e}"))?;
    Ok(())
}

/// Policy cleanup: earlier builds set DisableBrowse=1. That policy also makes Windows Installer reject
/// adding a NEW source to an already-registered product, so the AMD chainer's reconfigure of AMD PSP
/// Driver failed (1729 -> 1625) and the whole AMD chipset install returned 1603 / exit 2.
/// Remove the value (pre-seeded SourceLists + dialog_guard keep installs prompt-free). Returns the old value.
pub fn clear_disable_browse() -> Result<Option<u32>, String> {
    use winreg::{enums::*, RegKey};
    let Ok(k) = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"SOFTWARE\Policies\Microsoft\Windows\Installer", KEY_ALL_ACCESS) else { return Ok(None) };
    let old: Option<u32> = k.get_value("DisableBrowse").ok();
    if old.is_some() {
        k.delete_value("DisableBrowse").map_err(|e| format!("DisableBrowse delete: {e}"))?;
    }
    Ok(old)
}

/// Pre-seed SourceList (LastUsedSource + Net) of EVERY AMD product to the cache folder, before any
/// msiexec/AMD installer runs, even when no msi copy exists yet. `writer` does the registry write.
pub fn preseed_with(regs: &[MsiReg], writer: &dyn Fn(&str, &str) -> Result<(), String>) -> Vec<String> {
    let dir = format!("{}\\", cache_dir());
    let mut lines = vec![];
    for r in regs {
        match writer(&r.key, &dir) {
            Ok(()) => lines.push(format!("MSI guard: pre-seeded SourceList of {} -> {dir}", r.name)),
            Err(e) => lines.push(format!("MSI guard: pre-seed failed for {}: {e}", r.name)),
        }
    }
    lines
}

/// Preflight at every run start. `heal=false` (dry-run) only reports. Returns log lines.
pub fn preflight(heal: bool) -> Vec<String> {
    let exists = |p: &str| Path::new(p).exists();
    let regs = scan();
    let mut lines = vec![];
    if heal {
        let _ = std::fs::create_dir_all(cache_dir());
        match clear_disable_browse() {
            Ok(Some(v)) => lines.push(format!("MSI guard: DisableBrowse policy removed (was {v}); new MSI sources allowed")),
            Ok(None) => lines.push("MSI guard: DisableBrowse policy not set (ok)".into()),
            Err(e) => lines.push(format!("MSI guard: DisableBrowse cleanup failed: {e}")),
        }
        lines.extend(preseed_with(&regs, &set_source));
    }
    lines.extend(preflight_with(&regs, heal, &exists, &heal_one));
    #[cfg(windows)]
    lines.extend(heal_windows_temp_acl(heal));
    #[cfg(windows)]
    lines.extend(drop_stale_arp(heal));
    lines
}

/// Testable core: for every registration verify LocalPackage + SourceList, call `fixer` when broken, log each fix.
pub fn preflight_with(regs: &[MsiReg], heal: bool, exists: &dyn Fn(&str) -> bool, fixer: &dyn Fn(&MsiReg) -> Result<String, String>) -> Vec<String> {
    let mut lines = vec![format!("MSI guard: {} AMD MSI products checked", regs.len())];
    for r in regs {
        let Some(why) = diagnose(r, exists) else { continue };
        lines.push(format!("MSI guard: BROKEN {} (product key {}, package {}): {why}", r.name, r.key, r.package_name));
        lines.push(format!("MSI guard: BROKEN-DETAIL {}: {}; missing source = {}", r.name, registration_detail(r), why));
        if !heal { lines.push(format!("MSI guard: would heal {} from a stable source", r.name)); continue; }
        match fixer(r) {
            Ok(m) => lines.push(format!("MSI guard: FIXED {}: {m}", r.name)),
            Err(e) => lines.push(format!("MSI guard: fix failed for {}: {e}", r.name)),
        }
    }
    lines
}

/// Registry keys that make up one MSI product registration (machine context).
pub fn registration_keys(key: &str) -> Vec<String> {
    vec![
        format!(r"HKLM\SOFTWARE\Classes\Installer\Products\{key}"),
        format!(r"HKLM\SOFTWARE\Classes\Installer\Features\{key}"),
        format!(r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Installer\UserData\S-1-5-18\Products\{key}"),
    ]
}

/// "{0B86B4E2-F481-4FF9-B8D6-998DBCB4F4E3}" -> packed 32-char product key used under Installer\Products.
pub fn pack_guid(g: &str) -> Option<String> {
    let h: String = g.trim_matches(|c| c == '{' || c == '}').to_string();
    let p: Vec<&str> = h.split('-').collect();
    if p.len() != 5 || p[0].len() != 8 || p[1].len() != 4 || p[2].len() != 4 || p[3].len() != 4 || p[4].len() != 12 || !h.chars().all(|c| c == '-' || c.is_ascii_hexdigit()) { return None; }
    let rev = |s: &str| s.chars().rev().collect::<String>();
    let swap = |s: &str| s.as_bytes().chunks(2).map(|c| format!("{}{}", c[1] as char, c[0] as char)).collect::<String>();
    Some(format!("{}{}{}{}{}", rev(p[0]), rev(p[1]), rev(p[2]), swap(p[3]), swap(p[4])).to_ascii_uppercase())
}

/// Pure: product GUID of an ARP uninstall string like "MsiExec.exe /X{guid}" / "msiexec /x {guid} /qr".
pub fn msi_guid_of_uninstall(s: &str) -> Option<String> {
    let l = s.to_ascii_lowercase();
    if !l.contains("msiexec") { return None; }
    let a = s.find('{')?; let b = s[a..].find('}')? + a;
    Some(s[a..=b].to_string())
}

/// icacls arguments that restore the Windows default rights on %SystemRoot%\Temp: BUILTIN\Users may traverse
/// and create files/folders, CREATOR OWNER gets full control of what it creates. Without them Windows Installer
/// custom actions fail with Error 2503/2502 and the AMD chipset installer ends with 1603 / exit 2.
/// SIDs are used so it works on every Windows language. Granting is idempotent (merges with existing ACEs).
pub fn windows_temp_acl_args(temp: &str) -> Vec<String> {
    vec![
        temp.to_string(),
        "/grant".into(), "*S-1-5-32-545:(CI)(S,WD,AD,X)".into(),
        "/grant".into(), "*S-1-3-0:(OI)(CI)(IO)(F)".into(),
        "/Q".into(),
    ]
}

/// Heal the %SystemRoot%\Temp ACL before any MSI runs (only when `heal`). Returns log lines.
pub fn heal_windows_temp_acl(heal: bool) -> Vec<String> {
    use std::os::windows::process::CommandExt;
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let temp = format!(r"{sys}\Temp");
    if !heal { return vec![format!("MSI guard: would ensure default Users/CREATOR OWNER rights on {temp}")]; }
    let mut log = Vec::new();
    // %SystemRoot%\Temp can be missing (cleaners delete it); the machine TEMP still points there, so MSI and
    // icacls fail with "The system cannot find the file specified". Recreate it first.
    if !std::path::Path::new(&temp).is_dir() {
        match std::fs::create_dir_all(&temp) {
            Ok(()) => log.push(format!("MSI guard: {temp} was missing - recreated")),
            Err(e) => return vec![format!("MSI guard: {temp} missing and could not be created: {e}")],
        }
    }
    let r =std::process::Command::new(format!(r"{sys}\System32\icacls.exe")).args(windows_temp_acl_args(&temp)).creation_flags(0x0800_0000).output();
    log.push(match r {
        Ok(o) if o.status.success() => format!("MSI guard: {temp} ACL ensured (Users create/traverse, CREATOR OWNER full) - prevents MSI Error 2503/2502"),
        Ok(o) => format!("MSI guard: {temp} ACL fix failed: exit {:?} {}", o.status.code(), String::from_utf8_lossy(&o.stderr).trim()),
        Err(e) => format!("MSI guard: {temp} ACL fix failed: {e}"),
    });
    log
}

/// An "Add/Remove Programs" entry of an AMD MSI whose Windows Installer registration is gone makes the AMD
/// installer run "msiexec /x {guid}", which fails with "This action is only valid for products that are
/// currently installed" (a popup, exit 2). Back it up and drop only that stale ARP entry. Returns log lines.
pub fn drop_stale_arp(heal: bool) -> Vec<String> {
    use std::os::windows::process::CommandExt;
    use winreg::{enums::*, RegKey};
    let mut lines = vec![];
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    for base in [r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall", r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"] {
        let Ok(u) = hklm.open_subkey(base) else { continue };
        for name in u.enum_keys().flatten() {
            let Ok(k) = u.open_subkey(&name) else { continue };
            let us: String = k.get_value("UninstallString").unwrap_or_default();
            let dn: String = k.get_value("DisplayName").unwrap_or_default();
            let pubr: String = k.get_value("Publisher").unwrap_or_default();
            let Some(guid) = msi_guid_of_uninstall(&us) else { continue };
            if !(dn.to_ascii_uppercase().starts_with("AMD") || pubr.to_ascii_uppercase().contains("ADVANCED MICRO")) { continue; }
            let Some(packed) = pack_guid(&guid) else { continue };
            if hklm.open_subkey(format!(r"SOFTWARE\Classes\Installer\Products\{packed}")).is_ok() { continue; }
            if !heal { lines.push(format!("MSI guard: stale ARP entry {dn} {guid} (product not registered) would be dropped")); continue; }
            let dir = backup_dir(); let dir = dir.as_str();
            let _ = std::fs::create_dir_all(dir);
            let part = format!(r"{dir}\arp-{}.reg", packed);
            let full = format!(r"HKLM\{base}\{name}");
            let ok = std::process::Command::new("reg.exe").args(["export", &full, &part, "/y"]).creation_flags(0x0800_0000).output().map(|o| o.status.success()).unwrap_or(false);
            if !ok { lines.push(format!("MSI guard: stale ARP entry {dn} {guid}: export failed, nothing deleted")); continue; }
            let _ = std::process::Command::new("reg.exe").args(["delete", &full, "/f"]).creation_flags(0x0800_0000).output();
            lines.push(format!("MSI guard: stale ARP entry {dn} {guid} dropped (product not registered; backup {part})"));
        }
    }
    lines
}

/// Export the registration to <exe folder>\.state\msi-backup, then delete it. Returns the backup folder.
fn unregister_orphan(key: &str) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    if key.len() != 32 || !key.chars().all(|c| c.is_ascii_hexdigit()) { return Err(format!("refusing odd product key {key}")); }
    let dir = backup_dir(); let dir = dir.as_str();
    std::fs::create_dir_all(dir).map_err(|e| format!("mkdir backup: {e}"))?;
    let mut exported = false;
    for (i, k) in registration_keys(key).iter().enumerate() {
        let part = format!(r"{dir}\{key}.{i}.reg");
        let _ = std::fs::remove_file(&part);
        exported |= std::process::Command::new("reg.exe").args(["export", k, &part, "/y"]).creation_flags(0x0800_0000).output().map(|o| o.status.success()).unwrap_or(false);
    }
    if !exported { return Err("registry export failed; nothing deleted".into()); }
    for k in registration_keys(key) {
        let _ = std::process::Command::new("reg.exe").args(["delete", &k, "/f"]).creation_flags(0x0800_0000).output();
    }
    Ok(dir.to_string())
}

/// msiexec exit codes that mean the repair worked.
pub fn repair_exit_ok(code: i32) -> bool { code == 0 || code == 3010 || code == 1641 }

/// Copy every sub-folder (not the msi files) of `from` into `to`, merging, never overwriting same-size files.
fn copy_payload_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    for e in std::fs::read_dir(from)?.flatten() {
        let p = e.path();
        if p.is_dir() {
            copy_all(&p, &to.join(e.file_name()))?;
        }
    }
    Ok(())
}

fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let p = e.path();
        let d = to.join(e.file_name());
        if p.is_dir() { copy_all(&p, &d)?; }
        else if std::fs::metadata(&d).ok().map(|m| m.len()) != std::fs::metadata(&p).ok().map(|m| m.len()) { std::fs::copy(&p, &d)?; }
    }
    Ok(())
}

fn norm(s: &str) -> String { s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase() }

/// True when `dir` holds the payload folder an AMD driver msi reads its files from
/// ("AMD-GPIO2-Driver.msi" -> sub-folder like "GPIO2 Driver"). Other packages are always allowed.
pub fn payload_present(dir: &Path, package_name: &str) -> bool {
    if !package_name.to_ascii_lowercase().starts_with("amd-") { return true; }
    let stem = package_name.get(4..).unwrap_or(package_name);
    let want = norm(stem.trim_end_matches(".msi").trim_end_matches(".MSI"));
    std::fs::read_dir(dir).map(|rd| rd.flatten().any(|e| e.path().is_dir() && norm(&e.file_name().to_string_lossy()) == want)).unwrap_or(false)
}

/// True when the msi file contains the ProductCode GUID text (stored in its string pool).
pub fn file_has_product_code(p: &Path, code: &str) -> bool {
    let Ok(d) = std::fs::read(p) else { return false };
    let g = code.as_bytes();
    !g.is_empty() && !code.contains("unknown") && d.windows(g.len()).any(|w| w.eq_ignore_ascii_case(g))
}

fn heal_one(r: &MsiReg) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    let Some(found) = find_msi(&r.package_name) else {
        // No copy anywhere and the cached package is gone: an orphan registration that can never be repaired and
        // only makes Windows Installer ask for a source. Back it up, drop ONLY the registration (files/drivers
        // stay); the fresh AMD installer registers it again.
        if r.local_package.as_deref().map_or(true, |p| !Path::new(p).exists()) {
            let b = unregister_orphan(&r.key)?;
            return Ok(format!("orphan registration dropped (backup {b}); files and drivers untouched, the AMD installer re-registers it"));
        }
        // The registered cached package still exists: it is a full copy of the msi, so it becomes the source copy.
        if let Some(lp) = r.local_package.as_deref().filter(|p| Path::new(p).exists()) {
            let _ = std::fs::create_dir_all(cache_dir());
            let stable = cached_copy(&r.package_name);
            std::fs::copy(lp, &stable).map_err(|e| format!("copy of cached package {lp} to cache failed: {e}"))?;
            set_source(&r.key, &format!("{}\\", cache_dir()))?;
            return Ok(format!("source set to {} from the registered cached package {lp}", stable.display()));
        }
        return Err(format!("no copy of {} found yet; the chipset install step supplies it, then this guard re-runs", r.package_name));
    };
    let _ = std::fs::create_dir_all(cache_dir());
    let stable = cached_copy(&r.package_name);
    if found != stable {
        std::fs::copy(&found, &stable).map_err(|e| format!("copy to cache failed: {e}"))?;
    }
    // Cached package (C:\Windows\Installer\xxxx.msi) missing: put the cached copy back when it carries the same
    // ProductCode (needs no payload), so Windows Installer no longer sees the product as broken.
    if let Some(lp) = r.local_package.as_deref() {
        if !Path::new(lp).exists() && file_has_product_code(&stable, &product_code(&r.key)) {
            std::fs::copy(&stable, lp).map_err(|e| format!("restore of cached package {lp} failed: {e}"))?;
            crate::log::info(&format!("MSI guard: cached package {lp} restored from {}", stable.display()));
        }
    }
    // The msi reads its files relative to its source folder (e.g. "GPIO2 Driver\W11x64\Readme.txt"):
    // keep the payload folders that sit beside the msi in the cache too, or the repair fails with 1603/1309.
    if let Some(dir) = found.parent() { if dir != Path::new(&cache_dir()) { let _ = copy_payload_tree(dir, Path::new(&cache_dir())); } }
    // Never point the source at the cache while its payload folder is missing: the AMD installer's own
    // reconfigure of the sub-package would read from there and log MsiInstaller Error 1309/11309
    // (seen live 00:13). Source and repair both wait until the payload folder is cached.
    if !payload_present(Path::new(&cache_dir()), &r.package_name) {
        return Err(format!("payload folder of {} is not in the cache yet; source left unchanged, repair skipped (no msiexec started)", stable.display()));
    }
    set_source(&r.key, &format!("{}\\", cache_dir()))?;
    let args = repair_args(&stable.display().to_string());
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let s = std::process::Command::new(format!(r"{sys}\System32\msiexec.exe")).args(&args).creation_flags(0x0800_0000).status().map_err(|e| format!("msiexec failed: {e}"))?;
    let code = s.code().unwrap_or(-1);
    if !repair_exit_ok(code) { return Err(format!("source set to {} but msiexec repair failed (exit {code})", stable.display())); }
    Ok(format!("source set to {} and repaired in place (msiexec exit {})", stable.display(), code))
}

#[cfg(test)]
mod temp_acl_tests {
    #[test]
    fn windows_temp_acl_args_grant_users_and_creator_owner_by_sid() {
        let a = super::windows_temp_acl_args(r"C:\Windows\Temp");
        assert_eq!(a[0], r"C:\Windows\Temp");
        assert!(a.contains(&"*S-1-5-32-545:(CI)(S,WD,AD,X)".to_string()));
        assert!(a.contains(&"*S-1-3-0:(OI)(CI)(IO)(F)".to_string()));
        assert_eq!(a.iter().filter(|x| *x == "/grant").count(), 2);
        assert!(!a.iter().any(|x| x.eq_ignore_ascii_case("/reset") || x.eq_ignore_ascii_case("/remove")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn payload_gate() {
        let t = std::env::temp_dir().join(format!("dfpg{}", std::process::id()));
        std::fs::create_dir_all(t.join("GPIO2 Driver")).unwrap();
        assert!(payload_present(&t, "AMD-GPIO2-Driver.msi"));
        assert!(!payload_present(&t, "AMD-I2C-Driver.msi"));
        assert!(payload_present(&t, "AMD_Chipset_Drivers.msi"));
        let _ = std::fs::remove_dir_all(&t);
    }
    #[test]
    fn product_code_found_in_file() {
        let t = std::env::temp_dir().join(format!("dfpc{}.msi", std::process::id()));
        std::fs::write(&t, b"xx{4537278A-8E70-4021-A866-38CE644D92F8}yy").unwrap();
        assert!(file_has_product_code(&t, "{4537278A-8E70-4021-A866-38CE644D92F8}"));
        assert!(!file_has_product_code(&t, "{00000000-8E70-4021-A866-38CE644D92F8}"));
        let _ = std::fs::remove_file(&t);
    }
    #[test]
    fn repair_exit_codes() { assert!(repair_exit_ok(0) && repair_exit_ok(3010)); assert!(!repair_exit_ok(1603) && !repair_exit_ok(1612)); }
    #[test]
    fn payload_tree_copied_beside_msi() {
        let t = std::env::temp_dir().join(format!("dfpt{}", std::process::id()));
        let (a, b) = (t.join("src"), t.join("dst"));
        std::fs::create_dir_all(a.join("GPIO2 Driver").join("W11x64")).unwrap();
        std::fs::write(a.join("GPIO2 Driver").join("W11x64").join("Readme.txt"), b"x").unwrap();
        std::fs::create_dir_all(&b).unwrap();
        copy_payload_tree(&a, &b).unwrap();
        assert!(b.join("GPIO2 Driver").join("W11x64").join("Readme.txt").is_file());
        let _ = std::fs::remove_dir_all(&t);
    }
    fn reg(local: Option<&str>, src: Option<&str>) -> MsiReg {
        MsiReg { key: "K".into(), name: "AMD_Chipset_Drivers".into(), package_name: "AMD_Chipset_Drivers.msi".into(),
            local_package: local.map(String::from), last_source: src.map(String::from) }
    }
    #[test]
    fn permanent_copy_is_made_and_byte_identical() {
        let base = std::env::temp_dir().join(format!("df-mc-{}", std::process::id()));
        let (src_dir, cache) = (base.join("src"), base.join("cache"));
        std::fs::create_dir_all(&src_dir).unwrap();
        let src = src_dir.join("AMD_Chipset_Drivers.msi");
        std::fs::write(&src, b"MSI-BYTES-0123456789").unwrap();
        let dst = cache_copy_into(&src, &cache).unwrap();
        assert_eq!(dst, cache.join("AMD_Chipset_Drivers.msi"));
        assert_eq!(std::fs::read(&dst).unwrap(), std::fs::read(&src).unwrap());
        assert_eq!(cache_copy_into(&dst, &cache).unwrap(), dst); // already in cache: idempotent
        let _ = std::fs::remove_dir_all(&base);
    }
    #[test]
    fn registration_keys_cover_product_feature_userdata() {
        let k = registration_keys("A872735407E812048A6683EC46D4298F");
        assert_eq!(k.len(), 3);
        assert!(k.iter().all(|x| x.ends_with("A872735407E812048A6683EC46D4298F") && x.starts_with("HKLM")));
        assert!(unregister_orphan(r"..\evil").is_err());
    }
    #[test]
    fn product_code_unpacks_and_detail_names_missing_source() {
        assert_eq!(product_code("A872735407E812048A6683EC46D4298F"), "{4537278A-8E70-4021-A866-38CE644D92F8}");
        assert!(product_code("short").contains("unknown"));
        let mut r = reg(Some(r"C:\WINDOWS\Installer\aeda3.msi"), Some(r"n;1;C:\gone\"));
        r.key = "A872735407E812048A6683EC46D4298F".into();
        let none = |_: &str| false;
        let lines = preflight_with(&[r], false, &none, &|_| Ok(String::new()));
        let d = lines.iter().find(|l| l.contains("BROKEN-DETAIL")).expect("detail line");
        assert!(d.contains("ProductCode={4537278A-8E70-4021-A866-38CE644D92F8}"));
        assert!(d.contains(r"LocalPackage=C:\WINDOWS\Installer\aeda3.msi") && d.contains(r"SourceList=n;1;C:\gone\"));
        assert!(d.contains(r"source missing: C:\gone\AMD_Chipset_Drivers.msi"));
    }
    #[test]
    fn search_roots_cover_appdata_amd_extraction_dir() {
        let roots = msi_search_roots();
        assert!(roots.iter().any(|r| r.to_string_lossy().ends_with(r"AppData\Roaming\AMD") || r.to_string_lossy().to_ascii_lowercase().ends_with(r"\amd")));
        assert!(roots.contains(&PathBuf::from(r"C:\AMD")));
    }
    #[test]
    fn source_path_strips_prefix() {
        assert_eq!(source_path(r"n;1;C:\a\b\"), r"C:\a\b\");
    }
    #[test]
    fn broken_registration_is_reported_and_healthy_is_not() {
        let none = |_: &str| false;
        let r = reg(Some(r"C:\WINDOWS\Installer\aeda3.msi"), Some(r"n;1;C:\Windows\SysWOW64\config\systemprofile\AppData\Roaming\AMD\Chipset_Software\{X}\"));
        let why = diagnose(&r, &none).unwrap();
        assert!(why.contains("aeda3.msi") && why.contains("source missing"));
        let all = |_: &str| true;
        assert!(diagnose(&r, &all).is_none());
    }
    #[test]
    fn missing_local_package_registration_is_reported() {
        let all = |_: &str| true;
        assert!(diagnose(&reg(None, None), &all).unwrap().contains("no cached package"));
    }
    #[test]
    fn every_msiexec_arg_set_is_silent() {
        for a in [install_args(r"C:\x.msi"), repair_args(r"C:\x.msi")] {
            assert!(is_silent(&a), "{a:?}");
            assert!(a.iter().any(|x| x == "/norestart") && a.iter().any(|x| x == "REBOOT=ReallySuppress"));
        }
        assert!(repair_args("a.msi").contains(&"REINSTALL=ALL".to_string()));
        assert!(!repair_args("a.msi").iter().any(|x| x.eq_ignore_ascii_case("/x") || x.eq_ignore_ascii_case("/uninstall")));
    }
    #[test]
    fn preseed_covers_every_product_with_cache_dir() {
        use std::cell::RefCell;
        let a = reg(None, None);
        let mut b = reg(None, None); b.key = "K2".into(); b.name = "AMD Other".into();
        let seen = RefCell::new(vec![]);
        let w = |k: &str, d: &str| { seen.borrow_mut().push((k.to_string(), d.to_string())); Ok(()) };
        let lines = preseed_with(&[a, b], &w);
        let want = format!("{}\\", cache_dir());
        assert_eq!(*seen.borrow(), vec![("K".to_string(), want.clone()), ("K2".to_string(), want)]);
        assert_eq!(lines.len(), 2);
    }
    #[test]
    fn preflight_reports_and_fixes_missing_source() {
        use std::cell::RefCell;
        let bad = reg(Some(r"C:\WINDOWS\Installer\x.msi"), Some(r"n;1;C:\gone\"));
        let mut good = reg(Some(r"C:\ok.msi"), Some(r"n;1;C:\ok\"));
        good.key = "G".into(); good.name = "AMD Good".into();
        let exists = |p: &str| p == r"C:\ok.msi" || p == r"C:\ok\AMD_Chipset_Drivers.msi" || p == r"C:\WINDOWS\Installer\x.msi";
        let fixed = RefCell::new(vec![]);
        let fixer = |r: &MsiReg| { fixed.borrow_mut().push(r.key.clone()); Ok("source set".to_string()) };
        let lines = preflight_with(&[bad.clone(), good.clone()], true, &exists, &fixer);
        assert_eq!(*fixed.borrow(), vec!["K".to_string()]);
        assert!(lines.iter().any(|l| l.contains("BROKEN") && l.contains("source missing")));
        assert!(lines.iter().any(|l| l.contains("FIXED AMD_Chipset_Drivers")));
        assert!(!lines.iter().any(|l| l.contains("AMD Good") && l.contains("BROKEN")));
        fixed.borrow_mut().clear();
        let l2 = preflight_with(&[bad], false, &exists, &fixer);
        assert!(fixed.borrow().is_empty() && l2.iter().any(|l| l.contains("would heal")));
    }
}
