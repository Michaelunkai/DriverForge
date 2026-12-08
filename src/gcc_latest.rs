//! Discover the latest GIGABYTE Control Center release online.
//! Sources are tried in order; the first source that yields a valid version and https installer link wins.
//! Pages are fetched with browser-grade headers (gigabyte.com answers 403 to plain clients).
#![allow(dead_code)]
use crate::http;

#[derive(Debug, Clone, Default)] pub struct GccRelease { pub version:String, pub url:String, pub sha256:Option<String>, pub size_bytes:Option<u64>, pub source:String }

/// One discovery page. Tried in order by `latest()`.
pub struct Source { pub name: &'static str, pub url: &'static str }

/// Ordered GIGABYTE sources. Board support tab first, then the Control Center product page.
pub const SOURCES: &[Source] = &[
    Source { name: "gigabyte-support-x870e-aorus-pro", url: "https://www.gigabyte.com/Motherboard/X870E-AORUS-PRO-rev-10/support" },
    Source { name: "gigabyte-control-center-page", url: "https://www.gigabyte.com/Consumer/Software/GIGABYTE-Control-Center/" },
];

/// GIGABYTE's own Live Update server, the source GCC itself checks (path found in the GCC 26.10.21.01
/// binaries: LiveUpdate4 root + "GCC/" + LIB + "/ver2.ini"). Answers plain clients; gigabyte.com pages give 403.
pub const LIVE_UPDATE_BASE: &str = "https://mb.download.gigabyte.com/FileList/Swhttp/LiveUpdate4/GCC/GIGABYTE%20Control%20Center/";

/// Latest main program from the Live Update `ver2.ini` (`ApName`, `Ver`, `Size`). Pure.
/// The installer lives next to it as `GIGABYTE Control Center_<Ver>.exe`.
pub(crate) fn parse_ver2(txt: &str) -> Option<GccRelease> {
    let field = |k: &str| {
        txt.lines().find_map(|l| {
            let (key, val) = l.split_once('=')?;
            key.trim().eq_ignore_ascii_case(k).then(|| val.trim().to_string())
        })
    };
    if !field("ApName")?.eq_ignore_ascii_case("GIGABYTE Control Center") {
        return None;
    }
    let ver = field("Ver")?;
    // Whole value must be the dotted version: it is pasted into the URL.
    let (_, text) = version_in(&ver)?;
    if text != ver {
        return None;
    }
    let url = format!("{LIVE_UPDATE_BASE}GIGABYTE%20Control%20Center_{ver}.exe");
    let size_bytes = field("Size").and_then(|s| s.parse::<u64>().ok());
    Some(GccRelease { version: ver, url, sha256: None, size_bytes, source: "gigabyte-liveupdate4".into() })
}

fn live_update() -> Result<GccRelease, String> {
    crate::log::progress("  GIGABYTE latest: checking gigabyte-liveupdate4 (GCC's own update server) ...");
    let url = format!("{LIVE_UPDATE_BASE}ver2.ini");
    let txt = http::get_text(&url).map_err(|e| format!("gigabyte-liveupdate4: {e}"))?;
    let r = parse_ver2(&txt).ok_or_else(|| "gigabyte-liveupdate4: ver2.ini has no GIGABYTE Control Center version".to_string())?;
    crate::log::progress(&format!("  GIGABYTE latest: found {} from gigabyte-liveupdate4", r.version));
    Ok(r)
}

/// Latest release: GIGABYTE Live Update server first, then the product pages (`SOURCES`),
/// then the installed app's own update list. Size comes from ver2.ini or a HEAD probe.
pub fn latest() -> Result<GccRelease, String> {
    let lu_err = match live_update() {
        Ok(r) => return Ok(r),
        Err(e) => {
            crate::log::progress(&format!("  GIGABYTE latest: {e}"));
            e
        }
    };
    match latest_web().map_err(|e| format!("{e}; {lu_err}")) {
        Ok(r) => Ok(r),
        Err(e) => match local_feed() {
            Some(r) => {
                // The per-source reasons were already printed above; do not repeat the
                // "latest unknown" error text here, because the feed DOES give the latest.
                crate::log::progress(&format!("  GIGABYTE latest: product pages give no direct link; using GIGABYTE's own Live Update list {} -> {}", FEED_PATH, r.url));
                crate::log::info(&format!("gcc_latest: web sources failed: {e}"));
                Ok(r)
            }
            None => Err(e),
        },
    }
}

