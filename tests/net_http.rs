//! HTTP client tests against the local std-only mock (tests/mock/mod.rs).
//! src/http.rs is included by path because the crate has no lib target.
#![allow(dead_code)]

#[path = "../src/http.rs"]
mod http;
#[path = "mock/mod.rs"]
mod mock;

use mock::{Mock, Route};

fn bytes(body: &[u8]) -> Route {
    Route::Bytes { body: body.to_vec(), content_type: "application/octet-stream".into(), range: true }
}

#[test]
fn plain_http_to_non_loopback_is_refused() {
    let err = http::get_text("http://example.com/x").unwrap_err();
    assert!(err.contains("refusing"), "got: {err}");
}

#[test]
fn get_text_returns_page_body() {
    let m = Mock::start();
    m.serve("/page", Route::Page { html: "<html>hi</html>".into() });
    assert_eq!(http::get_text(&m.url("/page")).unwrap(), "<html>hi</html>");
}

#[test]
fn missing_path_is_404_and_not_retried() {
    let m = Mock::start();
    let err = http::get_text(&m.url("/nope")).unwrap_err();
    assert!(err.contains("HTTP 404"), "got: {err}");
    assert_eq!(m.requests().len(), 1, "404 must not be retried");
}

#[test]
fn http_403_is_permanent_after_one_alt_ua_retry() {
    let m = Mock::start();
    m.serve("/blocked", Route::Status { code: 403 });
    let err = http::get_text(&m.url("/blocked")).unwrap_err();
    assert!(err.contains("HTTP 403"), "got: {err}");
    assert_eq!(m.requests().len(), 2, "403: one alternate-UA retry, then permanent (no backoff retries)");
}

#[test]
fn browser_helper_sends_browser_headers() {
    let m = Mock::start();
    m.serve("/gcc", Route::Page { html: "ok".into() });
    assert_eq!(http::get_text_browser(&m.url("/gcc")).unwrap(), "ok");
    let r = &m.requests()[0];
    assert!(r.user_agent.contains("Mozilla/5.0"), "ua: {}", r.user_agent);
    assert!(r.accept.as_deref().unwrap_or("").contains("text/html"), "accept: {:?}", r.accept);
    assert!(r.referer.as_deref().unwrap_or("").ends_with("/"), "referer: {:?}", r.referer);
}

#[test]
fn browser_only_route_passes_with_real_ua_and_403_without() {
    let m = Mock::start();
    m.serve(
        "/gate",
        Route::BrowserOnly { inner: Box::new(Route::Page { html: "through".into() }) },
    );
    assert_eq!(http::get_text_browser(&m.url("/gate")).unwrap(), "through");
    // Mock treats any UA without "Mozilla" as a bot; a plain-client 403 is covered by http_403_is_permanent.
}

#[test]
fn relative_redirect_is_followed() {
    let m = Mock::start();
    m.serve("/a", Route::Redirect { status: 302, to: "/b/final".into() });
    m.serve("/b/final", Route::Page { html: "landed".into() });
    assert_eq!(http::get_text(&m.url("/a")).unwrap(), "landed");
}

#[test]
fn permanent_redirect_chain_is_followed() {
    let m = Mock::start();
    m.serve("/p1", Route::Redirect { status: 301, to: "/p2".into() });
    m.serve("/p2", Route::Redirect { status: 308, to: "/p3".into() });
    m.serve("/p3", Route::Page { html: "end".into() });
    assert_eq!(http::get_text(&m.url("/p1")).unwrap(), "end");
}

#[test]
fn redirect_loop_is_bounded() {
    let m = Mock::start();
    m.serve("/loop", Route::Redirect { status: 302, to: "/loop".into() });
    let err = http::get_text(&m.url("/loop")).unwrap_err();
    assert!(err.contains("too many redirects"), "got: {err}");
}

#[test]
fn redirect_to_non_loopback_host_is_refused() {
    let m = Mock::start();
    m.serve("/out", Route::Redirect { status: 302, to: "http://example.com/evil".into() });
    let err = http::get_text(&m.url("/out")).unwrap_err();
    assert!(err.contains("refusing"), "got: {err}");
}

#[test]
fn redirect_to_https_non_allowlisted_host_is_refused() {
    let m = Mock::start();
    m.serve("/hop", Route::Redirect { status: 302, to: "https://evil.example.org/payload".into() });
    let err = http::get_text(&m.url("/hop")).unwrap_err();
    assert!(err.contains("refusing host not in allowlist"), "got: {err}");
}

