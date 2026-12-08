#!/usr/bin/env python3
"""Phase 6 fix-ups for the 4 test failures in phase6-test.log (bin tests).
Runs ON the PC, in the source dir, after patch6.py. Reuses patch6.patch.
"""
import sys
sys.path.insert(0, '.')
from patch6 import patch

patch("catalog.rs", [
    # NoHwid needs an empty hardware_ids vec, not vec![""] (one empty
    # string still counts as "has a hardware id", so route() said Catalog).
    (r"""        let cases: Vec<(Device, Route)> = vec![
            (mk("media", "Acme", r"PCI\VEN_1234&DEV_5678", Some("1.0"), 0), Route::Catalog),
            (mk("media", "Acme", r"PCI\VEN_1234&DEV_5678", None, 0), Route::Catalog),
            (mk("volume", "Acme", r"PCI\VEN_1234&DEV_5678", Some("1.0"), 28), Route::Catalog),
            (mk("volume", "Acme", r"PCI\VEN_1234&DEV_5678", Some("1.0"), 0), Route::UncoveredClass),
            (mk("media", "Microsoft", r"PCI\VEN_1234&DEV_5678", Some("1.0"), 0), Route::WindowsUpdateOnly),
            (mk("display", "AMD", r"PCI\VEN_1002&DEV_1234", Some("1.0"), 0), Route::Amd),
            (mk("display", "NVIDIA", r"PCI\VEN_10DE&DEV_1234", Some("1.0"), 0), Route::Nvidia),
            (mk("system", "Acme", r"ROOT\FOO\0000", Some("1.0"), 0), Route::RootVirtual),
            (mk("media", "Acme", "", Some("1.0"), 0), Route::NoHwid),
        ];
""",
     r"""        let mut cases: Vec<(Device, Route)> = vec![
            (mk("media", "Acme", r"PCI\VEN_1234&DEV_5678", Some("1.0"), 0), Route::Catalog),
            (mk("media", "Acme", r"PCI\VEN_1234&DEV_5678", None, 0), Route::Catalog),
            (mk("volume", "Acme", r"PCI\VEN_1234&DEV_5678", Some("1.0"), 28), Route::Catalog),
            (mk("volume", "Acme", r"PCI\VEN_1234&DEV_5678", Some("1.0"), 0), Route::UncoveredClass),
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
""", 1),
])

patch("staging.rs", [
    # stage_one: use the downloader's own URL rule (https + host allowlist,
    # test-only loopback mock allowed under cfg(test)) instead of a bare
    # https-prefix check that rejects the loopback test server.
    (r"""    if !c.url.to_ascii_lowercase().starts_with("https://") {
        return Err("no downloadable https URL for this update".into());
    }
""",
     r"""    // Same URL rule as the downloader itself (https + host allowlist, with
    // the test-only loopback mock allowed under cfg(test)).
    if let Err(e) = crate::http::scheme_ok(&c.url) {
        return Err(e);
    }
""", 1),
    # Safe-component test: no ".." COMPONENT (no traversal), not substring —
    # ".." may legitimately appear inside one safe name such as "_.._evil".
    (r"""        let weird = Candidate { vendor: "a/b".into(), component: "..\\..\\evil".into(), ..cand("https://x/y.exe", InstallKind::ExeSilent) };
        let d2 = stage_dir_for(root, &weird);
        assert!(!d2.to_string_lossy().contains(".."), "{}", d2.display());
""",
     r"""        let weird = Candidate { vendor: "a/b".into(), component: "..\\..\\evil".into(), ..cand("https://x/y.exe", InstallKind::ExeSilent) };
        let d2 = stage_dir_for(root, &weird);
        // No ".." path component (no traversal), even though ".." may appear
        // inside one safe component name such as "_.._evil".
        assert!(d2.components().all(|c| c.as_os_str().to_string_lossy() != ".."), "{}", d2.display());
        assert!(d2.starts_with(root), "{}", d2.display());
""", 1),
])

patch("http.rs", [
    # Expose the downloader's URL rule so staging enforces exactly the same
    # rule (https + host allowlist) instead of its own weaker prefix check.
    (r"""fn scheme_ok(url: &str) -> Result<(), String> {""",
     r"""pub(crate) fn scheme_ok(url: &str) -> Result<(), String> {""", 1),
])

print("ALL PATCH6B FIXES APPLIED")
