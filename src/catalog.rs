//! Microsoft Update Catalog provider: search by hardware id, parse results, resolve CAB URL.
use crate::provider::Provider;
use crate::types::{Candidate, Device, InstallKind};
use regex::Regex;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const BASE: &str = "https://www.catalog.update.microsoft.com";
/// Audio effect components belong to one audio driver package: a build made for another PC would break the
/// sound effects, so they are updated together with the audio driver, never on their own.
const BUNDLED_CLASSES: &[&str] = &["audioprocessingobject"];

/// Pure: per device class, (total devices, devices the catalog will look up).
pub fn class_summary(devices: &[Device]) -> Vec<(String, usize, usize)> {
    let mut m: std::collections::BTreeMap<String, (usize, usize)> = Default::default();
    for d in devices {
        let e = m.entry(d.class.to_lowercase()).or_default();
        e.0 += 1;
        if wanted(d) {
            e.1 += 1;
        }
    }
    m.into_iter().map(|(k, (t, q))| (k, t, q)).collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub update_id: String,
    pub title: String,
    pub products: String,
    pub classification: String,
    /// ISO yyyy-mm-dd (sortable)
    pub date: String,
    pub version: String,
    pub size_bytes: Option<u64>,
}

fn re(cell: &'static OnceLock<Regex>, p: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(p).expect("static regex"))
}

