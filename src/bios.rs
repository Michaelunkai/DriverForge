//! BIOS check for GIGABYTE boards: installed version (WMI) vs latest on the board support page.
use crate::{gcc_sources, http};

/// Rank of a release without a suffix letter. GIGABYTE publishes lettered betas first and the plain number as the
/// final release (FB1a, FB1b, FB1 / FB2a..FB2e, FB2), so no letter ranks above every letter.
const FINAL: u32 = 99;

/// Extracts the newest BIOS version token (e.g. "F12a") from a support page.
/// Looks for `BIOS` rows; GIGABYTE versions look like F<digits><optional letter>.
pub fn parse_latest(html: &str) -> Option<String> {
    // GIGABYTE versions: F<digits>[a-z] (F9, F12a) then FA<digits>, FB<digits>[a-z] (FB2a, FB2e) - later prefix letter = newer.
    let b = html.as_bytes();
    let mut best: Option<(u32, String)> = None;
    let mut i = 0;
    while i + 1 < b.len() {
        if b[i] == b'F' && (i == 0 || !b[i - 1].is_ascii_alphanumeric()) {
            let mut j = i + 1;
            let pre = if j < b.len() && b[j].is_ascii_uppercase() { j += 1; (b[j - 1] - b'A' + 1) as u32 } else { 0 };
            if pre > 4 { i = j.max(i + 1); continue; } // GIGABYTE prefixes are only A..D (FA, FB, ...); FM2 is a socket name, not a BIOS
            let ds = j;
            while j < b.len() && b[j].is_ascii_digit() { j += 1; }
            if j > ds {
                let num: u32 = html[ds..j].parse().unwrap_or(0);
                let mut letter = FINAL;
                if j < b.len() && b[j].is_ascii_lowercase() { letter = (b[j] - b'a' + 1) as u32; j += 1; }
                if j >= b.len() || !b[j].is_ascii_alphanumeric() {
                    let key = pre * 100_000 + num * 100 + letter;
                    if best.as_ref().map_or(true, |(k, _)| key > *k) { best = Some((key, html[i..j].to_string())); }
                }
            }
            i = j.max(i + 1);
        } else { i += 1; }
    }
    best.map(|(_, t)| t)
}

/// Mirror listing pages (gigabyte.com answers 403 to non-browser clients). Board name `X870E AORUS PRO` -> `Gigabyte_X870E_Aorus_Pro_(rev._1.1)`.
pub fn mirror_urls(product: &str) -> Vec<String> {
    let name: Vec<String> = product.split_whitespace().map(|w| {
        if w.chars().any(|c| c.is_ascii_digit()) { w.to_ascii_uppercase() }
        else { let l = w.to_ascii_lowercase(); let mut c = l.chars(); c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default() }
    }).collect();
    if name.is_empty() { return Vec::new(); }
    ["1.1", "1.0"].iter().map(|r| format!("https://flashmyboard.com/mb/Gigabyte_{}_(rev._{})", name.join("_"), r)).collect()
}

/// Version tokens from `.../mb_bios_*_<ver>.zip?v=<md5>` links in a mirror page; newest first by (number, letter).
pub fn parse_mirror(html: &str) -> Vec<String> {
    let mut v: Vec<(u32, String)> = Vec::new();
    for part in html.split("mb_bios_").skip(1) {
        let Some(end) = part.find(".zip") else { continue };
        let Some(tok) = part[..end].rsplit('_').next() else { continue };
        let b = tok.as_bytes();
        if b.len() >= 2 && b.len() <= 5 && b[0] == b'f' && !(b'e'..=b'z').contains(&b[1]) && b[1..].iter().all(|c| c.is_ascii_alphanumeric()) && b.iter().any(|c| c.is_ascii_digit()) {
            let letter = if b[b.len() - 1].is_ascii_lowercase() && b.len() > 2 && b[b.len() - 2].is_ascii_digit() { (b[b.len() - 1] - b'a' + 1) as u32 } else { 0 };
            let core = if letter > 0 { &tok[..tok.len() - 1] } else { tok };
            let digits: u32 = core.trim_start_matches(|c: char| c.is_ascii_alphabetic()).parse().unwrap_or(0);
            let t = format!("{}{}", core.to_ascii_uppercase(), if letter > 0 { &tok[tok.len() - 1..] } else { "" });
            if !v.iter().any(|(_, x)| *x == t) { let pre = if b[1].is_ascii_lowercase() { (b[1] - b'a' + 1) as u32 } else { 0 };
                v.push((pre * 100_000 + digits * 100 + if letter > 0 { letter } else { FINAL }, t)); }
        }
    }
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().map(|(_, t)| t).collect()
}

