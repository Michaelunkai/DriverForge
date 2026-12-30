# qa/RESULTS.md (QaFixtures log)

## Fixtures captured (qa/fixtures/, see INDEX.md)

| Date | File | Result |
|---|---|---|
| 2026-11-20 | nvidia-api-driver-lookup.json | captured, 93327 B, real NVIDIA lookup XML |
| 2026-11-20 | amd-support-radeon.html | captured, 830100 B, real AMD drivers page |
| 2026-11-20 | mscatalog-search.html | captured, 131078 B, real Catalog search HTML |
| 2026-11-20 | gigabyte-gcc-page.html | captured, 427 B, Akamai 403 body (negative fixture) |
| 2026-11-20 | nvidia-app-product-page.html | captured, 287550 B, https://www.nvidia.com/en-us/software/nvidia-app/ with browser UA. Contains x64 link us.download.nvidia.com/nvapp/client/11.0.9.585/x64/NVIDIA_app_v11.0.9.585_x64.exe (exe not captured). Source of the NvApp version regex. |
| 2026-11-20 | amd chipset page (amd_chipset.rs PAGE_URL) | URL verified: https://www.amd.com/en/support/downloads/drivers.html/chipsets/am5/x870.html returns HTTP 200 on HEAD with browser UA (QaFixtures check). Body not captured. |

## Observed by others (reported by CoreMain, not reproduced by QaFixtures)
- `DriverForge --scan-only --dry-run` did not finish: exit 124 after 600 s, hung in the Windows Update driver sweep (src/wupdater.rs, owner Wu), after the online vendor checks. Violates the never-hang requirement. Needs a repro in QaE2e/NoDoubt runs.

## Test runs reported by owners (not reproduced by QaFixtures)
- QaMock: `CARGO_TARGET_DIR=.targets/qamock cargo test --test net_http` -> 29 passed, 0 failed, 1 ignored (live network). Full `cargo test` not run by QaMock.

- NvApp: `fixture_product_page_yields_latest` (src/nvapp.rs) parses nvidia-app-product-page.html and expects 11.0.9.585. `cargo test --bin DriverForge nvapp` -> 7 passed, 0 failed, 1 ignored. Caveat: pinned to this captured version; it fails once NVIDIA publishes a newer page, so refresh the fixture and expectation together.

- QaGcc: `CARGO_TARGET_DIR=.targets/g8-qagcc cargo test --test gcc_flow` -> 5 passed, 0 failed (184 s). Covers --help, unknown flag exit 64, gigabyte dry-run exit stability, --no-gcc. NOT covered: 403, truncation, bad hash, zip-slip, timeout, exit 3010. Bin-only crate, so these need in-module tests or an approved loopback mock.

- QaE2e: `tests/e2e.rs` 5/5 pass (362 s); `qa/e2e/run.sh` GREEN 6/6 (dry-run only, no install or launch). Scan takes about 6 min, which is close to the 600 s hang CoreMain reported. Compare timings before calling the hang fixed. Details in qa/e2e/RESULTS.md.

- QaCore: `tests/core_cli.rs` 15/15 pass (1087.7 s). Scan variants (`--scan`, `/scan`, `-s`) each exit 1 in about 362 s. The cause of exit 1 is not established, because the scan report was not captured. Open for NoDoubt: whether to add a `--json` cause check.

## Open
- NVIDIA App latest manifest URL needed from NvApp/GccResearch before a fixture can be captured.
- AMD chipset page URL needed from AmdChip.
- GCC release page: gigabyte.com blocks non-browser clients; only the 403 body is real.
