# RESEARCH-S4: latest GIGABYTE Control Center (GCC) endpoints

Box 29 (GccResearch). Researched 2026-12-08 by agent 1845. Read-only: nothing was installed. Only HEAD requests and a 1024-byte Range download were used.

## 1. Latest full package (VERIFIED)

| field | value |
|---|---|
| version | **26.11.19.01** (newer than the 26.11.05.01 in TEAM-S4.md) |
| release date | 2026-11-23 |
| URL | `https://download.gigabyte.com/FileList/Utility/GCC_26.11.19.01.zip?v=8d94b870b9f4c9490f31d42410d3cbcf0` |
| size | 901814634 bytes (`Content-Length`, matches the support-page JSON `fileSize`) |
| type | `application/zip`, `Accept-Ranges: bytes` |
| ETag | `"8d94b870b9f4c9490f31d42410d3cbcf:1795456488.892672"` |
| Last-Modified | Mon, 23 Nov 2026 04:02:30 GMT |
| server | AkamaiNetStorage |

- The first ETag field (`8d94b870b9f4c9490f31d42410d3cbcf`) is the Akamai NetStorage MD5 of the object. The `?v=` query is the same MD5 with a trailing `0` appended. GccPkg can use it as the expected MD5 after a full download. This is a supplementary check only; Authenticode (GIGABYTE signer) stays the trust anchor.
- The zip holds one entry, **stored with no compression** (method 0): `GIGABYTE Control Center_2026_OCT_release_All_Setup_26.11.19.01.exe`. The local header shows CRC32 `0x0862df08` and an uncompressed size of 0x35c09860 = 901814368 bytes. The inner name still says `OCT`, so do not parse the month from it; parse the trailing `NN.NN.NN.NN`.
- The installer is Inno Setup. Its silent switches (`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-`) were NOT re-verified here because no real install is allowed.

Component versions bundled in 26.11.19.01 (from the support-page description):
Cooler 26.08.24.01, Keyboard 26.10.08.01, VGA 26.11.12.01, Power 26.08.24.01, Mouse 26.10.05.01, SingleLed 26.10.08.01, **MBUpdate 26.10.06.01, MBEasyTune 26.10.08.01, MBStorage 26.09.22.01**, RGB_Sync_Control 26.10.14.01, rgbMotherboard 26.10.14.01, Notebook 26.08.28.01, Sidekick 26.10.21.01, **GCC Main Program 26.10.21.01**.

CORRECTION (see RESEARCH-S4B.md): the registry on this PC says installed GCC is **26.11.17.01**, equal to ver2.ini, so the main program is already current. The 26.10.21.01 figure from TEAM-S4.md is stale. The paragraph below is superseded on that point.

Note: the bundled *Main Program* version in the zip is 26.10.21.01. The package version (26.11.19.01) and the main-program version are different numbers. Idempotence must compare like with like (see section 4).

## 2. LiveUpdate feed (VERIFIED, no UA needed)

`https://mb.download.gigabyte.com/FileList/Swhttp/LiveUpdate4/GCC/GIGABYTE%20Control%20Center/ver2.ini` returns 200:
```
Ver=26.11.17.01
Size=53790136
Date=2026/11/26
eng=Gigabyte GIGABYTE Control Center Main Program
```
This is the main-program-only updater (about 54 MB), already used by `src/gcc_latest.rs` (`LIVE_UPDATE_BASE`). Its version (26.11.17.01) is newer than the main program inside the 26.11.19.01 full package (26.10.21.01).

## 3. Access behaviour (VERIFIED)

| host / URL | plain curl | curl + browser UA/Referer | headed Chrome (Playwright) |
|---|---|---|---|
| `www.gigabyte.com/Motherboard/X870E-AORUS-PRO-rev-10/support` | 403 | 403 | 200 |
| `www.gigabyte.com/WebPage/942/global/` | 403 | 403 | not tried |
| `download.gigabyte.com/FileList/Utility/GCC_*.zip` | **200 HEAD, 206 Range** | 200 | n/a |
| `mb.download.gigabyte.com/.../ver2.ini` | 200 | 200 | n/a |

- Akamai blocks www.gigabyte.com for any non-browser client, even with browser headers. The exe (pure Rust, WinHTTP) cannot rely on scraping the support page.
- The download CDN has no bot wall.
- The support page is a Nuxt app. File data sits in the serialized JSON payload with `/` escaped as `/`, not in `<a href>`. An href scraper (`gcc_latest::hrefs`) would find nothing even if the page loaded. Records look like `"GCC_26.11.19.01",901814634,"26.11.19.01","<desc>","2026-11-23T00:00:00","https://download.gigabyte.com/FileList/Utility/GCC_26.11.19.01.zip?v=..."`.

## 4. Recommendations for owners

1. **GccLatest** (`src/gcc_latest.rs`) and **GccProvider**: the full-package filename follows `FileList/Utility/GCC_<ver>.zip`. Support-page scraping is dead for WinHTTP (403). Options:
   - (a) Keep LiveUpdate `ver2.ini` as the primary source for main-program version and URL (works now).
   - (b) For the full package, probe candidate URLs `https://download.gigabyte.com/FileList/Utility/GCC_<ver>.zip` with HEAD. The CDN answers 404 for unknown names. Seed with the known 26.11.19.01.
   - (c) If any page parser remains, unescape `/` before matching, and accept the `GCC_` prefix and `.zip` suffix.
2. **GccDetect / idempotence**: installed `GCC Main Program` version is the right comparison key. Package 26.11.19.01 contains Main Program 26.10.21.01, the same as installed. Do not reinstall the full package because 26.11.19.01 > 26.10.21.01. Compare the main program against ver2.ini 26.11.17.01 instead.
3. **GccPkg**: the zip uses the stored method. The `zip` crate handles it. Verify size 901814634 and the ETag MD5 before extracting. Then verify the inner exe's Authenticode signature (GIGABYTE).
4. **Tests / fixtures (QaGcc, QaFixtures)**: hardcoded `26.11.05.01` in `gcc.rs`, `gcc_detect.rs`, `gcc_drivers.rs`, `gcc_install.rs`, and `gcc_latest.rs` tests is now one release stale. That is fine for fixtures but not for any "latest" constant.
5. TEAM-S4 MACHINE FACTS say a local `qa/gcc/GCC.zip` exists. **It does not exist** in this tree (`qa/gcc/` was absent before this file).

## 5. Other X870E AORUS PRO utility items (support page, Utility section)

| file | version | date | URL |
|---|---|---|---|
| mb_utility_ITESHFU_v4.1.37_5711 | 4.1.37 | 2026-10-15 | `https://download.gigabyte.com/FileList/Utility/mb_utility_ITESHFU_v4.1.37_5711.zip?v=8709d7acd54d8aa75988af49ead72c02` (3412009 B) |
| mb_utility_ITESHFU_v4.1.36_5711 | 4.1.36 | 2026-01-23 | `...mb_utility_ITESHFU_v4.1.36_5711.zip?v=db708d16e11b36cce5575dfce3b126c6` (3885605 B) |

ITESHFU is IT5711 RGB-controller **firmware**. DriverForge must not flash it automatically (firmware: unsafe, not a driver). Performance Library, Storage Library, and A.I. Snatch are not separate downloads on this board's page; they ship inside the GCC full package (MBEasyTune, MBStorage).

## Method

Headed Chrome via Playwright (`playwright-core`, system Chrome, temp profile) loaded the support page (HTTP 200, 841 KB DOM). Records were extracted with a regex over the serialized payload. CDN checks used curl `-I` and `-r 0-1023` only.
