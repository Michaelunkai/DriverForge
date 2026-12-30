use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Only {
    All,
    Nvidia,
    Amd,
    Windows,
    Gigabyte,
}

#[derive(Debug, Clone)]
pub struct Args {
    pub scan_only: bool,
    pub dry_run: bool,
    pub apply_performance: bool,
    pub yes: bool,
    pub only: Only,
    pub json: bool,
    pub no_restore_point: bool,
    pub auto_reboot: bool,
    pub no_launch: bool,
    pub no_gcc: bool,
    pub ryzenmaster_latest: bool,
    pub quiet: bool,
    pub log: Option<PathBuf>,
    pub help: bool,
    pub reinstall: Option<String>,
    pub flash_bios: bool,
    pub show_apps: bool,
}

pub const USAGE: &str = "DriverForge - scan, find and silently install the latest drivers

USAGE: DriverForge [/scan] [--dry-run] [--yes] [--only nvidia|amd|windows|gigabyte|all] [--json] [--no-restore-point] [--auto-reboot] [--no-launch] [--no-gcc] [--quiet] [--log <path>]

  (no switch)          find EVERYTHING missing/outdated and install it
  /scan                scan only: list exactly what would be installed/updated, install nothing
                       (also --scan, --scan-only)
  --dry-run            do everything except actually installing
  --yes                non-interactive (no prompts)
  --only <set>         limit providers: nvidia, amd, windows, gigabyte or all (default all)
  --json               machine-readable report on stdout
  --reinstall amd|chipset   repair: reinstall the latest AMD Radeon / chipset package even if current
  /flash-bios          install a newer BIOS now: verifies the file against GIGABYTE's checksum, flashes it with
                       @BIOS, restarts the PC by itself and reports the result after the restart.
                       Does nothing when no newer BIOS exists
  --show-apps          only bring the open vendor apps to the main screen
  --no-restore-point   skip creating a system restore point
  --auto-reboot        restart automatically (after 30 s) when a restart is needed
  --no-launch          do not start GIGABYTE Control Center at the end
  --no-gcc             skip the GIGABYTE Control Center install/update step
  --quiet, -q          hide live progress lines (default: verbose progress on the console)
  --log <path>         log file path
  -h, --help, /?       show this help

EXIT CODES: 0 ok/up to date, 1 real failure only (a Windows Update search timeout or a blocked GIGABYTE
            site is a warning, not a failure), 2 restart pending, 3 not administrator,
            5 (/scan) updates available, 64 usage error";

