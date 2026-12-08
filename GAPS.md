# DriverForge gap list

Status as of the S4 tree (in progress). Each item states what the code does now and what is still
unproven. Items are removed only when a test or a real run proves them.

## Closed (code + evidence)

- Only 2 devices shown: SetupAPI inventory (`pnpinv.rs`) lists every device node, present and hidden. Printed as totals in the run and as a table with `/scan`.
- Windows Update pause (`wupolicy.rs`): applied for the run, re-checked at the end, re-applied after a panic. The run reports whether the pause was confirmed.
- WU `0x80240022` ("cannot deliver"): `catalog::candidate_for_update_id` falls back to the Microsoft Update Catalog for the same UpdateID.
- WU sweep output: `/scan` lists every criteria x service query with its update titles.
- Restart handling: reboot reasons are read from the registry on each run; a restart is asked once, or handled by `--auto-reboot`.
- Provider isolation: one failing or panicking provider is reported and does not stop the others (unit test in `main.rs`).

## Open

1. Unknown-class devices are not yet itemised in the run output. `pnpinv::unknown_report` exists but is not called by `main.rs` or `report.rs`.
2. Direct INF installer (`DiInstallDriver` / `UpdateDriverForPlugAndPlayDevices`) is not verified on this PC.
3. Vendor lookup for generic OEM, Intel, Realtek and MediaTek drivers by hardware ID is not implemented; they depend on Windows Update and the Catalog.
4. A per-device fallback chain with the exact unresolved reason is not in the report.
5. Real install behaviour (restore point, rollback, reboot prompt, timeouts) has only unit-test and dry-run evidence. No real install has been run by the team.
6. Simulated-new-hardware-ID test is not written.
7c. Live progress (user requirement, orchestrator broadcast): numbered phase headers, per-provider live lines, download progress (MB, %, speed, ETA; GCC 861 MB package included), live install steps, heartbeat at least every 10 s, elapsed time, final per-component table and exit code. Partial: Windows Update sweep emits progress lines and a 10 s heartbeat (`wupdater.rs`, per shared knowledge `wu-progress-lines`); other items not verified. README does not describe live progress until QaE2e verifies it.
7b. Windows Update pause after a hard kill (process killed before the guard runs) is not recovered on the next run: no persisted armed marker and no startup hook yet (WuPolicy, decision with orchestrator). README's "paused at the end of every real run" holds only when the run exits normally.
7a. End-to-end `--scan-only --dry-run` has not finished on this PC: CoreMain's run hit the 600 s timeout during the Windows Update driver sweep (`wupdater.rs`). QaCore and QaE2e later got exit 1 in about 362 s per run; the cause of exit 1 is not established (no report captured). Until a run's report is checked, no runtime claim about the full flow is proven.
7. Build warnings: the S4 tree does not yet compile cleanly across all owners' in-progress edits. Warning count must be re-checked after the tree builds.

### GIGABYTE Control Center

8. Latest-release download URL is not verified (qa/gcc/RESEARCH-S4.md: no URL, hash or size confirmed; silent switches never run). gigabyte.com and the support pages return 403 to non-browser clients; the download host allowlist needs a decision (SecGcc / orchestrator).
9. Silent switches `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-` come from the Inno Setup 5.5.6 build string, not from a test install.
10. Prerequisites (VC++ runtime, .NET) for GCC are not verified.
11. GCC executable path on this PC is not confirmed (registry InstallLocation is empty). Launch uses registry, Program Files and Start Menu lookup.
12. Gigabyte component update candidates depend on registered Uninstall entries; components that do not register are not detected.
12a. No Gigabyte component install candidates are produced yet: the `LATEST` table in `gcc_drivers.rs` is empty (REVIEW-GCC.md, blocking). GOAL item 2 is therefore unmet.
12b. Code fixed (GccDetect: exe filter excludes setup/unins/update/crash); awaiting RevGcc re-review (REVIEW-GCC.md:81).
12c. GccLaunch code approved by RevGcc (item 2 closed): exact publisher check, de-elevated start, reuse of a live instance, window verify, one relaunch. Not verified live: a real launch needs orchestrator approval.
12e. GCC security (SECURITY-GCC.md): work dir moved to a protected per-run ProgramData dir (GccProvider reports fix; awaiting SecGcc re-audit). Open: no pinned SHA-256 for the GCC package (IMPORTANT). GCC release discovery accepts only `download.gigabyte.com` links; `www.gigabyte.com` pages are refused (403 or allowlist), so the GCC download URL is still unverified. Revocation checks off (accepted risk).
12d. Installer signer check added (GccInstall): run refused unless the Authenticode signer matches GIGABYTE exactly. Real installer not run.

### NVIDIA

13. NVIDIA App failure root cause (the "There was a problem with NVIDIA App" dialog) is not established. The verified launch path (service wait, window check, one relaunch, one repair) is implemented but not proven on a failing machine.
14. Per-user NVIDIA services are not verified on this PC.
15. Other NVIDIA components (HD Audio, PhysX, USB-C, Control Panel) are covered only when Windows Update or the Catalog publishes them.

### Tests

16. Binary-level GCC flow tests exist (`tests/gcc_flow.rs`, 5 passed). Not covered by binary tests (bin-only crate): HTTP 403, truncated download, bad hash, zip-slip, timeout, exit 3010. These need in-module tests or an approved loopback mock.
17. Core CLI flag and exit-code tests are pending `tests/core_*.rs`.

### Security (SECURITY.md, SecCore re-audit; no blocking item open)

18. Open: revocation check off and second signer not read (S-3). Download size cap not applied to the body (S-7). No Job object, so a timed-out child process tree is not guaranteed to die (S-10; README's "tree is killed" depends on this). NTFS alternate data streams and reserved names are accepted (S-11).
20. NVIDIA and AMD silent switches are unproven on a real install (nvapp.rs:8-9, nvidia.rs:206). AMD chipset `PAGE_URL` (amd.com x870 page) is not verified live (AmdChip).
21. Runtimes: DirectX End-User Runtime download URL not checked online. `dotnet_installed()` (registry and folder reader) has no offline test; only the merge step is tested. Awaiting orchestrator sign-off (Runtimes).
19. Partial: sibling files of an installer are not hashed (S-5); `pnputil_args` not fully verified (S-6); proxy use not logged (S-9).
