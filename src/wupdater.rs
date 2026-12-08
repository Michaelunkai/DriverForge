// Windows Update Agent COM driver sweep - catches driver types Microsoft catalogs
// (audio, LAN, USB, chipset components, Intel, Realtek, etc.), not just GPU vendors.
use crate::comdisp::{com_initialize_mta, create_from_progid, ComObj, Val};
use crate::provider::Provider;
use crate::types::{Candidate, Device, InstallKind};
use std::sync::mpsc;
use std::time::Duration;

/// WUA hides hidden updates from a default search, so a hidden driver is only found by its own query.
/// All DRIVER_QUERIES OR'd into one WUA criteria string, so the whole driver search is a single Search call.
pub fn driver_criteria() -> String {
    DRIVER_QUERIES.join(" or ")
}

pub const DRIVER_QUERIES: [&str; 4] = [
    "IsInstalled=0 and Type='Driver' and IsHidden=0",
    // Optional drivers (Settings > Windows Update > Advanced options > Optional updates > Driver updates); run before the slow hidden query so the time limit never skips them.
    "IsInstalled=0 and Type='Driver' and BrowseOnly=1",
    "IsInstalled=0 and Type='Driver' and IsHidden=1",
    "IsInstalled=0 and Type='Driver' and BrowseOnly=1 and IsHidden=1",
];
/// Upper bound for the online search (WUA Search is synchronous and can hang on bad networks).
pub const SEARCH_TIMEOUT: Duration = Duration::from_secs(120);
/// Scan-only sweep budget: at most 120 s so all 8 queries finish (30 s timed out 5 of 8 on real hardware).
fn sweep_budget() -> Duration {
    search_timeout().min(Duration::from_secs(120))
}
/// Effective search budget: 120 s by default (keeps a run with nothing to update under 3 minutes); DRIVERFORGE_WU_TIMEOUT_SECS overrides it (tests use a short one).
fn search_timeout() -> Duration {
    std::env::var("DRIVERFORGE_WU_TIMEOUT_SECS").ok().and_then(|v| v.parse::<u64>().ok()).filter(|s| *s > 0).map(Duration::from_secs).unwrap_or(SEARCH_TIMEOUT)
}
/// Upper bound for download+install of the selected updates.
pub const INSTALL_TIMEOUT: Duration = Duration::from_secs(3600);
/// Live progress interval while a WU call is silent.
const HEARTBEAT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Default)]
pub struct WuEntry {
    pub title: String,
    pub update_id: String,
#[allow(dead_code)]
    pub category: String,
    pub manufacturer: String,
    pub version: String,
    pub hardware_id: String,
    pub size_mb: f64,
}

/// Result of an install run.
#[derive(Debug, Clone, PartialEq)]
pub struct WuInstallResult {
    pub installed: usize,
    pub total: usize,
    pub reboot_required: bool,
    pub message: String,
}

fn prop(o: &ComObj, name: &str) -> Val {
    o.get(name).unwrap_or(Val::Empty)
}

/// Item i of a COM update collection; None when the item is unreadable (skipped, not fatal).
fn item_at(updates: &ComObj, i: i64) -> Option<ComObj> {
    updates.call("Item", &[Val::Int(i)]).ok()?.into_obj()
}