/// GIGABYTE Control Center's own Live Update list (JSON, written by the app on each update check).
pub const FEED_PATH: &str = "C:/Program Files/GIGABYTE/Control Center/GCCUpdate.txt";

fn local_feed() -> Option<GccRelease> {
    let txt = std::fs::read_to_string(FEED_PATH).ok()?;
    let r = parse_feed(&txt)?;
    Some(GccRelease { source: "gcc-app-feed".into(), ..r })
}

/// Highest "GIGABYTE Control Center" main-program entry of the app's update list. Pure.
pub(crate) fn parse_feed(txt: &str) -> Option<GccRelease> {
    let t = txt.replace("\\/", "/");
    let mut best: Option<(Vec<u64>, String, String)> = None;
    for chunk in t.split("\"Link\":\"").skip(1) {
        let url = chunk.split('"').next().unwrap_or("").replace(' ', "%20");
        if !url.starts_with("https://") || !url.contains("Control%20Center_") || !crate::http::host_ok(&url) { continue; }
        let Some(v) = chunk.split("\"NewVersion\":\"").nth(1).and_then(|r| r.split('"').next()) else { continue };
        let Some((nums, text)) = version_in(v) else { continue };
        if best.as_ref().map_or(true, |b| nums > b.0) { best = Some((nums, text, url)); }
    }
    best.map(|(_, version, url)| GccRelease { version, url, ..Default::default() })
}

fn latest_web() -> Result<GccRelease, String> {
    discover(
        SOURCES,
        &|u| http::get_text_browser(u),
        &|u| http::head(u).ok().and_then(|(status, len, _)| if status == 200 { len } else { None }),
    )
}

/// Core of `latest()` with injected transport so tests run offline.
/// `get` returns the page body; `probe` returns the installer Content-Length when it answers 200.
fn discover(
    sources: &[Source],
    get: &dyn Fn(&str) -> Result<String, String>,
    probe: &dyn Fn(&str) -> Option<u64>,
) -> Result<GccRelease, String> {
    let mut errs: Vec<String> = Vec::new();
    for s in sources {
        crate::log::progress(&format!("  GIGABYTE latest: checking {} ...", s.name));
        let html = match get(s.url) {
            Ok(h) => h,
            Err(e) => {
                let msg = if e.contains("403") {
                    format!("{}: HTTP 403 (client blocked), skipped", s.name)
                } else {
                    format!("{}: {}", s.name, e)
                };
                crate::log::progress(&format!("  GIGABYTE latest: {}", msg));
                errs.push(msg);
                continue;
            }
        };
        match parse_release(&html) {
            Some((version, url)) => {
                let size_bytes = probe(&url);
                crate::log::progress(&format!("  GIGABYTE latest: found {} from {}", version, s.name));
                return Ok(GccRelease { version, url, sha256: None, size_bytes, source: s.name.to_string() });
            }
            None => {
                crate::log::progress(&format!("  GIGABYTE latest: {}: no Control Center release link", s.name));
                errs.push(format!("{}: no Control Center release link", s.name));
            }
        }
    }
    if errs.is_empty() {
        return Err("GIGABYTE Control Center latest unknown: no sources configured".into());
    }
    Err(format!("GIGABYTE Control Center latest unknown (offline or sources unusable): {}", errs.join("; ")))
}

/// Pick the highest-version https installer/archive link naming Control Center. Returns (version, url).
pub(crate) fn parse_release(html: &str) -> Option<(String, String)> {
    let mut best: Option<(Vec<u64>, String, String)> = None;
    for href in hrefs(html) {
        let Some(url) = absolute(&href) else { continue };
        if !host_allowed(&url) {
            continue;
        }
        let path = url.split(['?', '#']).next().unwrap_or("");
        let file = path.rsplit('/').next().unwrap_or("");
        let lower = file.to_ascii_lowercase();
        if !(lower.ends_with(".exe") || lower.ends_with(".zip")) {
            continue;
        }
        if !(lower.contains("control") || lower.contains("gcc")) {
            continue;
        }
        let Some((nums, text)) = version_in(file) else { continue };
        let better = match &best {
            Some((cur, _, _)) => nums > *cur,
            None => true,
        };
        if better {
            best = Some((nums, text, url));
        }
    }
    best.map(|(_, version, url)| (version, url))
}

