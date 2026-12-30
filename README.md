# DriverForge

One pure-Rust Windows executable (`DriverForge.exe`) that scans this PC, finds missing or outdated
drivers and vendor components, fetches the latest version, verifies it and installs it silently.
PowerShell is used at runtime for one step only: reading the live list of Control Center's Update Center.

Platform: Windows 10/11 x64. Run as Administrator (the exe requests elevation through its manifest).

## Usage

```
DriverForge [/scan] [--dry-run] [--yes] [--only nvidia|amd|windows|gigabyte|all] [--json]
            [--reinstall amd|chipset] [--no-restore-point] [--auto-reboot]
            [--no-launch] [--no-gcc] [--log <path>]
DriverForge -h | --help | /?
DriverForge --version | -v
```

| Switch | Meaning |
|--------|---------|
| (none) | Find everything missing or outdated and install it. |
| `/scan`, `--scan`, `--scan-only` | Scan only: list what would be installed or updated. Installs nothing. Exit `5` when updates exist. |
| `--dry-run` | Do everything except the install. Never runs an installer. |
| `--yes` | Non-interactive: no restart prompt. A needed restart is only reported. |
| `--only <set>` | Limit providers: `nvidia`, `amd`, `windows` (Windows Update, Catalog, runtimes), `gigabyte`, or `all` (default). |
| `--json` | Machine-readable report on stdout. |
| `--reinstall amd` / `--reinstall chipset` | Repair: reinstall the latest AMD Radeon or chipset package even if current. |
| `--no-restore-point` | Skip the system restore point before installing. |
| `--auto-reboot` | Restart 30 s after the run if a restart is needed. |
| `--no-launch` | Do not open NVIDIA App or GIGABYTE Control Center at the end. |
| `--no-gcc` | Skip the GIGABYTE Control Center install/update step. |
| `--log <path>` | Log file (default `%TEMP%\DriverForge.log`). |

