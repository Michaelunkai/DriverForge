// Windows Update permanent-pause enforcement (pure registry, no scripts).
// Contract: whenever DriverForge finishes an install run - success, failure, error or panic -
// automatic Windows Update is left paused/off with far-future expiry, and automatic driver
// delivery through Windows Update is off. During the run the two policies that could interfere
// with the explicit WUA driver search are lifted, then everything is re-applied.
use std::sync::atomic::{AtomicBool, Ordering};
use winreg::enums::*;
use winreg::RegKey;

const FAR: &str = "2099-12-31T23:59:59Z";
const START: &str = "2020-01-01T00:00:00Z";
const POLICY: &str = r"SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate";
const POLICY_AU: &str = r"SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate\AU";
const UX: &str = r"SOFTWARE\Microsoft\WindowsUpdate\UX\Settings";
const DRVSEARCH: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\DriverSearching";

static ARMED: AtomicBool = AtomicBool::new(false);

/// One expected registry value.
#[derive(Debug, Clone, PartialEq)]
pub enum Want {
    Dword(&'static str, &'static str, u32),
    FarDate(&'static str, &'static str),
}

pub fn wanted() -> Vec<Want> {
    let mut v = vec![
        Want::Dword(POLICY_AU, "NoAutoUpdate", 1),
        Want::Dword(POLICY_AU, "AUOptions", 1),
        Want::Dword(POLICY_AU, "NoAutoRebootWithLoggedOnUsers", 1),
        Want::Dword(POLICY, "ExcludeWUDriversInQualityUpdate", 1),
        Want::Dword(DRVSEARCH, "SearchOrderConfig", 0),
    ];
    for n in [
        "PauseUpdatesExpiryTime",
        "PauseUpdatesExpiryDate",
        "PauseFeatureUpdatesEndTime",
        "PauseQualityUpdatesEndTime",
        "PausePreviewBuildsEndTime",
    ] {
        v.push(Want::FarDate(UX, n));
    }
    for n in ["PauseUpdatesStartTime", "PauseFeatureUpdatesStartTime", "PauseQualityUpdatesStartTime", "PausePreviewBuildsStartTime"] {
        v.push(Want::FarDate(UX, n)); // start values are only required to exist (checked leniently)
    }
    v
}

/// Pure: a pause date counts as "permanent" when its year is 2090 or later.
pub fn is_far(date: &str) -> bool {
    date.get(..4).and_then(|y| y.parse::<u32>().ok()).map(|y| y >= 2090).unwrap_or(false)
}

fn is_start(name: &str) -> bool {
    name.ends_with("StartTime")
}

/// Pure: a DWORD value satisfies the want only when present and equal.
pub fn dword_ok(got: Option<u32>, want: u32) -> bool {
    got == Some(want)
}

/// Pure: a pause date value satisfies the want. Start values only need to be non-empty;
/// end values must be permanent (see `is_far`).
pub fn date_ok(name: &str, got: Option<&str>) -> bool {
    match got {
        Some(s) if is_start(name) => !s.is_empty(),
        Some(s) => is_far(s),
        None => false,
    }
}

/// Pure: the value `apply` should write for a pause date, or `None` to keep the existing start value.
pub fn desired_date(name: &str, existing: Option<&str>) -> Option<String> {
    if is_start(name) {
        match existing {
            Some(s) if !s.is_empty() => None,
            _ => Some(START.to_string()),
        }
    } else {
        Some(FAR.to_string())
    }
}

/// Names of everything that is NOT in the paused state (empty = fully paused).
pub fn violations() -> Vec<String> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let mut bad = Vec::new();
    for w in wanted() {
        match w {
            Want::Dword(path, name, val) => {
                let got: Option<u32> = hklm.open_subkey(path).ok().and_then(|k| k.get_value(name).ok());
                if !dword_ok(got, val) {
                    bad.push(format!("{name}={got:?} (want {val})"));
                }
            }
            Want::FarDate(path, name) => {
                let got: Option<String> = hklm.open_subkey(path).ok().and_then(|k| k.get_value(name).ok());
                if !date_ok(name, got.as_deref()) {
                    bad.push(format!("{name}={got:?}"));
                }
            }
        }
    }
    bad
}

pub fn is_paused() -> bool {
    violations().is_empty()
}

/// Read-only: true when a policy that hides drivers from the Windows Update search is active
/// (ExcludeWUDriversInQualityUpdate=1, or SearchOrderConfig=0). A scan run while this is true
/// may return zero drivers from Windows Update; callers must warn, never claim "up to date".
pub fn driver_blockers_active() -> bool {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let exclude: Option<u32> = hklm.open_subkey(POLICY).ok().and_then(|k| k.get_value("ExcludeWUDriversInQualityUpdate").ok());
    if exclude == Some(1) {
        return true;
    }
    let search: Option<u32> = hklm.open_subkey(DRVSEARCH).ok().and_then(|k| k.get_value("SearchOrderConfig").ok());
    search == Some(0)
}

/// Write every pause value. Returns the list of values that could not be written.
pub fn apply() -> Vec<String> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let mut failed = Vec::new();
    for w in wanted() {
        match w {
            Want::Dword(path, name, val) => {
                let r = hklm.create_subkey(path).and_then(|(k, _)| k.set_value(name, &val));
                if let Err(e) = r {
                    failed.push(format!("{name}: {e}"));
                }
            }
            Want::FarDate(path, name) => {
                let existing: Option<String> = hklm.open_subkey(path).ok().and_then(|k| k.get_value(name).ok());
                let Some(val) = desired_date(name, existing.as_deref()) else {
                    continue;
                };
                let r = hklm.create_subkey(path).and_then(|(k, _)| k.set_value(name, &val));
                if let Err(e) = r {
                    failed.push(format!("{name}: {e}"));
                }
            }
        }
    }
    // Maximum pause length the UI would allow, so the far-future dates are honoured.
    if let Err(e) = hklm.create_subkey(UX).and_then(|(k, _)| k.set_value("FlightSettingsMaxPauseDays", &3650u32)) {
        crate::log::err(&format!("windows update: FlightSettingsMaxPauseDays not written: {e}"));
    }
    if failed.is_empty() {
        crate::log::info("windows update: paused permanently (policies + pause dates written)");
    } else {
        crate::log::err(&format!("windows update: pause incomplete: {}", failed.join("; ")));
    }
    failed
}

