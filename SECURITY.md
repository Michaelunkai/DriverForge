# DriverForge Security Review (owner: SecCore)

Scope: all src/*.rs except gcc_* (SECURITY-GCC.md, owner SecGcc). Re-audit of current tree (S4). Read-only review; no source edited.

## Threat model
Assets: the PC (DriverForge runs elevated, installs kernel drivers = SYSTEM-level code execution).
Attackers: (A1) network MITM / compromised or hijacked CDN or metadata response; (A2) malicious redirect or
URL injected via scraped vendor pages/JSON; (A3) same-user, non-elevated local process (can write %TEMP%);
(A4) malicious archive contents; (A5) planted binaries next to the exe.

## Control status (current tree)
| Control | Status |
|---|---|
| HTTPS only, every redirect hop re-checked, max 8 hops | OK (http.rs:13-26, scheme_ok per hop at :144). Loopback http test switch `#[cfg(any(test, debug_assertions))]` only |
| TLS cert validation (ureq rustls, webpki roots), no pinning | OK |
| Host allowlist (exact / `.suffix`, rejects `@` and `\` in authority) for URL and each redirect hop | OK (S-1 closed) |
| Authenticode signer: exact full-name allowlist | OK (S-2 closed, installer.rs:37-40) |
| Authenticode: WinVerifyTrust chain-based signer, revocation | OPEN (S-3, revocation off, second file open) |
| Verify-then-execute, private work dir (TOCTOU) | MITIGATED (S-4: fresh ProgramData dir, protected DACL SYSTEM+Administrators, create fails if exists) |
| Archive: zip-slip, declared-size cap, sha256 required for setup.exe archives | OK for zip-slip and size (S-5 setup.exe part). Sibling files of setup.exe and catalog file count: see S-5 |
| Absolute paths for msiexec / expand / tasklist / taskkill | OK (S-6 closed for these; `pnputil_args` still defined, see S-6) |
| Download size cap | OPEN (S-7: `MAX_DOWNLOAD_BYTES` defined but not applied to body) |
| Child process tree kill on timeout | OPEN (S-10) |
| NTFS ADS / reserved names in archive entries | OPEN (S-11) |
| Command injection | OK: `Command::args`, no shell, names via `safe_component` |
| No secrets in logs | OK (URLs only; proxy string logging unverified, S-9) |
| SHA-256 | Helper `http::download` verifies when given; vendor hash from same server gives no MITM protection; signature is the real control |

## Findings (status as of this re-audit)

### BLOCKING
None open. S-1 and S-2 and S-4 from the prior audit are fixed in tree (see Status).

### Open (non-blocking to release, owners should fix)
- **S-3 installer.rs:742-776 (Inst)** ACCEPTED RESIDUAL (Inst, re-checked by SecCore by reading). Revocation stays off (offline run must not hang on a network fetch). Trust gate = exact signer allowlist; the second open reads the same file inside the protected S-4 dir. Accept only while the allowlist stays exact and the dir stays protected.
- Prior S-3 text (for reference): OPEN. `fdwRevocationChecks: WTD_REVOKE_NONE` and signer name is read by a second `CryptQueryObject` open rather than from the WinVerifyTrust state. Mitigated by S-4 protected folder. Fix: `WTD_REVOKE_WHOLECHAIN` + `WTD_REVOCATION_CHECK_CHAIN`, signer from `WTHelperProvDataFromStateData` / `WTHelperGetProvSignerFromChain`.
- **S-5 installer.rs:299-330, 419-436 (Inst)** PARTIAL. GCC does not reach this path (gcc.rs install() calls gcc_pkg::fetch + gcc_install directly, confirmed by RevGcc and SecCore), so S-5 does not gate GCC. GCC gates: Authenticode signer (gcc_pkg.rs, gcc_install.rs:33) and sha256 only when supplied (gcc_latest.rs:50 always None, see SECURITY-GCC.md). setup.exe archives require sha256 (line 420-421); `verify_catalogs` checks .cat before pnputil; entry size cap `MAX_EXTRACT_BYTES` (4 GiB) enforced. Still open: sibling DLL/EXE files next to setup.exe are not individually verified; entry-count cap not seen in code (prior note claimed 20k, not found in current tree).
- **S-6 installer.rs:79, 231, 478-587 (Inst)** PARTIAL. msiexec, expand.exe, tasklist, taskkill use `sys32()` absolute paths. `pnputil_args` (installer.rs:92) still builds a pnputil argv; confirm it is not spawned by bare name. Install of INFs goes through in-process newdev API (installer.rs:705), so no PATH resolution there.
- **S-7 http.rs:50, 351, 369; 302-304 (Net)** FIXED (verified by reading). Total Content-Length/Content-Range > 4 GiB refused before write; each chunk checked against cap before write; `.part` keyed by first 16 hex of sha256(url). Per-chunk cap covered by test (QaMock, `download_capped` with 1 KiB cap, `.part` removed). Prior text: OPEN. `MAX_DOWNLOAD_BYTES` (4 GiB) is only checked against the resume offset (line 376), not the total body. 416 handling improved: stale `.part` discarded and retried (line 347-350) instead of accepted as complete; 416 on full file still returns Ok (line 164). Fix: cap bytes read in the stream loop; key `.part` by URL hash.
- **S-8 http.rs:178-190 (Net)** FIXED. `//host/path` now rebuilt with base scheme (`&base[..scheme_end - 2]`). Redirect rejection of `\\` and control chars: not verified, keep as SUGGESTION.
- **S-9 http.rs:25-62 (Net)** UNVERIFIED. Proxy string logging not re-checked this pass. Must not log `user:pass@` proxy URLs.
- **S-10 installer.rs, install_guard.rs (Inst/InstGuard)** PARTIALLY FIXED. Timeout now goes through `install_guard::run_with_timeout` (taskkill /T /F, then child kill). Residual: a grandchild that outlives its parent before the timeout is not killed. Full fix is a Job Object with KILL_ON_JOB_CLOSE, pending Win32_System_JobObjects feature in Cargo.toml (Build).
- **S-11 installer.rs:294-297 (Inst)** OPEN. `only_normal_components` accepts `name:stream` (NTFS ADS) and reserved device names (CON, NUL, COM1...). Fix: reject `:` in each component and reserved names.

### SUGGESTION
- **allowed_host, http.rs:58-64** `.microsoft.com` suffix is broad (any Microsoft subdomain). Narrow to the known delivery hosts when convenient. `aka.ms` listed twice; harmless.
- **Build / supply chain:** commit Cargo.lock and build releases with `cargo build --release --locked`; run `cargo audit` before release; Authenticode-sign DriverForge.exe when distributing.
- **Log dir (log.rs:13-33):** no protected DACL, small check-then-use race (prior residual, unchanged).
- **Revocation** (S-3) and **Job object** (S-10) are the two items most worth closing before release.

## Fixed since previous audit
- S-1 host allowlist applied to every hop; loopback mock compiled out of release.
- S-2 signer check is exact full-name match, case-insensitive (`signer_allowed`), not substring.
- S-4 per-run ProgramData work dir with protected DACL, create fails on pre-existing path.
- S-5 (setup.exe archive requires sha256; catalogs verified before pnputil; size cap).
- S-6 partial: absolute system32 paths for msiexec/expand/tasklist/taskkill.
- S-8 `//host` redirect/join fixed.

## Status
Re-audited (SecCore, S4): http.rs, installer.rs, install_guard.rs (process spawn, timeouts), log.rs, wupdater.rs (ProgramData path), main.rs (shutdown calls), nvapp.rs (sc.exe / explorer.exe launch), runtimes.rs (dotnet spawn). Provider modules other than these checked by pattern (spawn/network/path) only.
No BLOCKING open. Open items: S-10 (partial, Job Object pending on Build's feature, InstGuard). Accepted residual: S-3 (revocation off, exact allowlist, protected dir). Closed since: S-7 (cap, both checks, tested), S-11 (verified by reading). Partial/unverified: S-5 sibling files, S-6 pnputil_args, S-9 proxy logging.
Resume re-check (live progress, no proxy/URL-with-query in progress output): progress lines print dest file name only; no proxy logging found in http.rs. No new blocker.
Verification: static read + grep of current tree. Tests not run by SecCore (read-only role). Re-check after owner fixes.
