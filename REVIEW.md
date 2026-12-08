# REVIEW.md (RevCore) — correctness review vs GOAL (TEAM-S4.md)

Status: OPEN / FIXED / WONTFIX. Re-reviewed at tree state with `cargo check` (own target `.targets/rev`).
Build now: FAILS only in `src/main.rs:424-429` (see B1). No installer.rs errors.

## BLOCKING
| # | Owner | Where | Expected vs actual | Status |
|---|-------|-------|--------------------|--------|
| B1 | CoreMain + NvApp + GccLaunch | main.rs:424-429 | Compile break. Re-checked: `cargo check` now clean; launch block at main.rs:421-432 uses `launch_verified(false)` mapping + `launch_gcc()`. | FIXED (re-verified) |
| B2 | CoreMain | main.rs:423 | Launch still gated on `failures == 0 && !reboot`. GOAL 4: skip only on --dry-run/--scan-only/--no-launch. NVIDIA App + GCC must open even after partial run (GOAL 0b). Expected: `if !dry && !args.no_launch`. | PARTIAL: CoreMain now `!dry && !no_launch && !reboot` (failures no longer block). Reboot still skips launch. TEAM-S4 GOAL 4 text says skip only dry/scan/no-launch; orchestrator's "report restart instead" rule would override. Needs orchestrator ruling. |
| B3 | Wu | wupdater.rs:355-366 | Re-checked: `check` uses `devices`, `candidate_for_devices` sets installed from scan and drops `!is_newer`; test `matches_devices_and_skips_current` at wupdater.rs:420. Wu's claim is correct; my earlier citation was from an older copy. | FIXED (re-verified) |

| B4 | Wu | wupdater.rs:12,152-182,240 | Was: `--scan-only --dry-run` past 600 s. Now bounded: SEARCH_TIMEOUT 120 s shared deadline across sweep cells, per-provider WUA check 120 s, timed-out cells become Err rows. Wu timed run exit 1, 242 s, no hang. Scan is still ~4 min on this PC (WUA Search doesn't return). Non-blocking speed note. | FIXED (bounded) |

## SUGGESTION
| # | Owner | Where | Note |
|---|-------|-------|------|
| S1 | CoreMain + Cli | main.rs:415-416; cli.rs:USAGE | Exit code 5 (/scan updates) and 64 (usage) are not in charter list (0/1/2/3). Charter says 0,1,2,3. Either document in charter (orchestrator decides) or map to charter codes. Current docs and code agree, so not a bug. |
| S2 | CoreMain | main.rs:401-407 | `waiting` uses substring match of component names (`contains` both ways). Short names can match wrong rows. Prefer compare by device/instance id. |
| S3 | CoreMain | main.rs:487 + 500 | `wupolicy::finalize()` runs twice on normal path (line 487 and main() line 501). Harmless; one call is cleaner. |
| S4 | CoreMain | main.rs:265-266 | println! with embedded newline literal; cosmetic. |
| S5 | Inst | installer.rs:346-349 | WindowsUpdate short-circuits to Skipped; main handles WU before calling install, so OK. Keep a test that asserts main path never hits it. |

## Status of earlier findings (from previous REVIEW.md rev)
| # | Now | Evidence |
|---|-----|----------|
| R1 (Restore/nStatus compile) | FIXED | cargo check: no installer.rs errors. |
| R2 (WU never installed) | FIXED in main.rs:315-347 (calls wupdater::install_updates, 0x80240022 catalog fallback). Installer still returns Skipped for WU kind by design. |
| R3 (WU installed None) | OPEN -> B3 |
| R4 (catalog .cab via zip) | FIXED: installer.rs:217-236 `is_cab` (MSCF magic) -> `expand.exe -F:*`; zip path only for zip. |
| S8 (signer substring match) | FIXED: installer.rs:37-40 exact CN compare (`eq_ignore_ascii_case`). |
| S9 (TOCTOU in %TEMP%) | FIXED: installer.rs:346-360 `secure_run_dir` under ProgramData, protected DACL, fresh name. |
| S12 (admin check blocks dry-run) | FIXED: main.rs:192 `!dry && !is_admin`. |

Not re-verified in this pass (owners still in progress): pnpinv.rs, scan.rs, report.rs, types.rs, provider.rs in depth; rest of installer.rs (ZipThenSetup extract/containment, timeouts). installer.rs unit tests reported green by Inst (19 passed) on earlier tree.

## Re-review round (Inst changes)
- installer.rs:294-313 `only_normal_components`: rejects `:` (ADS), CON/PRN/AUX/NUL, COM1-9, LPT1-9 (with extension). Correct. Inst S-11 closed.
- installer.rs:355-357 `run_with_timeout` delegates to install_guard, whole seconds, min 1 s. Correct.
- `cargo check` clean at time of review.
- Real installs not run; installer tests reported green by Inst (20 passed), not re-run by me.

## Verified OK
- main.rs `gather_with`: provider Err and panic isolated; test `one_offline_or_panicking_provider_does_not_abort_others`.
- main.rs admin gate (exit 3) before any install; WU pause guard lifecycle.
- cli.rs: flags, `/scan`, `--only gigabyte`, `--no-launch`, `--no-gcc`, negative cases tested.
- install_guard.rs `run_with_timeout`: exit code, timeout with tree kill (`taskkill /T /F`), missing exe error; tests present.
- installer.rs `map_exit_code` (0, 3010/1641 reboot, 259 staged) and `secure_run_dir`.
