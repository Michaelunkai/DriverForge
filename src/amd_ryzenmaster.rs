//! Latest AMD Ryzen Master version + installer URL, with fallback source.
use regex::Regex;

const PRIMARY: &str = "https://www.amd.com/en/products/software/ryzen-master.html";
const FALLBACK: &str = "https://www.amd.com/en/support/downloads/drivers.html/processors/ryzen-master.html";

/// Best (highest) Ryzen Master (version, url) found in page HTML.
/// Handles drivers.amd.com `amd_ryzen_master_X.Y.Z.B.exe` and download.amd.com `amd-ryzen-master-X-Y-Z-B.exe`.
pub fn parse_latest(html: &str) -> Option<(String, String)> {
    let re = Regex::new(r#"https://(?:drivers|download)\.amd\.com/[A-Za-z]+/amd[_-]ryzen[_-]master[_-](\d+(?:[._-]\d+)+)\.exe"#).ok()?;
    let mut best: Option<(String, String)> = None;
    for c in re.captures_iter(html) {
        let v = c[1].replace('-', ".").replace('_', ".");
        if best.as_ref().map_or(true, |(b, _)| crate::version::is_newer(&v, b)) {
            best = Some((v, c[0].to_string()));
        }
    }
    best
}

/// Try the primary page, then the fallback page; error names every cause.
pub fn latest_from(fetch: &dyn Fn(&str) -> Result<String, String>) -> Result<(String, String, &'static str), String> {
    let mut errs = Vec::new();
    for (name, url) in [("primary", PRIMARY), ("fallback", FALLBACK)] {
        match fetch(url) {
            Ok(h) => match parse_latest(&h) {
                Some((v, u)) => return Ok((v, u, name)),
                None => errs.push(format!("{name}: no Ryzen Master link in page")),
            },
            Err(e) => errs.push(format!("{name}: {e}")),
        }
    }
    Err(errs.join("; "))
}

pub fn latest() -> Result<(String, String, &'static str), String> {
    latest_from(&|u| crate::http::get_text_browser(u))
}

use crate::types::{Candidate, Device, InstallKind};
use crate::provider::Provider;

/// Candidate when Ryzen Master is missing or older than the latest version.
pub fn build_candidate(installed: Option<String>, latest: Option<(String, String)>) -> Vec<Candidate> {
    let Some((ver, url)) = latest else { return vec![] };
    if let Some(i) = &installed {
        if !crate::version::is_newer(&ver, i) { return vec![]; }
    }
    vec![Candidate {
        vendor: "AMD".into(),
        component: "AMD Ryzen Master".into(),
        installed,
        latest: ver,
        url,
        sha256: None,
        size_bytes: None,
        kind: InstallKind::ExeSilent,
        silent_args: vec!["/S".into(), "/v/qn".into(), "/v/norestart".into()],
        needs_reboot_hint: false,
    }]
}

struct P;
impl Provider for P {
    fn name(&self) -> &'static str { "amd_ryzenmaster" }
    fn check(&self, _d: &[Device]) -> Result<Vec<Candidate>, String> {
        let installed = crate::ryzen_master::detect().map(|d| d.version);
        let (v, u, src) = latest()?;
        crate::log::progress(&format!("AMD Ryzen Master: installed {} -> latest {} ({}) {}", installed.as_deref().unwrap_or("none"), v, src, u));
        crate::provider::note_app("AMD Ryzen Master", installed.as_deref(), Some(&v));
        Ok(build_candidate(installed, Some((v, u))))
    }
}
pub fn provider() -> Box<dyn Provider> { Box::new(P) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn candidate_only_when_missing_or_older() {
        let l = Some(("3.1.2.5621".to_string(), "u".to_string()));
        assert_eq!(build_candidate(None, l.clone()).len(), 1);
        assert_eq!(build_candidate(Some("2.14.0.2965".into()), l.clone()).len(), 1);
        assert!(build_candidate(Some("3.1.2.5621".into()), l).is_empty());
    }
    #[test]
    fn picks_highest() {
        let h = "a https://drivers.amd.com/drivers/amd_ryzen_master_2.14.3.5040.exe b https://drivers.amd.com/drivers/amd_ryzen_master_3.1.2.5621.exe c https://download.amd.com/Desktop/amd-ryzen-master-2-13-1-3097.exe";
        assert_eq!(parse_latest(h).unwrap().0, "3.1.2.5621");
    }
    #[test]
    fn falls_back_when_primary_fails() {
        let f = |u: &str| if u == PRIMARY { Err("403".to_string()) } else { Ok("https://download.amd.com/Desktop/amd-ryzen-master-2-13-1-3097.exe".to_string()) };
        let (v, _, s) = latest_from(&f).unwrap();
        assert_eq!((v.as_str(), s), ("2.13.1.3097", "fallback"));
    }
    #[test]
    fn both_fail_names_causes() {
        let e = latest_from(&|_| Err("x".to_string())).unwrap_err();
        assert!(e.contains("primary") && e.contains("fallback"));
    }
}
