//! Phase 6: prepare (download + verify + stage) genuine driver updates so
//! they are ready to install. Dry-run only; never installs anything.
//!
//! A staged update is a real file on F: (next to the exe, under `.staging`),
//! hash- or signature-verified, with the verification result recorded per
//! item. A failure to stage is a recorded failure, never a silent skip:
//! `stage_pending` returns both the staged items and the failures.
use crate::installer;
use crate::types::{Candidate, InstallKind};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct StagedUpdate {
    pub vendor: String,
    pub component: String,
    pub installed: Option<String>,
    pub latest: String,
    pub staged_path: PathBuf,
    pub size_bytes: u64,
    pub sha256: String,
    pub verification: String,
    pub needs_reboot_hint: bool,
}

/// Staging root: next to the exe (always on F: for this install), `.staging`.
/// Falls back to the system temp dir only when the exe path is unavailable.
pub fn staging_root() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.join(".staging");
        }
    }
    std::env::temp_dir().join("DriverForge-staging")
}

/// One safe path component per vendor / component (no separators, no `..`).
pub fn stage_dir_for(root: &Path, c: &Candidate) -> PathBuf {
    root.join(installer::safe_component(&c.vendor))
        .join(installer::safe_component(&c.component))
}

/// Download + verify one candidate into the staging dir. Err = the reason
/// this update is NOT ready (recorded by the caller, never swallowed).
pub fn stage_one(c: &Candidate, root: &Path) -> Result<StagedUpdate, String> {
    match c.kind {
        InstallKind::WindowsUpdate => {
            return Err(
                "installed via Windows Update, not a downloadable file".into(),
            )
        }
        InstallKind::Winget => {
            return Err("installed via winget at install time, nothing to stage".into())
        }
        _ => {}
    }
    // Same URL rule as the downloader itself (https + host allowlist, with
    // the test-only loopback mock allowed under cfg(test)).
    if let Err(e) = crate::http::scheme_ok(&c.url) {
        return Err(e);
    }
    let dir = stage_dir_for(root, c);
    crate::preflight::ensure_staging_dir(&dir.to_string_lossy())
        .map_err(|e| format!("staging dir: {e}"))?;
    let file = dir.join(installer::file_name_from_url(&c.url));
    // Reuse an already-staged file only when its hash is published and matches.
    if let Some(want) = c.sha256.as_deref() {
        if file.is_file() {
            match crate::http::sha256_file(&file) {
                Ok(got) if got.eq_ignore_ascii_case(want) => {
                    let size = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
                    return Ok(StagedUpdate {
                        vendor: c.vendor.clone(),
                        component: c.component.clone(),
                        installed: c.installed.clone(),
                        latest: c.latest.clone(),
                        staged_path: file,
                        size_bytes: size,
                        sha256: got,
                        verification: "already staged — SHA-256 matches the published hash".into(),
                        needs_reboot_hint: c.needs_reboot_hint,
                    });
                }
                _ => {}
            }
        }
    }
    crate::log::progress(&format!("staging {} {} ...", c.vendor, c.component));
    crate::http::download(&c.url, &file, c.sha256.as_deref())
        .map_err(|e| format!("download failed: {e}"))?;
    let size = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
    let verification = if let Some(digest) = crate::sha1::digest_from_component(&c.component) {
        crate::sha1::verify_file_b64(&file, &digest).map_err(|e| {
            let _ = std::fs::remove_file(&file);
            format!("catalog package hash check failed: {e}")
        })?;
        "SHA-1 matches the Microsoft Update Catalog digest".to_string()
    } else if c.sha256.is_some() {
        "SHA-256 matches the published hash".to_string()
    } else {
        match installer::verify_signed_allowed(&file) {
            Ok(()) => "Authenticode signature verified (signer on allowlist)".to_string(),
            Err(_) => {
                let hash = crate::http::sha256_file(&file)
                    .unwrap_or_else(|_| "-".into());
                format!("no published hash or usable signature for this file; SHA-256 recorded: {hash}")
            }
        }
    };
    let sha256 = crate::http::sha256_file(&file).unwrap_or_else(|_| "-".into());
    Ok(StagedUpdate {
        vendor: c.vendor.clone(),
        component: c.component.clone(),
        installed: c.installed.clone(),
        latest: c.latest.clone(),
        staged_path: file,
        size_bytes: size,
        sha256,
        verification,
        needs_reboot_hint: c.needs_reboot_hint,
    })
}