fn strip(s: &str) -> String {
    static TAG: OnceLock<Regex> = OnceLock::new();
    let t = re(&TAG, r"(?s)<[^>]*>").replace_all(s, " ");
    let t = t.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&#x27;", "'").replace("&amp;", "&");
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Number of result rows present in a Search.aspx page (parsed or not).
pub fn count_rows(html: &str) -> usize {
    static ROW_ANY: OnceLock<Regex> = OnceLock::new();
    re(&ROW_ANY, r#"<tr id="[0-9a-fA-F-]{36}_R\d+""#).find_iter(html).count()
}

/// m/d/yyyy -> yyyy-mm-dd
fn iso_date(s: &str) -> Option<String> {
    let p: Vec<&str> = s.trim().split('/').collect();
    if p.len() != 3 {
        return None;
    }
    let (m, d, y) = (p[0].parse::<u32>().ok()?, p[1].parse::<u32>().ok()?, p[2].parse::<u32>().ok()?);
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

/// Pure parser of a Search.aspx results page. Unknown markup yields an empty Vec.
pub fn parse_search(html: &str) -> Vec<Entry> {
    static ROW: OnceLock<Regex> = OnceLock::new();
    static CELL: OnceLock<Regex> = OnceLock::new();
    static SIZE: OnceLock<Regex> = OnceLock::new();
    let row = re(&ROW, r#"<tr id="([0-9a-fA-F-]{36})_R\d+""#);
    let cell = re(&CELL, r#"(?s)id="[0-9a-fA-F-]{36}_C(\d)_R\d+"[^>]*>(.*?)</td>"#);
    let size = re(&SIZE, r#"_originalSize">\s*(\d+)\s*<"#);
    let starts: Vec<(usize, String)> = row.captures_iter(html).map(|c| (c.get(0).unwrap().start(), c[1].to_string())).collect();
    let mut out = Vec::new();
    for (i, (s, id)) in starts.iter().enumerate() {
        let e = starts.get(i + 1).map(|x| x.0).unwrap_or(html.len());
        let chunk = &html[*s..e];
        let mut c: [String; 8] = Default::default();
        for m in cell.captures_iter(chunk) {
            if let Ok(n) = m[1].parse::<usize>() {
                if n < 8 {
                    c[n] = m[2].to_string();
                }
            }
        }
        let title = strip(&c[1]);
        let date = match iso_date(&strip(&c[4])) {
            Some(d) => d,
            None => continue,
        };
        if title.is_empty() {
            continue;
        }
        // Many rows carry "n/a" as version; the real version is then the last number in the title.
        static TITLE_VER: OnceLock<Regex> = OnceLock::new();
        let mut version = strip(&c[5]);
        if !version.starts_with(|c: char| c.is_ascii_digit()) {
            if let Some(m) = re(&TITLE_VER, r"\d+(?:\.\d+){1,3}").find_iter(&title).last() {
                version = m.as_str().to_string();
            }
        }
        out.push(Entry {
            update_id: id.to_lowercase(),
            title,
            products: strip(&c[2]),
            classification: strip(&c[3]),
            date,
            version,
            size_bytes: size.captures(&c[6]).and_then(|m| m[1].parse().ok()),
        });
    }
    out
}

/// Pure parser of a DownloadDialog.aspx response: all file URLs (https only).
#[allow(dead_code)]
pub fn parse_download_urls(html: &str) -> Vec<String> {
    static URL: OnceLock<Regex> = OnceLock::new();
    re(&URL, r#"files\[\d+\]\.url\s*=\s*'(https://[^']+)'"#)
        .captures_iter(html)
        .map(|c| c[1].to_string())
        .filter(|u| host_allowed(u))
        .collect()
}

/// Only Microsoft download hosts are accepted (host must end in windowsupdate.com or microsoft.com).
pub fn host_allowed(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("").to_lowercase();
    if host.contains('@') || host.contains(':') {
        return false;
    }
    ["windowsupdate.com", "microsoft.com"].iter().any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

/// Base64 SHA-1 digests the dialog publishes per file (same order as the URLs).
pub fn parse_download_digests(html: &str) -> Vec<String> {
    static D: OnceLock<Regex> = OnceLock::new();
    re(&D, r#"files\[\d+\]\.digest\s*=\s*'([^']+)'"#).captures_iter(html).map(|c| c[1].to_string()).collect()
}

fn is_arm(e: &Entry) -> bool {
    let t = format!("{} {}", e.title, e.products).to_lowercase();
    t.contains("arm64") || t.contains("arm-based")
}

/// Newest applicable x64 Windows 11 driver (falls back to any non-ARM entry if none mention Windows 11).
#[allow(dead_code)]
pub fn pick_best(entries: &[Entry]) -> Option<&Entry> {
    let ok: Vec<&Entry> = entries.iter().filter(|e| !is_arm(e) && e.classification.to_lowercase().contains("driver")).collect();
    let w11: Vec<&Entry> = ok.iter().copied().filter(|e| e.products.contains("Windows 11")).collect();
    let pool = if w11.is_empty() { ok } else { w11 };
    pool.into_iter().max_by(|a, b| a.date.cmp(&b.date).then_with(|| crate::version::cmp(&a.version, &b.version)))
}

/// Reduce a hardware id to a catalog search key (drop SUBSYS/REV).
pub fn search_key(hwid: &str) -> String {
    let u = hwid.trim();
    match u.to_uppercase().find("&SUBSYS") {
        Some(i) => u[..i].to_string(),
        None => match u.to_uppercase().find("&REV") {
            Some(i) => u[..i].to_string(),
            None => u.to_string(),
        },
    }
}

/// AMD devices are covered by the AMD providers. NVIDIA GPUs are covered by nvidia.rs (driver
/// candidate per GPU). Other NVIDIA devices (HD Audio, USB-C, PhysX) stay in the Catalog sweep.
fn vendor_handled(d: &Device) -> bool {
    let ids = d.hardware_ids.join(" ").to_uppercase();
    let amd = ids.contains("VEN_1002") || ids.contains("VID_1002");
    let nvidia_gpu = (ids.contains("VEN_10DE") || ids.contains("VID_10DE")) && matches!(d.class.to_lowercase().as_str(), "display" | "");
    amd || nvidia_gpu
}

/// Root/software/virtual node with no driver of its own to look up. A chipset (ACPI) node counts only
/// when it is healthy and has no driver at all; every other ACPI device is looked up like any device.
fn is_virtual_node(d: &Device, first_upper: &str) -> bool {
    first_upper.starts_with("ROOT\\")
        || first_upper.starts_with("SWD\\")
        || first_upper.starts_with("BTH\\")
        || first_upper.contains("\\VIRTUAL")
        || (first_upper.starts_with("ACPI\\") && d.problem_code == 0 && d.driver_version.is_none())
}

/// Why `wanted` skipped this device; None when the Catalog will look it up.
/// Mirrors `wanted` branch for branch — keep the two in sync (see test below).
fn skip_reason(d: &Device) -> Option<&'static str> {
    if d.hardware_ids.is_empty() {
        return Some("no hardware id");
    }
    if vendor_handled(d) {
        return Some("handled by the AMD/NVIDIA provider");
    }
    let first = d.hardware_ids[0].to_uppercase();
    if is_virtual_node(d, &first) {
        return Some("root/software/virtual device (no Catalog driver)");
    }
    // Healthy + driver present: only a problem/missing driver is always looked up.
    if d.problem_code == 0 && d.driver_version.is_some() {
        let m = d.manufacturer.to_lowercase();
        if m.contains("microsoft") || m.starts_with("(standard") {
            return Some("healthy Windows inbox device (updates via Windows Update)");
        }
        if BUNDLED_CLASSES.contains(&d.class.to_lowercase().as_str()) {
            return Some("audio effect component (updated together with the audio driver)");
        }
    }
    None
}

/// Which source can check this device, or why no source can. Mirrors
/// `wanted`/`skip_reason` (see the `route_mirrors_wanted` test) — keep the
/// three in sync. A device is never "checked" by a source that cannot see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    /// The Catalog sweep will look it up.
    Catalog,
    /// Covered by an AMD provider (amd_gpu / amd_chipset / amd_ryzenmaster).
    Amd,
    /// Covered by an NVIDIA provider (nvidia / nvapp).
    Nvidia,
    /// Healthy inbox device: only Windows Update carries its updates.
    WindowsUpdateOnly,
    /// Audio effect component: updated together with the audio driver package.
    BundledWithAudio,
    /// No hardware id: no source can look it up.
    NoHwid,
    /// Root/software/virtual node: no driver to check.
    RootVirtual,
}

pub(crate) fn route(d: &Device) -> Route {
    if wanted(d) {
        return Route::Catalog;
    }
    match skip_reason(d) {
        Some("handled by the AMD/NVIDIA provider") => {
            let ids = d.hardware_ids.join(" ").to_uppercase();
            if ids.contains("VEN_1002") || ids.contains("VID_1002") {
                Route::Amd
            } else {
                Route::Nvidia
            }
        }
        Some("healthy Windows inbox device (updates via Windows Update)") => {
            Route::WindowsUpdateOnly
        }
        Some("audio effect component (updated together with the audio driver)") => {
            Route::BundledWithAudio
        }
        Some("no hardware id") => Route::NoHwid,
        Some("root/software/virtual device (no Catalog driver)") => Route::RootVirtual,
        // skip_reason mirrors wanted: unreachable when wanted() is false.
        _ => Route::Catalog,
    }
}

/// Hardware-id keys whose Catalog lookup failed in the current check, so the
/// final coverage report can mark exactly those devices not-checked instead
/// of claiming the sweep covered them.
static FAILED_LOOKUPS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn note_failed_lookup(key: &str) {
    if let Ok(mut v) = FAILED_LOOKUPS.lock() {
        if !v.iter().any(|x| x == key) {
            v.push(key.to_string());
        }
    }
}

pub(crate) fn take_failed_lookup_keys() -> Vec<String> {
    FAILED_LOOKUPS.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default()
}

fn wanted(d: &Device) -> bool {
    if d.hardware_ids.is_empty() || vendor_handled(d) {
        return false;
    }
    let first = d.hardware_ids[0].to_uppercase();
    // Software, root and virtual devices never get a Catalog driver worth installing.
    if is_virtual_node(d, &first) {
        return false;
    }
    // Missing driver / driver problem: always look. Otherwise skip Windows inbox ("Microsoft",
    // "(Standard ...)") devices, whose updates come through Windows Update.
    let m = d.manufacturer.to_lowercase();
    let generic = m.contains("microsoft") || m.starts_with("(standard");
    d.problem_code != 0 || d.driver_version.is_none() || (!generic && !BUNDLED_CLASSES.contains(&d.class.to_lowercase().as_str()))
}

pub fn search_url(key: &str) -> String {
    let enc: String = key.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    format!("{BASE}/Search.aspx?q={enc}")
}

/// Resolve the CAB URL for an update id via the DownloadDialog POST.
/// Returns (url, base64 SHA-1 digest if published).
pub(crate) fn resolve_cab(update_id: &str) -> Result<Option<(String, Option<String>)>, String> {
    let body = format!(r#"[{{"size":0,"languages":"","uidInfo":"{id}","updateID":"{id}"}}]"#, id = update_id);
    let html = crate::http::post_form(&format!("{BASE}/DownloadDialog.aspx"), &[("updateIDs", &body)])?;
    if is_throttled(&html) || html.contains("Too many") && !html.contains("files[") {
        return Err("Microsoft Update Catalog is throttling requests".into());
    }
    let digests = parse_download_digests(&html);
    // Digest index matches the raw files[] index, so locate the CAB among all raw URLs.
    static U: OnceLock<Regex> = OnceLock::new();
    let raw = re(&U, r#"files\[(\d+)\]\.url\s*=\s*'(https://[^']+)'"#);
    for c in raw.captures_iter(&html) {
        if host_allowed(&c[2]) && c[2].to_lowercase().ends_with(".cab") {
            let idx: usize = c[1].parse().unwrap_or(usize::MAX);
            return Ok(Some((c[2].to_string(), digests.get(idx).cloned())));
        }
    }
    Ok(None)
}

/// Fallback for a Windows Update driver update that WUA lists but cannot download:
/// the same UpdateID is fetched as a CAB from the Microsoft Update Catalog and installed with pnputil.
pub fn candidate_for_update_id(title: &str, version: &str, installed: Option<String>, update_id: &str) -> Result<Option<Candidate>, String> {
    let mut cab = Err(String::new());
    for attempt in 0..4u64 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_secs(4 * attempt));
        }
        cab = resolve_cab(update_id);
        if cab.is_ok() {
            break;
        }
    }
    match cab? {
        Some((url, sha1)) => Ok(Some(Candidate {
            vendor: "Microsoft Update Catalog".into(),
            component: match sha1 {
                Some(s) => format!("{title} sha1b64={s}"),
                None => title.to_string(),
            },
            installed,
            latest: version.to_string(),
            url,
            sha256: None,
            size_bytes: None,
            kind: InstallKind::ZipThenSetup,
            silent_args: vec!["/add-driver".into(), "*.inf".into(), "/subdirs".into(), "/install".into()],
            needs_reboot_hint: false,
        })),
        None => Ok(None),
    }
}

/// Pure: the "Supported Hardware IDs" of a Catalog details page, lower-cased.
pub fn parse_supported_ids(html: &str) -> Vec<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = re(&R, r#"(?s)id="driverhwIDs"[^>]*>(.*?)</div>\s*</div>\s*</div>"#);
    let block = match r.captures(html) {
        Some(c) => c[1].to_string(),
        None => match html.find("id=\"driverhwIDs\"") {
            Some(i) => html[i..].chars().take(400_000).collect(),
            None => return Vec::new(),
        },
    };
    static D: OnceLock<Regex> = OnceLock::new();
    // The block regex above stops before the LAST id's closing </div>, so that id ends at the block end (\z).
    let d = re(&D, r#"(?s)<div[^>]*>\s*([^<\s][^<]*?)\s*(?:</div>|\z)"#);
    d.captures_iter(&block).map(|c| c[1].replace("&amp;", "&").trim().to_lowercase()).filter(|x| x.contains('\\')).collect()
}

/// True when the package lists one of the device's hardware/compatible ids.
#[allow(dead_code)]
pub fn applies_to(device: &Device, supported: &[String]) -> bool {
    let set: std::collections::HashSet<&str> = supported.iter().map(|x| x.as_str()).collect();
    device.hardware_ids.iter().chain(device.compat_ids.iter()).any(|h| set.contains(h.to_lowercase().as_str()))
}

/// Windows 11 feature release as a sortable number: "25H2" -> 252.
fn release_num(s: &str) -> Option<u32> {
    let (y, h) = s.trim().split_once(['H', 'h'])?;
    Some(y.parse::<u32>().ok()? * 10 + h.parse::<u32>().ok()?)
}

/// Release of this Windows (None when it cannot be read: nothing is filtered then).
fn this_release() -> Option<u32> {
    static R: OnceLock<Option<u32>> = OnceLock::new();
    *R.get_or_init(|| {
        let k = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").ok()?;
        release_num(&k.get_value::<String, _>("DisplayVersion").ok()?)
    })
}

/// True when the row is only for a Windows release newer than `release`.
fn too_new_for(products: &str, release: Option<u32>) -> bool {
    static V: OnceLock<Regex> = OnceLock::new();
    let Some(rel) = release else { return false };
    let min = re(&V, r"\b(\d{2}[Hh]\d)\b").captures_iter(products).filter_map(|c| release_num(&c[1])).min();
    min.is_some_and(|m| m > rel)
}

/// Entries in preference order. "Windows 10 ... and later" packages apply to Windows 11 too.
pub fn ranked(entries: &[Entry]) -> Vec<&Entry> {
    ranked_for(entries, this_release())
}

fn ranked_for(entries: &[Entry], release: Option<u32>) -> Vec<&Entry> {
    let ok: Vec<&Entry> = entries.iter().filter(|e| !is_arm(e) && e.classification.to_lowercase().contains("driver") && !too_new_for(&e.products, release)).collect();
    let w11: Vec<&Entry> = ok.iter().copied().filter(|e| e.products.contains("Windows 11") || e.products.to_lowercase().contains("and later")).collect();
    let mut pool = if w11.is_empty() { ok } else { w11 };
    pool.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| crate::version::cmp(&b.version, &a.version)));
    pool
}

/// Position of the most specific device id the package supports (0 = exact match; Windows prefers the lowest).
/// A healthy device is matched by its hardware ids only: a generic compatible-id driver is not an update.
fn match_rank(device: &Device, supported: &[String]) -> Option<usize> {
    let set: std::collections::HashSet<&str> = supported.iter().map(|x| x.as_str()).collect();
    let generic = if is_missing_driver(device) { device.compat_ids.as_slice() } else { &[] };
    device.hardware_ids.iter().chain(generic).position(|h| set.contains(h.to_lowercase().as_str()))
}

/// Position of the id the installed driver matched. Windows never replaces it with a less specific match.
fn installed_rank(d: &Device) -> Option<usize> {
    if d.pnp_id.is_empty() || is_missing_driver(d) {
        return None;
    }
    let hklm = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE);
    let drv: String = hklm.open_subkey(format!(r"SYSTEM\CurrentControlSet\Enum\{}", d.pnp_id)).ok()?.get_value("Driver").ok()?;
    let id: String = hklm.open_subkey(format!(r"SYSTEM\CurrentControlSet\Control\Class\{drv}")).ok()?.get_value("MatchingDeviceId").ok()?;
    d.hardware_ids.iter().chain(d.compat_ids.iter()).position(|h| h.eq_ignore_ascii_case(&id))
}

/// Fetch the details page of an update and check it really supports this device.
/// Returns Ok(true/false); Err when the page could not be read after retries.
fn package_applies(device: &Device, update_id: &str, fetch: Fetch, deadline: Instant) -> Result<bool, String> {
    let url = format!("{BASE}/ScopedViewInline.aspx?updateid={update_id}");
    let mut last = String::new();
    for attempt in 0..4u64 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_secs(5 * attempt).min(deadline.saturating_duration_since(Instant::now())));
            if Instant::now() >= deadline {
                break;
            }
        }
        match fetch(&url) {
            Ok(h) if is_throttled(&h) => last = "Microsoft Update Catalog is throttling requests".into(),
            Ok(h) => {
                let ids = parse_supported_ids(&h);
                if ids.is_empty() {
                    return Err(format!("details page for {update_id} listed no hardware ids"));
                }
                let Some(rank) = match_rank(device, &ids) else { return Ok(false) };
                return Ok(installed_rank(device).is_none_or(|cur| rank <= cur));
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Parallel lookups in flight at once.
const WORKERS: usize = 8;
/// Pause after each lookup, per worker, to stay polite to the Catalog.
const PAUSE_MS: u64 = 1200;
/// Whole-provider wall-clock limit; devices not reached by then are reported as partial.
const TOTAL_BUDGET: Duration = Duration::from_secs(300);
/// Per-request limit, enforced here (the HTTP agent's read timeout is longer).
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Page fetcher: real network in production, a stub in tests.
type Fetch<'a> = &'a (dyn Fn(&str) -> Result<String, String> + Sync);

/// GET with a hard per-request limit. A request that overruns is abandoned (its thread ends
/// when the HTTP layer gives up) and reported as an error.
fn get_with_timeout(url: &str) -> Result<String, String> {
    fetch_within(url, REQUEST_TIMEOUT, crate::http::get_text)
}

fn fetch_within(url: &str, limit: Duration, get: fn(&str) -> Result<String, String>) -> Result<String, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let u = url.to_string();
    std::thread::spawn(move || {
        let _ = tx.send(get(&u));
    });
    match rx.recv_timeout(limit) {
        Ok(r) => r,
        Err(_) => Err(format!("request to {url} timed out after {} ms", limit.as_millis())),
    }
}

/// True when the Catalog returned its "throttled" page instead of real results.
pub fn is_throttled(html: &str) -> bool {
    html.contains("Too many search requests") && !html.contains("_originalSize")
}

/// Look up one hardware id (with retries). Ok(None) = nothing newer / nothing available.
/// A device with no driver or a driver problem: the Catalog is tried with every hardware id.
pub fn is_missing_driver(d: &Device) -> bool {
    d.problem_code != 0 || d.driver_version.is_none()
}

/// Catalog query keys for a device: hardware ids first, then compatible ids, REV dropped, deduped.
/// A healthy device is searched by its model id and, when it has one, by its exact board id (SUBSYS): the
/// model search shows only the newest 25 of up to 1000 packages, most of them made for other PCs.
/// Only missing-driver devices get the compatible ids (a generic match for a device with no driver at all).
pub fn query_keys(d: &Device) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    // The Catalog knows ACPI devices as ACPI\AMDI0030; the ACPI\VEN_AMDI&DEV_0030 form finds nothing.
    let usable = |h: &&String| !h.to_uppercase().starts_with("ACPI\\VEN_") && !h.starts_with('*');
    let mut ids: Vec<&String> = if is_missing_driver(d) { d.hardware_ids.iter().chain(d.compat_ids.iter()).filter(usable).collect() } else { d.hardware_ids.iter().filter(usable).take(1).collect() };
    if ids.is_empty() {
        ids = d.hardware_ids.iter().take(1).collect();
    }
    let mut keys: Vec<String> = ids.into_iter().map(|h| search_key(h)).collect();
    if let Some(h) = d.hardware_ids.iter().find(|h| h.to_uppercase().contains("&SUBSYS_")) {
        let end = h.to_uppercase().find("&REV").unwrap_or(h.len());
        keys.push(h[..end].to_string());
    }
    keys.retain(|k| !k.is_empty() && seen.insert(k.to_uppercase()));
    keys
}

fn lookup(d: &Device, key: &str, fetch: Fetch, deadline: Instant) -> Result<Option<Candidate>, String> {
    let mut keys = query_keys(d);
    if keys.is_empty() {
        keys.push(key.to_string());
    }
    if is_missing_driver(d) {
        crate::log::info(&format!("catalog: missing driver for \"{}\": querying {} id(s): {}", d.name, keys.len(), keys.join(", ")));
    }
    // Every key is searched and the newest applicable package wins; one failed search makes the check
    // incomplete only when no other key found an update.
    let mut best: Option<Candidate> = None;
    let mut failed = None;
    for k in keys {
        match lookup_key(d, &k, fetch, deadline) {
            Ok(Some(c)) => {
                if best.as_ref().is_none_or(|b| crate::version::is_newer(&c.latest, &b.latest)) {
                    best = Some(c);
                }
                if is_missing_driver(d) {
                    break;
                }
            }
            Ok(None) => {}
            Err(e) => failed = Some(e),
        }
        if Instant::now() >= deadline {
            break;
        }
    }
    match (best, failed) {
        (Some(c), _) => Ok(Some(c)),
        (None, Some(e)) => Err(e),
        (None, None) => Ok(None),
    }
}

fn lookup_key(d: &Device, key: &str, fetch: Fetch, deadline: Instant) -> Result<Option<Candidate>, String> {
    lookup_key_with(d, key, fetch, &resolve_cab, deadline)
}

type CabResolver<'a> = &'a dyn Fn(&str) -> Result<Option<(String, Option<String>)>, String>;

/// Same as `lookup_key`, with the DownloadDialog (CAB url) step injectable for offline tests.
fn lookup_key_with(d: &Device, key: &str, fetch: Fetch, resolve: CabResolver, deadline: Instant) -> Result<Option<Candidate>, String> {
    // The Catalog throttles heavy use: it answers HTTP 200 with a page saying "Too many search
    // requests" and no results. That must never be mistaken for "no driver found", so we retry
    // until the provider deadline and report the check as incomplete if it never clears.
    let mut last = String::new();
    let mut entries = Vec::new();
    let mut ok = false;
    for attempt in 0..8u64 {
        if attempt > 0 {
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_secs(10 * attempt * attempt.min(4)).min(deadline.saturating_duration_since(Instant::now())));
            if Instant::now() >= deadline {
                break;
            }
        }
        match fetch(&search_url(key)) {
            Ok(h) if is_throttled(&h) => {
                last = "Microsoft Update Catalog is throttling requests".into();
                crate::log::info(&format!("catalog: {key} throttled (attempt {attempt})"));
            }
            Ok(h) => {
                entries = parse_search(&h);
                let rows = count_rows(&h);
                if entries.is_empty() && rows > 0 {
                    return Err(format!("search {key}: catalog layout changed, {rows} rows present but none parsed"));
                }
                crate::log::info(&format!("catalog: {key} -> {} bytes, {} entries", h.len(), entries.len()));
                ok = true;
                break;
            }
            Err(e) => last = e,
        }
    }
    if !ok {
        return Err(format!("search {key} failed: {last}"));
    }
    // Walk every package that would really be an update, newest first, until one supports this device
    // (the Catalog search is fuzzy, and one version often fills many rows made for different PCs).
    let mut chosen: Option<&Entry> = None;
    let mut unreadable: Option<String> = None;
    for e in ranked(&entries) {
        if d.driver_version.as_ref().is_some_and(|inst| !crate::version::is_newer(&e.version, inst)) {
            continue;
        }
        // Windows ranks a driver by its date before its version, so a package published before the
        // installed driver's date would be staged but never selected; it is not a real update.
        if d.driver_date.as_ref().is_some_and(|i| !e.date.is_empty() && e.date.as_str() < i.as_str()) {
            continue;
        }
        if Instant::now() >= deadline {
            unreadable = Some(format!("search {key}: time limit reached before every package was checked"));
            break;
        }
        match package_applies(d, &e.update_id, fetch, deadline) {
            Ok(true) => {
                chosen = Some(e);
                break;
            }
            Ok(false) => crate::log::info(&format!("catalog: {} not applicable to {}", e.title, d.name)),
            Err(er) => unreadable = Some(er),
        }
    }
    let Some(best) = chosen else {
        return match unreadable {
            Some(e) => Err(e),
            None => Ok(None),
        };
    };
    let mut cab = Err(String::new());
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(1500 * attempt));
        }
        cab = resolve(&best.update_id);
        if cab.is_ok() {
            break;
        }
    }
    match cab {
        Ok(Some((url, sha1))) => Ok(Some(Candidate {
            vendor: "Microsoft Update Catalog".into(),
            // SHA-1 (base64) is kept in the note because Candidate has no SHA-1 field.
            component: match sha1 {
                Some(s) => format!("{} [{}] sha1b64={}", d.name, best.title, s),
                None => format!("{} [{}]", d.name, best.title),
            },
            installed: d.driver_version.clone(),
            latest: best.version.clone(),
            url,
            sha256: None,
            size_bytes: best.size_bytes,
            // CAB: extract then `pnputil /add-driver *.inf /subdirs /install`
            kind: InstallKind::ZipThenSetup,
            silent_args: vec!["/add-driver".into(), "*.inf".into(), "/subdirs".into(), "/install".into()],
            needs_reboot_hint: false,
        })),
        Ok(None) => Ok(None),
        Err(e) => Err(format!("download dialog {} failed: {e}", best.update_id)),
    }
}

