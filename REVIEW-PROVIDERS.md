# Provider review (RevProv) — PARTIAL, not fully approved

Current status (latest, after session resume):

## Approved
- `nvidia.rs` (NvDrv): per-GPU isolation, unknown installed version not re-offered, note_incomplete on failure. Progress lines present.
- `amd_chipset.rs` (AmdChip): PAGE_URL verified; progress lines at :90, :92, :95. Re-approved by message.
- `catalog.rs` (Catalog): LOOKUP_BUDGET 6 min cap, catch_unwind per lookup, NVIDIA GPUs skipped (owned by NvDrv). Progress line at :506.
- `wupolicy.rs` (WuPolicy): FlightSettingsMaxPauseDays failure logged. Armed-marker gap non-blocking (GAPS).
- `comdisp.rs` (ComDisp): Send invariant documented; payload unwraps on fixed [u8;16].
- `runtimes.rs` (Runtimes): dotnet child process removed; registry and folder reader; merge seam tested. Probe progress lines requested (non-blocking).
- `http.rs` (Net): read_body_text 64 MiB error, join_url guard, loopback cfg(test) only, rename without pre-delete. Download progress (download_with_progress) present.
- `wupdater.rs` (Wu): timeout returns Ok "still running"; per-update count; dedup by id or title. main.rs must not map "still running" to failure (CoreMain).
- `version.rs` (Ver/version owner): is_newer and cmp verified; junk never newer. Re-approved by message.

## Blocking (open)
1. `src/nvapp.rs:91` — silent switches `-s -noreboot -noeula` unverified. Needs orchestrator decision (accept as unverified, or sanctioned evidence).
2. `src/amd_gpu.rs:163` — silent switches `-INSTALL -OUTPUT SCREEN` unverified. Same decision.

## Non-blocking / pending
- `amd_gpu.rs`: no progress lines yet (binding progress requirement). Owner AmdGpu asked.
- `runtimes.rs`: probe progress lines requested.
- Run-wide retry budget (http retries up to 3 x 60 s per URL): orchestrator decision.
- `main.rs`: CoreMain dry-run timing and exit code pending; "still running" must not map to failure.
- `wupolicy.rs`: persisted armed-marker for hard-kill recovery (orchestrator decision).
- `nvidia.rs`: NVIDIA scope beyond GPU driver (HD Audio, PhysX, USB-C, Control Panel) is an orchestrator decision.

## Not yet read in full
- `wupdater.rs` install path and scan helpers: read and approved.
- Note: `approve()` by name fails after the session restart; approvals to AmdChip and Ver were sent as messages.

## Open questions to orchestrator
- Silent-switch acceptance for NvApp and AmdGpu.
- Run-wide retry budget owner.
- NVIDIA dedup and scope for HD Audio, PhysX, USB-C, Control Panel.