/// Download link of version `ver` (case-insensitive) in a mirror page.
pub fn mirror_zip_url(html: &str, ver: &str) -> Option<String> {
    let suffix = format!("_{}.zip", ver.to_ascii_lowercase());
    let mut from = 0;
    while let Some(i) = html[from..].find("mb_bios_") {
        let at = from + i;
        let start = html[..at].rfind("https://")?;
        let end = html[at..].find(|c: char| matches!(c, '"' | '\'' | '<' | '>' | '\\') || c.is_whitespace()).map_or(html.len(), |e| at + e);
        let url = &html[start..end];
        if url.split('?').next().unwrap_or("").to_ascii_lowercase().ends_with(&suffix) && !url[..url.len().min(8)].is_empty() { return Some(url.to_string()); }
        from = at + 8;
    }
    None
}

/// Downloads the BIOS zip, extracts it to `<base>/USB_READY_<ver>` and returns (file name, folder). Reuses an existing ready folder.
pub fn prepare_ready(url: &str, ver: &str, base: &std::path::Path) -> Result<(String, std::path::PathBuf), String> {
    let ready = base.join(format!("USB_READY_{ver}"));
    // BIOS image = the largest non-underscore file (a zip may hold extra small files).
    let image = |d: &std::path::Path| std::fs::read_dir(d).ok().and_then(|r| r.flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('_')).filter_map(|e| { let m = e.metadata().ok()?; if m.is_file() { Some((m.len(), e.file_name().to_string_lossy().to_string())) } else { None } }).max().map(|x| x.1));
    // Reuse only a complete folder: the marker README is written last.
    if ready.join("_README_HASH.txt").exists() { if let Some(f) = image(&ready) { return Ok((f, ready)); } }
    let _ = std::fs::remove_dir_all(&ready);
    let dl = base.join("dl");
    std::fs::create_dir_all(&dl).map_err(|e| e.to_string())?;
    let zip = dl.join(format!("{}.zip", ver.to_ascii_lowercase()));
    let md5 = url.split("?v=").nth(1).unwrap_or("").to_ascii_lowercase();
    http::download(url, &zip, None)?;
    let sha = http::sha256_file(&zip)?;
    let md5_known = md5.len() == 32;
    if md5_known {
        let out = std::process::Command::new("certutil").args(["-hashfile"]).arg(&zip).arg("MD5").output().map_err(|e| e.to_string())?;
        let txt = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase().replace(' ', "");
        if !txt.lines().any(|l| l.trim() == md5) { let _ = std::fs::remove_file(&zip); return Err("downloaded BIOS zip failed the GIGABYTE md5 check".into()); }
    }
    crate::installer::extract_zip(&zip, &ready)?;
    let f = image(&ready).ok_or("zip had no BIOS file")?;
    if let Err(e) = check_image(&ready.join(&f), ver) { let _ = std::fs::remove_dir_all(&ready); return Err(e); }
    let md5_note = if md5_known { format!("gigabyte md5 {md5} verified") } else { "from download.gigabyte.com, no md5 published for this link".to_string() };
    let _ = std::fs::write(ready.join("_README_HASH.txt"), format!("{ver} zip sha256 {sha} ({md5_note}). Copy {f} to FAT32 USB root.
"));
    Ok((f, ready))
}

/// The extracted file must be a flash image for exactly `ver`: extension = version, size = 16/32/64 MiB.
fn check_image(file: &std::path::Path, ver: &str) -> Result<(), String> {
    let ext = file.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
    if !ext.eq_ignore_ascii_case(ver) { return Err(format!("BIOS file {} is not version {ver}", file.display())); }
    let len = std::fs::metadata(file).map_err(|e| e.to_string())?.len();
    if ![16u64, 32, 64].iter().any(|m| m * 1024 * 1024 == len) { return Err(format!("BIOS file has an unexpected size ({len} bytes)")); }
    Ok(())
}

/// Versions GIGABYTE could publish next after `from`: later betas and the final of the same number, then the next two numbers.
pub fn next_versions(from: &str) -> Vec<String> {
    if cached_latest(from).is_none() { return Vec::new(); }
    let head: String = from.chars().take_while(|c| !c.is_ascii_digit()).collect();
    let num: u32 = from[head.len()..].chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(0);
    let mut v = Vec::new();
    for n in num..=num + 2 {
        v.push(format!("{head}{n}"));
        if n < num + 2 { v.extend(('a'..='j').map(|c| format!("{head}{n}{c}"))); }
    }
    v.retain(|x| bios_key(x) > bios_key(from));
    v
}

/// `https://.../mb_bios_<board>_<id>_` part shared by every BIOS zip of this board.
pub fn zip_prefix(url: &str) -> Option<String> {
    let u = url.split('?').next()?;
    if !u.starts_with("https://download.gigabyte.com/FileList/BIOS/mb_bios_") || !u.ends_with(".zip") { return None; }
    Some(u[..=u.rfind('_')?].to_string())
}

/// Ask GIGABYTE's download server directly for releases newer than `from` (the support page answers 403 to this
/// program and the mirror lags by weeks). A published file answers 200 with its real size, anything else redirects.
fn probe_newer(prefix: &str, from: &str) -> Option<(String, String)> {
    let list = next_versions(from);
    let hits = std::sync::Mutex::new(Vec::new());
    for chunk in list.chunks(8) {
        std::thread::scope(|s| for v in chunk {
            let hits = &hits;
            s.spawn(move || {
                let url = format!("{prefix}{}.zip", v.to_ascii_lowercase());
                if let Ok((200, Some(len), _)) = http::head(&url) {
                    if len > 1_000_000 { if let Ok(mut h) = hits.lock() { h.push((v.clone(), url)); } }
                }
            });
        });
    }
    hits.into_inner().ok()?.into_iter().max_by_key(|(v, _)| bios_key(v))
}

/// True when the online file was published before the installed BIOS was built: never an update, whatever its name.
fn older_than_installed(last_modified: &str, installed_date: &str) -> bool {
    let (Ok(up), Ok(inst)) = (chrono::DateTime::parse_from_rfc2822(last_modified), chrono::NaiveDate::parse_from_str(installed_date.trim(), "%m/%d/%Y")) else { return false };
    up.date_naive() < inst
}

/// `/flash-bios`: hand over to Update-BIOS.ps1, which re-checks the version online, verifies the file against
/// GIGABYTE's published checksum and flashes only a newer BIOS.
pub fn flash() -> i32 {
    let Some(script) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("Update-BIOS.ps1"))).filter(|p| p.is_file()) else {
        eprintln!("Update-BIOS.ps1 is missing beside DriverForge.exe");
        return 1;
    };
    match std::process::Command::new(crate::installer::sys32(r"WindowsPowerShell\v1.0\powershell.exe")).args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]).arg(&script).status() {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => { eprintln!("BIOS update could not start: {e}"); 1 }
    }
}

