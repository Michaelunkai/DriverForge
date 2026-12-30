//! Download GCC package (zip or exe), extract (pure Rust), verify hash + Authenticode (GIGABYTE signer).
//! Trust gate: the setup exe must pass WinVerifyTrust and its signer name must contain "GIGABYTE".
//! Size and sha256 are checked when the release supplies them; the signature is always checked.
#![allow(dead_code)]
use crate::gcc_latest::GccRelease;
use crate::http;
use crate::log;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

const MAX_EXTRACT_BYTES: u64 = 4 << 30;
/// Exact Authenticode subject names accepted for GIGABYTE packages.
/// Exact signer names (same list as gcc_install::GIGABYTE_SIGNERS; current setups are signed "GIGA-BYTE TECHNOLOGY CO., LTD.").
const SIGNER_NAMES: &[&str] = &["GIGABYTE TECHNOLOGY Co., Ltd.", "GIGA-BYTE TECHNOLOGY CO., LTD.", "GIGA-BYTE TECHNOLOGY CO.,LTD.", "GIGA-BYTE Technology Co., Ltd."];

/// Download (resumable, sha256 when known), extract when zipped, verify the setup exe signer.
/// Reuses an already-downloaded file in `work_dir` when its sha256 matches the release.
/// Returns the path of the verified setup .exe.
pub fn fetch(r: &GccRelease, work_dir: &Path) -> Result<PathBuf, String> {
    fetch_with(r, work_dir, &verify_gigabyte_signer)
}

fn fetch_with(
    r: &GccRelease,
    work_dir: &Path,
    verify: &dyn Fn(&Path) -> Result<String, String>,
) -> Result<PathBuf, String> {
    if !r.url.starts_with("https://") {
        return Err(format!("refusing non-https package url: {}", r.url));
    }
    fs::create_dir_all(work_dir).map_err(|e| format!("cannot create {}: {e}", work_dir.display()))?;
    let pkg = work_dir.join(package_file_name(&r.url));
    let reuse = pkg.is_file()
        && match (&r.sha256, sha_of(&pkg)) {
            (Some(want), Ok(got)) => got.eq_ignore_ascii_case(want.trim()),
            _ => false,
        };
    if reuse {
        log::info(&format!("GCC package already downloaded and hash-verified: {}", pkg.display()));
    } else {
        http::download_with_progress(&r.url, &pkg, r.sha256.as_deref(), &http::console_progress)?;
    }
    if let Some(want) = r.size_bytes {
        let got = fs::metadata(&pkg).map_err(|e| format!("stat {}: {e}", pkg.display()))?.len();
        if got != want {
            return Err(format!("package size mismatch: expected {want} bytes, got {got}"));
        }
    }
    prepare(&pkg, work_dir, &r.version, verify)
}

/// From a downloaded package: extract if zip, locate the setup exe, verify its signer.
fn prepare(
    pkg: &Path,
    work_dir: &Path,
    version: &str,
    verify: &dyn Fn(&Path) -> Result<String, String>,
) -> Result<PathBuf, String> {
    let setup = if is_zip(pkg)? {
        let out = work_dir.join(format!("extract-{}", sanitize(version)));
        if out.exists() {
            fs::remove_dir_all(&out).map_err(|e| format!("clear {}: {e}", out.display()))?;
        }
        crate::report::step("GIGABYTE Control Center: extracting package");
        let n = extract_zip(pkg, &out)?;
        log::info(&format!("extracted {n} files to {}", out.display()));
        find_setup(&out, version)?
    } else {
        pkg.to_path_buf()
    };
    crate::report::step("GIGABYTE Control Center: verifying installer signature");
    let signer = verify(&setup)?;
    if !SIGNER_NAMES.contains(&signer.as_str()) {
        return Err(format!("setup signer is not GIGABYTE: {signer:?}"));
    }
    log::info(&format!("verified signer {signer:?} for {}", setup.display()));
    Ok(setup)
}

fn sha_of(p: &Path) -> Result<String, String> {
    http::sha256_file(p)
}

fn is_zip(p: &Path) -> Result<bool, String> {
    let mut f = fs::File::open(p).map_err(|e| format!("open {}: {e}", p.display()))?;
    let mut magic = [0u8; 4];
    let n = f.read(&mut magic).map_err(|e| format!("read {}: {e}", p.display()))?;
    Ok(n == 4 && &magic == b"PK\x03\x04")
}

fn package_file_name(url: &str) -> String {
    let last = url.split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or("");
    let clean = sanitize(last);
    if clean.is_empty() { "gcc-package.bin".to_string() } else { clean }
}

fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' })
        .collect()
}

fn only_normal_components(p: &Path) -> bool {
    !p.as_os_str().is_empty() && p.components().all(|c| matches!(c, Component::Normal(_)))
}

/// Pure-Rust zip extraction with zip-slip protection and an expansion cap.
fn extract_zip(zip_path: &Path, dest: &Path) -> Result<usize, String> {
    let f = fs::File::open(zip_path).map_err(|e| format!("open zip: {e}"))?;
    let mut ar = zip::ZipArchive::new(f).map_err(|e| format!("bad zip: {e}"))?;
    fs::create_dir_all(dest).map_err(|e| format!("mkdir: {e}"))?;
    let mut n = 0usize;
    let mut total: u64 = 0;
    for i in 0..ar.len() {
        let mut ent = ar.by_index(i).map_err(|e| format!("zip entry: {e}"))?;
        let rel = match ent.enclosed_name() {
            Some(p) if only_normal_components(&p) => p,
            _ => return Err(format!("unsafe path in archive: {}", ent.name())),
        };
        let out = dest.join(rel);
        if ent.is_dir() {
            fs::create_dir_all(&out).map_err(|e| format!("mkdir: {e}"))?;
            continue;
        }
        let declared = ent.size();
        total = total.checked_add(declared).ok_or("archive size overflow")?;
        if total > MAX_EXTRACT_BYTES {
            return Err(format!("archive expands beyond {MAX_EXTRACT_BYTES} bytes"));
        }
        if let Some(p) = out.parent() {
            fs::create_dir_all(p).map_err(|e| format!("mkdir: {e}"))?;
        }
        let mut w = fs::File::create(&out).map_err(|e| format!("create: {e}"))?;
        // Read at most declared+1 so a lying header cannot expand without bound.
        let written = std::io::copy(&mut (&mut ent).take(declared + 1), &mut w).map_err(|e| format!("extract: {e}"))?;
        if written != declared {
            return Err(format!("archive entry size mismatch: {}", out.display()));
        }
        n += 1;
    }
    Ok(n)
}

/// Pick the setup exe: name contains "setup" and ends in .exe. Prefers one containing the version.
/// Ambiguous or missing -> Err.
fn find_setup(root: &Path, version: &str) -> Result<PathBuf, String> {
    let mut found = Vec::new();
    collect_exes(root, &mut found, 0)?;
    let setups: Vec<PathBuf> = found
        .into_iter()
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.to_ascii_lowercase().contains("setup"))
                .unwrap_or(false)
        })
        .collect();
    if setups.is_empty() {
        return Err(format!("no setup .exe under {}", root.display()));
    }
    let with_ver: Vec<&PathBuf> = setups
        .iter()
        .filter(|p| p.file_name().and_then(|n| n.to_str()).map(|n| n.contains(version)).unwrap_or(false))
        .collect();
    match (with_ver.len(), setups.len()) {
        (1, _) => Ok(with_ver[0].clone()),
        (_, 1) => Ok(setups[0].clone()),
        _ => Err(format!("ambiguous setup .exe candidates under {}: {}", root.display(), setups.len())),
    }
}

fn collect_exes(dir: &Path, out: &mut Vec<PathBuf>, depth: u32) -> Result<(), String> {
    if depth > 8 {
        return Ok(());
    }
    for ent in fs::read_dir(dir).map_err(|e| format!("read {}: {e}", dir.display()))? {
        let p = ent.map_err(|e| e.to_string())?.path();
        if p.is_dir() {
            collect_exes(&p, out, depth + 1)?;
        } else if p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("exe")).unwrap_or(false) {
            out.push(p);
        }
    }
    Ok(())
}

pub(crate) fn verify_gigabyte_signer(path: &Path) -> Result<String, String> {
    win::verify_authenticode(path)
}

#[cfg(windows)]
mod win {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Security::Cryptography::*;
    use windows::Win32::Security::WinTrust::*;

    fn wide(p: &Path) -> Vec<u16> {
        p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
    }

