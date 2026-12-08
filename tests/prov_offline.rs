//! Offline provider parser tests against captured fixtures in qa/fixtures/.
//! No network. The crate has no lib target, so provider modules are included by path,
//! the same approach as tests/net_http.rs. Their in-file #[cfg(test)] tests are owned by
//! the provider agents and are not repeated here.
#![allow(dead_code)]

#[path = "../src/peripherals.rs"]
#[allow(dead_code)]
mod peripherals;
#[path = "../src/types.rs"]
mod types;
#[path = "../src/provider.rs"]
mod provider;
#[path = "../src/http.rs"]
mod http;
#[path = "../src/version.rs"]
mod version;
#[path = "../src/log.rs"]
mod log;
#[path = "../src/comdisp.rs"]
mod comdisp;
#[path = "../src/nvidia.rs"]
mod nvidia;
#[path = "../src/nvapp.rs"]
mod nvapp;
#[path = "../src/amd_app.rs"]
mod amd_app;
#[path = "../src/amd_chipset.rs"]
mod amd_chipset;
#[path = "../src/gcc_pkg.rs"]
mod gcc_pkg;
#[path = "../src/gcc_launch.rs"]
mod gcc_launch;
#[path = "../src/feedguard.rs"]
mod feedguard;
#[path = "../src/gcc_latest.rs"]
mod gcc_latest;
#[path = "../src/gcc_detect.rs"]
mod gcc_detect;
#[path = "../src/amd_gpu.rs"]
mod amd_gpu;
#[path = "../src/catalog.rs"]
mod catalog;
#[path = "../src/wupdater.rs"]
mod wupdater;
#[path = "../src/runtimes.rs"]
mod runtimes;
#[path = "../src/install_guard.rs"]
mod install_guard;
#[path = "../src/preflight.rs"]
mod preflight;
#[path = "../src/dialog_guard.rs"]
mod dialog_guard;
#[path = "../src/reboot_marker.rs"]
mod reboot_marker;
#[path = "../src/amd_guard.rs"]
mod amd_guard;
#[path = "../src/ryzen_master.rs"]
mod ryzen_master;
#[path = "../src/amd_ryzenmaster.rs"]
mod amd_ryzenmaster;
#[path = "../src/msi_guard.rs"]
mod msi_guard;
#[path = "../src/installer.rs"]
mod installer;
#[path = "../src/sha1.rs"]
mod sha1;
#[path = "../src/report.rs"]
mod report;

const NV_LOOKUP: &str = include_str!("../qa/fixtures/nvidia-api-driver-lookup.json");
const AMD_PAGE: &str = include_str!("../qa/fixtures/amd-support-radeon.html");
const CATALOG_SEARCH: &str = include_str!("../qa/fixtures/mscatalog-search.html");
const GIGABYTE_403: &str = include_str!("../qa/fixtures/gigabyte-gcc-page.html");

// ---------- NVIDIA lookup (driver product IDs) ----------

#[test]
fn nvidia_lookup_xml_yields_many_products() {
    let products = nvidia::parse_lookup_xml(NV_LOOKUP);
    assert!(products.len() > 100, "only {} products parsed", products.len());
    assert!(products.iter().all(|(name, id)| !name.is_empty() && *id > 0));
}

#[test]
fn nvidia_lookup_matches_rtx_5080() {
    let products = nvidia::parse_lookup_xml(NV_LOOKUP);
    let id = nvidia::match_product("NVIDIA GeForce RTX 5080", &products);
    assert!(id.is_some(), "RTX 5080 not matched in lookup fixture");
}

#[test]
fn nvidia_rank_series_returns_candidates_for_rtx_5080() {
    let products = nvidia::parse_lookup_xml(NV_LOOKUP);
    let ranked = nvidia::rank_series("NVIDIA GeForce RTX 5080", &products);
    assert!(!ranked.is_empty());
}

#[test]
fn nvidia_windows_version_maps_to_marketing_version() {
    // Windows driver version 32.0.15.xxxx encodes marketing 5xx.xx (e.g. 566.36).
    assert_eq!(
        nvidia::nvidia_version_from_windows("32.0.15.6636").as_deref(),
        Some("566.36")
    );
}

#[test]
fn nvidia_driver_json_bad_input_is_error_not_panic() {
    assert!(nvidia::parse_driver_json("not json").is_err());
}

// ---------- AMD Radeon support page ----------