fn installed_bios_date() -> String {
    winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"HARDWARE\DESCRIPTION\System\BIOS")
        .and_then(|k| k.get_value("BIOSReleaseDate")).unwrap_or_default()
}

/// Sort key for GIGABYTE BIOS names (F9 < F12a < FA9 < FB2e < FB2 < FB3a).
pub fn bios_key(v: &str) -> u32 {
    parse_latest(v).map_or(0, |_| {
        let b = v.as_bytes();
        let mut j = 1;
        let pre = if j < b.len() && b[j].is_ascii_uppercase() { j += 1; (b[j - 1] - b'A' + 1) as u32 } else { 0 };
        let ds = j;
        while j < b.len() && b[j].is_ascii_digit() { j += 1; }
        let num: u32 = v[ds..j].parse().unwrap_or(0);
        let letter = if j < b.len() && b[j].is_ascii_lowercase() { (b[j] - b'a' + 1) as u32 } else { FINAL };
        pre * 100_000 + num * 100 + letter
    })
}

/// True only when the latest BIOS differs from and is newer than the installed one (equal versions: no download).
pub fn needs_download(installed: &str, latest: &str) -> bool {
    !latest.eq_ignore_ascii_case(installed) && bios_key(latest) > bios_key(installed)
}

pub fn line(board: &str, installed: &str, latest: &Result<String, String>) -> String {
    let inst = if installed.is_empty() { "unknown" } else { installed };
    match latest {
        Ok(l) if l.eq_ignore_ascii_case(installed) => format!("  BIOS ({board}): installed {inst} | latest {l} | up to date"),
        Ok(l) if installed.is_empty() || needs_download(installed, l) => format!("  BIOS ({board}): installed {inst} | latest {l} | UPDATE AVAILABLE"),
        // The installed BIOS is newer than anything found online: an older file is never offered.
        Ok(_) => format!("  BIOS ({board}): installed {inst} | latest {inst} | up to date"),
        Err(e) => format!("  BIOS ({board}): installed {inst} | latest unknown ({e})"),
    }
}