/// Run every DRIVER_QUERIES search and merge the results, keyed by update id (first wins).
fn search_updates(online: bool) -> Result<(ComObj, Vec<ComObj>), String> {
    com_initialize_mta();
    let session = create_from_progid("Microsoft.Update.Session")?;
    let searcher = session
        .call("CreateUpdateSearcher", &[])?
        .into_obj()
        .ok_or("CreateUpdateSearcher did not return an object")?;
    // ServerSelection 2 = ssWindowsUpdate: drivers are published on Windows Update. The default (0) follows the
    // AU default service, which on a PC opted into Microsoft Update searches every Microsoft product catalog too
    // and ran past the 120 s budget on real runs (realrun7/8) while the WU-only search is much shorter.
    searcher.put("ServerSelection", &Val::Int(2))?;
    // Online=false searches the local Windows Update datastore (the catalog of the last WU sync) without a new
    // online sync: seconds instead of minutes. Used as the fallback when the online search runs past its budget
    // (wuauserv serialises searches; measured 35 s..240 s online) and for the install step, whose ids were just
    // found by a search and are therefore in the datastore.
    if !online {
        searcher.put("Online", &Val::Bool(false))?;
    }
    // Superseded packages are NOT requested: they are older than what WU offers (never the latest), and on a
    // real PC IncludePotentiallySupersededUpdates=true made the first query run past the whole search budget
    // (measured: >180 s with it, 47 s without), so WU ended UNCHECKED on every run.
    crate::log::progress(&format!("WU driver search: latest (non-superseded) drivers; criteria: {}", DRIVER_QUERIES.join(" | ")));
    let mut items: Vec<ComObj> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    // ONE Search call with the four criteria OR'd together: WUA does one online sync per Search call (the slow
    // part, measured 47 s on this PC), so four sequential calls ran past the 120 s budget on a real run (realrun6:
    // the first call alone was still running at 120 s). The OR'd criteria return exactly the union of the four.
    let criteria = driver_criteria();
    crate::log::progress(&format!("WU driver query starting: one search covering recommended + optional + hidden drivers [{criteria}]"));
    let result = searcher
        .call("Search", &[Val::Str(criteria.clone())])?
        .into_obj()
        .ok_or("Search did not return an object")?;
    let updates = result.get("Updates")?.into_obj().ok_or("Search result had no Updates collection")?;
    let count = updates.get("Count")?.as_i64().ok_or("Update collection Count missing")?;
    crate::log::progress(&format!("WU driver query finished: {count} update(s) (recommended + optional + hidden)"));
    for i in 0..count {
        let Some(item) = item_at(&updates, i) else { continue };
        // Key by update id; an item without one is keyed by its title so it is still deduplicated.
        let id = prop(&item, "Identity").into_obj().map(|id| prop(&id, "UpdateID").as_str()).unwrap_or_default();
        let key = if id.is_empty() { format!("title:{}", prop(&item, "Title").as_str()) } else { id.clone() };
        if !seen.contains(&key) {
            seen.push(key);
            items.push(item);
        }
    }
    crate::log::progress(&format!("WU driver search: {} unique driver update(s) found (installed=0, incl. optional/hidden)", items.len()));
    Ok((session, items))
}

fn entry_from(item: &ComObj) -> WuEntry {
    let update_id = match prop(item, "Identity").into_obj() {
        Some(id) => prop(&id, "UpdateID").as_str(),
        None => String::new(),
    };
    WuEntry {
        title: prop(item, "Title").as_str(),
        update_id,
        category: prop(item, "DriverClass").as_str(),
        manufacturer: {
            let m = prop(item, "DriverManufacturer").as_str();
            if m.is_empty() { prop(item, "DriverProvider").as_str() } else { m }
        },
        version: {
            let v = prop(item, "DriverVerVersion").as_str();
            if v.trim().is_empty() { version_from_title(&prop(item, "Title").as_str()) } else { v }
        },
        hardware_id: prop(item, "DriverHardwareID").as_str(),
        size_mb: prop(item, "MaxDownloadSize").as_f64() / 1_048_576.0,
    }
}

fn scan_blocking() -> Result<Vec<WuEntry>, String> {
    let (_session, items) = search_updates(true)?;
    Ok(items.iter().map(entry_from).collect())
}

/// One sweep cell: search criteria x update service. Returns (count, titles-with-state).
#[derive(Debug, Clone)]
// Kept for diagnostics: full_sweep is no longer called from scan mode (see its note).
#[allow(dead_code)]
pub struct SweepRow { pub service: String, pub criteria: String, pub result: Result<Vec<String>, String> }

const MU_SERVICE_ID: &str = "7971f918-a847-4430-9279-4a52d1efe18d";

fn sweep_one(service_id: Option<&str>, criteria: &str) -> Result<Vec<String>, String> {
    com_initialize_mta();
    let session = create_from_progid("Microsoft.Update.Session")?;
    let searcher = session.call("CreateUpdateSearcher", &[])?.into_obj().ok_or("no searcher")?;
    if let Some(id) = service_id {
        searcher.put("ServerSelection", &Val::Int(3))?; // ssOthers
        searcher.put("ServiceID", &Val::Str(id.into()))?;
    }
    let result = searcher.call("Search", &[Val::Str(criteria.into())])?.into_obj().ok_or("Search returned no object")?;
    let updates = result.get("Updates")?.into_obj().ok_or("no Updates")?;
    let n = updates.get("Count")?.as_i64().unwrap_or(0);
    let mut out = Vec::new();
    for i in 0..n {
        if let Some(it) = item_at(&updates, i) {
            let hidden = prop(&it, "IsHidden").as_bool();
            let inst = prop(&it, "IsInstalled").as_bool();
            let ver = prop(&it, "DriverVerVersion").as_str();
            out.push(format!("{} [ver {}; installed={}; hidden={}; hw {}]", prop(&it, "Title").as_str(), if ver.is_empty() { "-" } else { &ver }, inst, hidden, prop(&it, "DriverHardwareID").as_str()));
        }
    }
    Ok(out)
}