    /// WinVerifyTrust (Authenticode), then the signer's simple display name.
    pub fn verify_authenticode(path: &Path) -> Result<String, String> {
        let w = wide(path);
        unsafe {
            let mut fi = WINTRUST_FILE_INFO {
                cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
                pcwszFilePath: PCWSTR(w.as_ptr()),
                ..Default::default()
            };
            let mut data = WINTRUST_DATA {
                cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
                dwUIChoice: WTD_UI_NONE,
                fdwRevocationChecks: WTD_REVOKE_NONE,
                dwUnionChoice: WTD_CHOICE_FILE,
                dwStateAction: WTD_STATEACTION_VERIFY,
                ..Default::default()
            };
            data.Anonymous.pFile = &mut fi;
            let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
            let rc = WinVerifyTrust(HWND(std::ptr::null_mut()), &mut action, &mut data as *mut _ as *mut _);
            data.dwStateAction = WTD_STATEACTION_CLOSE;
            let _ = WinVerifyTrust(HWND(std::ptr::null_mut()), &mut action, &mut data as *mut _ as *mut _);
            if rc != 0 {
                return Err(format!("signature invalid or missing (WinVerifyTrust 0x{:08X})", rc as u32));
            }
        }
        signer_name(&w)
    }

    fn signer_name(w: &[u16]) -> Result<String, String> {
        unsafe {
            let mut store = HCERTSTORE::default();
            let mut msg: *mut core::ffi::c_void = std::ptr::null_mut();
            CryptQueryObject(
                CERT_QUERY_OBJECT_FILE,
                w.as_ptr() as *const _,
                CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
                CERT_QUERY_FORMAT_FLAG_BINARY,
                0,
                None,
                None,
                None,
                Some(&mut store),
                Some(&mut msg),
                None,
            )
            .map_err(|e| format!("CryptQueryObject: {e}"))?;
            let res = (|| {
                let mut sz = 0u32;
                CryptMsgGetParam(msg, CMSG_SIGNER_INFO_PARAM, 0, None, &mut sz)
                    .map_err(|e| format!("CryptMsgGetParam size: {e}"))?;
                let mut buf = vec![0u8; sz as usize];
                CryptMsgGetParam(msg, CMSG_SIGNER_INFO_PARAM, 0, Some(buf.as_mut_ptr() as *mut _), &mut sz)
                    .map_err(|e| format!("CryptMsgGetParam: {e}"))?;
                let si = &*(buf.as_ptr() as *const CMSG_SIGNER_INFO);
                let ci = CERT_INFO { Issuer: si.Issuer, SerialNumber: si.SerialNumber, ..Default::default() };
                let ctx = CertFindCertificateInStore(
                    store,
                    X509_ASN_ENCODING | PKCS_7_ASN_ENCODING,
                    0,
                    CERT_FIND_SUBJECT_CERT,
                    Some(&ci as *const _ as *const _),
                    None,
                );
                if ctx.is_null() {
                    return Err("signer certificate not found".to_string());
                }
                let n = CertGetNameStringW(ctx, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, None);
                let mut name = vec![0u16; n as usize];
                CertGetNameStringW(ctx, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, Some(&mut name));
                let _ = CertFreeCertificateContext(Some(ctx));
                let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
                Ok(String::from_utf16_lossy(&name[..end]))
            })();
            let _ = CertCloseStore(Some(store), 0);
            if !msg.is_null() {
                let _ = CryptMsgClose(Some(msg));
            }
            res
        }
    }
}

