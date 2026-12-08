//! Path guard before any child installer is spawned (InstallShield errors 1152 / 1155).
//! Fails fast with a named cause instead of letting the installer pop a dialog and hang.
use std::path::Path;

const FILE_EXTS: [&str; 7] = ["msi", "msp", "exe", "cab", "inf", "mst", "zip"];

fn looks_like_path(s: &str) -> bool {
    let b = s.as_bytes();
    (b.len() > 2 && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')) || s.starts_with("\\\\")
}

/// Strip a leading switch such as `-OUTPUT:` or `/i=`; returns the remaining value.
fn value_of(arg: &str) -> &str {
    let a = arg.trim().trim_matches('"');
    if looks_like_path(a) {
        return a;
    }
    if a.starts_with(['-', '/']) {
        if let Some(i) = a.find([':', '=']) {
            let v = a[i + 1..].trim_matches('"');
            if looks_like_path(v) {
                return v;
            }
        }
    }
    ""
}

/// A full path must be a file; a bare name (cmd.exe) is resolved through PATH like CreateProcess does.
fn exe_exists(exe: &str) -> bool {
    let p = Path::new(exe);
    if p.is_file() { return true; }
    if exe.contains('\\') || exe.contains('/') || exe.contains(':') { return false; }
    let mut names = vec![exe.to_string()];
    if p.extension().is_none() { names.push(format!("{exe}.exe")); }
    std::env::var_os("PATH").map_or(false, |path| std::env::split_paths(&path).any(|d| names.iter().any(|n| d.join(n).is_file())))
}

/// Check exe and every path-like arg. Err text starts with `preflight: <CAUSE>`.
pub fn preflight_paths(exe: &str, args: &[String]) -> Result<(), String> {
    if exe.trim().is_empty() {
        return Err("preflight: EMPTY_EXE no executable path given".into());
    }
    if exe.contains('{') || exe.contains('}') {
        return Err(format!("preflight: BRACES_IN_EXE_PATH {exe}"));
    }
    if !exe_exists(exe) {
        return Err(format!("preflight: EXE_MISSING {exe} does not exist right before spawn (error 1155/1152 guard)"));
    }
    for a in args {
        let v = value_of(a);
        if v.is_empty() {
            continue;
        }
        if v.contains('{') || v.contains('}') {
            return Err(format!("preflight: BRACES_IN_ARG_PATH {v}"));
        }
        let p = Path::new(v);
        let is_file = p.extension().and_then(|e| e.to_str()).map(|e| FILE_EXTS.contains(&e.to_ascii_lowercase().as_str())).unwrap_or(false);
        if is_file && !p.is_file() {
            return Err(format!("preflight: ARG_FILE_MISSING {v}"));
        }
        if let Some(parent) = p.parent() {
            if !parent.as_os_str().is_empty() && !parent.is_dir() {
                return Err(format!("preflight: ARG_FOLDER_MISSING {}", parent.display()));
            }
        }
    }
    Ok(())
}

/// Create the staging folder before launch; refuses braces in the path.
// Retained: staging-dir guard for a future launch path; unit-tested.
#[allow(dead_code)]
pub fn ensure_staging_dir(dir: &str) -> Result<(), String> {
    if dir.contains('{') || dir.contains('}') {
        return Err(format!("preflight: BRACES_IN_STAGING_DIR {dir}"));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("preflight: STAGING_DIR_CREATE_FAILED {dir}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn s(v: &[&str]) -> Vec<String> { v.iter().map(|x| x.to_string()).collect() }

    #[test]
    fn preflight_paths_fails_fast_with_named_cause() {
        let d = std::env::temp_dir().join("df_preflight_t");
        let _ = std::fs::remove_dir_all(&d);
        let dd = d.to_string_lossy().to_string();
        ensure_staging_dir(&dd).unwrap();
        let exe = d.join("a.exe");
        std::fs::write(&exe, b"x").unwrap();
        let e = exe.to_string_lossy().to_string();
        assert!(preflight_paths(&e, &s(&["-install", "/S"])).is_ok());
        assert!(preflight_paths("", &[]).unwrap_err().contains("EMPTY_EXE"));
        assert!(preflight_paths(&format!("{dd}\\nope.exe"), &[]).unwrap_err().contains("EXE_MISSING"));
        assert!(preflight_paths(&format!("{dd}\\{{G}}\\a.exe"), &[]).unwrap_err().contains("BRACES_IN_EXE_PATH"));
        assert!(preflight_paths(&e, &s(&[&format!("-OUTPUT:{dd}\\{{ABC}}\\x.log")])).unwrap_err().contains("BRACES_IN_ARG_PATH"));
        assert!(preflight_paths(&e, &s(&["/i", &format!("{dd}\\gone.msi")])).unwrap_err().contains("ARG_FILE_MISSING"));
        assert!(preflight_paths(&e, &s(&[&format!("/l*v {dd}\\nodir\\x.log")])).is_ok()); // not a path-start arg: ignored
        assert!(preflight_paths(&e, &s(&[&format!("-OUTPUT:{dd}\\nodir\\x.log")])).unwrap_err().contains("ARG_FOLDER_MISSING"));
        assert!(ensure_staging_dir(&format!("{dd}\\{{X}}")).unwrap_err().contains("BRACES_IN_STAGING_DIR"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
