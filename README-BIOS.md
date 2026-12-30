# BIOS update  - X870E AORUS PRO rev 1.1

**Update 2026-12-30.** Version order: a letter marks a beta, the plain number is the final release and is NEWER
(FB1a, FB1b, FB1, FB2a ... FB2e, FB2, FB3a). Earlier builds ranked FB2e above FB2 and offered a downgrade. A file
published before the installed BIOS was built is never offered. DriverForge now also asks download.gigabyte.com directly
for newer files, but only GIGABYTE's own support page for this board (rev 1.1) can announce an update.

`updatebios` installs it: no other step. It confirms the version on the page, downloads and checks the file (name, size,
checksum), runs as its own Windows task (closing the window cannot interrupt a flash), enables the GIGABYTE driver
`gdrv3` for the update only (it is normally disabled, and @BIOS cannot work without it), drives @BIOS, restarts into
Windows, checks the version and shows the result at sign-in. With no newer BIOS it changes nothing.
`Update-BIOS.ps1 -Rehearse` runs all of it with the installed version and presses Cancel on the last page.
A flash resets BIOS settings to defaults (EXPO, PBO, fan curves), set them again afterwards. FB2 is the latest as of
2026-12-30, so the "Current state" table below is history.

Files here (also on the PC at `F:\study\projects\DriverForge\`):
- `Update-BIOS.ps1`  - the script. Run it yourself when ready.
- `Verify-BIOS.ps1`  - one-time post-reboot check (registered as a scheduled task by Update-BIOS.ps1; it removes itself after one run).
- `Refresh-BiosLatest.ps1`  - refreshes the recorded-latest BIOS record by trying a live check against Gigabyte's site. Run by the DriverForge monitor every 6 hours (see below).
- `README-BIOS.md`  - this file.
- The recorded-latest data file lives at `F:\backup\driverforge\bios\latest-bios.json` (not in this folder): it is what the script uses to know the latest BIOS version. See "Future-proofing" below.

## Current state (verified 2026-12-07)

| Item | Value |
|---|---|
| Board | Gigabyte X870E AORUS PRO, rev 1.1 (FB-series BIOS) |
| Current BIOS | FB2a, AMI, release date 2026-06-09 |
| Latest BIOS | **FB2e**, Gigabyte checksum **F2A3**, AGESA 1.3.0.1e, EXPO Ultra Low Latency, CXSH memory compatibility, security mitigations |
| Source | Gigabyte AORUS rev 1.1 support page, checked 2026-12-07 |
| BIOS file | `X870EAORUSPRO11.FB2e`, 33,554,432 bytes |
| File SHA-256 | `D0879514DCE8ED56A7D0F250CDF93E14C1EF5D58CF70E7E13D9DA4BAD35F9E84` |
| Prepared location | `F:\study\projects\DriverForge\.targets\release\x86_64-pc-windows-gnu\release\bios\USB_READY_FB2e\` |
| @BIOS (Windows flash tool) | **NOT installed, NOT verified** for this board  - see below |

Rev 1.0 boards use a different BIOS series (latest F13e)  - the FB2e file is for rev 1.1 only. The script refuses to run if the current BIOS is not FB-series.

## Future-proofing  - how the script stays correct over time

The target BIOS version is **not hardcoded** in the script. It is determined at run time, so the script keeps working after FB2e is installed and when FB2f, FB2g, or any later version appears:

1. **Live check first.** Every run tries Gigabyte's site (the AORUS support page, then the gigabyte.com support page) and reads the BIOS versions listed there, newest first. If it actually **sees** a newer version than the one it has verified, it stops and says so  - it never flashes a version it has not verified.
2. **Recorded latest as the source of truth.** The version, file, size, SHA-256, and Gigabyte checksum come from the recorded-latest data file `F:\backup\driverforge\bios\latest-bios.json`. That file is refreshed by the DriverForge monitor (see below).
3. **Freshness rule: 30 days.** The record carries the date it was last checked. If it is older than 30 days **and** the live check cannot confirm it is still the latest, the script refuses to proceed and says why. It never flashes on stale or guessed data. If the live check **confirms** the recorded version is still the latest on Gigabyte's site, the age does not matter (the confirmation is as good as a fresh check). Passing `-Force` overrides the refusal, but only do that after checking the support page yourself.
4. **Board identity is verified live.** Every run reads the board from SMBIOS (manufacturer, product `X870E AORUS PRO`) and cross-checks the record (board, revision `1.1`, BIOS family `FB`, filename prefix `X870EAORUSPRO11`). The BIOS file is accepted only if it matches that exact board + revision in **four independent ways**: the filename, the file size (always 33,554,432 bytes for this board), the SHA-256, and Gigabyte's published checksum. Any mismatch aborts. It never downgrades.
5. **Gigabyte's published checksum is the 16-bit byte-sum of the BIOS file** (sum of all bytes mod 65536), verified live 2026-12-07: the byte-sum of `X870EAORUSPRO11.FB2e` is `F2A3`, exactly Gigabyte's published checksum for FB2e. The script computes it for every file it would flash, so a newly downloaded file can be tied to Gigabyte's published checksum even before its SHA-256 is recorded anywhere.

### Which live route works? (checked 2026-12-07)

**None, from this PC.** The AORUS support page and the gigabyte.com support page both return **HTTP 403** (for every client tried: PowerShell, curl, different user agents). The Wayback Machine has a snapshot of the support page, but it is 8 months stale, so it cannot be used as a latest-version source. The download host (`download.gigabyte.com`) is reachable, but the BIOS zip path for this board is unknown (9 URL patterns tested, all HTTP 404)  - the real path only comes from the support page. That is why the recorded-latest file exists: a failed live check is **expected** here and does not block the script, as long as the record is fresh. If a route starts working later, the script will use it automatically (it tries the live check on every run).

### The refresh schedule  - the record stays fresh

The DriverForge monitor (scheduled task `\DriverForge\DriverForgeMonitor`, at logon + every 6 hours: 06:00, 12:00, 18:00, 00:00) runs `Refresh-BiosLatest.ps1` as its first step on every run. The refresh:

- Tries the same live routes and logs every attempt to `F:\backup\driverforge\bios\refresh.log` (and into the monitor's own log).
- If a route works and the page's latest **matches** the record, it refreshes the record's `checked_date` to today  - the record is confirmed fresh.
- If a route works and the page shows a **newer** version, it logs that loudly (`*** NEW BIOS VERSION SEEN ONLINE ***`), records it in `online_latest_seen`, and leaves `latest_version` **unchanged**  - the new file has not been downloaded or verified yet, and `Update-BIOS.ps1` will refuse to use it until it is.
- If **all routes fail**, it logs that loudly (`*** LIVE CHECK FAILED ***`), updates only `last_refresh_attempt` / `last_refresh_result`, and leaves everything else untouched. The record is **not** refreshed, so it will go stale  - and `Update-BIOS.ps1` will then refuse to proceed. Stale data is never silently served.
- It **never** changes `latest_version`, `latest_checksum`, `filename`, `file_size`, `file_sha256`, or `source_file`. Only a human updates those, after downloading and verifying a new BIOS file (see below). A failed refresh never blocks the monitor's driver scan.

### Exact behaviour in each case (tested live 2026-12-07)

| Case | What happens |
|---|---|
| Current BIOS is already the latest in the record (e.g. FB2e / FB2e) | Prints `No BIOS update available - your BIOS FB2e is already the latest. Nothing was changed.` and exits 0, changing nothing. |
| A newer BIOS is recorded and verified (e.g. FB2a / FB2f) | Proceeds: verifies the file (filename, size, SHA-256, byte-sum), then plans the update. In `-WhatIf` it stops at the drive plan and changes nothing. |
| The BIOS file is for the **wrong board/revision** (e.g. a rev 1.0 `X870EAORUSPRO10.F13e` file) | Aborts (exit 1): `source file name mismatch`  - the file is never flashed. |
| The **record itself** is for the wrong board/revision | Aborts (exit 1): `the recorded-latest file is for a different board`  - before any other check. |
| Recorded latest is **stale** (> 30 days) and the online check cannot confirm it | Aborts (exit 1): `the recorded latest BIOS is more than 30 days old ... The script cannot establish with confidence that ... is still the latest. Nothing was changed.` Re-check the support page yourself, or re-run with `-Force` if you have verified it yourself. |
| The live check **sees** a newer version on Gigabyte's site | Stops (exit 1): `a newer BIOS exists on Gigabyte's site: ... Nothing was changed - download and verify the new file first.` |
| Current BIOS is **newer** than the recorded latest | Prints that it is newer, exits 0, and does **not** flash an older BIOS over a newer one. |
| `expected.json` is missing when the post-reboot verification runs | `Verify-BIOS.ps1` reports **FAILURE** with `expected=UNKNOWN`  - it never assumes a version (an assumed FB2e could falsely report SUCCESS for a different target). |

All of the above was tested live on 2026-12-07 with test copies and test records (no reboot, no flash, no partition changes): **11 / 11 passed**  - including a fake 33,554,432-byte FB2f file whose SHA-256 and byte-sum the script verified independently. The monitor's refresh step was also verified live in a `-DryRun` run (both routes 403, loud log, record left unrefreshed, driver scan unaffected).

### When a genuinely new BIOS version appears  - what you (a human) do

The script cannot download a BIOS file by itself: Gigabyte's site returns 403 from this PC, so the file must come from a browser. When the support page shows a new version (or the refresh log says `*** NEW BIOS VERSION SEEN ONLINE ***`):

1. Open the support page yourself: https://www.aorus.com/motherboards/X870E-AORUS-PRO-rev-11/support/driver  - and confirm the new version is listed for the **X870E AORUS PRO rev 1.1** (not rev 1.0).
2. Download the BIOS zip, note Gigabyte's published **checksum** for the new version, and extract the BIOS file (it must be 33,554,432 bytes and named `X870EAORUSPRO11.<new version>`, e.g. `X870EAORUSPRO11.FB2f`).
3. Verify the file: compute its 16-bit byte-sum and check it equals Gigabyte's published checksum; compute its SHA-256.
4. Put the file where the script expects it (the prepared location under `F:\study\projects\DriverForge\.targets\release\x86_64-pc-windows-gnu\release\bios\`) and update `F:\backup\driverforge\bios\latest-bios.json`: `latest_version`, `latest_checksum`, `latest_agesa`, `filename`, `file_size`, `file_sha256`, `source_file`, `checked_date` (today), `check_method`. Leave `online_latest_seen` as it was (the next refresh will clear it once the page confirms the new version).
5. Run the dry run: `powershell -ExecutionPolicy Bypass -File F:\study\projects\DriverForge\Update-BIOS.ps1 -WhatIf`  - it will verify the new file and show the plan. If it proceeds to the WhatIf summary, the new version is picked up correctly.

## The no-update guard  - the script does nothing if there is no update

The very first check in `Update-BIOS.ps1` (before any drive work, file copying, task creation, or reboot) compares the live BIOS version against the latest available version:

- If the current BIOS is already the latest (FB2e), it prints `No BIOS update available  - your BIOS FB2e is already the latest. Nothing was changed.` and exits immediately.
- If the current BIOS is **newer** than the version the script has (e.g. FB2f), it prints that, exits immediately, and does **not** flash an older BIOS over a newer one.
- If the current BIOS version cannot be parsed, it aborts rather than guessing.
- It also best-effort checks Gigabyte's support page for a newer version; if one is found, it stops (the script only flashes a version it has verified). Gigabyte blocks requests from this PC (HTTP 403), so a failed fetch is expected and does not block the script  - see "Future-proofing" above for which routes were tested.
- If the recorded "latest" is more than 30 days old and the online check cannot confirm it is still the latest, the script refuses unless you pass `-Force` after checking the page yourself.

No drive is created, no file is copied, no task is created, and no reboot happens when there is no update. The guard was tested live on 2026-12-07 (simulated FB2e and FB2f current versions)  - both printed the message and exited before any drive/task/reboot step. The full future scenario set (new version available, already latest, wrong-board file, wrong-board record, stale record) was tested live the same day: 11 / 11 passed  - see "Future-proofing" above.

## The temporary one-time drive  - no USB stick needed

By default the script creates the drive it needs by itself:

- It finds a disk with at least 96 MB of **genuinely unallocated space** (verified live 2026-12-07: disk 0, the Samsung 9100 PRO boot disk, has ~100 MB unallocated) and creates a small 96 MB **FAT32** partition there with `diskpart`, labelled `DF-BIOS-TMP`, containing only the BIOS file (verified by SHA-256) and a marker file.
- Creating it **deletes, formats, shrinks, or overwrites nothing** that holds data: it uses only space that is already unallocated. If no disk has enough unallocated space, the script does **not** shrink any partition  - it falls back to the USB-stick path and says why.
- If a `DF-BIOS-TMP` partition already exists from an earlier run and its BIOS file matches the expected hash, it is reused. If its file is missing or wrong, it is removed (only after confirming it is ours) and recreated.
- After Windows boots back and the verification task confirms the new BIOS version, the verification task **removes the temporary drive automatically** (diskpart `delete partition`), verifies it is gone, and logs the result. If the update did **not** succeed, the drive is **kept** for retry/diagnosis.
- To force the USB-stick path instead, pass `-UseUsb`.

### What Q-Flash can and cannot see

- **It can see the temporary drive.** Per Gigabyte's own Q-Flash documentation: "Extract the file and save the new BIOS file to your USB flash drive, **or hard drive**. Note: The USB flash drive or hard drive must use FAT32/16/12 file system." Q-Flash only supports USB flash drives or hard drives using FAT32/16/12. The temporary drive is a real FAT32 partition on a real internal hard drive, so Q-Flash can read it.
- **It cannot see a Windows-mounted VHD/VHDX or a RAM disk.** Those are not visible to BIOS after a reboot and are never used here.
- **Honest caveat:** this exact board's Q-Flash listing this exact new NVMe partition has **not** been verified live (that would need entering Q-Flash, i.e. a reboot). If Q-Flash does not list the temporary drive, exit Q-Flash **without** flashing, boot back to Windows, and re-run the script with `-UseUsb` and a USB stick. The verification task will see the BIOS is unchanged, report the update did not happen, and keep the temporary drive for retry.

## How to run it

1. **Dry run first** (checks everything, changes nothing):
   `powershell -ExecutionPolicy Bypass -File F:\study\projects\DriverForge\Update-BIOS.ps1 -WhatIf`
   No USB stick is needed for the dry run: it reports the temporary-drive plan (disk, unallocated space, the diskpart commands it would run) and the predicted drive letter.
2. **Real run** (as Administrator):
   `powershell -ExecutionPolicy Bypass -File F:\study\projects\DriverForge\Update-BIOS.ps1`
   The script creates the temporary drive, copies the BIOS file to its root, verifies the copy by SHA-256, registers the one-time verification task, then reboots the PC into UEFI firmware settings.
   - To use a USB stick instead: add `-UseUsb`. Insert a USB flash drive (FAT32, at least 64 MB free) before the run so the drive check can find it. If several USB drives are attached, or the stick enumerates as a fixed disk (e.g. a Ventoy stick), pass the letter explicitly: `-UseUsb -DriveLetter E:`
   - If the stick is not FAT32 and you want the script to format it: add `-AllowFormat`  - it will still ask you to type YES first, and it only formats the USB drive you named.
3. **In BIOS setup, run Q-Flash yourself**: select the temporary drive (or the USB drive), select the BIOS file named in the script output (currently `X870EAORUSPRO11.FB2e`), confirm, and wait until it finishes. **Do not power off during the flash.**
4. After the flash the board restarts on its own. If it stops at a BIOS setup screen, press **F10 (Save & Exit)** to boot into Windows.
5. When Windows starts, the verification task checks the BIOS version and writes the result to `F:\backup\driverforge\bios\latest-verify.txt` (and a dated log next to it). SUCCESS means the BIOS is now the version the script targeted  - and the task removes the temporary drive automatically and logs that it is gone.

## What is automatic and what needs you  - exactly

- **Automatic:** the no-update guard, BIOS-file hash verification, temporary-drive creation (or USB preparation on fallback), creating the post-reboot verification task, rebooting into firmware settings, and  - after a successful update  - removal of the temporary drive.
- **Needs you (cannot be automated):** in BIOS setup, selecting the drive and the file in Q-Flash and confirming the flash, waiting for it to finish, and pressing F10 if the board stops at a setup screen afterwards. Q-Flash runs inside BIOS setup and cannot be driven from Windows  - no script, tool, or agent can click inside it. Anyone claiming a fully automatic Q-Flash is wrong.

## Why not @BIOS

Gigabyte @BIOS is the Windows BIOS-flash utility. It is **not installed** on this PC (checked 2026-12-07: no @BIOS executable anywhere, no Gigabyte Control Center folder, no @BIOS entry in the Uninstall registry), and it was **not verified** for the X870E AORUS PRO rev 1.1. Installing an unverified Windows flash tool to save a few clicks is not worth the brick risk. Q-Flash is Gigabyte's own supported path for this board. If @BIOS is ever verified for this board, Update-BIOS.ps1 can be extended  - until then it uses Q-Flash and says so.

## Safety checks inside the script

- Runs only as Administrator.
- **No-update guard first:** refuses to do anything if the current BIOS is already the latest or newer; aborts if the version cannot be parsed.
- Refuses if the current BIOS is not FB-series (wrong board revision).
- Verifies the board identity from live SMBIOS and cross-checks the recorded-latest file (board, revision, BIOS family, filename prefix)  - a record for a different board is refused before any other check.
- Refuses if the BIOS file is missing, wrong size, or its SHA-256 does not match  - and computes the file's 16-bit byte-sum and checks it against Gigabyte's published checksum for the version.
- Best-effort check of Gigabyte's support page for a newer BIOS; stops if one is found. (Gigabyte blocks requests from this PC with HTTP 403, so a failed fetch is expected and does not block the script  - but if the recorded "latest" is more than 30 days old and the online check cannot confirm it, the script refuses unless you pass `-Force` after checking the page yourself.)
- The verification task fails loudly if `expected.json` is missing  - it never assumes a version.
- The temporary drive is created only from genuinely unallocated space (verified live per disk before creation). It never deletes, formats, shrinks, or overwrites anything that holds data. If there is not enough unallocated space, it falls back to USB.
- The temporary drive is only ever removed if it is verifiably ours: the recorded disk/partition numbers must match, and the volume must carry the `DF-BIOS-TMP` label. Anything else is refused.
- Never writes to a drive that is not USB-attached. By default only a removable USB drive is used; a fixed-enumerating USB disk needs an explicit `-DriveLetter`.
- Never auto-formats. Formatting needs `-AllowFormat` + an explicit `-DriveLetter` + typing YES at the prompt.
- The verification task runs once at startup as SYSTEM, logs to `F:\backup\driverforge\bios\`, and removes itself.

## Undo

- Before running the real script: nothing was changed (the dry run changes nothing).
- After a real run but before the reboot: delete the BIOS file from the temporary drive (or the USB stick) and remove the verification task: `Unregister-ScheduledTask -TaskName DriverForge-BIOS-Verify -TaskPath \DriverForge\ -Confirm:$false`. To remove the temporary drive yourself: `diskpart`  - `select disk 0`, `select partition <number of the DF-BIOS-TMP partition>`, `delete partition`. Only ever delete the partition labelled `DF-BIOS-TMP`.
- After a failed flash (verification says FAILURE): do not retry blindly. Re-run the dry run, check the update drive, and re-check the support page. The temporary drive is kept in place so the BIOS file is still there for a retry.
- Backups of the scripts as they were before the guard + temporary-drive changes (2026-12-07) are in `F:\study\projects\DriverForge\bak\muse3-20261207\` (Update-BIOS.ps1.guard-20261207, Verify-BIOS.ps1.guard-20261207, README-BIOS.md.guard-20261207) and in the workspace `~/workspace/pally-takeover/driverforge/` (Update-BIOS.ps1.live, Verify-BIOS.ps1, README-BIOS.md.live).
- Backups of the scripts as they were before the future-proofing changes (2026-12-07) are in `F:\study\projects\DriverForge\bak\muse3-20261207\` (Update-BIOS.ps1.future-20261207, Verify-BIOS.ps1.future-20261207, Monitor-DriverForge.ps1.future-20261207, README-BIOS.md.future-20261207) and in the workspace `~/workspace/pally-takeover/driverforge/` (same names). To undo the future-proofing changes, copy those files back over the live ones and verify the hashes match the backups; the recorded-latest file `F:\backup\driverforge\bios\latest-bios.json` can simply be deleted (the pre-future-proofing script does not read it)  - but then the script is frozen at FB2e again.
