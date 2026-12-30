# RESEARCH-S4B: GCC installed state on this PC (read-only survey)

Box 30 (GccResearch2), agent 1845, 2026-12-08. Registry/service/file reads only. Nothing installed or changed.

## 1. Installed GIGABYTE items (HKLM Uninstall, 64+32-bit hives)

| DisplayName | DisplayVersion | Publisher |
|---|---|---|
| GIGABYTE Control Center 26.11.17.01 | **26.11.17.01** | GIGABYTE |
| GIGABYTE Storage Library | 26.12.02.01 | GIGABYTE |
| GBT_rgbMotherboard_UC 26.11.18.01 | 26.11.18.01 | GIGABYTE |
| GBT_RGB_Sync_Control 26.11.18.01 | 26.11.18.01 | GIGABYTE |
| GBT_VGA 26.11.12.01 | 26.11.12.01 | GIGABYTE |
| Sidekick 26.11.24.01 | 26.11.24.01 | GIGABYTE |
| GIGABYTE A.I. Snatch | 24.11.19.01 | GIGA-BYTE TECHNOLOGY CO., LTD. |
| ENE_DRAM_RGB_AIO / ENE_MousePad_HAL / Patriot Viper M2 SSD RGB | 1.0.27.1 / 1.0.1.8 / 1.1.0.3 | third-party (installed by MBStorage ExtSoftware) |

`InstallLocation` is empty for every GIGABYTE key. Detection must key off DisplayName prefix plus DisplayVersion, or the real install dir `C:\Program Files\GIGABYTE\Control Center\`.

## 2. CORRECTION to TEAM-S4.md and RESEARCH-S4.md

- The charter says GCC installed is **26.10.21.01**. The registry says **26.11.17.01**. (26.10.21.01 is the main-program version bundled in the 26.11.19.01 full package, which is the source of the old figure.)
- `ver2.ini` (LiveUpdate main-program feed) also says 26.11.17.01. **GCC main program is already current on this PC.** A correct run must say "up to date" and NOT download the 861-901 MB package.
- Storage Library 26.12.02.01 and Sidekick 26.11.24.01 are NEWER than the versions bundled in the full package (MBStorage 26.09.22.01, Sidekick 26.10.21.01). The full package is therefore an old baseline. Components update themselves by individual downloads into `Control Center\Lib\Download\`, so the full package is not the right "latest" source for components.
- The newest installed component (26.12.02.01) postdates the zip (2026-11-23), so any "newer than installed" comparison against the zip must be per component and must expect the zip to be older.

## 3. File evidence (`C:\Program Files\GIGABYTE`)

- `Control Center\GCC.exe` file version 25.09.12.1 (exe version is not the release version; do not use it for comparison). `LaunchGCC.exe` 24.01.18.01. Registry DisplayVersion is the authoritative number.
- `Control Center\Lib\Download\` holds the component installers GCC fetched itself: `GBT_rgbMotherboard_UC_26.11.18.01.exe`, `MBStorage_26.12.02.01.exe`, `Sidekick_26.11.24.01.exe`, `3711_24.11.19.01_AISNATCH.EXE`. This confirms the naming pattern `<Component>_<ver>.exe` and that GCC's own updater is the supply path.
- Component folders under `Control Center\Lib\`: `GBT_MB_Update`, `GBT_rgbMotherboard_UC`, `GBT_RGB_Sync_Control`, `MBStorage` (with `ExtSoftware\Aac*Setup*.exe` for ENE/Patriot RGB hardware).
- Separate roots: `C:\Program Files\GIGABYTE\AISnatch\` (`AiSnatchCpl.exe` 24.9.27.1, `AIMemoryBoostModule.exe`) and `AIMemoryBoostModule\` (`main.exe`, `SCEWIN_64.exe`).

## 4. Services

| Service | State | Start |
|---|---|---|
| GigabyteUpdateService (GIGABYTE Update Service) | Running | Manual |
| AorusLcdService (GIGABYTE AORUS LCD Service) | Stopped | Manual |
| embeddedmode (Embedded Mode) | Stopped | Manual |

Regex on `GIGA|GCC|GBT|MB|Aorus|RGB|Sidekick|Snatch` also matched the Microsoft Passport Container (`NgcCtnrSvc`); ignore it. Not found by that regex: any service named GCC, GIO, or ACPI-WMI. They may use other names; GccDetect should enumerate service binaries under `C:\Program Files\GIGABYTE\` rather than guess names.

## 5. Not verified (open)

- Drivers (GIO, ACPI/WMI): the check was not run here; `pnputil /enum-drivers` filtering for GIGABYTE is still to do.
- MBEasyTune ("Performance Library") has no Uninstall entry. Whether it is installed was not determined; `Lib\GBT_MB_Update` exists, so MBUpdate is present.
- Component-level download URLs (e.g. `MBStorage_26.12.02.01.exe`) were not located. ver2.ini exists only for the main program; check `mb.download.gigabyte.com/FileList/Swhttp/LiveUpdate4/GCC/` sibling folders (`MBStorage`, `Sidekick`, etc.) for their own `ver2.ini`.

## 6. Recommendations

1. GccLatest/GccDetect: compare registry `GIGABYTE Control Center` DisplayVersion to `ver2.ini` Ver. Today both are 26.11.17.01 so no action.
2. GccDrivers: do not use the 26.11.19.01 zip to judge components; it is older than what is installed. Use per-component LiveUpdate feeds (to be located) or let GCC's own updater run.
3. GccLaunch: GCC service dependency is `GigabyteUpdateService` (Running). Launch `Control Center\GCC.exe` or `LaunchGCC.exe`, de-elevated.
4. Tests expecting installed = 26.10.21.01 must use fixtures, not live machine state.

## 7. Per-component LiveUpdate feeds (VERIFIED 2026-12-08, HTTP 200, no UA needed)

Base: `https://mb.download.gigabyte.com/FileList/Swhttp/LiveUpdate4/GCC/<ApName>/ver2.ini`

| ApName | DisplayName | feed Ver | feed Size | installed (registry) | status |
|---|---|---|---|---|---|
| GCC (`GIGABYTE Control Center`) | GIGABYTE Control Center | 26.11.17.01 | 53790136 | 26.11.17.01 | current |
| MBStorage | GIGABYTE Storage Library | 26.12.02.01 | 72485976 | 26.12.02.01 | current |
| Sidekick | Sidekick | 26.11.24.01 | 47477856 | 26.11.24.01 | current |
| GBT_rgbMotherboard_UC | Gigabyte MB RGB tool | 26.11.18.01 | 2558400 | 26.11.18.01 | current |
| GBT_RGB_Sync_Control | RGB Fusion | 26.11.18.01 | 2316720 | 26.11.18.01 | current |
| MBEasyTune | GIGABYTE Performance Library | 26.10.08.01 | 68028920 | not in Uninstall hive | feed only; verify install |
| GBT_MB_Update | Gigabyte MB Update library | 26.11.12.01 | 1288360 | not in Uninstall hive | feed only; verify install |
| AISnatch | (not found) | - | - | 24.11.19.01 | feed path unknown |

Notes:
- Feed key = `ApName` in the URL. Only `ver2.ini` was probed; the ZIP/EXE name is not in the feed, so the download name must be taken from the feed/zip listing (not yet located).
- The 26.11.19.01 full package is older than all of these, so per-component feeds are the correct "latest" source.
- `pnputil /enum-drivers` returned no GIGABYTE lines in the non-elevated shell, so the driver check (GIO/ACPI-WMI) is still open.