pub fn parse<I: IntoIterator<Item = String>>(it: I) -> Result<Args, String> {
    let mut a = Args {
        scan_only: false,
        dry_run: false,
        apply_performance: false,
        yes: false,
        only: Only::All,
        json: false,
        no_restore_point: false,
        auto_reboot: false,
        no_launch: false,
        no_gcc: false,
        ryzenmaster_latest: false,
        quiet: false,
        log: None,
        help: false,
        reinstall: None,
        flash_bios: false,
        show_apps: false,
    };
    let mut it = it.into_iter();
    while let Some(arg) = it.next() {
        // Accept Windows-style switches: /scan, /yes, /? ... (same as --scan, --yes, --help)
        let arg = match arg.strip_prefix('/') {
            Some("?") => "--help".to_string(),
            Some(r) if !r.is_empty() && !r.contains(['/', '\\', ':']) => format!("--{r}"),
            // Git Bash rewrites "/scan" into "C:/Program Files/Git/scan"; recover the switch name.
            None if arg.to_ascii_lowercase().ends_with("/git/scan") => "--scan".to_string(),
            None if arg.to_ascii_lowercase().ends_with("/git/flash-bios") => "--flash-bios".to_string(),
            _ => arg,
        };
        match arg.to_ascii_lowercase().as_str() {
            "--scan-only" | "--scan" | "-scan" | "scan" | "-s" => a.scan_only = true,
            "--dry-run" => a.dry_run = true,
            "--apply-performance" => a.apply_performance = true,
            "--yes" | "-y" => a.yes = true,
            "--json" => a.json = true,
            "--no-restore-point" => a.no_restore_point = true,
            "--auto-reboot" => a.auto_reboot = true,
            "--no-launch" => a.no_launch = true,
            "--no-gcc" => a.no_gcc = true,
            "--ryzenmaster-latest" => a.ryzenmaster_latest = true,
            "--flash-bios" => a.flash_bios = true,
            "--show-apps" => a.show_apps = true,
            "--quiet" | "-q" => a.quiet = true,
            "-h" | "--help" => a.help = true,
            "--version" | "-v" => {
                println!("DriverForge {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            "--only" => {
                let v = it.next().ok_or("--only needs a value")?;
                a.only = match v.to_ascii_lowercase().as_str() {
                    "all" => Only::All,
                    "nvidia" => Only::Nvidia,
                    "amd" => Only::Amd,
                    "windows" => Only::Windows,
                    "gigabyte" => Only::Gigabyte,
                    o => return Err(format!("invalid --only value '{o}'")),
                };
            }
            "--reinstall" => a.reinstall = Some(it.next().ok_or("--reinstall needs amd")?.to_ascii_lowercase()),
            "--log" => a.log = Some(PathBuf::from(it.next().ok_or("--log needs a path")?)),
            o => return Err(format!("unknown argument '{o}'")),
        }
    }
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(s: &[&str]) -> Result<Args, String> {
        parse(s.iter().map(|x| x.to_string()))
    }
    #[test]
    fn flash_bios_forms() {
        for f in ["/flash-bios", "--flash-bios", "C:/Program Files/Git/flash-bios"] { assert!(p(&[f]).unwrap().flash_bios, "{f}"); }
        assert!(!p(&[]).unwrap().flash_bios);
    }
    #[test]
    fn flags() {
        let a = p(&["--scan-only", "--json", "--only", "AMD", "--log", "x.log"]).unwrap();
        assert!(a.scan_only && a.json && a.only == Only::Amd);
        assert!(a.log.is_some());
    }
    #[test]
    fn slash_scan() {
        assert!(p(&["/scan"]).unwrap().scan_only);
        assert!(p(&["/SCAN"]).unwrap().scan_only);
        assert!(p(&["/yes"]).unwrap().yes);
        assert!(p(&["/?"]).unwrap().help);
        assert!(!p(&[]).unwrap().scan_only);
    }
    #[test]
    fn bad() {
        assert!(p(&["--nope"]).is_err());
        assert!(p(&["--only"]).is_err());
        assert!(p(&["--only", "x"]).is_err());
    }
    #[test]
    fn only_gigabyte() {
        assert_eq!(p(&["--only", "gigabyte"]).unwrap().only, Only::Gigabyte);
        assert_eq!(p(&["--only", "GIGABYTE"]).unwrap().only, Only::Gigabyte);
        assert_eq!(p(&[]).unwrap().only, Only::All);
        assert!(p(&["--only", "gigabyte-x"]).is_err());
    }
    #[test]
    fn no_launch_flag() {
        assert!(p(&["--no-launch"]).unwrap().no_launch);
        assert!(!p(&[]).unwrap().no_launch);
        assert!(!p(&["--no-gcc"]).unwrap().no_launch);
    }
    #[test]
    fn no_gcc_flag() {
        assert!(p(&["--no-gcc"]).unwrap().no_gcc);
        assert!(!p(&[]).unwrap().no_gcc);
        assert!(!p(&["--no-launch"]).unwrap().no_gcc);
    }
    #[test]
    fn quiet_flag() {
        assert!(p(&["--quiet"]).unwrap().quiet);
        assert!(p(&["-q"]).unwrap().quiet);
        assert!(!p(&[]).unwrap().quiet);
        assert!(!p(&["--no-gcc"]).unwrap().quiet);
    }
    #[test]
    fn help_lists_new_flags() {
        assert!(USAGE.contains("--only nvidia|amd|windows|gigabyte|all"));
        assert!(USAGE.contains("EXIT CODES: 0 ok/up to date, 1 real failure only") && USAGE.contains("2 restart pending"));
        assert!(USAGE.contains("--no-launch"));
        assert!(USAGE.contains("--no-gcc"));
        assert!(USAGE.contains("--quiet"));
    }
}
