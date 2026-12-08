# SECURITY-GCC: GIGABYTE Control Center trust chain

Scope: download, verify, install and launch of GIGABYTE Control Center (GCC).
Files: `src/gcc_latest.rs`, `src/gcc_pkg.rs`, `src/gcc_install.rs`, `src/gcc_launch.rs`,
`src/gcc.rs`, plus the `src/http.rs` and `src/install_guard.rs` paths they use.
Reviewer: SecGcc (read-only). Source was not edited. Status: first audit pass, by reading code.
Build and tests were not run here (tree did not compile at audit time).

## Findings

| # | Sev | Where | Issue | Required fix |
|---|-----|-------|-------|--------------|
| 1 | BLOCKING | `gcc_launch.rs` `launch_verified` / `start_detached` | `ShellExecuteExW` runs from the elevated DriverForge process, so GCC starts elevated. Goal 0b requires de-elevated launch as the desktop user. | Start through the shell as the desktop user (`Shell.Application` `ShellExecute` via explorer), as GccLaunch planned. Verify the result is non-elevated. |
| 2 | BLOCKING | `gcc_launch.rs` `find_gcc_exe` | Any `gcc*.exe` or `*control*center*.exe` under `Program Files\GIGABYTE` (or a Start Menu `.lnk` target) is run elevated with no Authenticode check. A planted file gets admin execution. | Verify Authenticode signer contains GIGABYTE (same gate as `gcc_pkg`) before launch. Refuse on failure. |
| 3 | BLOCKING | `gcc_pkg.rs` `verify_authenticode` / `prepare` | Signer test is substring `gigabyte` on the simple display name (CN). A CA-issued cert with a CN such as "Gigabyte Fake Ltd" passes. | Exact match on the publisher: `GIGABYTE TECHNOLOGY Co., Ltd.` (subject O field or full name). |
| 4 | BLOCKING | `gcc_pkg.rs` / `gcc_install.rs` | Setup exe lives in `%TEMP%\driverforge-gcc` (user-writable). A same-user process can swap it after verify and before run. `install_gcc` runs any path it gets. | Re-verify Authenticode inside `install_gcc` immediately before `run_with_timeout` (GccInstall agreed). Or move the work dir to an admin-only path. |
| 5 | BLOCKING | `gcc_latest.rs` `parse_release` | Installer URL is taken from any `https://` href on the page. Host is not checked against an allowlist. | Accept only allowlisted hosts (`download.gigabyte.com`, plus any other host added to `http.rs` ALLOWED_HOSTS). Reject all others. |
| 6 | IMPORTANT | `gcc_pkg.rs` `fetch_with` | `sha256` is optional. With no hash, Authenticode is the only gate. No hash is pinned anywhere; `latest()` always returns `sha256: None`. | Pin the expected SHA-256 for each release in code (or require it from a trusted source). Keep Authenticode as a second gate. |
| 7 | IMPORTANT | `http.rs` (`get_text_browser`, `head`) | `gigabyte.com` support pages are not in `ALLOWED_HOSTS` (only `download.gigabyte.com`). `latest()` cannot read the pages it is configured to use, so discovery always fails offline. This is a function gap, and it blocks the trust chain from working. | Either allowlist `www.gigabyte.com` (read-only page fetch) or pin the download URL from a verified source. |
| 8 | SUGGESTION | `gcc_pkg.rs` `win::verify_authenticode` | `WTD_REVOKE_NONE`: no revocation check. | Use `WTD_REVOKE_WHOLECHAIN` where the network allows, or document the gap. |
| 9 | SUGGESTION | `gcc_install.rs` | Log path and last 15 log lines are printed in `Failed` messages. No secrets seen in Inno logs, but paths leak. | Show only the log file name (GccInstall agreed). |

## Checked and OK