struct P;
impl Provider for P {
    fn name(&self) -> &'static str {
        "catalog"
    }
    fn check(&self, devices: &[Device]) -> Result<Vec<Candidate>, String> {
        // Fresh per-device failure accounting for this check (Phase 6).
        let _ = take_failed_lookup_keys();
        for (c, t, q) in class_summary(devices) {
            crate::log::info(&format!("catalog: class {} - {} device(s), {} queried", if c.is_empty() { "(none)" } else { &c }, t, q));
        }
        // Itemise Catalog-skipped devices by reason (one line per reason, with examples).
        {
            let mut reasons: std::collections::BTreeMap<&'static str, Vec<&str>> = Default::default();
            for d in devices.iter().filter(|d| !wanted(d)) {
                if let Some(r) = skip_reason(d) {
                    reasons.entry(r).or_default().push(d.name.as_str());
                }
            }
            for (r, names) in &reasons {
                let ex: Vec<&str> = names.iter().take(3).copied().collect();
                crate::log::info(&format!("catalog skipped: {} device(s) - {r} (e.g. {})", names.len(), ex.join("; ")));
            }
        }
        // One job per unique hardware id; every wanted device is checked (no cap).
        let mut seen = std::collections::HashSet::new();
        let mut jobs: Vec<(&Device, String)> = Vec::new();
        for d in devices.iter().filter(|d| wanted(d)) {
            let key = search_key(&d.hardware_ids[0]);
            // Two devices of one model can differ in board id or installed version: both are checked.
            if seen.insert((d.hardware_ids[0].to_uppercase(), d.driver_version.clone(), d.problem_code != 0)) {
                jobs.push((d, key));
            }
        }
        let deadline = Instant::now() + TOTAL_BUDGET;
        let fetch = |u: &str| get_with_timeout(u);
        let (mut out, unchecked) = run_jobs(&jobs, &fetch, deadline, WORKERS, Duration::from_millis(PAUSE_MS));
        if unchecked > 0 {
            crate::provider::note_incomplete(format!(
                "Microsoft Update Catalog check stopped at the {} s limit; {unchecked} device(s) not checked",
                TOTAL_BUDGET.as_secs()
            ));
        }
        out.sort_by(|a, b| a.component.cmp(&b.component));
        Ok(out)
    }
}