/// Attribute values of every `href="..."` / `href='...'` in the page. Never panics on any input.
fn hrefs(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find("href") {
        let after = &rest[i + 4..];
        let Some(t) = after.trim_start().strip_prefix('=') else {
            rest = after;
            continue;
        };
        let t = t.trim_start();
        let Some(q) = t.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            rest = after;
            continue;
        };
        let body = &t[1..];
        match body.find(q) {
            Some(e) => {
                out.push(body[..e].to_string());
                rest = &body[e + 1..];
            }
            None => break,
        }
    }
    out
}

/// Absolute https URL from an href. Protocol-relative `//host` gets https. Relative paths are dropped.
fn absolute(href: &str) -> Option<String> {
    let h = href.trim().replace("&amp;", "&");
    if let Some(rest) = h.strip_prefix("//") {
        return Some(format!("https://{}", rest));
    }
    if h.len() >= 8 && h[..8].eq_ignore_ascii_case("https://") {
        return Some(h);
    }
    None
}

/// Exact GIGABYTE hosts an installer link may point to. Must stay a subset of http::ALLOWED_HOSTS.
const GCC_HOSTS: &[&str] = &["download.gigabyte.com", "mb.download.gigabyte.com", "dlcdnets.gigabyte.com"];

/// True when the https URL's host (no port, no userinfo) is exactly one of `GCC_HOSTS`.
fn host_allowed(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return false;
    }
    let host = authority.split(':').next().unwrap_or("").to_ascii_lowercase();
    GCC_HOSTS.contains(&host.as_str())
}