/// Validate a cached BIOS name (e.g. FB2e) read from disk.
pub fn cached_latest(t: &str) -> Option<String> { let t = t.trim(); if parse_latest(t).as_deref() == Some(t) { Some(t.to_string()) } else { None } }

/// Newest BIOS version among `USB_READY_<ver>` folders under `dir` (valid names only).
pub fn newest_prepared(dir: &std::path::Path) -> Option<String> {
    let mut best: Option<String> = None;
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        if let Some(v) = n.strip_prefix("USB_READY_").and_then(cached_latest) {
            if best.as_ref().map_or(true, |b| bios_key(&v) > bios_key(b)) { best = Some(v); }
        }
    }
    best
}

/// Newest of the live answer, the remembered answer and a prepared release (by `bios_key`).
pub fn best_known(live: Result<String, String>, cached: Option<String>, prepared: Option<String>) -> Result<String, String> {
    let mut best = live;
    for c in [cached, prepared].into_iter().flatten() {
        let better = match &best { Ok(cur) => bios_key(&c) > bios_key(cur), Err(_) => true };
        if better { best = Ok(c); }
    }
    best
}

/// Answer of `Update-BIOS.ps1 -Check`: GIGABYTE's own support page for this exact board and revision, read with the
/// installed browser. `None` = the page could not be read now.
#[derive(Debug, PartialEq, Clone)]
pub struct Official { pub installed: String, pub latest: String, pub update: bool }

pub fn parse_official(out: &str) -> Option<Official> {
    let l = out.lines().find(|l| l.starts_with("BIOSCHECK "))?;
    let f = |k: &str| l.split_whitespace().find_map(|t| t.strip_prefix(k)).map(str::to_string);
    if f("ok=")? != "1" { return None; }
    let (installed, latest) = (cached_latest(&f("installed=")?)?, cached_latest(&f("latest=")?)?);
    let update = f("update=")? == "1" && needs_download(&installed, &latest);
    Some(Official { installed, latest, update })
}

fn official() -> Option<Official> {
    let script = std::env::current_exe().ok()?.parent()?.join("Update-BIOS.ps1");
    if !script.is_file() { return None; }
    let mut c = std::process::Command::new(crate::installer::sys32(r"WindowsPowerShell\v1.0\powershell.exe"));
    c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]).arg(&script).arg("-Check")
        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }
    let mut child = c.spawn().ok()?;
    let end = std::time::Instant::now() + std::time::Duration::from_secs(75);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < end => std::thread::sleep(std::time::Duration::from_millis(200)),
            _ => { let _ = child.kill(); return None; }
        }
    }
    let mut s = String::new();
    std::io::Read::read_to_string(&mut child.stdout.take()?, &mut s).ok()?;
    parse_official(&s)
}