A full run takes several minutes; the Windows Update sweep is the slowest step (about 6 minutes in QaE2e's run on the test PC).

Windows-style switches (`/yes`, `/scan`) are accepted. Unknown switches and bad values are usage
errors (exit `64`).

### Exit codes

| Code | Meaning |
|------|---------|
| `0` | Everything current or installed. |
| `1` | At least one failure, or the check was incomplete. |
| `2` | Restart needed to finish. |
| `3` | Not Administrator (real run only; `/scan` and `--dry-run` do not need it). |
| `5` | `/scan` only: updates are available. |
| `64` | Usage error. |

## NVIDIA

- GPU driver: looked up from NVIDIA's download API for the detected GPU and installed with the silent switches. **Unverified:** the silent switches have not been proven on a real install (GAPS.md 20).
- NVIDIA App: installed or updated when missing or older than the latest release.
- Other NVIDIA devices (HD Audio, USB-C, PhysX) are looked up in the Microsoft Update Catalog. The Catalog skips AMD and NVIDIA GPUs, which the GPU providers handle. Control Panel and PhysX packages depend on what Windows or the Catalog publishes.
- At the end, when the run succeeded and no restart is pending, NVIDIA App is started and its main window is checked. If the error dialog shows or no window appears, it is relaunched once. A failed launch is a warning; the exit code does not change.

## Runtimes

- Visual C++ Redistributable, DirectX End-User Runtime and .NET Desktop Runtime are checked against the installed version. .NET versions come from the registry and the Program Files shared-framework folders only; no `dotnet` process is started.
- **Unverified:** the DirectX download URL has not been checked online (GAPS.md 21).

## GIGABYTE Control Center (GCC)

- Board identity comes from SMBIOS. Vendor support pages are used only for GIGABYTE boards.
- GCC is installed when missing, or when the latest release is newer than the installed version (read from the uninstall registry).
- Download: HTTPS; checked against the published SHA-256 when one is available. The installer's Authenticode signer must match GIGABYTE exactly, and the run is refused otherwise. **Unverified:** no GCC download URL has been confirmed yet (gigabyte.com returns 403 to non-browser clients).
- Install: Inno Setup runs silently (`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-`, log written beside the setup file) with a 30-minute timeout. **Unverified:** the switches are taken from the Inno Setup build string and have not been run on a real install.
  - Exit `0` is success. `3010` and `1641` mean a restart is needed.
  - Any other exit code fails and appends the tail of the Inno log.
  - A timeout fails with a "timed out" message.
  - After the run the registry version must equal the expected version.
- Every Control Center module that belongs to this PC is installed or updated from GIGABYTE's update server.
- Update Center: on every run the live motherboard list for this PC is read from GIGABYTE's own library, and everything it offers is installed silently (`-s`, GIGABYTE signature required). Never installed: Norton. The BIOS is left to `updatebios`, and device firmware is only reported. The graphics card driver comes from NVIDIA directly; firmware for GIGABYTE monitors and SSDs is not covered.
- At the end, GCC is started de-elevated and its window is checked (one relaunch on failure), unless `--no-launch`, a dry run, a scan, or a pending restart. The exe must carry a GIGABYTE Authenticode signature. **Not verified on a real PC:** the launch has not been run live (GAPS.md 12c). Code review passed.

## Run flow

1. Check Administrator rights (real runs only).
2. Start the log.
3. Scan devices (WMI and SetupAPI). Devices with problem codes are listed.
4. Run all providers in parallel. A provider that fails or panics is reported; the others continue.
5. Compare each candidate with the installed version.
6. Install (skipped for `--dry-run` and `/scan`): restore point first, then each candidate in turn.
7. Re-scan and re-check. A device that still has a problem code fails the run.
8. Report per device. If a restart is needed, asked once (`[N]ow / [L]ater`) unless `--yes` or `--auto-reboot`.
9. Open NVIDIA App and GCC (see above).
10. Exit with the code from the table.

## Safety

- HTTPS only. Downloads are limited to an allowlist of vendor hosts, including across redirects.
- Hash checks where a vendor publishes a hash; Authenticode signature checks (WinVerifyTrust) for installers.
- A system restore point is created before installing, unless `--no-restore-point`.
- `/scan` and `--dry-run` change nothing on the system.
- Windows Update is paused at the end of every real run (automatic updates and driver delivery off, paused until 2099). The run reports whether the pause was confirmed. Undo it manually if you want Windows Update back. If the process is killed before it exits normally, the pause is not recovered on the next run (GAPS.md 7b).
- Installers run under a timeout. Killing the whole child process tree on timeout is not guaranteed yet (GAPS.md 18).

## AMD guarantee

- DriverForge never uninstalls an AMD component. Before a run it saves every installed AMD / Ryzen / Radeon package to `%TEMP%\DriverForge-amd-before.json`; after the run it compares and prints a red line if anything vanished.
- A failed driver install only rolls back INF files that are byte-identical to its own package, never anything another installer added.
- Latest AMD Chipset Software, AMD Software (Adrenalin) and Ryzen Master are installed or updated by the exe itself.

## Max performance (permanent)

Every real run (and a logon task `DriverForge-MaxPerformance`, `--apply-performance`) sets: power plan (your own active plan is kept and tuned; stock Balanced is replaced by Ultimate Performance), CPU min/max 100 %, boost mode aggressive, no core parking, PCIe link-state power saving off, USB selective suspend off, Game Mode on, hardware GPU scheduling on, best-performance visual effects.

## Device coverage

- Every present device with a driver is looked up, whatever its class, including chipset (ACPI) devices. A device is searched by model id and by its exact board id, and every newer package is checked against the device's hardware ids.
- Skipped on purpose: virtual entries without a driver, packages made only for a newer Windows release, and audio effect components (they come with the audio driver).

## Windows startup

Every real run switches off the background parts that vendor apps start with Windows (GIGABYTE Control Center, AMD Software, NVIDIA App, Logi Options+ updater, Realtek helper). Nothing is deleted: tasks and startup entries are disabled, services are set to Manual, and the apps start what they need when opened. An app can switch its item back on when it is opened by hand; the next run switches it off again. Driver services are never touched.

## Cleanup

Every real run deletes its own temporary files on C:, installer leftovers (`C:\AMD`, `C:\NVIDIA\DisplayDriver`, AMD install logs, its winget downloads), staged downloads, and prepared BIOS files that are not newer than the installed BIOS. The log is kept under 2 MB. Kept on purpose: `.state\msi-cache` (about 340 MB), which Windows Installer needs to repair or update the AMD packages.

## BIOS update

When a newer BIOS exists the exe downloads it into a ready-to-flash USB folder with a short numbered `BIOS-STEPS.txt` (Q-Flash from the BIOS).

## How to use it yourself

1. Double-click `DriverForge.exe`. Windows asks for Administrator (UAC); accept.
2. It scans this PC (NVIDIA, AMD, Windows, GIGABYTE components), finds missing or outdated drivers, downloads the latest versions, verifies them and installs them silently. Every install, update and setting is done by the exe itself at run time.
3. Progress and results are written to `C:\Temp\DriverForge.log`. A reboot may be needed afterwards (exit code 3010).
4. To only look without changing anything, run it from a terminal with `--dry-run`.

### Rebuild with update-build-test.ps1

```
powershell -ExecutionPolicy Bypass -File scripts\update-build-test.ps1
```

`scripts/update-build-test.ps1` pulls the latest sources, runs `cargo build --release`, runs `cargo test --release`, and copies the new `DriverForge.exe` to the repo root.

## Build

Toolchain `stable-x86_64-pc-windows-gnu`; `windres` must be on PATH for the manifest.

```
cargo build --release
cargo test
```

`build.rs` embeds `app.manifest` through `app.rc`. The release profile is size-optimised with LTO, stripped, `panic = "abort"`.

## Sources

NVIDIA download API and driver/App pages, GIGABYTE support pages (browser User-Agent required),
Windows Update Agent COM API, Microsoft Update Catalog.