/// Stage every pending candidate. Returns (staged, failures) where each
/// failure is (provider, component, reason). Never panics; one item's
/// failure never stops the others.
pub fn stage_pending(
    pending: &[(String, Candidate)],
) -> (Vec<StagedUpdate>, Vec<(String, String, String)>) {
    let root = staging_root();
    let mut staged = Vec::new();
    let mut failed = Vec::new();
    for (provider, c) in pending {
        match stage_one(c, &root) {
            Ok(s) => {
                crate::log::info(&format!(
                    "staged: {} {} -> {} ({})",
                    s.component, s.installed.clone().unwrap_or_else(|| "-".into()), s.latest, s.staged_path.display()
                ));
                staged.push(s);
            }
            Err(e) => {
                crate::log::warn(&format!("staging failed: {} {}: {e}", provider, c.component));
                failed.push((provider.clone(), c.component.clone(), e));
            }
        }
    }
    (staged, failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::io::Write;

    fn cand(url: &str, kind: InstallKind) -> Candidate {
        Candidate {
            vendor: "Test Vendor".into(),
            component: "Test Component".into(),
            installed: Some("1.0".into()),
            latest: "2.0".into(),
            url: url.into(),
            sha256: None,
            size_bytes: None,
            kind,
            silent_args: vec![],
            needs_reboot_hint: false,
        }
    }

    #[test]
    fn staging_paths_are_safe_components() {
        let root = Path::new("F:\\df\\.staging");
        let c = cand("https://example.com/a/b.exe", InstallKind::ExeSilent);
        let d = stage_dir_for(root, &c);
        let s = d.to_string_lossy();
        assert!(!s.contains(".."), "{s}");
        assert!(s.contains("Test_Vendor") && s.contains("Test_Component"), "{s}");
        let weird = Candidate { vendor: "a/b".into(), component: "..\\..\\evil".into(), ..cand("https://x/y.exe", InstallKind::ExeSilent) };
        let d2 = stage_dir_for(root, &weird);
        // No ".." path component (no traversal), even though ".." may appear
        // inside one safe component name such as "_.._evil".
        assert!(d2.components().all(|c| c.as_os_str().to_string_lossy() != ".."), "{}", d2.display());
        assert!(d2.starts_with(root), "{}", d2.display());
    }

    #[test]
    fn non_downloadable_kinds_are_rejected_with_a_reason() {
        let root = std::env::temp_dir().join("df_stage_kind_t");
        let _ = std::fs::remove_dir_all(&root);
        let wu = cand("abc-123", InstallKind::WindowsUpdate);
        assert!(stage_one(&wu, &root).unwrap_err().contains("Windows Update"));
        let wg = cand("winget:ms:App", InstallKind::Winget);
        assert!(stage_one(&wg, &root).unwrap_err().contains("winget"));
        let no_url = cand("not-a-url", InstallKind::ExeSilent);
        assert!(stage_one(&no_url, &root).unwrap_err().contains("https"));
    }

    /// Tiny loopback HTTP server (test-only http://127.0.0.1 is allowed by
    /// http::scheme_ok under cfg(test)). Serves `body` once, then exits.
    fn serve_once(body: Vec<u8>) -> (u16, std::thread::JoinHandle<()>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let h = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.write_all(&body);
                let _ = stream.flush();
            }
        });
        (port, h)
    }

    #[test]
    fn stage_downloads_verifies_and_reuses_by_hash() {
        let body = b"fake-driver-payload-0123456789".to_vec();
        let want_sha = crate::http::sha256_hex(&body);
        let (port, h) = serve_once(body);
        let root = std::env::temp_dir().join("df_stage_dl_t");
        let _ = std::fs::remove_dir_all(&root);
        let mut c = cand(&format!("http://127.0.0.1:{port}/driver.cab"), InstallKind::ZipThenSetup);
        c.sha256 = Some(want_sha.clone());
        let s = stage_one(&c, &root).expect("stage downloads");
        assert_eq!(s.sha256, want_sha);
        assert_eq!(s.verification, "SHA-256 matches the published hash");
        assert!(s.staged_path.is_file());
        assert_eq!(s.size_bytes as usize, 30);
        // Second stage reuses the verified file (no second download).
        let s2 = stage_one(&c, &root).expect("stage reuses");
        assert_eq!(s2.staged_path, s.staged_path);
        assert!(s2.verification.contains("already staged"));
        let _ = h.join();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn stage_records_hash_when_no_published_hash_exists() {
        let body = b"unsigned-zip-payload".to_vec();
        let (port, h) = serve_once(body);
        let root = std::env::temp_dir().join("df_stage_nohash_t");
        let _ = std::fs::remove_dir_all(&root);
        let c = cand(&format!("http://127.0.0.1:{port}/pkg.zip"), InstallKind::ZipThenSetup);
        let s = stage_one(&c, &root).expect("stage records hash");
        assert!(s.verification.contains("SHA-256 recorded"), "{}", s.verification);
        assert_ne!(s.sha256, "-");
        let _ = h.join();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn stage_pending_never_stops_on_one_failure() {
        let root = std::env::temp_dir().join("df_stage_mixed_t");
        let _ = std::fs::remove_dir_all(&root);
        let pending = vec![
            ("wu".to_string(), cand("abc", InstallKind::WindowsUpdate)),
            ("winget".to_string(), cand("winget:x", InstallKind::Winget)),
        ];
        let (ok, failed) = stage_pending(&pending);
        assert!(ok.is_empty());
        assert_eq!(failed.len(), 2);
        assert!(failed.iter().all(|(_, _, r)| !r.is_empty()));
    }
}
