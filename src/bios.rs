//! BIOS check for GIGABYTE boards: installed version (WMI) vs latest on the board support page.
use crate::{gcc_sources, http};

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
                let mut letter = 0;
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
                v.push((pre * 100_000 + digits * 100 + letter, t)); }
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
    if md5.len() == 32 {
        let out = std::process::Command::new("certutil").args(["-hashfile"]).arg(&zip).arg("MD5").output().map_err(|e| e.to_string())?;
        let txt = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase().replace(' ', "");
        if !txt.lines().any(|l| l.trim() == md5) { let _ = std::fs::remove_file(&zip); return Err("downloaded BIOS zip failed the GIGABYTE md5 check".into()); }
    }
    crate::installer::extract_zip(&zip, &ready)?;
    let f = image(&ready).ok_or("zip had no BIOS file")?;
    let _ = std::fs::write(ready.join("_README_HASH.txt"), format!("{ver} zip sha256 {sha} (gigabyte md5 {md5} verified). Copy {f} to FAT32 USB root.
"));
    Ok((f, ready))
}

/// Sort key for GIGABYTE BIOS names (F9 < F12a < FA9 < FB2e).
pub fn bios_key(v: &str) -> u32 {
    parse_latest(v).map_or(0, |_| {
        let b = v.as_bytes();
        let mut j = 1;
        let pre = if j < b.len() && b[j].is_ascii_uppercase() { j += 1; (b[j - 1] - b'A' + 1) as u32 } else { 0 };
        let ds = j;
        while j < b.len() && b[j].is_ascii_digit() { j += 1; }
        let num: u32 = v[ds..j].parse().unwrap_or(0);
        let letter = if j < b.len() && b[j].is_ascii_lowercase() { (b[j] - b'a' + 1) as u32 } else { 0 };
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
        Ok(l) => format!("  BIOS ({board}): installed {inst} | latest {l} | UPDATE AVAILABLE"),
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
    if let (Ok(v), Some(c)) = (&latest, &cache) { if let Some(d) = c.parent() { let _ = std::fs::create_dir_all(d); } let _ = std::fs::write(c, v); }
    let mut out = line(&b.product, &b.bios_version, &latest);
    if let Ok(l) = &latest {
        if needs_download(&b.bios_version, l) {
            let base = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("bios"))).unwrap_or_else(|| "bios".into());
            match prepare_ready(&zip_url.unwrap_or_default(), l, &base) {
                Ok((file, dir)) => { out.push('\n'); out.push_str(&crate::bios_guide::qflash_instructions(&b.product, &b.bios_version, l, &file, &dir.display().to_string())); }
                Err(e) => out.push_str(&format!("\n  BIOS download not prepared: {e}")),
            }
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
    fn line_both_versions() {
        let s = line("X870E AORUS PRO", "FB2a", &Ok("F12a".into()));
        assert!(s.contains("installed FB2a") && s.contains("latest F12a"));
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