/// Full WU driver sweep: not-installed, installed, hidden, optional(+non-optional by type) x Windows Update + Microsoft Update service. Each cell has its own timeout.
/// Kept for diagnostics: the scan-mode sweep no longer calls it since WU was removed from scan/dry-run paths.
#[allow(dead_code)]
pub fn full_sweep() -> Vec<SweepRow> {
    let crits = [
        ("IsInstalled=0 and Type='Driver' and IsHidden=0", "not installed"),
        ("IsInstalled=1 and Type='Driver'", "installed"),
        ("Type='Driver' and IsHidden=1", "hidden"),
        ("IsInstalled=0 and Type='Driver' and BrowseOnly=1", "optional (browse-only)"),
    ];
    let cells: Vec<(&str, Option<&str>, &str, &str)> = [("Windows Update", None), ("Microsoft Update", Some(MU_SERVICE_ID))]
        .into_iter()
        .flat_map(|(svc, id)| crits.iter().map(move |(c, label)| (svc, id, *c, *label)))
        .collect();
    // All cells run concurrently under one shared deadline, so the sweep is bounded by SEARCH_TIMEOUT in total.
    let (tx, rx) = mpsc::channel();
    for (i, (_, id, c, _)) in cells.iter().enumerate() {
        let (tx, id, c) = (tx.clone(), id.map(|x| x.to_string()), c.to_string());
        std::thread::spawn(move || {
            let _ = tx.send((i, sweep_one(id.as_deref(), &c)));
        });
    }
    drop(tx);
    let start = std::time::Instant::now();
    let deadline = start + sweep_budget();
    crate::log::progress(&format!("Windows Update sweep: {} queries in parallel, budget {}s", cells.len(), sweep_budget().as_secs()));
    let mut results: Vec<Option<Result<Vec<String>, String>>> = (0..cells.len()).map(|_| None).collect();
    while let Some(remaining) = deadline.checked_duration_since(std::time::Instant::now()) {
        match rx.recv_timeout(remaining.min(HEARTBEAT)) {
            Ok((i, r)) => {
                let (svc, _, _, label) = cells[i];
                let state = match &r {
                    Ok(v) => format!("{} update(s)", v.len()),
                    Err(e) => e.clone(),
                };
                crate::log::progress(&format!("  [{svc} / {label}] {state} ({:.0}s)", start.elapsed().as_secs_f64()));
                results[i] = Some(r);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                crate::log::progress(&format!("  Windows Update sweep: waiting ({}s of {}s)", start.elapsed().as_secs(), sweep_budget().as_secs()));
            }
            Err(_) => break,
        }
    }
    cells
        .iter()
        .zip(results)
        .map(|((svc, _, _, label), r)| SweepRow {
            service: svc.to_string(),
            criteria: label.to_string(),
            result: r.unwrap_or_else(|| Err(format!("WU sweep timed out after {}s", sweep_budget().as_secs()))),
        })
        .collect()
}

fn run_with_timeout<T: Send + 'static>(
    what: &str,
    timeout: Duration,
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    let start = std::time::Instant::now();
    crate::log::progress(&format!("{what}: started, limit {}s", timeout.as_secs()));
    let deadline = start + timeout;
    loop {
        let Some(remaining) = deadline.checked_duration_since(std::time::Instant::now()) else {
            return Err(format!("{} timed out after {}s", what, timeout.as_secs()));
        };
        match rx.recv_timeout(remaining.min(HEARTBEAT)) {
            Ok(r) => {
                crate::log::progress(&format!("{what}: finished ({:.0}s)", start.elapsed().as_secs_f64()));
                return r;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                crate::log::progress(&format!("{what}: still running ({}s of {}s)", start.elapsed().as_secs(), timeout.as_secs()));
            }
            Err(_) => return Err(format!("{} worker thread died", what)),
        }
    }
}

