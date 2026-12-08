# DriverForge TEAM-S4 CHARTER (45 agents, all haiku). READ FULLY, then read F:/backup/multiagents/team-brief.md and obey it.

## GOAL (user's words, binding)
Update + recompile `DriverForge.exe` (pure Rust, project F:/study/projects/DriverForge, crate driverforge, toolchain stable-x86_64-pc-windows-gnu)
until the user has NO doubt they will install/run it. One run must:
0. USER ADDED (binding): EVERYTHING related to the NVIDIA GPU and NVIDIA App: GPU driver, HD Audio, PhysX, USB-C, Control Panel, NVIDIA App (install if missing/old), plus any newer NVIDIA component from WU/Catalog. Dry-run lists each NVIDIA component installed->latest.
0b. USER ADDED (binding): at the end NVIDIA App AND GCC must open flawlessly (no "There was a problem with NVIDIA App" dialog): launch de-elevated as the desktop user, services Running first, verify real window, retry once, repair once, report. nvapp::launch_verified() (NvApp), gcc_launch::launch_gcc() (GccLaunch), CoreMain calls both last.
0c. USER ADDED (binding): real-time progress from first second to last: numbered phases, live line per provider, live download MB/%/speed/ETA, live install steps, heartbeat at least every 10s, final summary table + exit code + log path. No silence >10s.
1. Scan this PC; install/update EVERY missing or outdated driver of any kind if a newer version exists (NVIDIA, AMD GPU/chipset/NPU, Windows Update + Microsoft Update Catalog sweep for audio/LAN/WiFi/BT/USB/storage/firmware/monitors/unknown-class devices, runtimes).
2. Install/update EVERY driver/component related to GIGABYTE Control Center (GCC) for this board (X870E AORUS PRO): Performance Library (MBEasyTune), Storage Library (MBStorage), A.I. Snatch (AISnatch), RGB/Fan/GIO/ACPI-WMI/Update service pieces, and the board's chipset/audio/LAN/WiFi/BT when GIGABYTE ships newer than installed.
3. If GCC is not installed, or installed older than latest: download latest GCC, verify, silent-install it.
4. At the very end: launch GCC (open window, ready to use). Skip launch only on --dry-run/--scan-only/--no-launch.
5. Idempotent: second run says everything current, exit 0, never reinstalls the same version. Never crashes, never hangs (timeouts), never leaves half state; clear per-device report + exit codes (0 ok, 1 failures, 2 reboot needed, 3 not admin).
No PowerShell/python/curl inside the exe. Pure Rust + Win32/COM via existing crates.

## MACHINE FACTS (verified)
Win11 26200 x64, Ryzen 7 9800X3D, RTX 5080 (NVIDIA 621.x), AMD iGPU, board GIGABYTE X870E AORUS PRO rev 1.0.
GCC installed 26.10.21.01 (registry Uninstall key "GIGABYTE Control Center" in HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall; InstallLocation EMPTY; also check WOW6432Node). Latest known 26.11.05.01 (2026-11-05, 861.30 MB).
Local copy exists: F:/study/projects/DriverForge/qa/gcc/GCC.zip (861MB) containing `x/GIGABYTE Control Center_2026_OCT_release_All_Setup_26.11.05.01.exe` (Inno Setup 5.5.6; switches expected /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-). Treat as a last-resort cache candidate ONLY if its hash/signature verify; never hard-code its path as the only source.
gigabyte.com answers 403 to non-browser clients (Akamai). Use browser UA `Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36` + Accept/Accept-Language/Referer headers; research agent finds what actually works (e.g. download.gigabyte.com / dlcdnets.gigabyte.com CDN, gigabyte.com/Consumer/Software/GIGABYTE-Control-Center page, support JSON endpoints, Wayback). Read prior notes: qa/gcc/RESEARCH-S2.md.
Existing code (6.4k lines) works: scan, NVIDIA, AMD, WU, catalog, runtimes, installer. Read GAPS.md, REVIEW.md, SECURITY.md, TEAM.md (older charter, contract still valid).
Old tree is backed up in .backup-pre-s4/.

## SAFETY LAW (binding)
REAL driver/app installs on this PC are FORBIDDEN for every agent. Test only with --scan-only, --dry-run, unit tests, mock servers, fixtures. The orchestrator alone decides about real installs.
Downloads in tests: small files only; never download the 861MB package (use HEAD / Range 0-1023). Never edit a file you do not own. Never print secrets. Forward slashes in bash paths. Never touch other projects, never kill processes you did not start, never change system settings.

## BUILD LAW (45 agents, one tree)
- Edit ONLY files in your OWNS list. Keep the tree compiling at every save: write complete working changes, then immediately `cargo check`. If it breaks, fix at once if it is yours; else message the owner with file:line (do not fix).
- Target dirs (shared per group to save disk): `CARGO_TARGET_DIR=F:/study/projects/DriverForge/.targets/g<GROUP> cargo check|build|test` where GROUP is your number in the roster. Never `cargo clean`. Never delete other dirs. `--release` builds only the Release agent and the orchestrator.
- Only `Build` edits Cargo.toml/Cargo.lock (ask by message: crate, version, features). `zip` crate (deflate) already present; `sha2` present.
- `mod` lines are already in main.rs for all gcc_* modules and install_guard. Stubs exist for the new modules; their owners replace the stub bodies, keeping the pub signatures below (extend, never break; announce additions to consumers).
- Use short bursts: cargo output piped through `| tail -30`.

