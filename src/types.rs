#[derive(Debug, Clone, Default)]
pub struct Device {
    pub name: String,
    pub hardware_ids: Vec<String>,
    pub compat_ids: Vec<String>,
    pub class: String,
    pub manufacturer: String,
    pub driver_version: Option<String>,
    pub driver_date: Option<String>,
#[allow(dead_code)]
    pub inf_name: Option<String>,
    pub problem_code: u32,
    pub pnp_id: String,
}

/// How a candidate's payload is installed. No InnoSilent variant: Inno Setup packages
/// (e.g. GIGABYTE Control Center) use `ZipThenSetup` with Inno silent args.
#[derive(Debug, Clone)]
pub enum InstallKind {
    /// Self-contained installer exe run with `silent_args`.
    ExeSilent,
#[allow(dead_code)]
    Msi,
    /// Zip archive that is unpacked, then its setup exe run with `silent_args`.
    ZipThenSetup,
    /// Installed through the Windows Update driver sweep (wupdater), not by the installer.
    WindowsUpdate,
    /// Vendor app installed/upgraded through winget (url = `winget:<source>:<id>`).
    Winget,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_default_is_empty() {
        let d = Device::default();
        assert!(d.name.is_empty());
        assert!(d.hardware_ids.is_empty());
        assert_eq!(d.problem_code, 0);
        assert!(d.driver_version.is_none());
    }

    #[test]
    fn outcome_variants_compare() {
        assert_eq!(Outcome::Installed, Outcome::Installed);
        assert_ne!(Outcome::Failed("a".into()), Outcome::Failed("b".into()));
        assert_ne!(Outcome::InstalledRebootNeeded, Outcome::Installed);
    }
}

#[derive(Debug, Clone)]
pub struct Candidate {
    pub vendor: String,
    pub component: String,
    pub installed: Option<String>,
    pub latest: String,
    pub url: String,
    pub sha256: Option<String>,
#[allow(dead_code)]
    pub size_bytes: Option<u64>,
    pub kind: InstallKind,
    pub silent_args: Vec<String>,
    pub needs_reboot_hint: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Installed,
    InstalledRebootNeeded,
    Skipped(String),
    Failed(String),
    DryRun,
}