/// Report line for this PC; empty when the board is not GIGABYTE or WMI fails.
pub fn report_line() -> String {
    let b = match gcc_sources::board() { Ok(b) if gcc_sources::is_gigabyte() => b, _ => return String::new() };
    let mut latest: Result<String, String> = Err("no support page answered".into());
    let mut zip_url: Option<String> = None;
    for u in gcc_sources::support_urls(&b).iter().take(2) {
        match http::get_text_browser(u) {
            Ok(h) => match parse_latest(&h) { Some(v) => { latest = Ok(v); break; } None => latest = Err("no BIOS version on page".into()) },
            Err(e) => latest = Err(if e.contains("403") { "gigabyte.com HTTP 403 blocked".into() } else { e }),
        }
    }
    // The mirror lists every release; always consult it and keep the newer of the two answers.
    for u in mirror_urls(&b.product) {
        if let Ok(h) = http::get_text_browser(&u) {
            if let Some(v) = parse_mirror(&h).into_iter().next() {
                let newer = match &latest { Ok(cur) => bios_key(&v) > bios_key(cur), Err(_) => true };
                if newer { latest = Ok(v); }
                if let Ok(l) = &latest { zip_url = mirror_zip_url(&h, l); }
                break;
            }
        }
    }
    // Sources can be blocked (gigabyte.com 403) or rate-limited (mirror) or show only an older release: remember the best answer ever seen
    // (cache file + releases already prepared on disk) and never let a lower live answer replace it.
    let cache = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("bios").join("latest-bios.txt")));
    let cached = cache.as_ref().and_then(|c| cached_latest(&std::fs::read_to_string(c).unwrap_or_default()));
    let prepared = cache.as_ref().and_then(|c| c.parent()).and_then(newest_prepared);
    latest = best_known(latest, cached, prepared);
    // GIGABYTE's download server itself: finds releases the mirror does not list yet.
    let prefix_file = cache.as_ref().and_then(|c| c.parent()).map(|d| d.join("url-prefix.txt"));
    let prefix = zip_url.as_deref().and_then(zip_prefix)
        .or_else(|| prefix_file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).map(|t| t.trim().to_string()).filter(|t| zip_prefix(&format!("{t}x.zip")).is_some()));
    if let Some(p) = &prefix {
        if let Some(f) = &prefix_file { let _ = std::fs::create_dir_all(f.parent().unwrap_or(f)); let _ = std::fs::write(f, p); }
        let from = match &latest { Ok(l) if needs_download(&b.bios_version, l) => l.clone(), _ => b.bios_version.clone() };
        if let Some((v, u)) = probe_newer(p, &from) {
            crate::log::info(&format!("BIOS {v} found on GIGABYTE's download server: {u}"));
            latest = Ok(v); zip_url = Some(u);
        }
    }
    if let Ok(l) = &latest {
        if needs_download(&b.bios_version, l) {
            let url = zip_url.clone().filter(|u| zip_prefix(u).is_some()).or_else(|| prefix.as_ref().map(|p| format!("{p}{}.zip", l.to_ascii_lowercase())));
            let modified = url.as_deref().and_then(|u| http::head(u).ok()).and_then(|(_, _, h)| h.into_iter().find(|(k, _)| k.eq_ignore_ascii_case("last-modified"))).map(|x| x.1).unwrap_or_default();
            if older_than_installed(&modified, &installed_bios_date()) {
                crate::log::info(&format!("BIOS {l} was published {modified}, before the installed {} was built: not an update", b.bios_version));
                latest = Ok(b.bios_version.clone());
            } else if zip_url.is_none() { zip_url = url; }
        } else if !b.bios_version.is_empty() {
            // Remember the installed (newest) version, so an older beta can never come back from the cache.
            latest = Ok(b.bios_version.clone());
        }
    }
    if let (Ok(v), Some(c)) = (&latest, &cache) { if let Some(d) = c.parent() { let _ = std::fs::create_dir_all(d); } let _ = std::fs::write(c, v); }
    // The final word is GIGABYTE's page for this exact board. Anything it does not confirm is never offered.
    match official().filter(|o| o.installed.eq_ignore_ascii_case(&b.bios_version)) {
        Some(o) if o.update => {
            if zip_url.as_deref().map_or(true, |u| !u.split('?').next().unwrap_or("").to_ascii_lowercase().ends_with(&format!("_{}.zip", o.latest.to_ascii_lowercase()))) {
                zip_url = prefix.as_ref().map(|p| format!("{p}{}.zip", o.latest.to_ascii_lowercase()));
            }
            latest = Ok(o.latest);
        }
        Some(_) => latest = Ok(b.bios_version.clone()),
        None => if let Ok(l) = &latest { if needs_download(&b.bios_version, l) {
            latest = Err(format!("{l} may exist, but GIGABYTE's page for this board could not confirm it now; checked again on the next run"));
        } }
    }
    let mut out = line(&b.product, &b.bios_version, &latest);
    if let Ok(l) = &latest {
        if needs_download(&b.bios_version, l) {
            let base = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("bios"))).unwrap_or_else(|| "bios".into());
            match prepare_ready(&zip_url.unwrap_or_default(), l, &base) {
                Ok((file, dir)) => { let _ = std::fs::write(base.join("BIOS-STEPS.txt"), crate::bios_guide::qflash_instructions(&b.product, &b.bios_version, l, &file, &dir.display().to_string())); out.push('\n'); out.push_str(&crate::bios_guide::qflash_instructions(&b.product, &b.bios_version, l, &file, &dir.display().to_string())); }
                Err(e) => out.push_str(&format!("\n  BIOS download not prepared: {e}")),
            }
        } else if let Some(steps) = cache.as_ref().and_then(|c| c.parent()).map(|d| d.join("BIOS-STEPS.txt")).filter(|f| f.exists()) {
            let _ = std::fs::write(steps, format!("No BIOS update is pending. {} runs the latest BIOS {}. Do not flash an older file.\n", b.product, b.bios_version));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn best_known_never_downgrades() {
        assert_eq!(best_known(Ok("F200".into()), Some("FB2e".into()), None), Ok("FB2e".into()));
        assert_eq!(best_known(Ok("FB2e".into()), Some("F200".into()), None), Ok("FB2e".into()));
        assert_eq!(best_known(Err("x".into()), None, Some("FB2d".into())), Ok("FB2d".into()));
        assert_eq!(best_known(Err("x".into()), None, None), Err("x".into()));
    }
    #[test]
    fn cache_validates() { assert_eq!(cached_latest("FM2"), None); assert_eq!(parse_latest("socket FM2 and FB2e").as_deref(), Some("FB2e")); assert_eq!(cached_latest(" FB2e
"), Some("FB2e".into())); assert_eq!(cached_latest("junk"), None); assert_eq!(cached_latest(""), None); }
    #[test]
    fn picks_newest() { assert_eq!(parse_latest("<td>BIOS</td> F9 F12a F12 x FB2a F3"), Some("FB2a".into()));
        assert_eq!(parse_latest("FA9 FB2e FB2d F20"), Some("FB2e".into())); }
    #[test]
    fn mirror_parse_and_urls() {
        let h = "x/mb_bios_x870e-aorus-pro_8arpl340_fb2d.zip?v=a y/mb_bios_x870e-aorus-pro_8arpl340_fb2e.zip?v=b z/mb_bios_x870e-aorus-pro_8arpl340_fb1a.zip?v=c";
        assert_eq!(parse_mirror(h), vec!["FB2e", "FB2d", "FB1a"]);
        assert_eq!(parse_mirror("mb_bios_a_fa9.zip mb_bios_b_f12.zip mb_bios_c_fb1.zip"), vec!["FB1", "FA9", "F12"]);
        assert_eq!(mirror_urls("X870E AORUS PRO")[0], "https://flashmyboard.com/mb/Gigabyte_X870E_Aorus_Pro_(rev._1.1)");
    }
    #[test]
    fn zip_url_found() {
        let h = r#"<a href="https://download.gigabyte.com/FileList/BIOS/mb_bios_x_fb2d.zip?v=aa">a</a><a href="https://download.gigabyte.com/FileList/BIOS/mb_bios_x_fb2e.zip?v=bb">b</a>"#;
        assert_eq!(mirror_zip_url(h, "FB2e").unwrap(), "https://download.gigabyte.com/FileList/BIOS/mb_bios_x_fb2e.zip?v=bb");
        assert!(mirror_zip_url(h, "FB9").is_none());
    }
    #[test]
    fn ready_folder_reused() {
        let d = std::env::temp_dir().join("bios_ready_test"); let r = d.join("USB_READY_FB9"); let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&r).unwrap(); std::fs::write(r.join("X.FB9"), b"x").unwrap(); std::fs::write(r.join("_README_HASH.txt"), b"ok").unwrap();
        assert_eq!(prepare_ready("https://x/", "FB9", &d).unwrap().0, "X.FB9");
    }
    #[test]
    fn equal_versions_give_no_download() {
        assert!(!needs_download("FB2e", "FB2e"));
        assert!(!needs_download("fb2e", "FB2E"));
        assert!(!needs_download("FB2e", "FB2d"));
        assert!(needs_download("FB2a", "FB2e"));
    }
    #[test]
    fn final_release_outranks_its_betas() {
        // Real case 2026-12-30: FB2 (built 12/07/2026) installed, FB2e (uploaded 10/21/2026) was offered as an update.
        assert!(!needs_download("FB2", "FB2e"));
        assert!(needs_download("FB2e", "FB2") && needs_download("FB2", "FB3a") && needs_download("FB2", "FC1"));
        assert_eq!(parse_mirror("mb_bios_a_fb2e.zip mb_bios_a_fb2.zip mb_bios_a_fb1.zip"), vec!["FB2", "FB2e", "FB1"]);
        assert_eq!(parse_latest("FB2 FB2e FB1"), Some("FB2".into()));
        let s = line("X870E AORUS PRO", "FB2", &Ok("FB2e".into()));
        assert!(s.contains("up to date") && !s.contains("FB2e") && !s.contains("UPDATE"), "{s}");
        assert_eq!(best_known(Ok("FB2".into()), Some("FB2e".into()), Some("FB2e".into())), Ok("FB2".into()));
    }
    #[test]
    fn file_older_than_installed_bios_is_never_an_update() {
        assert!(older_than_installed("Wed, 21 Oct 2026 03:30:36 GMT", "12/07/2026"));
        assert!(!older_than_installed("Thu, 10 Dec 2026 06:32:08 GMT", "12/07/2026"));
        assert!(!older_than_installed("", "12/07/2026"));
    }
    #[test]
    fn only_the_official_page_can_announce_an_update() {
        let p = |s: &str| parse_official(s);
        assert_eq!(p("BIOSCHECK ok=1 installed=FB2 latest=FB3 update=1 checksum=AB12").unwrap().update, true);
        assert_eq!(p("BIOSCHECK ok=1 installed=FB2 latest=FB2 update=0 checksum=E419").unwrap().update, false);
        // Even a wrong flag cannot turn an older beta into an update.
        assert_eq!(p("BIOSCHECK ok=1 installed=FB2 latest=FB2e update=1 checksum=F2A3").unwrap().update, false);
        assert!(p("BIOSCHECK ok=0 reason=page-not-readable").is_none() && p("").is_none());
        assert!(p("BIOSCHECK ok=1 installed=FB2 latest=<junk> update=1 checksum=").is_none());
    }
    #[test]
    fn probe_list_and_prefix() {
        let n = next_versions("FB2");
        assert!(n.contains(&"FB3".into()) && n.contains(&"FB3a".into()) && n.contains(&"FB4".into()) && !n.iter().any(|v| v.starts_with("FB2")), "{n:?}");
        assert!(next_versions("FB2d").contains(&"FB2e".into()) && next_versions("FB2e").contains(&"FB2".into()));
        assert!(next_versions("junk").is_empty());
        assert_eq!(zip_prefix("https://download.gigabyte.com/FileList/BIOS/mb_bios_x_8a_fb2e.zip?v=1").as_deref(), Some("https://download.gigabyte.com/FileList/BIOS/mb_bios_x_8a_"));
        assert!(zip_prefix("https://evil.example/mb_bios_x_fb2.zip").is_none());
    }
    #[test]
    #[ignore = "live: asks GIGABYTE's download server"]
    fn live_probe_finds_fb2_after_fb2e() {
        assert_eq!(probe_newer("https://download.gigabyte.com/FileList/BIOS/mb_bios_x870e-aorus-pro_8arpl340_", "FB2e").map(|x| x.0).as_deref(), Some("FB2"));
    }
    #[test]
    fn line_both_versions() {
        let s = line("X870E AORUS PRO", "FB2a", &Ok("FB2e".into()));
        assert!(s.contains("installed FB2a") && s.contains("latest FB2e") && s.contains("UPDATE AVAILABLE"));
    }

    #[test]
    fn newest_prepared_reads_usb_ready_dirs() {
        let d = std::env::temp_dir().join(format!("df_np_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for n in ["USB_READY_FB2a", "USB_READY_FB2e", "dl", "USB_READY_junk"] { std::fs::create_dir_all(d.join(n)).unwrap(); }
        assert_eq!(newest_prepared(&d).as_deref(), Some("FB2e"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