#[cfg(not(windows))]
mod win {
    use std::path::Path;
    pub fn verify_authenticode(_path: &Path) -> Result<String, String> {
        Err("Authenticode verification requires Windows".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gccpkg-test-{}-{}", std::process::id(), name));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let f = fs::File::create(path).unwrap();
        let mut w = zip::ZipWriter::new(f);
        for (name, data) in entries {
            w.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap();
    }

    fn release(url: &str, sha: Option<&str>, size: Option<u64>) -> GccRelease {
        GccRelease {
            version: "26.11.05.01".into(),
            url: url.into(),
            sha256: sha.map(|s| s.into()),
            size_bytes: size,
            source: "test".into(),
        }
    }

    fn gigabyte(_: &Path) -> Result<String, String> {
        Ok("GIGABYTE TECHNOLOGY Co., Ltd.".into())
    }

    fn other(_: &Path) -> Result<String, String> {
        Ok("Evil Corp".into())
    }

    #[test]
    fn hyphenated_giga_byte_signer_accepted_lookalikes_refused() {
        let d = tmp("hyphen-signer");
        let zp = d.join("GCC.zip");
        make_zip(&zp, &[("GIGABYTE Control Center_All_Setup_26.11.05.01.exe", b"MZfake")]);
        assert!(prepare(&zp, &d, "26.11.05.01", &|_| Ok("GIGA-BYTE TECHNOLOGY CO., LTD.".into())).is_ok());
        let e = prepare(&zp, &d, "26.11.05.01", &|_| Ok("GIGA-BYTE TECHNOLOGY CO., LTD. Evil".into())).unwrap_err();
        assert!(e.contains("not GIGABYTE"), "{e}");
    }

    #[test]
    fn extracts_and_finds_setup_exe() {
        let d = tmp("ok");
        let zp = d.join("GCC.zip");
        make_zip(&zp, &[("x/GIGABYTE Control Center_All_Setup_26.11.05.01.exe", b"MZfake"), ("x/readme.txt", b"hi")]);
        let setup = prepare(&zp, &d, "26.11.05.01", &gigabyte).unwrap();
        assert!(setup.ends_with("GIGABYTE Control Center_All_Setup_26.11.05.01.exe"));
        assert!(setup.is_file());
    }

    #[test]
    fn rejects_zip_slip() {
        let d = tmp("slip");
        let zp = d.join("bad.zip");
        make_zip(&zp, &[("../evil_setup.exe", b"x")]);
        let err = prepare(&zp, &d, "1", &gigabyte).unwrap_err();
        assert!(err.contains("unsafe path"), "{err}");
        assert!(!d.parent().unwrap().join("evil_setup.exe").exists());
    }

    #[test]
    fn rejects_non_gigabyte_signer() {
        let d = tmp("signer");
        let zp = d.join("GCC.zip");
        make_zip(&zp, &[("setup.exe", b"x")]);
        let err = prepare(&zp, &d, "1", &other).unwrap_err();
        assert!(err.contains("not GIGABYTE"), "{err}");
    }

    #[test]
    fn no_setup_exe_is_error() {
        let d = tmp("nosetup");
        let zp = d.join("GCC.zip");
        make_zip(&zp, &[("tool.exe", b"x"), ("data.bin", b"y")]);
        assert!(prepare(&zp, &d, "1", &gigabyte).is_err());
    }

    #[test]
    fn ambiguous_setup_prefers_version_match() {
        let d = tmp("ambig");
        let zp = d.join("GCC.zip");
        make_zip(&zp, &[("a/setup_one.exe", b"x"), ("b/setup_26.11.05.01.exe", b"y")]);
        let setup = prepare(&zp, &d, "26.11.05.01", &gigabyte).unwrap();
        assert!(setup.ends_with("setup_26.11.05.01.exe"));
        let zp2 = d.join("two.zip");
        make_zip(&zp2, &[("a/setup_one.exe", b"x"), ("b/setup_two.exe", b"y")]);
        assert!(prepare(&zp2, &d, "9.9", &gigabyte).unwrap_err().contains("ambiguous"));
    }

    #[test]
    fn plain_exe_is_verified_without_extract() {
        let d = tmp("exe");
        let p = d.join("GIGABYTE_setup.exe");
        fs::write(&p, b"MZfake").unwrap();
        assert_eq!(prepare(&p, &d, "1", &gigabyte).unwrap(), p);
    }

    #[test]
    fn rejects_non_https_url() {
        let d = tmp("http");
        let r = release("http://example.invalid/a.zip", None, None);
        assert!(fetch_with(&r, &d, &gigabyte).unwrap_err().contains("non-https"));
    }

    #[test]
    fn reuses_downloaded_file_when_hash_matches() {
        let d = tmp("reuse");
        let name = "GCC.zip";
        let zp = d.join(name);
        make_zip(&zp, &[("setup.exe", b"x")]);
        let sha = http::sha256_file(&zp).unwrap();
        // URL points to a host that must not be contacted: reuse path skips download.
        let r = release("https://example.invalid/GCC.zip", Some(&sha), Some(fs::metadata(&zp).unwrap().len()));
        let setup = fetch_with(&r, &d, &gigabyte).unwrap();
        assert!(setup.ends_with("setup.exe"));
    }

    #[test]
    fn size_mismatch_is_error() {
        let d = tmp("size");
        let name = "GCC.zip";
        let zp = d.join(name);
        make_zip(&zp, &[("setup.exe", b"x")]);
        let sha = http::sha256_file(&zp).unwrap();
        let real = fs::metadata(&zp).unwrap().len();
        let r = release("https://example.invalid/GCC.zip", Some(&sha), Some(real + 1));
        assert!(fetch_with(&r, &d, &gigabyte).unwrap_err().contains("size mismatch"));
    }

    #[test]
    fn package_name_is_sanitized() {
        assert_eq!(package_file_name("https://h/x/GCC%20v.zip?t=1"), "GCC_20v.zip");
        assert_eq!(package_file_name("https://h/"), "gcc-package.bin");
    }
}