const UNDELIVERABLE_DAYS: u64 = 7;

fn undeliverable_path() -> std::path::PathBuf {
    crate::log::state_dir().join("undeliverable.txt")
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Remember an update id Windows Update lists but cannot download (retried after a week).
pub fn mark_undeliverable(update_id: &str) {
    let p = undeliverable_path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut kept: Vec<String> = without_id(&std::fs::read_to_string(&p).unwrap_or_default(), update_id);
    kept.push(format!("{update_id}\t{}", now_secs()));
    let _ = std::fs::write(&p, kept.join("\n"));
}

/// Forget an update id once it has been delivered by another route.
pub fn unmark_undeliverable(update_id: &str) {
    let p = undeliverable_path();
    let kept = without_id(&std::fs::read_to_string(&p).unwrap_or_default(), update_id);
    let _ = std::fs::write(&p, kept.join("\n"));
}

/// Pure: the record lines except those whose id (before the tab) equals `update_id` exactly, case-insensitively.
fn without_id(text: &str, update_id: &str) -> Vec<String> {
    text.lines()
        .filter(|l| {
            let id = l.split('\t').next().unwrap_or("").trim();
            !id.eq_ignore_ascii_case(update_id.trim())
        })
        .map(|l| l.to_string())
        .collect()
}

/// Pure: ids recorded within the retry window.
pub fn recent_undeliverable(text: &str, now: u64) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let (id, t) = l.split_once('\t')?;
            let t: u64 = t.trim().parse().ok()?;
            (now.saturating_sub(t) < UNDELIVERABLE_DAYS * 86_400).then(|| id.trim().to_ascii_lowercase())
        })
        .collect()
}

/// Read-only: list every driver update Windows Update offers that is not installed yet.
pub fn scan_wu_driver_updates() -> Result<Vec<WuEntry>, String> {
    // 1) Local catalog first (Online=false, seconds): a result even when the online sync is slow. wuauserv runs
    //    searches one at a time, so this must go BEFORE the online search, not after it times out.
    let sync = last_wu_sync();
    let local = run_with_timeout(&format!("Windows Update catalog search (local, last sync {sync})"), OFFLINE_TIMEOUT, || {
        let (_s, items) = search_updates(false)?;
        Ok(items.iter().map(entry_from).collect::<Vec<WuEntry>>())
    });
    if let Ok(v) = &local {
        crate::log::progress(&format!("WU local catalog: {} driver update(s); refreshing online now", v.len()));
    }
    // 2) Online refresh within the budget; it wins when it finishes.
    match run_with_timeout("Windows Update search", search_timeout(), scan_blocking) {
        Ok(v) => Ok(v),
        Err(e) if e.contains("timed out") => match local {
            Ok(v) => {
                crate::log::progress(&format!(
                    "WU online refresh did not finish ({e}); using the local Windows Update catalog (last sync {sync}): {} driver update(s)",
                    v.len()
                ));
                Ok(v)
            }
            Err(e2) => Err(format!("{e}; local catalog search also failed: {e2}")),
        },
        Err(e) => Err(e),
    }
}

/// Budget of the local (Online=false) datastore search that runs before the online search. Short: wuauserv runs
/// one search at a time, so when it is still busy the local search only queues (realrun9: 60 s lost) and the
/// online search needs the time instead.
const OFFLINE_TIMEOUT: Duration = Duration::from_secs(15);

/// Date of the last successful Windows Update search on this PC (the age of the local catalog), or "unknown".
fn last_wu_sync() -> String {
    (|| -> Result<String, String> {
        com_initialize_mta();
        let au = create_from_progid("Microsoft.Update.AutoUpdate")?;
        let r = au.get("Results")?.into_obj().ok_or("no Results")?;
        Ok(ole_date_utc(prop(&r, "LastSearchSuccessDate").as_f64()))
    })()
    .ok()
    .filter(|s| !s.trim().is_empty())
    .unwrap_or_else(|| "unknown".into())
}

/// Pure: OLE automation date (days since 1899-12-30) as "YYYY-MM-DD HH:MM UTC"; empty for 0 / invalid.
fn ole_date_utc(d: f64) -> String {
    if !(d > 1.0) || !d.is_finite() {
        return String::new();
    }
    let secs = ((d - 25569.0) * 86400.0).round() as i64;
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // civil_from_days (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02} UTC", rem / 3600, rem % 3600 / 60)
}

