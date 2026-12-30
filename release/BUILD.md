# DriverForge release build

## Rules
- Only the Release agent and the orchestrator run `cargo build --release`.
- Target dir is fixed: `F:/study/projects/DriverForge/.targets/release`. It may be deleted after a release to save space (about 1.3 GB); the next build then takes a few minutes longer.
- Never overwrite `DriverForge.exe` in the project root. The orchestrator copies the built exe there.
- Real installs are forbidden for test runs. Smoke checks use `--help` and `--scan-only --dry-run` only.

## Build
```sh
cd /f/study/projects/DriverForge
CARGO_TARGET_DIR=F:/study/projects/DriverForge/.targets/release cargo build --release 2>&1 | tail -30
```
Output exe: `F:/study/projects/DriverForge/.targets/release/x86_64-pc-windows-gnu/release/DriverForge.exe` (toolchain sets default target triple, so cargo adds the triple dir).

Preconditions:
- `cargo check` is green for the whole tree.
- Zero warnings from the crate (`cargo build --release 2>&1 | grep -c '^warning'` must be 0).
- Release profile (Cargo.toml): `opt-level="s"`, `lto=true`, `codegen-units=1`, `strip=true`, `panic="abort"`.

## Smoke check
```sh
bash release/check-exe.sh                      # default exe path
bash release/check-exe.sh <path/to/DriverForge.exe>
```
Checks, in order:
1. Size between 100 KB and 20 MB.
2. PE: `MZ` header, `PE\0\0` at e_lfanew, machine x64 (0x8664).
3. Embedded manifest contains `requestedExecutionLevel level="requireAdministrator"`.
4. `--help` exits 0 and prints `USAGE`.
5. `--scan-only --dry-run --no-launch` exits 0 (600 s timeout).

Exit 0 = all pass. Exit 1 = at least one fail; failing lines print as `FAIL`.

## Exit codes of the exe (from charter)
0 ok, 1 failures, 2 reboot needed, 3 not admin.

## After each wave
Re-run `release/check-exe.sh` on a fresh release build when NoDoubt asks. Report size and PASS/FAIL lines to NoDoubt and the orchestrator.