/// Run `lookup` over `jobs` with up to `workers` threads, stopping new work at `deadline`.
/// Returns the candidates found and how many jobs were never started.
fn run_jobs(jobs: &[(&Device, String)], fetch: Fetch, deadline: Instant, workers: usize, pause: Duration) -> (Vec<Candidate>, usize) {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let finished = std::sync::atomic::AtomicUsize::new(0);
    let results: std::sync::Mutex<Vec<Candidate>> = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..workers.min(jobs.len().max(1)) {
            s.spawn(|| loop {
                if Instant::now() >= deadline {
                    break;
                }
                let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let Some((d, key)) = jobs.get(i) else { break };
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| lookup(d, key, fetch, deadline)))
                    .unwrap_or_else(|_| Err("internal error (panic) in catalog lookup".into()));
                let n = finished.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                let outcome = match res {
                    Ok(Some(c)) => {
                        let text = format!("update {}", c.latest);
                        if let Ok(mut r) = results.lock() {
                            r.push(c);
                        }
                        text
                    }
                    Ok(None) => "nothing newer".to_string(),
                    Err(e) => {
                        note_failed_lookup(key);
                        crate::log::warn(&format!("catalog: {e}"));
                        crate::provider::note_incomplete(format!("Microsoft Update Catalog lookup for \"{}\" failed ({e})", d.name));
                        "failed (see log)".to_string()
                    }
                };
                crate::log::progress(&format!("catalog [{n}/{}] {}: {outcome}", jobs.len(), d.name));
                if !pause.is_zero() {
                    std::thread::sleep(pause);
                }
            });
        }
    });
    let started = next.load(std::sync::atomic::Ordering::SeqCst).min(jobs.len());
    // Devices never reached count as not checked in the final report too.
    for (_, key) in &jobs[started..] {
        note_failed_lookup(key);
    }
    (results.into_inner().unwrap_or_default(), jobs.len() - started)
}
pub fn provider() -> Box<dyn Provider> {
    Box::new(P)
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_device_class_is_checked() {
        for c in ["media", "net", "bluetooth", "system", "usb", "usbdevice", "securitydevices", "volume", "battery", "keyboard", "mouse", "printqueue", "wpd", "neverseenbefore", ""] {
            let mk = |ver: Option<&str>| Device { class: c.to_string(), manufacturer: "Acme".into(), hardware_ids: vec![r"PCI\VEN_1234&DEV_5678".into()], driver_version: ver.map(Into::into), ..Default::default() };
            assert!(wanted(&mk(None)), "class {c} skipped although driver missing");
            assert!(wanted(&mk(Some("1.0"))), "class {c} skipped on a healthy device");
        }
    }

    #[test]
    fn chipset_acpi_devices_are_checked_by_their_catalog_id() {
        let ids = vec![r"ACPI\VEN_AMDI&DEV_0030".to_string(), r"ACPI\AMDI0030".into(), "*AMDI0030".into()];
        let d = Device { class: "System".into(), manufacturer: "Advanced Micro Devices, Inc".into(), hardware_ids: ids, driver_version: Some("2.2.0.137".into()), ..Default::default() };
        assert!(wanted(&d));
        assert_eq!(query_keys(&d), vec![r"ACPI\AMDI0030".to_string()]);
        let node = Device { driver_version: None, ..d.clone() };
        assert_eq!(route(&node), Route::RootVirtual, "healthy ACPI node without a driver");
        assert!(wanted(&Device { problem_code: 28, ..node }), "ACPI device with a missing driver");
    }

    fn page(rows: &[(&str, &str, &str, &str)]) -> String {
        rows.iter().enumerate().map(|(i, (uid, title, date, ver))| format!(
            r#"<tr id="{uid}_R{i}"><td id="{uid}_C1_R{i}">{title}</td><td id="{uid}_C2_R{i}">Windows 11 Client, version 22H2 and later, Servicing Drivers</td><td id="{uid}_C3_R{i}">Drivers (Other)</td><td id="{uid}_C4_R{i}">{date}</td><td id="{uid}_C5_R{i}">{ver}</td></tr>"#)).collect()
    }

    /// The real miss: many rows of a newer version made for other PCs hid the update for this one.
    #[test]
    fn update_behind_many_foreign_packages_is_found() {
        let good = "99999999-2222-3333-4444-555555555555";
        let foreign: Vec<String> = (0..12).map(|i| format!("{i:08}-2222-3333-4444-555555555555")).collect();
        let mut rows: Vec<(&str, &str, &str, &str)> = foreign.iter().map(|u| (u.as_str(), "Acme Update (9.0.0.0)", "10/1/2026", "9.0.0.0")).collect();
        rows.push((good, "Acme - MEDIA - 8.0.0.0", "9/1/2026", "n/a"));
        let search = page(&rows);
        let fetch = move |url: &str| -> Result<String, String> {
            if !url.contains("ScopedViewInline") { return Ok(search.clone()); }
            let id = if url.contains(good) { "pci\\ven_1&amp;dev_2&amp;subsys_3" } else { "pci\\ven_1&amp;dev_2&amp;subsys_other" };
            Ok(format!(r#"<div id="driverhwIDs"><div><div>{id}</div></div></div></div>"#))
        };
        let cab = |id: &str| -> Result<Option<(String, Option<String>)>, String> { Ok(Some((format!("https://x.windowsupdate.com/{id}.cab"), None))) };
        let d = Device { name: "Acme Audio".into(), class: "Media".into(), manufacturer: "Acme".into(), hardware_ids: vec![r"PCI\VEN_1&DEV_2&SUBSYS_3".into()], driver_version: Some("7.0.0.0".into()), driver_date: Some("2026-01-01".into()), ..Default::default() };
        let c = lookup_key_with(&d, "k", &fetch, &cab, Instant::now() + Duration::from_secs(30)).unwrap().expect("update found");
        assert_eq!(c.latest, "8.0.0.0");
        // Already newer than everything offered: nothing.
        let cur = Device { driver_version: Some("9.0.0.0".into()), ..d };
        assert!(lookup_key_with(&cur, "k", &fetch, &cab, Instant::now() + Duration::from_secs(30)).unwrap().is_none());
    }

    #[test]
    fn packages_for_a_newer_windows_are_skipped_and_later_ones_kept() {
        assert!(too_new_for("Windows 11 Client, version 26H1 and later, Servicing Drivers", Some(252)));
        assert!(!too_new_for("Windows 11 Client, version 25H2 and later, Servicing Drivers", Some(252)));
        assert!(!too_new_for("Windows 10, Vibranium and later, Servicing Drivers", Some(252)));
        assert!(!too_new_for("Windows 11 Client, version 26H1 and later", None));
    }

    #[test]
    fn generic_ids_never_replace_a_healthy_driver() {
        let d = Device { hardware_ids: vec!["a\\1&s".into(), "a\\1".into()], compat_ids: vec!["a\\class".into()], driver_version: Some("1.0".into()), ..Default::default() };
        assert_eq!(match_rank(&d, &["a\\1".into()]), Some(1));
        assert_eq!(match_rank(&d, &["a\\class".into()]), None);
        assert_eq!(match_rank(&Device { driver_version: None, ..d }, &["a\\class".into()]), Some(2));
    }

    #[test]
    fn class_summary_covers_every_class() {
        let mk = |c: &str| Device { class: c.into(), manufacturer: "Acme".into(), hardware_ids: vec![r"PCI\VEN_1&DEV_2".into()], driver_version: Some("1.0".into()), ..Default::default() };
        let d = vec![mk("MEDIA"), mk("NET"), mk("MONITOR"), mk("HIDCLASS"), mk("DISKDRIVE"), mk("USB"), mk("BLUETOOTH"), mk("SYSTEM"), mk("FIRMWARE"), mk("WEIRD")];
        let s = class_summary(&d);
        for c in ["media", "net", "monitor", "hidclass", "diskdrive", "usb", "bluetooth", "system", "firmware"] {
            assert!(s.iter().any(|x| x.0 == c && x.2 == 1), "class {c} not queried");
        }
        assert!(s.iter().any(|x| x.0 == "weird" && x.1 == 1 && x.2 == 1));
    }

    #[test]
    fn skip_reason_mirrors_wanted() {
        // Every device is either queried (skip_reason None) or skipped with a reason.
        let mk = |class: &str, mfr: &str, hw: &str, ver: Option<&str>, prob: u32| Device {
            class: class.into(),
            manufacturer: mfr.into(),
            hardware_ids: vec![hw.into()],
            driver_version: ver.map(Into::into),
            problem_code: prob,
            ..Default::default()
        };
        let healthy = mk("media", "Acme", r"PCI\VEN_1234&DEV_5678", Some("1.0"), 0);
        assert!(wanted(&healthy) && skip_reason(&healthy).is_none());
        let missing = mk("media", "Acme", r"PCI\VEN_1234&DEV_5678", None, 0);
        assert!(wanted(&missing) && skip_reason(&missing).is_none());
        let broken = mk("volume", "Acme", r"PCI\VEN_1234&DEV_5678", Some("1.0"), 28);
        assert!(wanted(&broken) && skip_reason(&broken).is_none());
        let skipped_class = mk("AudioProcessingObject", "Acme", r"PCI\VEN_1234&DEV_5678", Some("1.0"), 0);
        assert!(!wanted(&skipped_class) && skip_reason(&skipped_class).is_some());
        let inbox = mk("media", "Microsoft", r"PCI\VEN_1234&DEV_5678", Some("1.0"), 0);
        assert!(!wanted(&inbox) && skip_reason(&inbox).is_some());
        let amd = mk("display", "AMD", r"PCI\VEN_1002&DEV_1234", Some("1.0"), 0);
        assert!(!wanted(&amd) && skip_reason(&amd).is_some());
        let root = mk("system", "Acme", r"ROOT\FOO\0000", Some("1.0"), 0);
        assert!(!wanted(&root) && skip_reason(&root).is_some());
    }

    #[test]
    fn route_mirrors_wanted() {
        // Every device gets exactly one route, and the route agrees with
        // wanted()/skip_reason(): Catalog exactly when wanted(), else the
        // reason for the skip.
        let mk = |class: &str, mfr: &str, hw: &str, ver: Option<&str>, prob: u32| Device {
            class: class.into(),
            manufacturer: mfr.into(),
            hardware_ids: vec![hw.into()],
            driver_version: ver.map(Into::into),
            problem_code: prob,
            ..Default::default()
        };
        let mut cases: Vec<(Device, Route)> = vec![
            (mk("media", "Acme", r"PCI\VEN_1234&DEV_5678", Some("1.0"), 0), Route::Catalog),
            (mk("media", "Acme", r"PCI\VEN_1234&DEV_5678", None, 0), Route::Catalog),
            (mk("volume", "Acme", r"PCI\VEN_1234&DEV_5678", Some("1.0"), 28), Route::Catalog),
            (mk("volume", "Acme", r"PCI\VEN_1234&DEV_5678", Some("1.0"), 0), Route::Catalog),
            (mk("AudioProcessingObject", "Acme", r"SWC\VEN_1234&AID_1", Some("1.0"), 0), Route::BundledWithAudio),
            (mk("media", "Microsoft", r"PCI\VEN_1234&DEV_5678", Some("1.0"), 0), Route::WindowsUpdateOnly),
            (mk("display", "AMD", r"PCI\VEN_1002&DEV_1234", Some("1.0"), 0), Route::Amd),
            (mk("display", "NVIDIA", r"PCI\VEN_10DE&DEV_1234", Some("1.0"), 0), Route::Nvidia),
            (mk("system", "Acme", r"ROOT\FOO\0000", Some("1.0"), 0), Route::RootVirtual),
        ];
        // No hardware ids at all (an empty vec — not a vec holding one empty
        // string, which still counts as "has a hardware id").
        cases.push((Device {
            class: "media".into(),
            manufacturer: "Acme".into(),
            hardware_ids: vec![],
            driver_version: Some("1.0".into()),
            problem_code: 0,
            ..Default::default()
        }, Route::NoHwid));
        for (d, want) in cases {
            assert_eq!(route(&d), want, "device {:?} class {} mfr {}", d.hardware_ids, d.class, d.manufacturer);
            assert_eq!(wanted(&d), want == Route::Catalog, "wanted() disagrees with route for {:?}", d.hardware_ids);
        }
    }

    #[test]
    fn supported_ids_and_applicability() {
        let html = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/catalog_details_realtek.html")).unwrap();
        let ids = parse_supported_ids(&html);
        assert!(ids.len() > 3, "parsed {ids:?}");
        assert!(ids.contains(&"hdaudio\\func_01&ven_10ec&dev_0245&subsys_1558a742".to_string()));
        let hit = Device { hardware_ids: vec!["HDAUDIO\\FUNC_01&VEN_10EC&DEV_0245&SUBSYS_1558A742&REV_1001".into(), "HDAUDIO\\FUNC_01&VEN_10EC&DEV_0245&SUBSYS_1558A742".into()], ..Default::default() };
        assert!(applies_to(&hit, &ids));
        let miss = Device { hardware_ids: vec!["HDAUDIO\\FUNC_01&VEN_10EC&DEV_1220&SUBSYS_1458A0C3".into()], ..Default::default() };
        assert!(!applies_to(&miss, &ids));
    }

    #[test]
    fn hwid_query_builder_uses_hwids_then_compat_for_missing() {
        let d = Device {
            hardware_ids: vec![r"PCI\VEN_8086&DEV_1&SUBSYS_5&REV_02".into(), r"PCI\VEN_8086&DEV_1&SUBSYS_5".into(), r"PCI\VEN_8086&DEV_1".into()],
            compat_ids: vec![r"PCI\VEN_8086&CC_0604".into()],
            driver_version: None,
            ..Default::default()
        };
        assert_eq!(query_keys(&d), vec![r"PCI\VEN_8086&DEV_1".to_string(), r"PCI\VEN_8086&CC_0604".to_string(), r"PCI\VEN_8086&DEV_1&SUBSYS_5".to_string()]);
        let ok = Device { driver_version: Some("1.0".into()), ..d.clone() };
        assert_eq!(query_keys(&ok), vec![r"PCI\VEN_8086&DEV_1".to_string(), r"PCI\VEN_8086&DEV_1&SUBSYS_5".to_string()]);
        assert!(search_url(&query_keys(&d)[0]).contains("PCI%5CVEN_8086%26DEV_1"));
    }

    /// Box: a keyboard/mouse (HID) and a network adapter with NO driver get a Catalog candidate by hardware id (offline: fake pages).
    #[test]
    fn missing_hid_and_net_devices_get_catalog_candidate() {
        let uid = "11111111-2222-3333-4444-555555555555";
        let search = format!(
            r#"<table><tr id="{uid}_R1"><td id="{uid}_C1_R1">Fake Vendor - Net/HID - 9.9.9.9</td><td id="{uid}_C2_R1">Windows 11 Client, version 24H2 and later, Servicing Drivers</td><td id="{uid}_C3_R1">Drivers (Other Hardware)</td><td id="{uid}_C4_R1">10/1/2026</td><td id="{uid}_C5_R1">9.9.9.9</td><td id="{uid}_C6_R1"><span id="x_originalSize">12345</span></td></tr></table>"#
        );
        let details = r#"<div id="driverhwIDs"><div><div>hid\vid_1234&amp;pid_5678</div><div>pci\ven_10ec&amp;dev_8125</div></div></div></div>"#.to_string();
        let fetch = move |url: &str| -> Result<String, String> {
            if url.contains("ScopedViewInline") { Ok(details.clone()) } else { Ok(search.clone()) }
        };
        let cab = |id: &str| -> Result<Option<(String, Option<String>)>, String> {
            Ok(Some((format!("https://catalog.s.download.windowsupdate.com/d/msdownload/update/driver/drvs/2026/10/{id}.cab"), None)))
        };
        let hid = Device { name: "HID Keyboard Device".into(), class: "Keyboard".into(), hardware_ids: vec![r"HID\VID_1234&PID_5678&REV_0100".into(), r"HID\VID_1234&PID_5678".into()], driver_version: None, problem_code: 28, ..Default::default() };
        let net = Device { name: "Realtek 2.5GbE".into(), class: "Net".into(), hardware_ids: vec![r"PCI\VEN_10EC&DEV_8125&SUBSYS_00001234&REV_05".into(), r"PCI\VEN_10EC&DEV_8125".into()], driver_version: None, problem_code: 28, ..Default::default() };
        let deadline = Instant::now() + Duration::from_secs(30);
        for d in [&hid, &net] {
            assert!(is_missing_driver(d) && wanted(d), "{} must be queried", d.name);
            let key = query_keys(d)[0].clone();
            let c = lookup_key_with(d, &key, &fetch, &cab, deadline).expect("lookup ok").expect("candidate for missing device");
            assert_eq!(c.vendor, "Microsoft Update Catalog");
            assert_eq!(c.latest, "9.9.9.9");
            assert!(c.url.ends_with(&format!("{uid}.cab")) && c.installed.is_none(), "{c:?}");
        }
    }

    #[test]
    fn simulated_new_hardware_is_picked_up() {
        // A device never seen before (made-up vendor/device ID and class): no hard-coded list is involved.
        let new_hw = Device {
            name: "Future Gadget".into(),
            class: "FUTURECLASS".into(),
            manufacturer: "NewCo".into(),
            hardware_ids: vec![r"PCI\VEN_ABCD&DEV_9999&SUBSYS_12345678&REV_01".into(), r"PCI\VEN_ABCD&DEV_9999".into()],
            driver_version: None,
            ..Default::default()
        };
        assert!(wanted(&new_hw), "new device without driver must be queried");
        assert_eq!(search_key(&new_hw.hardware_ids[0]), r"PCI\VEN_ABCD&DEV_9999");
        let with_problem = Device { driver_version: Some("1.0".into()), problem_code: 28, ..new_hw.clone() };
        assert!(wanted(&with_problem));
        let s = class_summary(&[new_hw]);
        assert!(s.iter().any(|x| x.0 == "futureclass" && x.1 == 1), "unknown class reported, not dropped: {s:?}");
    }

    use super::*;
    static SEARCH: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/qa/fixtures/catalog_search_realtek.html")).unwrap_or_default());
    static DIALOG: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/qa/fixtures/catalog_download_dialog.html")).unwrap_or_default());

    #[test]
    #[ignore = "qa fixture not shipped on disk"]
    fn parses_real_search() {
        let e = parse_search(&SEARCH);
        assert!(e.len() >= 20, "{}", e.len());
        let f = &e[0];
        assert_eq!(f.update_id, "a6317cda-a850-45f2-a302-a2ded3a980bc");
        assert_eq!(f.title, "Realtek Net Driver Update (1125.30.50.508)");
        assert_eq!(f.version, "1125.30.50.508");
        assert_eq!(f.date, "2026-05-07");
        assert_eq!(f.size_bytes, Some(328320));
        assert!(f.classification.contains("Networking"));
    }
    #[test]
    #[ignore = "qa fixture not shipped on disk"]
    fn picks_newest() {
        let e = parse_search(&SEARCH);
        let b = pick_best(&e).unwrap();
        assert!(e.iter().all(|x| is_arm(x) || x.date <= b.date || !x.products.contains("Windows 11")));
    }
    #[test]
    #[ignore = "qa fixture not shipped on disk"]
    fn parses_download_url() {
        let u = parse_download_urls(&DIALOG);
        assert!(u[0].starts_with("https://catalog.s.download.windowsupdate.com/") && u[0].ends_with(".cab"));
    }
    #[test]
    #[ignore = "qa fixture not shipped on disk"]
    fn host_allowlist_and_digest() {
        assert!(host_allowed("https://catalog.s.download.windowsupdate.com/x.cab"));
        assert!(!host_allowed("http://catalog.s.download.windowsupdate.com/x.cab"));
        assert!(!host_allowed("https://evil.com/windowsupdate.com/x.cab"));
        assert!(!host_allowed("https://windowsupdate.com.evil.com/x.cab"));
        assert!(!host_allowed("https://microsoft.com@evil.com/x.cab"));
        assert_eq!(parse_download_digests(&DIALOG)[0], "Aub8HVoF0bUobX4mj09fyFMi+L4=");
    }
    fn empty_page(_: &str) -> Result<String, String> {
        Ok("<html></html>".to_string())
    }

    fn sample_devices(n: usize) -> Vec<Device> {
        (0..n)
            .map(|i| Device {
                name: format!("dev{i}"),
                class: "NET".into(),
                manufacturer: "Acme".into(),
                hardware_ids: vec![format!(r"PCI\VEN_1234&DEV_{i:04X}")],
                driver_version: None,
                ..Default::default()
            })
            .collect()
    }

    #[test]
    fn pool_runs_lookups_concurrently() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);
        static PEAK: AtomicUsize = AtomicUsize::new(0);
        fn slow_page(_: &str) -> Result<String, String> {
            let now = IN_FLIGHT.fetch_add(1, Ordering::SeqCst) + 1;
            PEAK.fetch_max(now, Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(100));
            IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
            Ok("<html></html>".to_string())
        }
        let devices = sample_devices(16);
        let jobs: Vec<(&Device, String)> = devices.iter().map(|d| (d, search_key(&d.hardware_ids[0]))).collect();
        let deadline = Instant::now() + Duration::from_secs(60);
        let (_, unchecked) = run_jobs(&jobs, &slow_page, deadline, WORKERS, Duration::ZERO);
        assert_eq!(unchecked, 0);
        assert!(PEAK.load(Ordering::SeqCst) >= 4, "peak in flight {}", PEAK.load(Ordering::SeqCst));
        assert!(PEAK.load(Ordering::SeqCst) <= WORKERS);
    }

    #[test]
    fn deadline_stops_new_work_and_reports_unchecked() {
        fn slow_page(_: &str) -> Result<String, String> {
            std::thread::sleep(std::time::Duration::from_millis(100));
            Ok("<html></html>".to_string())
        }
        let devices = sample_devices(40);
        let jobs: Vec<(&Device, String)> = devices.iter().map(|d| (d, search_key(&d.hardware_ids[0]))).collect();
        let start = Instant::now();
        let deadline = start + Duration::from_millis(250);
        let (_, unchecked) = run_jobs(&jobs, &slow_page, deadline, 4, Duration::ZERO);
        assert!(unchecked > 0, "deadline must leave devices unchecked");
        assert!(start.elapsed() < Duration::from_secs(3), "took {:?}", start.elapsed());
    }

    #[test]
    fn request_timeout_abandons_slow_fetch() {
        fn very_slow(_: &str) -> Result<String, String> {
            std::thread::sleep(std::time::Duration::from_secs(2));
            Ok(String::new())
        }
        let start = Instant::now();
        let r = fetch_within("https://x.test/", Duration::from_millis(50), very_slow);
        assert!(r.is_err_and(|e| e.contains("timed out")));
        assert!(start.elapsed() < Duration::from_secs(1));
        assert_eq!(fetch_within("https://x.test/", Duration::from_secs(5), empty_page).unwrap(), "<html></html>");
    }

    #[test]
    #[ignore = "qa fixture not shipped on disk"]
    fn changed_layout_is_detected_not_empty() {
        let id = "a6317cda-a850-45f2-a302-a2ded3a980bc";
        let html = format!(r#"<table><tr id="{id}_R0"><td id="{id}_C1_R0">Driver</td></tr></table>"#);
        assert_eq!(count_rows(&html), 1);
        assert!(parse_search(&html).is_empty());
        assert_eq!(count_rows(&SEARCH), parse_search(&SEARCH).len());
        assert_eq!(count_rows("<html>changed</html>"), 0);
    }
    #[test]
    fn nvidia_devices_are_queried_amd_and_gpu_are_not() {
        let hd = Device { class: "MEDIA".into(), manufacturer: "NVIDIA".into(), hardware_ids: vec![r"HDAUDIO\FUNC_01&VEN_10DE&DEV_0083&SUBSYS_10DE0000".into()], driver_version: Some("1.0".into()), ..Default::default() };
        assert!(wanted(&hd), "NVIDIA HD Audio must be queried");
        let gpu = Device { class: "Display".into(), manufacturer: "NVIDIA".into(), hardware_ids: vec![r"PCI\VEN_10DE&DEV_2C02".into()], driver_version: Some("1.0".into()), ..Default::default() };
        assert!(!wanted(&gpu), "NVIDIA GPU is handled by nvidia.rs");
        let amd = Device { class: "DISPLAY".into(), manufacturer: "AMD".into(), hardware_ids: vec![r"PCI\VEN_1002&DEV_164E".into()], driver_version: None, ..Default::default() };
        assert!(!wanted(&amd), "AMD stays with AMD providers");
    }
    #[test]
    fn entities_decoded() {
        assert_eq!(strip("Intel&#39;s &amp; &lt;x&gt;"), "Intel's & <x>");
        assert_eq!(strip("A&amp;lt;"), "A&lt;");
    }
    #[test]
    fn ranked_prefers_w11_newest_non_arm() {
        let mk = |t: &str, p: &str, date: &str, v: &str| Entry { update_id: t.into(), title: t.into(), products: p.into(), classification: "Drivers (Networking)".into(), date: date.into(), version: v.into(), size_bytes: None };
        let e = vec![
            mk("old-w11", "Windows 11", "2025-01-01", "1.0"),
            mk("new-w10", "Windows 10", "2026-06-01", "9.0"),
            mk("new-arm", "Windows 11 arm64", "2026-07-01", "9.1"),
            mk("new-w11", "Windows 11", "2026-05-01", "2.0"),
        ];
        let r = ranked(&e);
        assert_eq!(r[0].title, "new-w11");
        assert_eq!(r[1].title, "old-w11");
        assert_eq!(r.len(), 2);
    }
    #[test]
    fn iso_date_rejects_garbage() {
        assert_eq!(iso_date("5/7/2026").as_deref(), Some("2026-05-07"));
        assert_eq!(iso_date("2026-05-07"), None);
        assert_eq!(iso_date("x/y/z"), None);
    }
    #[test]
    #[ignore = "qa fixture not shipped on disk"]
    fn throttle_page_detected() {
        assert!(is_throttled("<p>Too many search requests</p>"));
        assert!(!is_throttled(&SEARCH));
    }
    #[test]
    fn garbage_is_graceful() {
        assert!(parse_search("<html>changed</html>").is_empty());
        assert!(parse_download_urls("").is_empty());
    }
    #[test]
    fn keys() {
        assert_eq!(search_key("PCI\\VEN_10EC&DEV_8125&SUBSYS_E0001458&REV_0C"), "PCI\\VEN_10EC&DEV_8125");
        assert_eq!(search_url("PCI\\VEN_10EC&DEV_8125"), format!("{BASE}/Search.aspx?q=PCI%5CVEN_10EC%26DEV_8125"));
    }

    fn realtek_dev(class: &str, hwid: &str, ver: Option<&str>) -> Device {
        Device { name: "Realtek".into(), hardware_ids: vec![hwid.into()], compat_ids: vec![], class: class.into(), manufacturer: "Realtek Semiconductor Corp.".into(),
            driver_version: ver.map(String::from), driver_date: None, inf_name: None, problem_code: 0, pnp_id: String::new() }
    }

    #[test]
    fn realtek_audio_lan_wifi_are_checked_and_newer_catalog_wins() {
        let devs = [
            realtek_dev("media", r"HDAUDIO\FUNC_01&VEN_10EC&DEV_0897", Some("6.0.1.8000")),
            realtek_dev("net", r"PCI\VEN_10EC&DEV_8168", Some("10.50.1.0")),
            realtek_dev("net", r"PCI\VEN_10EC&DEV_B852", None),
        ];
        for d in &devs {
            assert!(wanted(d), "Realtek {} must be looked up in the catalog", d.class);
        }
        // Missing driver: any catalog version is an install; older installed: only a newer one is.
        assert!(crate::version::is_newer("6.0.9300.1", "6.0.1.8000"));
        assert!(crate::version::is_newer("10.69.0.0", "10.50.1.0"));
        assert!(!crate::version::is_newer("6.0.1.8000", "6.0.9300.1"));
        assert!(!crate::version::is_newer("10.50.1.0", "10.50.1.0"));
    }
}