/// Lift only what could hide drivers from the explicit WUA search while DriverForge runs.
pub fn lift_driver_blockers() {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    if let Ok(k) = hklm.open_subkey_with_flags(POLICY, KEY_SET_VALUE) {
        let _ = k.delete_value("ExcludeWUDriversInQualityUpdate");
    }
    if let Ok((k, _)) = hklm.create_subkey(DRVSEARCH) {
        let _ = k.set_value("SearchOrderConfig", &1u32);
    }
}

/// Call once at the start of a real (installing) run.
pub fn arm() {
    ARMED.store(true, Ordering::SeqCst);
    lift_driver_blockers();
}

/// Re-pause when armed. Safe to call any number of times (explicit end, Drop, after panic).
pub fn finalize() -> bool {
    if !ARMED.load(Ordering::SeqCst) {
        return true;
    }
    let failed = apply();
    failed.is_empty() && is_paused()
}

/// RAII guard: pause is re-applied on every exit path of the scope it lives in.
pub struct Guard;
impl Guard {
    pub fn begin() -> Guard {
        arm();
        Guard
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = finalize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn far_dates() {
        assert!(is_far("2099-12-31T23:59:59Z"));
        assert!(is_far("2090-01-01T00:00:00Z"));
        assert!(!is_far("2026-12-01T00:00:00Z"));
        assert!(!is_far(""));
        assert!(!is_far("abc"));
    }
    #[test]
    fn wanted_covers_core_switches() {
        let w = wanted();
        assert!(w.contains(&Want::Dword(POLICY_AU, "NoAutoUpdate", 1)));
        assert!(w.contains(&Want::Dword(POLICY, "ExcludeWUDriversInQualityUpdate", 1)));
        assert!(w.contains(&Want::FarDate(UX, "PauseUpdatesExpiryTime")));
    }
    #[test]
    fn finalize_unarmed_is_noop() {
        assert!(finalize());
    }
    #[test]
    fn far_date_boundaries() {
        assert!(!is_far("2089-12-31T23:59:59Z"));
        assert!(is_far("2090-01-01T00:00:00Z"));
        assert!(is_far("9999-12-31T23:59:59Z"));
        assert!(!is_far("20"));
        assert!(!is_far("aaaa-bb"));
    }
    #[test]
    fn dword_check() {
        assert!(dword_ok(Some(1), 1));
        assert!(!dword_ok(Some(0), 1));
        assert!(!dword_ok(None, 0));
    }
    #[test]
    fn end_date_must_be_far() {
        assert!(date_ok("PauseUpdatesExpiryTime", Some(FAR)));
        assert!(!date_ok("PauseUpdatesExpiryTime", Some("2026-12-01T00:00:00Z")));
        assert!(!date_ok("PauseUpdatesExpiryTime", Some("")));
        assert!(!date_ok("PauseUpdatesExpiryTime", None));
    }
    #[test]
    fn start_date_only_needs_content() {
        assert!(date_ok("PauseUpdatesStartTime", Some("2026-01-01T00:00:00Z")));
        assert!(!date_ok("PauseUpdatesStartTime", Some("")));
        assert!(!date_ok("PauseUpdatesStartTime", None));
    }
    #[test]
    fn desired_date_rules() {
        assert_eq!(desired_date("PauseQualityUpdatesEndTime", None).as_deref(), Some(FAR));
        assert_eq!(desired_date("PauseQualityUpdatesEndTime", Some("2026-01-01T00:00:00Z")).as_deref(), Some(FAR));
        assert_eq!(desired_date("PauseQualityUpdatesStartTime", None).as_deref(), Some(START));
        assert_eq!(desired_date("PauseQualityUpdatesStartTime", Some("")).as_deref(), Some(START));
        assert_eq!(desired_date("PauseQualityUpdatesStartTime", Some("2026-01-01T00:00:00Z")), None);
    }
    #[test]
    fn wanted_has_no_duplicates_and_every_date_is_checkable() {
        let w = wanted();
        for (i, a) in w.iter().enumerate() {
            assert!(!w[i + 1..].contains(a), "duplicate want: {a:?}");
        }
        for x in &w {
            if let Want::FarDate(_, name) = x {
                assert!(name.starts_with("Pause"), "unexpected date name {name}");
            }
        }
    }

    fn early_return_path() -> Result<(), String> {
        let _g = Guard::begin();
        Err("forced failure".into())
    }
    /// Live (elevated): the guard lifts the driver blockers, then a forced failure / early return / panic
    /// must still end with Windows Update paused.
    #[test]
    #[ignore]
    fn live_guard_repauses_after_forced_failure_and_panic() {
        assert!(apply().is_empty(), "baseline pause");
        assert!(is_paused());
        assert!(early_return_path().is_err());
        assert!(is_paused(), "paused after early return");
        let r = std::panic::catch_unwind(|| {
            let _g = Guard::begin();
            assert!(!is_paused(), "blockers lifted while armed");
            panic!("forced panic");
        });
        assert!(r.is_err());
        assert!(is_paused(), "paused after panic: {:?}", violations());
    }
}