- **TLS and scheme:** `http.rs` `scheme_ok` requires `https://`. Redirects are followed manually (`redirects(0)`), and every hop is re-checked against the allowlist and https (`http.rs:134-175`). Test `redirect_to_http_rejected` covers this.
- **Host allowlist:** Exact hosts plus suffix matches. Tests cover userinfo tricks (`drivers.amd.com@evil.com`), suffix spoofing and `#` fragments (`http.rs:537-556`).
- **Zip-slip:** `extract_zip` uses `enclosed_name()` and rejects any non-`Normal` component (`gcc_pkg.rs:100-117`). Test `rejects_zip_slip` covers `../`. Symlinks are not created by the zip crate path used.
- **Zip bomb:** total declared size capped at 4 GiB, and each entry read is capped at declared+1 bytes (`gcc_pkg.rs:12,122-135`).
- **Size check:** `size_bytes` checked when present (`gcc_pkg.rs:42-47`).
- **Hash reuse:** A cached package is reused only when its SHA-256 matches the release (`gcc_pkg.rs:32-36`).
- **Command execution:** `run_with_timeout` uses `Command::new(exe).args(args)`. No shell, no `cmd /c`, no string concatenation. Rust quotes each argument (`install_guard.rs:14-19`). Args are fixed constants plus `/LOG=`.
- **Timeout:** 30-minute cap, child killed with `taskkill /T /F` on timeout (`install_guard.rs:52`).
- **Installer switches:** Fixed `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-`. Not user-controlled.
- **Dry-run:** `install_gcc` and `gcc::install` return `DryRun` before any network or process action.
- **Elevation of installer:** Installer inherits DriverForge's token (admin per manifest). No token change is made. Acceptable for install; this is the reason findings 2 and 4 matter.

## Not verified here

- No build or test run (tree does not compile at audit time). All findings are from reading the code.
- No live download and no real Authenticode check on a real GCC package (forbidden by SAFETY LAW; GCC site also returns 403 from this network).
- Real GIGABYTE signer name string not confirmed against a signed binary. Expected: `GIGABYTE TECHNOLOGY Co., Ltd.` Confirm once a legitimate signed sample is available as a fixture.

## Re-check 1 (static read, tree did not build-verify by me)

| # | Status | Evidence |
|---|--------|----------|
| 1 | Closed | `gcc_launch.rs:155-180` launches via Shell.Application `ShellExecute` (explorer runs it as desktop user). Read by SecGcc; GccLaunch reports `cargo test --bin DriverForge gcc_launch` 8 passed. |
| 2 | Closed | `gcc_launch.rs:320` calls `gate_signer` (`:325-332`), exact publisher match, before `launch_verified`. Test `unsigned_or_non_gigabyte_exe_is_refused_before_start` (`:405-417`) covers a non-GIGABYTE copy of cmd.exe and a non-PE file. |
| 3 | Fixed | `gcc_pkg.rs:14,71` exact match on `GIGABYTE TECHNOLOGY Co., Ltd.`. |
| 4 | Closed | Install side: `gcc_install.rs:33` re-verifies signer before `run_with_timeout`. Work dir: `gcc.rs:97` uses `installer::secure_run_dir` (`installer.rs:381-389`), fresh name, fails if it exists, no temp fallback. DACL verified in `installer.rs:656`: SDDL `D:P(A;OICI;GA;;;SY)(A;OICI;GA;;;BA)`, protected (no inherited ACEs), SYSTEM and Administrators only. |
| 5 | Fixed | `gcc_latest.rs:130-140` `GCC_HOSTS` exact-host check; test at `gcc_latest.rs:184-187`. |
| 6 | Open (IMPORTANT) | No pinned SHA-256; `latest()` returns `sha256: None`. |
| 7 | Closed (security); functional gap | `gcc_latest.rs:129-130` `GCC_HOSTS` = `download.gigabyte.com` only, a subset of `http.rs:40-44` `ALLOWED_HOSTS`. `www.gigabyte.com` is refused, so the page sources fall through and discovery returns Err. Functional gap: no version discovery until a verified source is added (orchestrator decision). |
| 8 | Accepted risk | Revocation off, offline hang trumps it (GccPkg). |
| 9 | Fixed | Failed messages show log file name only (GccInstall). |

Open BLOCKING: none (finding 4 closed, re-verified after restart: `gcc.rs:97`, `installer.rs:658`). Open non-blocking: 6 (no pinned SHA-256), 7 functional gap (no verified GCC source). Re-check again after fixes.
Re-verified after session restart: `gate_signer` (`gcc_launch.rs:347,352`), `check_signer` before run (`gcc_install.rs:34`), `SIGNER_NAMES` exact (`gcc_pkg.rs:14`), `GCC_HOSTS` (`gcc_latest.rs:137`). Remaining `temp_dir()` uses in gcc_* are tests only.
Pending: progress output (orchestrator broadcast) must not print full URLs or signer details beyond the publisher name; to be checked when Report/CoreMain/GccPkg emit lines.
Not run by SecGcc: build and tests.