/// First dotted numeric token of 3-4 parts (e.g. `26.11.05.01`) in `s`. Returns (numbers, text).
fn version_in(s: &str) -> Option<(Vec<u64>, String)> {
    for tok in s.split(|c: char| !(c.is_ascii_digit() || c == '.')) {
        let tok = tok.trim_matches('.');
        let parts: Vec<&str> = tok.split('.').collect();
        if !(3..=4).contains(&parts.len()) {
            continue;
        }
        if parts.iter().all(|p| !p.is_empty() && p.len() <= 4 && p.bytes().all(|b| b.is_ascii_digit())) {
            let nums = parts.iter().filter_map(|p| p.parse::<u64>().ok()).collect::<Vec<u64>>();
            if nums.len() == parts.len() {
                return Some((nums, tok.trim_matches('.').to_string()));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn app_feed_gives_latest_main_program() {
        let j = r#"[{"Link":"https:\/\/mb.download.gigabyte.com\/FileList\/Swhttp\/LiveUpdate4\/GCC\/GIGABYTE Control Center\/GIGABYTE Control Center_26.10.21.01.exe","NewVersion":"26.10.21.01"},{"Link":"https:\/\/evil.example\/GIGABYTE Control Center_99.0.0.1.exe","NewVersion":"99.0.0.1"}]"#;
        let r = super::parse_feed(j).unwrap();
        assert_eq!(r.version, "26.10.21.01");
        assert!(r.url.starts_with("https://mb.download.gigabyte.com/"));
    }
    use super::*;

    // Captured 2026-12-08 from https://mb.download.gigabyte.com/FileList/Swhttp/LiveUpdate4/GCC/GIGABYTE%20Control%20Center/ver2.ini
    const VER2_INI: &str = "[Info]\r\nApName=GIGABYTE Control Center\r\nDisplayName=GIGABYTE Control Center\r\nVer=26.11.17.01\r\nApNum=0\r\nSize=53790136\r\nDate=2026/11/26\r\n\r\n[Description]\r\neng=Gigabyte GIGABYTE Control Center Main Program\r\n";

    #[test]
    fn live_update_ver2_gives_version_url_and_size() {
        let r = parse_ver2(VER2_INI).expect("ver2.ini parsed");
        assert_eq!(r.version, "26.11.17.01");
        assert_eq!(r.size_bytes, Some(53_790_136));
        assert_eq!(r.url, "https://mb.download.gigabyte.com/FileList/Swhttp/LiveUpdate4/GCC/GIGABYTE%20Control%20Center/GIGABYTE%20Control%20Center_26.11.17.01.exe");
        assert_eq!(r.source, "gigabyte-liveupdate4");
        assert!(host_allowed(&r.url) && crate::http::host_ok(&r.url));
    }

    #[test]
    fn live_update_ver2_rejects_bad_input() {
        assert!(parse_ver2("").is_none());
        assert!(parse_ver2("<html>403 Forbidden</html>").is_none());
        // Another module's ini (wrong ApName) must not be taken as the main program.
        assert!(parse_ver2("[Info]\nApName=GBT_MB_Update\nVer=26.11.12.01\nSize=1288360\n").is_none());
        // Version must be a plain dotted number: no path tricks in the built URL.
        assert!(parse_ver2("[Info]\nApName=GIGABYTE Control Center\nVer=../../x\nSize=1\n").is_none());
        assert!(parse_ver2("[Info]\nApName=GIGABYTE Control Center\nVer=26.11.17.01/../evil\nSize=1\n").is_none());
        // Missing/garbage size still gives version + url (size is optional).
        let r = parse_ver2("[Info]\nApName=GIGABYTE Control Center\nVer=26.11.17.01\nSize=abc\n").unwrap();
        assert_eq!((r.version.as_str(), r.size_bytes), ("26.11.17.01", None));
    }

    // Synthetic fixtures shaped like GIGABYTE support markup. Replace with captured pages when available.
    const PAGE_OK: &str = r#"<html><body>
<a href="/Consumer/Software/GIGABYTE-Control-Center/">GCC page</a>
<a href="https://download.gigabyte.com/FileList/Utility/GIGABYTE_Control_Center_2026_NOV_26.11.05.01.exe?v=1&amp;t=2">GCC 26.11.05.01</a>
<a href="https://download.gigabyte.com/FileList/Utility/GIGABYTE_Control_Center_2026_OCT_26.10.21.01.exe">older</a>
<a href="https://download.gigabyte.com/FileList/Utility/AORUS_Performance_Library_26.12.01.01.exe">not GCC</a>
<a href="/relative/Control_Center_27.00.00.01.exe">relative ignored</a>
</body></html>"#;

    #[test]
    fn picks_highest_gcc_link_and_strips_query_entities() {
        let (v, u) = parse_release(PAGE_OK).expect("release found");
        assert_eq!(v, "26.11.05.01");
        assert_eq!(u, "https://download.gigabyte.com/FileList/Utility/GIGABYTE_Control_Center_2026_NOV_26.11.05.01.exe?v=1&t=2");
    }

    #[test]
    fn foreign_or_lookalike_hosts_rejected() {
        let page = r#"<a href="https://evil.example/GCC_99.99.99.99.exe">x</a>
<a href="https://download.gigabyte.com.evil.example/GCC_98.0.0.1.exe">x</a>
<a href="https://user@download.gigabyte.com/Control_Center_97.0.0.1.exe">x</a>
<a href="http://download.gigabyte.com/Control_Center_96.0.0.1.exe">x</a>
<a href="https://download.gigabyte.com/Control_Center_26.11.05.01.exe">ok</a>"#;
        assert_eq!(parse_release(page).map(|x| x.0), Some("26.11.05.01".to_string()));
        assert!(host_allowed("https://download.gigabyte.com:443/a.exe"));
        assert!(host_allowed("https://mb.download.gigabyte.com/a.exe"));
        assert!(host_allowed("https://dlcdnets.gigabyte.com/a.exe"));
        assert!(!host_allowed("https://www.gigabyte.com/a.exe"));
        assert!(!host_allowed("https://GIGABYTE.com.evil/a.exe"));
    }

    /// Drift guard (Phase 6): every GCC host must also pass the generic
    /// downloader allowlist, so the two lists can never disagree again.
    #[test]
    fn gcc_hosts_are_allowed_by_http_downloader() {
        for h in super::GCC_HOSTS {
            assert!(
                crate::http::host_ok(&format!("https://{h}/a.exe")),
                "GCC host {h} is not in http::ALLOWED_HOSTS"
            );
        }
    }

    #[test]
    fn no_link_is_none() {
        assert!(parse_release("<html><a href=\"https://x.example/readme.txt\">r</a></html>").is_none());
        assert!(parse_release("").is_none());
    }

    #[test]
    fn garbage_and_multibyte_never_panic() {
        for s in ["href", "href=", "href=\"", "href='x", "href=\u{00fc}\u{00e9}", "href=\"ü\"", "\u{1F600}href=\"https://a/Control_1.2.3.exe\""] {
            let _ = parse_release(s);
        }
        assert_eq!(parse_release("href=\"https://download.gigabyte.com/GCC_1.2.3.zip\"").map(|x| x.0), Some("1.2.3".to_string()));
    }

    #[test]
    fn version_tokens() {
        assert_eq!(version_in("x_26.11.05.01.exe").map(|x| x.1), Some("26.11.05.01".into()));
        assert!(version_in("1.2.3.4.5.exe").is_none());
        assert!(version_in("a.b.c").is_none());
        assert!(version_in("12345.1.2.exe").is_none());
    }

    #[test]
    fn discover_falls_back_after_403_and_reports_size() {
        let get = |u: &str| -> Result<String, String> {
            if u.contains("Motherboard") {
                Err("HTTP 403 for https://www.gigabyte.com/Motherboard/X".into())
            } else {
                Ok(PAGE_OK.to_string())
            }
        };
        let probe = |u: &str| if u.contains("NOV") { Some(903136680u64) } else { None };
        let r = discover(SOURCES, &get, &probe).expect("second source works");
        assert_eq!(r.version, "26.11.05.01");
        assert_eq!(r.source, "gigabyte-control-center-page");
        assert_eq!(r.size_bytes, Some(903136680));
        assert!(r.sha256.is_none());
    }

    #[test]
    fn offline_is_clear_err() {
        let get = |_: &str| -> Result<String, String> { Err("request failed for x: Connection refused".into()) };
        let probe = |_: &str| None;
        let e = discover(SOURCES, &get, &probe).unwrap_err();
        assert!(e.starts_with("GIGABYTE Control Center latest unknown"), "{}", e);
        assert!(e.contains("Connection refused"));
    }

    #[test]
    fn no_sources_is_err() {
        let get = |_: &str| -> Result<String, String> { unreachable!() };
        let probe = |_: &str| None;
        assert!(discover(&[], &get, &probe).is_err());
    }

    #[test]
    fn size_none_when_probe_fails() {
        let get = |_: &str| -> Result<String, String> { Ok(PAGE_OK.to_string()) };
        let probe = |_: &str| None;
        let r = discover(&SOURCES[..1], &get, &probe).expect("ok");
        assert_eq!(r.size_bytes, None);
    }
}

/// Version-only fallback when gigabyte.com answers 403: the TechSpot listing of Control Center carries the
/// newest version in its JSON ("Version":"26.08.03.01"). No installer link, so it can only inform, never install.
pub const FALLBACK_VERSION_URL: &str = "https://www.techspot.com/downloads/7567-gigabyte-control-center.html";

pub fn parse_fallback_version(html: &str) -> Option<String> {
    let mut best: Option<(Vec<u64>, String)> = None;
    for key in ["\"Version\":\"", "Control Center Download Free - "] {
    let mut rest = html;
    while let Some(i) = rest.find(key) {
        rest = &rest[i + key.len()..];
        let v: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
        let nums: Vec<u64> = v.split('.').filter_map(|p| p.parse().ok()).collect();
        if nums.len() >= 3 && nums.len() == v.split('.').count() && best.as_ref().map_or(true, |(b, _)| nums > *b) {
            best = Some((nums, v));
        }
    }
    }
    best.map(|(_, v)| v)
}

pub fn fallback_version() -> Option<String> {
    http::get_text_browser(FALLBACK_VERSION_URL).ok().and_then(|h| parse_fallback_version(&h))
}

#[cfg(test)]
mod fallback_tests {
    use super::*;
    #[test]
    fn fallback_version_takes_highest() {
        let h = r#"x {"Version":"26.03.31.01"} y {"Version":"26.08.03.01"} z {"Version":""}"#;
        assert_eq!(parse_fallback_version(h).as_deref(), Some("26.08.03.01"));
        assert_eq!(parse_fallback_version("nothing"), None);
        let t = "<title>Gigabyte Control Center Download Free - 26.08.03.01 - TechSpot</title>";
        assert_eq!(parse_fallback_version(t).as_deref(), Some("26.08.03.01"));
    }
}
