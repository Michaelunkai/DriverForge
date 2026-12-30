//! Run-end cleanup: everything a run leaves behind that nothing needs any more is deleted, on C: and next to the exe.
//! Kept on purpose: the current log, the driver snapshots, the AMD repair sources and a BIOS that is still to be flashed.
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// What one cleanup removed.
#[derive(Debug, Default, PartialEq)]
pub struct Freed {
    pub items: usize,
    pub bytes: u64,
}

fn is_link(p: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    std::fs::symlink_metadata(p).map(|m| m.file_attributes() & 0x400 != 0).unwrap_or(true)
}

fn size(p: &Path) -> u64 {
    let Ok(m) = std::fs::symlink_metadata(p) else { return 0 };
    if !m.is_dir() {
        return m.len();
    }
    std::fs::read_dir(p).map(|r| r.flatten().filter(|e| !is_link(&e.path())).map(|e| size(&e.path())).sum()).unwrap_or(0)
}

/// Delete one file or folder. A link is never followed or touched; a file in use simply stays for the next run.
fn remove(p: &Path, f: &mut Freed) {
    if is_link(p) {
        return;
    }
    let before = size(p);
    let ok = if p.is_dir() { std::fs::remove_dir_all(p).is_ok() } else { std::fs::remove_file(p).is_ok() };
    f.bytes += before.saturating_sub(if ok { 0 } else { size(p) });
    f.items += usize::from(ok);
}

fn children(d: &Path) -> Vec<PathBuf> {
    if is_link(d) {
        return Vec::new();
    }
    std::fs::read_dir(d).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default()
}

fn name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

/// Of the files whose name matches, the newest `keep` stay and the rest go.
fn prune_old(d: &Path, matches: impl Fn(&str) -> bool, keep: usize, f: &mut Freed) {
    let mut v: Vec<(SystemTime, PathBuf)> = children(d)
        .into_iter()
        .filter(|p| p.is_file() && matches(&name(p)))
        .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, p) in v.into_iter().skip(keep) {
        remove(&p, f);
    }
}

/// Files DriverForge keeps next to the exe. `installed_bios`: prepared BIOS folders that are not newer are obsolete.
fn own_folder(root: &Path, installed_bios: &str, f: &mut Freed) {
    remove(&root.join(".staging"), f);
    remove(&root.join(".state").join("amd-logs"), f);
    let bios = root.join("bios");
    remove(&bios.join("dl"), f);
    for p in children(&bios) {
        if let Some(v) = name(&p).strip_prefix("USB_READY_") {
            if !installed_bios.is_empty() && crate::bios::bios_key(v) <= crate::bios::bios_key(installed_bios) {
                remove(&p, f);
            }
        }
    }
}

/// What installers started by this run left on C:.
fn installer_leftovers(started: SystemTime, f: &mut Freed) {
    // NVIDIA's driver package unpacks here and leaves the folder behind.
    remove(Path::new(r"C:\NVIDIA\DisplayDriver"), f);
    let _ = std::fs::remove_dir(r"C:\NVIDIA");
    for p in children(Path::new(r"C:\Program Files\AMD\CIM\Log")) {
        remove(&p, f);
    }
    // Only what winget downloaded during this run: another program may be using winget too.
    for p in children(&std::env::temp_dir().join("WinGet")) {
        if p.metadata().and_then(|m| m.created()).is_ok_and(|t| t >= started) {
            remove(&p, f);
        }
    }
}

/// Clean everything. `started` = when this run began.
pub fn run(started: SystemTime, installed_bios: &str) -> Freed {
    let mut f = Freed::default();
    if let Some(root) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        own_folder(&root, installed_bios, &mut f);
    }
    let bios = Path::new(r"F:\backup\driverforge\bios");
    for prefix in ["updatebios-", "verify-", "latest-bios.json.bak-"] {
        prune_old(bios, |n| n.starts_with(prefix), 3, &mut f);
    }
    installer_leftovers(started, &mut f);
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("df_cleanup_{n}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn obsolete_files_go_and_needed_ones_stay() {
        let d = scratch("own");
        for p in [".staging/x/a.exe", ".state/amd-logs/a.log", ".state/DriverForge.log", ".state/msi-cache/a.msi", "bios/dl/a.zip", "bios/USB_READY_FB2e/i", "bios/USB_READY_FB3/i", "bios/url-prefix.txt"] {
            let q = d.join(p);
            std::fs::create_dir_all(q.parent().unwrap()).unwrap();
            std::fs::write(q, "1234").unwrap();
        }
        let mut f = Freed::default();
        own_folder(&d, "FB2", &mut f);
        assert_eq!(f, Freed { items: 4, bytes: 16 });
        for gone in [".staging", ".state/amd-logs", "bios/dl", "bios/USB_READY_FB2e"] { assert!(!d.join(gone).exists(), "{gone}"); }
        for kept in [".state/DriverForge.log", ".state/msi-cache/a.msi", "bios/USB_READY_FB3/i", "bios/url-prefix.txt"] { assert!(d.join(kept).exists(), "{kept}"); }
        // Unknown installed BIOS: nothing prepared is thrown away.
        own_folder(&d, "", &mut f);
        assert!(d.join("bios/USB_READY_FB3/i").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn only_the_newest_logs_are_kept() {
        let d = scratch("logs");
        for i in 0..6 { std::fs::write(d.join(format!("a-{i}.log")), "x").unwrap(); std::thread::sleep(std::time::Duration::from_millis(15)); }
        std::fs::write(d.join("other.txt"), "x").unwrap();
        let mut f = Freed::default();
        prune_old(&d, |n| n.starts_with("a-"), 3, &mut f);
        let mut left: Vec<String> = children(&d).iter().map(|p| name(p)).collect();
        left.sort();
        assert_eq!(left, ["a-3.log", "a-4.log", "a-5.log", "other.txt"]);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