/// Pure: map a WUA IInstallationResult.ResultCode to (success, reboot-hint-text).
pub fn result_code_ok(code: i64) -> bool {
    matches!(code, 2 | 3) // orcSucceeded, orcSucceededWithErrors
}

pub fn result_code_text(code: i64) -> &'static str {
    match code {
        0 => "not started",
        1 => "in progress",
        2 => "succeeded",
        3 => "succeeded with errors",
        4 => "failed",
        5 => "aborted",
        _ => "unknown result",
    }
}

/// Pure: WU driver titles end with "(1.2.3.4)"; use it when DriverVerVersion is blank.
pub fn version_from_title(title: &str) -> String {
    let t = title.trim_end();
    if let (true, Some(open)) = (t.ends_with(')'), t.rfind('(')) {
        let inner = &t[open + 1..t.len() - 1];
        if !inner.is_empty() && inner.chars().all(|c| c.is_ascii_digit() || c == '.') && inner.chars().any(|c| c.is_ascii_digit()) {
            return inner.to_string();
        }
    }
    String::new()
}

/// Pure: build a Candidate from a WU entry.
pub fn candidate_from_entry(e: &WuEntry) -> Candidate {
    let component = if e.title.is_empty() { e.update_id.clone() } else { e.title.clone() };
    Candidate {
        vendor: if e.manufacturer.is_empty() { "Windows Update".to_string() } else { e.manufacturer.clone() },
        component,
        installed: None,
        latest: e.version.clone(),
        // The WU update id; install_updates() resolves it back to the COM update object.
        url: e.update_id.clone(),
        sha256: None,
        size_bytes: Some((e.size_mb * 1_048_576.0) as u64),
        kind: InstallKind::WindowsUpdate,
        silent_args: Vec::new(),
        needs_reboot_hint: true,
    }
}

/// Download + install the given WU update ids (this is the ONLY mutating path; callers must
/// not invoke it in dry-run). Ids not currently offered are ignored.
pub fn install_updates(update_ids: &[String]) -> Result<WuInstallResult, String> {
    let ids: Vec<String> = update_ids.to_vec();
    let n = ids.len();
    if ids.is_empty() {
        return Ok(WuInstallResult { installed: 0, total: 0, reboot_required: false, message: "nothing to install".into() });
    }
    match run_with_timeout("Windows Update install", INSTALL_TIMEOUT, move || install_blocking(&ids)) {
        // The WUA install keeps running on its detached thread; it is not a failure, so report it as still running.
        Err(e) if e.contains("timed out") => Ok(WuInstallResult {
            installed: 0,
            total: n,
            reboot_required: false,
            message: format!("still running after {}s (Windows Update continues in the background): {e}", INSTALL_TIMEOUT.as_secs()),
        }),
        other => other,
    }
}