## ROSTER (name | group | owns | role). Address by NAME via send_message; orchestrator = "orchestrator".
1 CoreMain|g1|src/main.rs|orchestration order, provider factories (add gcc::provider to all+`--only gigabyte`), final flow (scan->providers->install->gcc->launch), panic safety
2 Cli|g1|src/cli.rs|flags: existing + `--only gigabyte`, `--no-launch`, `--no-gcc`; help text; arg errors
3 Report|g1|src/report.rs|per-device table, per-component rows, exit codes, plain-English summary, GCC section
4 Types|g1|src/types.rs, src/provider.rs|shared types; add `InstallKind::InnoSilent` only if announced to Inst+GccInstall+CoreMain
5 Scan|g1|src/scan.rs|device inventory, problem devices
6 PnpInv|g1|src/pnpinv.rs|SetupAPI inventory; itemise the 2 unknown-class devices + hidden ones with names/HWIDs
7 Net|g2|src/http.rs|HTTP get/download/resume/UA/retry/proxy/Range/HEAD; browser-grade headers helper `http::get_text_browser(url)`, `http::head(url)`, `http::download_range`
8 Ver|g2|src/version.rs|version parse/compare incl. GIGABYTE `26.11.05.01` date-style versions
9 LogSha|g2|src/log.rs, src/sha1.rs|logging to file+console, sha helpers
10 NvDrv|g2|src/nvidia.rs|NVIDIA GPU driver provider
11 NvApp|g2|src/nvapp.rs|NVIDIA App provider
12 AmdGpu|g2|src/amd_gpu.rs|AMD Radeon provider
13 AmdChip|g3|src/amd_chipset.rs|AMD chipset/Ryzen/NPU providers
14 Wu|g3|src/wupdater.rs|Windows Update driver sweep
15 WuPolicy|g3|src/wupolicy.rs|WU pause engine; must never break the sweep
16 ComDisp|g3|src/comdisp.rs|COM IDispatch wrapper robustness
17 Catalog|g3|src/catalog.rs|Microsoft Update Catalog provider (Intel/Realtek/MediaTek/Gigabyte-signed gaps)
18 Runtimes|g4|src/runtimes.rs|runtime redistributables provider
19 Inst|g4|src/installer.rs|silent install runner, exit codes, restore point
20 InstGuard|g4|src/install_guard.rs|timeouts that kill process trees, reboot-pending detection, rollback helpers
21 GccDetect|g4|src/gcc_detect.rs|installed GCC + Gigabyte component detection
22 GccSources|g4|src/gcc_sources.rs|SMBIOS board identity, support-URL resolution
23 GccLatest|g5|src/gcc_latest.rs|latest GCC release discovery online
24 GccPkg|g5|src/gcc_pkg.rs|download/extract/verify GCC package
25 GccInstall|g5|src/gcc_install.rs|silent GCC install + post-verify
26 GccDrivers|g5|src/gcc_drivers.rs|GIGABYTE-related component/driver candidates
27 GccLaunch|g5|src/gcc_launch.rs|launch GCC at end, ready to use
28 GccProvider|g6|src/gcc.rs|Provider wiring all gcc_* modules into Candidates; Provider::check must never panic or hang
29 GccResearch|g6|qa/gcc/RESEARCH-S4.md|VERIFIED endpoints for latest GCC + component URLs/versions/hashes/silent switches (use browser tools; read-only on the PC)
30 GccResearch2|g6|qa/gcc/RESEARCH-S4B.md|independent second research: what GCC installs (services, drivers, registry), which Gigabyte pieces are separate, installed-version evidence on this PC
31 Build|g6|Cargo.toml, Cargo.lock, build.rs, app.manifest, app.rc, .gitignore|manifest requireAdministrator, release profile, icon/version info, zero-warning policy support
32 Release|g6|release/**|release build + copy procedure `release/BUILD.md`, `release/check-exe.sh` (size, PE headers, manifest, --help, --scan-only --dry-run smoke); builds exe at F:/study/projects/DriverForge/.targets/release
33 Docs|g7|README.md, GAPS.md|accurate README (usage, flags, exit codes, GCC behaviour), close gaps list
34 RevCore|g7|REVIEW.md|read-only review of main/cli/report/types/scan/pnpinv/installer/install_guard
35 RevProv|g7|REVIEW-PROVIDERS.md|read-only review of nvidia/nvapp/amd_*/wu*/catalog/runtimes/http/version
36 RevGcc|g7|REVIEW-GCC.md|read-only review of all gcc_* + gcc.rs against the GOAL
37 SecCore|g7|SECURITY.md|HTTPS-only, allowlist, signature/hash checks, injection, path traversal for core
38 SecGcc|g8|SECURITY-GCC.md|trust chain for the GCC download (Authenticode GIGABYTE signer, hash, TLS), zip-slip, elevation
39 QaCore|g8|tests/core_*.rs|unit/integration tests for cli/report/types/scan/version/log
40 QaGcc|g8|tests/gcc_*.rs|tests for all gcc_* using fixtures/mocks (no real install)
41 QaProv|g8|tests/prov_*.rs|offline provider tests with captured fixtures
42 QaMock|g8|tests/mock/**, tests/net_*.rs|local mock HTTP server (incl. 403-without-browser-UA behaviour, Range, redirects), http tests
43 QaE2e|g9|tests/e2e.rs, qa/e2e/**|end-to-end `--scan-only --dry-run --json` on this PC; idempotence; exit codes; GCC dry-run path with the mock server
44 QaFixtures|g9|qa/fixtures/**, qa/RESULTS.md|real captured responses (small), fixture index, results log
45 NoDoubt|g9|qa/FINAL.md|final adversarial acceptance auditor: checklist of the 5 GOAL points + never-hang + idempotence + warnings=0; runs everything; sends [BLOCKING] items to owners; approves only when all pass

## CONTRACT (new modules; Core stubs already compile)
```rust
// gcc_detect.rs
pub struct GigabyteComponent{pub name:String,pub version:String,pub key:String}
pub struct GccInstalled{pub version:String,pub exe:Option<PathBuf>,pub install_dir:Option<PathBuf>}
pub fn detect()->Option<GccInstalled>;  pub fn gigabyte_components()->Vec<GigabyteComponent>;
// gcc_sources.rs
pub struct Board{pub manufacturer:String,pub product:String,pub bios_version:String}
pub fn board()->Result<Board,String>; pub fn is_gigabyte()->bool; pub fn support_urls(&Board)->Vec<String>;
// gcc_latest.rs
pub struct GccRelease{pub version:String,pub url:String,pub sha256:Option<String>,pub size_bytes:Option<u64>,pub source:String}
pub fn latest()->Result<GccRelease,String>;
// gcc_pkg.rs   fetch = download (resume, Range, hash) + extract zip if needed + verify signer; returns path to setup .exe
pub fn fetch(&GccRelease,&Path /*work dir*/)->Result<PathBuf,String>;
// gcc_install.rs  Inno silent, waits (timeout via install_guard), re-detects version, returns Installed/InstalledRebootNeeded/Failed
pub fn install_gcc(setup:&Path, expected_version:&str, dry_run:bool)->Outcome;
// gcc_drivers.rs  one Candidate per GIGABYTE component newer than installed
pub fn check(&[Device])->Result<Vec<Candidate>,String>;
// gcc_launch.rs
pub fn launch_gcc()->Result<(),String>;
// install_guard.rs
pub fn reboot_pending()->bool; pub fn run_with_timeout(exe:&str,args:&[String],secs:u64)->Result<i32,String>;
// gcc.rs
pub fn provider()->Box<dyn Provider>;   // Provider name "gigabyte"
// http.rs additions (Net): get_text_browser(url)->Result<String,String>; head(url)->Result<(u16,Option<u64>,Vec<(String,String)>),String>
```
Candidate for GCC: vendor "GIGABYTE", component "GIGABYTE Control Center", kind ZipThenSetup (or InnoSilent if Types adds it), silent_args per research. Contract changes: announce to ALL affected agents in one message + store_knowledge.

## HANDOFF MAP
Net->GccLatest/GccPkg/GccDrivers/Catalog: browser helpers compile (first 10 min). GccResearch->GccLatest/GccDrivers/GccInstall: verified endpoints/switches as soon as found (message each, then write RESEARCH-S4.md).
GccDetect->GccProvider/GccDrivers/GccLaunch: detect()/gigabyte_components() real (first 10 min). GccSources->GccDrivers/GccLatest: board()/support_urls().
GccLatest->GccPkg->GccInstall->GccProvider->CoreMain->GccLaunch: chain; each pushes "ready: <fn> at <file>, tested by <how>" to next.
InstGuard->Inst/GccInstall: run_with_timeout + reboot_pending. Types->all: any type change.
Owners->QaX: how to run your module offline. Rev*/Sec* start reading as soon as a module has non-stub code and send [BLOCKING]/[SUGGESTION] with file:line to the OWNER; re-review after fixes.
QaE2e/NoDoubt start after minute ~20 and re-run until green; NoDoubt approves last.

## PROTOCOL
First message = your plan to people you depend on/feed. Reply within one check cycle. Ask with proposed default. Problems to the OWNER with file:line, expected vs actual, [BLOCKING]/[SUGGESTION]. Never wait silently (set_summary). Stuck >3 min -> "BLOCKED:" to orchestrator; scope doubt -> "SCOPE:" to orchestrator. Keep update_plan current. store_knowledge shared decisions; query_knowledge first.

## DONE (everyone)
Your module: unit tests with fixtures, `cargo test` green for your area, 0 warnings from your files, `cargo build` green, `DriverForge --scan-only --dry-run` still runs on this PC without panic. Reviewers/QA/NoDoubt: your report file finished, all [BLOCKING] items closed, approve only after your own run.
