//! Time-proof feed resolver: no hardcoded versions; try every mirror, schema-check each reply,
//! warn LOUDLY when a feed format changed (never skip silently), fall back to last-known-good cache.
use std::path::{Path, PathBuf};

// Outcome carries source/cache/warning detail for callers that report feed health; the current
// callers only use `value`, so the fields are retained, not removed.
#[allow(dead_code)]
pub struct Outcome { pub value: (String, String), pub source: String, pub from_cache: bool, pub warnings: Vec<String> }

pub fn cache_dir() -> PathBuf {
    // Next to the exe (never on C:\Users\...\AppData): DriverForge leaves no files on C:.
    crate::log::state_dir().join("feedcache")
}
fn cache_file(dir: &Path, name: &str) -> PathBuf { dir.join(format!("{name}.lkg")) }

/// `schema_ok` = marker check that the reply still looks like this feed; `parse` extracts (version, url).
pub fn resolve(
    name: &str, urls: &[&str], cache: &Path,
    fetch: &dyn Fn(&str) -> Result<String, String>,
    schema_ok: &dyn Fn(&str) -> bool,
    parse: &dyn Fn(&str) -> Option<(String, String)>,
) -> Result<Outcome, String> {
    let mut warnings: Vec<String> = vec![];
    let mut warn = |w: String| { crate::log::warn(&w); warnings.push(w); };
    for (i, u) in urls.iter().enumerate() {
        match fetch(u) {
            Err(e) => warn(format!("FEED {name}: source {u} unreachable: {e}")),
            Ok(body) => {
                if !schema_ok(&body) {
                    warn(format!("FEED {name}: FORMAT CHANGED at {u} (expected markers missing, {} bytes) - update the parser", body.len()));
                    continue;
                }
                match parse(&body) {
                    None => warn(format!("FEED {name}: FORMAT CHANGED at {u} (markers present but no version/url parsed) - update the parser")),
                    Some(v) => {
                        let _ = std::fs::create_dir_all(cache);
                        let _ = std::fs::write(cache_file(cache, name), format!("{}\n{}\n", v.0, v.1));
                        if i > 0 { crate::log::info(&format!("FEED {name}: used mirror #{} {u}", i + 1)); }
                        return Ok(Outcome { value: v, source: u.to_string(), from_cache: false, warnings });
                    }
                }
            }
        }
    }
    if let Ok(t) = std::fs::read_to_string(cache_file(cache, name)) {
        let mut l = t.lines();
        if let (Some(v), Some(u)) = (l.next(), l.next()) {
            warn(format!("FEED {name}: ALL {} sources failed; using cached last-known-good {v}", urls.len()));
            return Ok(Outcome { value: (v.to_string(), u.to_string()), source: "cache".into(), from_cache: true, warnings });
        }
    }
    Err(format!("FEED {name}: ALL sources failed, no cache: {}", warnings.join(" | ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tmp(n: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("df-feed-{n}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); d }
    fn parse(h: &str) -> Option<(String, String)> { h.strip_prefix("v=").map(|v| (v.to_string(), format!("https://x/{v}.exe"))) }
    fn ok(h: &str) -> bool { h.starts_with("v=") }

    #[test]
    fn changed_format_warns_not_skips() {
        let c = tmp("chg");
        let fetch = |_: &str| Ok::<String, String>("{\"new\":\"json format\"}".to_string());
        let r = resolve("t", &["https://a/", "https://b/"], &c, &fetch, &ok, &parse);
        let e = r.err().expect("must not silently succeed");
        assert!(e.contains("FORMAT CHANGED"), "{e}");
        assert_eq!(e.matches("FORMAT CHANGED").count(), 2, "one warning per mirror");
    }
    #[test]
    fn changed_format_then_cache_still_warns() {
        let c = tmp("cache");
        let good = |_: &str| Ok::<String, String>("v=1.2.3".to_string());
        assert_eq!(resolve("t", &["https://a/"], &c, &good, &ok, &parse).unwrap().value.0, "1.2.3");
        let bad = |_: &str| Ok::<String, String>("<html>redesign</html>".to_string());
        let o = resolve("t", &["https://a/", "https://b/"], &c, &bad, &ok, &parse).unwrap();
        assert!(o.from_cache && o.value.0 == "1.2.3");
        assert!(o.warnings.iter().any(|w| w.contains("FORMAT CHANGED")));
    }
    #[test]
    fn second_mirror_used_when_first_fails() {
        let c = tmp("mir");
        let f = |u: &str| if u == "https://a/" { Err("403".to_string()) } else { Ok("v=9.9".to_string()) };
        let o = resolve("t", &["https://a/", "https://b/"], &c, &f, &ok, &parse).unwrap();
        assert_eq!(o.source, "https://b/");
        assert!(o.warnings.iter().any(|w| w.contains("unreachable")));
    }
}