fn install_blocking(ids: &[String]) -> Result<WuInstallResult, String> {
    // The ids come from the search moments ago, so the local datastore has them: search it (seconds) and only
    // go online when an id is missing there.
    let (session, items) = match search_updates(false) {
        Ok((s, it)) if ids.iter().all(|id| it.iter().any(|x| entry_from(x).update_id.eq_ignore_ascii_case(id))) => (s, it),
        _ => search_updates(true)?,
    };
    let selected = create_from_progid("Microsoft.Update.UpdateColl")?;
    for item in items {
        let e = entry_from(&item);
        if ids.iter().any(|id| id.eq_ignore_ascii_case(&e.update_id)) {
            // EULA must be accepted for the download to be allowed (drivers normally have none).
            let _ = item.call("AcceptEula", &[]);
            // A driver update someone hid is still a missing driver: unhide it so it can install.
            if prop(&item, "IsHidden").as_bool() {
                let _ = item.put("IsHidden", &Val::Bool(false));
            }
            selected.call("Add", &[Val::Obj(item)])?;
        }
    }
    let total = selected.get("Count")?.as_i64().unwrap_or(0) as usize;
    if total == 0 {
        return Ok(WuInstallResult { installed: 0, total: 0, reboot_required: false, message: "no matching updates offered".into() });
    }
    let downloader = session.call("CreateUpdateDownloader", &[])?.into_obj().ok_or("CreateUpdateDownloader failed")?;
    downloader.put("Updates", &Val::Obj(clone_ref(&selected)?))?;
    let dres = downloader.call("Download", &[])?.into_obj().ok_or("Download returned no result")?;
    let dcode = prop(&dres, "ResultCode").as_i64().unwrap_or(-1);
    if !result_code_ok(dcode) {
        return Ok(WuInstallResult { installed: 0, total, reboot_required: false, message: format!("download {} (HRESULT 0x{:08X})", result_code_text(dcode), prop(&dres, "HResult").as_i64().unwrap_or(0) as u32) });
    }
    let installer = session.call("CreateUpdateInstaller", &[])?.into_obj().ok_or("CreateUpdateInstaller failed")?;
    installer.put("Updates", &Val::Obj(clone_ref(&selected)?))?;
    let ires = installer.call("Install", &[])?.into_obj().ok_or("Install returned no result")?;
    let code = prop(&ires, "ResultCode").as_i64().unwrap_or(-1);
    let reboot = prop(&ires, "RebootRequired").as_bool() || prop(&installer, "RebootRequired").as_bool();
    // Count per update from the result collection; an unreadable entry counts as not installed.
    let mut installed = 0usize;
    for i in 0..total {
        let per = ires.call("GetUpdateResult", &[Val::Int(i as i64)]).ok().and_then(|v| v.into_obj());
        if per.map(|r| prop(&r, "ResultCode").as_i64().unwrap_or(-1)).is_some_and(result_code_ok) {
            installed += 1;
        }
    }
    crate::log::progress(&format!("WU driver install: {installed} of {total} installed, reboot_required={reboot}"));
    Ok(WuInstallResult {
        installed,
        total,
        reboot_required: reboot,
        message: format!("install {} (HRESULT 0x{:08X})", result_code_text(code), prop(&ires, "HResult").as_i64().unwrap_or(0) as u32),
    })
}

/// Obtain a second owned handle to the same COM object (Val::Obj consumes its ComObj).
fn clone_ref(o: &ComObj) -> Result<ComObj, String> {
    // Round-trip through a property that returns the same object is not available; use Item-less
    // trick: UpdateColl.Copy() returns an independent collection with the same updates.
    o.call("Copy", &[])?.into_obj().ok_or_else(|| "Copy failed".to_string())
}

/// Pure: match the entry's hardware id to a scanned device; fill `installed` and drop offers that
/// are not newer than the installed driver. Unmatched entries are kept (WU says they apply).
pub fn candidate_for_devices(e: &WuEntry, devices: &[Device]) -> Option<Candidate> {
    let mut c = candidate_from_entry(e);
    let hw = e.hardware_id.trim();
    if hw.is_empty() {
        return Some(c);
    }
    let dev = devices.iter().find(|d| {
        d.hardware_ids.iter().chain(d.compat_ids.iter()).any(|id| id.eq_ignore_ascii_case(hw))
    });
    if let Some(d) = dev {
        if let Some(inst) = d.driver_version.as_deref().filter(|v| !v.is_empty()) {
            if !e.version.is_empty() && !crate::version::is_newer(&e.version, inst) {
                return None;
            }
            c.installed = Some(inst.to_string());
        }
    }
    Some(c)
}

struct WuProvider;

impl Provider for WuProvider {
    fn name(&self) -> &'static str {
        "windows-update"
    }
    fn check(&self, devices: &[Device]) -> Result<Vec<Candidate>, String> {
        let skip = recent_undeliverable(&std::fs::read_to_string(undeliverable_path()).unwrap_or_default(), now_secs());
        let mut out = Vec::new();
        for e in scan_wu_driver_updates()? {
            if skip.contains(&e.update_id.to_ascii_lowercase()) {
                crate::provider::note_info(format!(
                    "{} - Windows Update offers it but cannot deliver it yet (no downloadable package); it is retried weekly",
                    e.title
                ));
                continue;
            }
            if let Some(c) = candidate_for_devices(&e, devices) {
                out.push(c);
            }
        }
        Ok(out)
    }
}

pub fn provider() -> Box<dyn Provider> {
    Box::new(WuProvider)
}

#[cfg(test)]
mod tests {
    #[test]
    fn undeliverable_window() {
        let now = 10_000_000u64;
        let txt = format!("AAA\t{}\nbbb\t{}\nbad line", now - 100, now - 8 * 86_400);
        assert_eq!(recent_undeliverable(&txt, now), vec!["aaa".to_string()]);
    }

    use super::*;