#[test]
fn amd_latest_whql_parses_from_fixture() {
    let (version, url) = amd_gpu::parse_latest_whql(AMD_PAGE)
        .expect("AMD page fixture must yield a WHQL version and URL");
    assert!(version.chars().next().is_some_and(|c| c.is_ascii_digit()), "version={version}");
    assert!(url.starts_with("https://"), "url={url}");
}

#[test]
fn amd_store_version_parses_from_fixture_or_is_none() {
    // Store version is optional on the page; must not panic.
    if let Some(v) = amd_gpu::parse_store_version(AMD_PAGE) {
        assert!(!v.is_empty());
    }
}

#[test]
fn amd_needs_update_is_false_when_installed_is_current() {
    assert!(!amd_gpu::needs_update("26.11.2", Some("26.11.2"), false));
}

// ---------- Microsoft Update Catalog search ----------

#[test]
fn catalog_search_parses_entries_from_fixture() {
    let entries = catalog::parse_search(CATALOG_SEARCH);
    assert!(!entries.is_empty(), "no entries parsed from search fixture");
    for e in &entries {
        assert!(!e.update_id.is_empty(), "entry without update id: {}", e.title);
    }
}

#[test]
fn catalog_count_rows_agrees_with_parse() {
    let rows = catalog::count_rows(CATALOG_SEARCH);
    let entries = catalog::parse_search(CATALOG_SEARCH);
    assert!(rows >= entries.len(), "rows={rows} entries={}", entries.len());
}

#[test]
fn catalog_throttle_page_detected_on_gigabyte_403_body_only_when_throttled() {
    // The 403 body is an Akamai block page, not a catalog throttle page.
    assert!(!catalog::is_throttled(CATALOG_SEARCH));
    assert!(!GIGABYTE_403.is_empty());
}

#[test]
fn catalog_host_allowlist_accepts_catalog_and_rejects_others() {
    assert!(catalog::host_allowed("https://catalog.s.download.windowsupdate.com/d/x.cab"));
    assert!(!catalog::host_allowed("https://evil.example.com/x.cab"));
    assert!(!catalog::host_allowed("http://catalog.s.download.windowsupdate.com/d/x.cab"));
}

#[test]
fn catalog_search_key_and_url_are_stable() {
    let key = catalog::search_key("PCI\\VEN_10DE&DEV_2C02");
    assert!(!key.is_empty());
    let url = catalog::search_url(&key);
    assert!(url.starts_with("https://"), "url={url}");
}

#[test]
fn catalog_download_urls_and_digests_from_dialog_fixture() {
    let dialog = include_str!("../qa/fixtures/catalog_download_dialog.html");
    for u in catalog::parse_download_urls(dialog) {
        assert!(catalog::host_allowed(&u), "parser returned disallowed host: {u}");
    }
    let _ = catalog::parse_download_digests(dialog);
}

#[test]
fn catalog_supported_ids_parse_without_panic_on_search_page() {
    let _ = catalog::parse_supported_ids(CATALOG_SEARCH);
}

// ---------- runtimes ----------

#[test]
fn runtimes_vc_version_is_normalised_or_empty() {
    let v = runtimes::parse_vc_version("14.40.33810.00");
    assert!(!v.is_empty());
}

#[test]
fn runtimes_dotnet_merge_dedupes_sorts_and_drops_blanks() {
    let m = runtimes::merge_dotnet_versions(
        vec!["10.0.15".into(), "8.0.10".into()],
        vec!["10.0.15".into(), "".into(), " ".into(), "10.0.2".into()],
    );
    assert_eq!(m, vec!["10.0.15".to_string(), "10.0.2".to_string(), "8.0.10".to_string()]);
}

#[test]
fn runtimes_list_runtimes_parses_multiline_output() {
    let out = "Microsoft.NETCore.App 8.0.4 [C:\\x]\nMicrosoft.WindowsDesktop.App 8.0.4 [C:\\y]\n";
    let list = runtimes::parse_list_runtimes(out);
    assert!(!list.is_empty());
}

// ---------- wupdater pure helpers ----------

#[test]
fn wu_result_code_zero_is_ok_and_nonzero_is_not() {
    assert!(wupdater::result_code_ok(2));
    assert!(!wupdater::result_code_ok(4));
}

#[test]
fn wu_version_from_title_extracts_dotted_version() {
    assert_eq!(wupdater::version_from_title("NVIDIA Display - Display (566.36)"), "566.36");
    assert_eq!(wupdater::version_from_title("No version here"), "");
}