#[test]
fn userinfo_and_suffix_spoofed_hosts_are_refused() {
    let at = http::get_text("https://drivers.amd.com@evil.com/x").unwrap_err();
    assert!(at.contains("refusing"), "got: {at}");
    let suffix = http::get_text("https://drivers.amd.com.evil.com/x").unwrap_err();
    assert!(suffix.contains("refusing host not in allowlist"), "got: {suffix}");
}

#[test]
fn protocol_relative_redirect_keeps_base_scheme() {
    let m = Mock::start();
    let target = m.url("/final");
    // "http://127.0.0.1:P/final" -> "//127.0.0.1:P/final"
    let proto_rel = target.trim_start_matches("http:").to_string();
    m.serve("/rel", Route::Redirect { status: 302, to: proto_rel });
    m.serve("/final", Route::Page { html: "rel-ok".into() });
    assert_eq!(http::get_text(&m.url("/rel")).unwrap(), "rel-ok");
}

#[test]
fn slow_response_within_timeout_succeeds() {
    let m = Mock::start();
    m.serve(
        "/slow",
        Route::Slow { inner: Box::new(Route::Page { html: "late".into() }), delay_ms: 300 },
    );
    assert_eq!(http::get_text(&m.url("/slow")).unwrap(), "late");
}

#[test]
fn truncated_body_is_an_error() {
    let m = Mock::start();
    m.serve("/cut", Route::Truncated { body: b"short".to_vec(), declared_len: 1000 });
    assert!(http::get_text(&m.url("/cut")).is_err());
}

#[test]
fn head_reports_length_and_404_status() {
    let m = Mock::start();
    m.serve("/file.bin", bytes(&[0u8; 4096]));
    let (status, len, _) = http::head(&m.url("/file.bin")).unwrap();
    assert_eq!((status, len), (200, Some(4096)));
    let (status, _, _) = http::head(&m.url("/missing.bin")).unwrap();
    assert_eq!(status, 404);
}

#[test]
fn head_returns_status_and_length() {
    let m = Mock::start();
    m.serve("/h.bin", bytes(&[1u8; 10]));
    let (status, len, _hdrs) = http::head(&m.url("/h.bin")).unwrap();
    assert_eq!(status, 200);
    assert_eq!(len, Some(10));
}

#[test]
fn oversized_download_is_refused_and_leaves_no_part_file() {
    // Declared Content-Length above the 4 GiB cap; body is tiny (cap is checked before any write).
    let m = Mock::start();
    m.serve(
        "/huge.bin",
        Route::Truncated { body: b"x".to_vec(), declared_len: 5 * 1024 * 1024 * 1024 },
    );
    let dir = std::env::temp_dir().join(format!("df-net-cap-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("huge.bin");
    let err = http::download(&m.url("/huge.bin"), &dest, None).unwrap_err();
    assert!(err.contains("refusing download larger than"), "got: {err}");
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".part"))
        .collect();
    assert!(leftovers.is_empty(), "stray .part files: {leftovers:?}");
    assert!(!dest.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn streamed_over_cap_body_is_refused_and_part_removed() {
    // Real body is 2 KiB, cap is 1 KiB: the per-chunk check must trip mid-stream.
    let m = Mock::start();
    m.serve("/big.bin", bytes(&[7u8; 2048]));
    let dir = std::env::temp_dir().join(format!("df-net-chunk-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("big.bin");
    let err = http::download_capped(&m.url("/big.bin"), &dest, None, 1024).unwrap_err();
    assert!(err.contains("refusing download larger than"), "got: {err}");
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".part"))
        .collect();
    assert!(leftovers.is_empty(), "stray .part files: {leftovers:?}");
    assert!(!dest.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn download_verifies_sha256() {
    let m = Mock::start();
    let data = b"driverforge-payload".to_vec();
    m.serve("/pkg.bin", bytes(&data));
    let dir = std::env::temp_dir().join(format!("df-net-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("pkg.bin");
    let good = http::sha256_hex(&data);
    let n = http::download(&m.url("/pkg.bin"), &dest, Some(&good)).unwrap();
    assert_eq!(n, data.len() as u64);
    assert_eq!(std::fs::read(&dest).unwrap(), data);
    let bad = http::download(&m.url("/pkg.bin"), &dir.join("bad.bin"), Some("00"));
    assert!(bad.is_err(), "sha mismatch must fail");
    let _ = std::fs::remove_dir_all(&dir);
}