    #[test]
    fn undeliverable_removal_is_exact_not_prefix() {
        let txt = "abc\t1\nabc-2\t2\nABC\t3\n";
        assert_eq!(without_id(txt, "abc"), vec!["abc-2\t2".to_string()]);
        assert_eq!(without_id(txt, ""), txt.lines().map(|s| s.to_string()).collect::<Vec<_>>());
    }

    #[test]
    fn optional_drivers_are_searched() {
        assert!(DRIVER_QUERIES.iter().any(|q| q.contains("BrowseOnly=1") && !q.contains("IsHidden=1")));
    }

    #[test]
    fn one_search_covers_every_driver_query() {
        let c = driver_criteria();
        assert_eq!(c.matches(" or ").count(), DRIVER_QUERIES.len() - 1);
        for q in DRIVER_QUERIES {
            assert!(c.contains(q), "{q} missing from {c}");
        }
    }

    #[test]
    fn hidden_drivers_are_searched() {
        assert!(DRIVER_QUERIES.iter().any(|q| q.contains("IsHidden=1")));
        assert!(DRIVER_QUERIES.iter().all(|q| q.contains("Type='Driver'") && q.contains("IsInstalled=0")));
    }

    #[test]
    fn candidate_mapping() {
        let e = WuEntry {
            title: "Realtek - Net - 10.1".into(), update_id: "abc-123".into(), manufacturer: "Realtek".into(),
            version: "10.1.2.3".into(), size_mb: 2.0, ..Default::default()
        };
        let c = candidate_from_entry(&e);
        assert_eq!(c.vendor, "Realtek");
        assert_eq!(c.url, "abc-123");
        assert_eq!(c.latest, "10.1.2.3");
        assert_eq!(c.size_bytes, Some(2 * 1_048_576));
        assert!(matches!(c.kind, InstallKind::WindowsUpdate));
        let c2 = candidate_from_entry(&WuEntry { update_id: "x".into(), ..Default::default() });
        assert_eq!(c2.vendor, "Windows Update");
        assert_eq!(c2.component, "x");
    }

    #[test]
    fn matches_devices_and_skips_current() {
        let e = WuEntry { update_id: "u".into(), hardware_id: r"PCI\VEN_10EC&DEV_8125".into(), version: "10.2".into(), ..Default::default() };
        let mut d = Device { hardware_ids: vec![r"pci\ven_10ec&dev_8125".into()], driver_version: Some("10.1".into()), ..Default::default() };
        let c = candidate_for_devices(&e, &[d.clone()]).unwrap();
        assert_eq!(c.installed.as_deref(), Some("10.1"));
        d.driver_version = Some("10.2".into());
        assert!(candidate_for_devices(&e, &[d]).is_none());
        assert!(candidate_for_devices(&e, &[]).unwrap().installed.is_none());
    }

    #[test]
    fn title_version() {
        assert_eq!(version_from_title("Microsoft AudioProcessingObject Driver Update (1.0.4.55794)"), "1.0.4.55794");
        assert_eq!(version_from_title("No version here"), "");
        assert_eq!(version_from_title("Thing (beta)"), "");
    }

    #[test]
    fn result_codes() {
        assert!(result_code_ok(2) && result_code_ok(3));
        assert!(!result_code_ok(4) && !result_code_ok(-1));
        assert_eq!(result_code_text(4), "failed");
    }

    #[test]
    fn empty_install_is_noop() {
        let r = install_updates(&[]).unwrap();
        assert_eq!(r.total, 0);
    }

    #[test]
    fn timeout_helper() {
        let r: Result<(), String> = run_with_timeout("x", Duration::from_millis(50), || {
            std::thread::sleep(Duration::from_millis(500));
            Ok(())
        });
        assert!(r.unwrap_err().contains("timed out"));
    }

    /// Real read-only search on this PC (run with --ignored --nocapture).
    #[test]
    #[ignore]
    fn live_search() {
        let v = scan_wu_driver_updates().expect("search");
        println!("WU pending driver updates: {}", v.len());
        for e in &v {
            println!("  - {} [{}] {} {:.1}MB", e.title, e.category, e.version, e.size_mb);
        }
    }

    #[test]
    fn ole_date_converts_to_utc_text() {
        assert_eq!(super::ole_date_utc(25569.0 + 0.5), "1970-01-01 12:00 UTC");
        assert_eq!(super::ole_date_utc(46360.25), "2026-12-04 06:00 UTC");
        assert_eq!(super::ole_date_utc(0.0), "");
    }
}
