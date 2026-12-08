# REVIEW-GCC (RevGcc, read-only)

Scope: src/gcc.rs, gcc_detect.rs, gcc_sources.rs, gcc_latest.rs, gcc_pkg.rs, gcc_install.rs, gcc_drivers.rs, gcc_launch.rs, install_guard.rs. Installer.rs re-review pending (see end).
Method: read source end to end, traced chain detect -> latest -> fetch -> install -> launch. No builds run (tree does not compile at review time: nvapp::launch_verified missing, other owners' in-progress edits). No installs run.

Status: NOT APPROVED. Blocking items open.

## Real-time progress (orchestrator binding requirement)
- gcc_install.rs:37-55 step lines + `with_heartbeat` (lines 59-77): PASS. Heartbeat thread stops via channel and is joined before the final "done/reboot needed/failed" line.
- gcc.rs:101-104 download and install step lines: PASS.
- gcc_pkg.rs:41 download uses `http::console_progress` callback (http.rs:291-292): PASS in wiring; per-2 s cadence not verified by run.
- gcc_launch.rs: OPEN. No progress lines in the launch waits (IDLE 5 s, WINDOW 30 s per attempt). Owner GccLaunch is not in the current roster; orchestrator must assign.

## Re-review (wave 2)
- Item 1 (gcc_detect exe filter): CLOSED. gcc_detect.rs:84-89 `is_gcc_exe_name`, used by find_gcc_exe.
- Item 7 (roots, HKCU): CLOSED. gcc_detect.rs:23, 58-61.
- Item 9 (file-scan doc): CLOSED. gcc_detect.rs:129.
- gcc_install.rs Authenticode gate (item new, SecGcc): PASS. check_signer exact match, lines 33-55.
- Item 2 (gcc_launch duplicate instance / window false-negative): OPEN. launch_verified still relaunches without live-instance check. gate_signer (324-332) and reboot guard PASS.
- Item 3 (LATEST empty, GOAL 2): OPEN, documented gap (GAPS 12a). Not approvable as GOAL-complete.
- Item 4 (no sha256, GccLatest): OPEN (SecGcc IMPORTANT, same root).
- Item 5 (gcc.rs work dir cleanup/shared dir): OPEN (SecGcc BLOCKING).
- Item 6 (host allowlist): CLOSED for gcc_latest.rs (SecGcc, lines 130-140). Net to add www.gigabyte.com to http.rs ALLOWED_HOSTS.
- installer.rs re-review: pending, cargo test installer reported 20 passed (Inst). Not independently run.

## Blocking

1. [BLOCKING] src/gcc_detect.rs:81 (owner GccDetect). `find_gcc_exe` accepts any `GCC*.exe` or `*CONTROL*CENTER*.exe` without the exclusions used in gcc_launch.rs:24 (`unins`, `setup`, `update`, `crash`). Failure: install dir contains `GCCUninstall.exe` or `GCC_Update.exe` found first -> `detect().exe` returns it -> gcc.rs/launch opens uninstaller/updater, not GCC. Fix: one shared `is_gcc_exe_name` filter, used by both files.

2. [BLOCKING] src/gcc_launch.rs:267-290 (owner GccLaunch). `launch_verified` treats a window as Ready/ErrorDialog only if its owner pid image lives under `exe.parent()` (`pid_runs_under`, line 239-254). Failure A: GCC starts from a launcher that spawns the real window from another folder -> Pending both attempts -> returns Err "reinstall needed" on a good install. Failure B: relaunch (line 282) starts a second instance while the first is still alive -> duplicate GCC windows. Failure C: crash dialog owned by `WerFault.exe` (outside dir) -> not seen as ErrorDialog -> reported as Pending. Fix: before relaunch, check whether a process from that image is already running and reuse it; count windows whose title matches GCC as well as pid-under-dir; include WerFault-titled dialogs (title check only for those).

3. [BLOCKING] src/gcc_drivers.rs:24 (owner GccDrivers, research GccResearch). `LATEST` is empty, so `check()` never emits a GIGABYTE component candidate. GOAL item 2 (Performance/Storage Library, A.I. Snatch, RGB/GIO/ACPI-WMI, chipset/audio/LAN) is unmet. Fix: fill from qa/gcc/RESEARCH-S4.md with verified URL/version/silent args, or record the gap in GAPS.md and report it as not-done to the orchestrator. Not approvable as-is for GOAL 2.

## Important (fix before approval)

4. [SUGGESTION -> upgrade to BLOCKING if GccResearch confirms no hash] src/gcc_latest.rs:50 (owner GccLatest). `sha256` is always `None`, so `gcc_pkg::fetch` (gcc_pkg.rs:32-36) never reuses or hash-checks a download; Authenticode (gcc_pkg.rs:69) is the only integrity gate. Re-run after a failed install re-downloads ~861 MB. Fix: take the hash from the research table when verified, else keep Authenticode-only and say so in the report.

5. [SUGGESTION] src/gcc.rs:96 (owner GccProvider). Fixed work dir `%TEMP%\driverforge-gcc` is never cleaned after success (~861 MB left behind) and two concurrent runs share it. Fix: remove `extract-*` and the package after a successful install; use a per-run subdir.

6. [SUGGESTION] src/gcc_latest.rs:115-122 (owner GccLatest, SecGcc informed). `absolute()` accepts any https host scraped from the page. Fix: host allowlist (download.gigabyte.com, dlcdnets.gigabyte.com) before the URL is used.

7. [SUGGESTION] src/gcc_detect.rs:14 (owner GccDetect). `GIGABYTE_ROOTS` hardcodes `C:\Program Files`; use `ProgramFiles` / `ProgramFiles(x86)` env vars like gcc_launch.rs:71-77. Also Uninstall scan is HKLM only (lines 42-61); per-user (HKCU) GCC installs are missed.

8. [SUGGESTION] src/gcc.rs:29 + src/gcc_drivers.rs:63 (owner GccProvider/GccDrivers). `is_gigabyte()` runs WMI board query twice per check. Cache once in `check()`.

9. [SUGGESTION] Path values from gcc_detect (`exe`, `install_dir`) are registry or file-scan results. Per GccResearch2 (RESEARCH-S4B.md), GCC InstallLocation and UninstallString are empty on this PC, so the exe path is a file-scan result, not a registry result. Doc comment in gcc_detect.rs should say so (owner GccDetect).

10. [SUGGESTION] Tests: no offline test covers `launch_verified` window classification (gcc_launch.rs:189-290) or the duplicate-instance path (item 2). Add a `classify` test per case (owner GccLaunch/QaGcc).

## Verified OK (no action)
- gcc_pkg.rs: https-only (27), zip-slip guard (100-116), expansion cap (124), size check (42-47), Authenticode signer must contain "gigabyte" (70, 184-226), tests cover these.
- gcc_install.rs: silent Inno args, exit code map (56-62), version re-probe (63-79), reboot codes 3010/1641, timeout via install_guard (52).
- gcc_latest.rs: parse picks highest version, rejects relative links (tests at 157-225).
- gcc_drivers.rs: match skips GCC itself (34), newer-only (38), dedup (41).
- install_guard.rs: timeout kills tree via taskkill /T /F then child (38-42); no shell; output nulled.
- gcc.rs: dry-run never fetches (86); idempotence: GCC candidate only if `is_newer(latest, installed)` (63-68); tests pass per owner.

## Pending
- src/installer.rs (Inst, cl-gpf5z8): re-review after tree compiles. Need `CARGO_TARGET_DIR=.targets/g7 cargo test installer` green. Not run yet.

## Re-review
Will re-check items 1-3 after owner fixes and re-run `cargo test gcc` and `cargo test installer` once tree compiles.
