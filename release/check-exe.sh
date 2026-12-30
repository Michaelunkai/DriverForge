#!/usr/bin/env bash
# Smoke-check a built DriverForge.exe. Usage: release/check-exe.sh [path/to/DriverForge.exe]
# Default path: F:/study/projects/DriverForge/.targets/release/x86_64-pc-windows-gnu/release/DriverForge.exe
# Exit 0 = all checks pass; exit 1 = at least one check failed. Dry-run exit 0, 2 (pending reboot) or 5 (incomplete) passes.
# Does NOT install anything: only --help and --scan-only --dry-run are executed.

set -u

EXE="${1:-F:/study/projects/DriverForge/.targets/release/x86_64-pc-windows-gnu/release/DriverForge.exe}"
MIN_BYTES=102400          # 100 KB floor: smaller means a broken/stub build
MAX_BYTES=20971520        # 20 MB ceiling: larger means debug info or lost strip/LTO
SCAN_TIMEOUT=600          # seconds, scan must never hang

fails=0
pass() { printf 'PASS  %s\n' "$1"; }
fail() { printf 'FAIL  %s\n' "$1"; fails=$((fails + 1)); }

if [ ! -f "$EXE" ]; then
  fail "exe not found: $EXE"
  echo "RESULT: FAIL ($fails)"; exit 1
fi
# timeout(1) cannot run a bare relative name (exit 127); make path absolute.
EXE="$(cd "$(dirname "$EXE")" && pwd)/$(basename "$EXE")"

# 1. size
size=$(stat -c %s "$EXE")
printf 'INFO  size=%s bytes (%s MB)\n' "$size" "$(( size / 1048576 ))"
if [ "$size" -ge "$MIN_BYTES" ] && [ "$size" -le "$MAX_BYTES" ]; then
  pass "size within $MIN_BYTES..$MAX_BYTES bytes"
else
  fail "size $size outside $MIN_BYTES..$MAX_BYTES"
fi

# 2. PE headers: 'MZ' at offset 0, 'PE\0\0' at offset e_lfanew (0x3c)
mz=$(od -An -tx1 -N2 "$EXE" | tr -d ' ')
if [ "$mz" = "4d5a" ]; then pass "DOS header MZ"; else fail "DOS header magic is '$mz', want 4d5a"; fi
lfanew_hex=$(od -An -tu4 -j60 -N4 "$EXE" | tr -d ' ')
pe=$(od -An -c -j"$lfanew_hex" -N4 "$EXE" | tr -d ' ')
if [ "$pe" = "P E\\0\\0" ] || [ "$pe" = 'PE\0\0' ]; then pass "PE signature at e_lfanew=$lfanew_hex"; else fail "PE signature missing at offset $lfanew_hex (got '$pe')"; fi
machine=$(od -An -tx2 -j$((lfanew_hex + 4)) -N2 "$EXE" | tr -d ' ')
if [ "$machine" = "8664" ]; then pass "machine x64 (0x8664)"; else fail "machine 0x$machine, want 0x8664 (x64)"; fi

# 3. manifest: requireAdministrator must be embedded as raw XML in .rsrc
if grep -aq 'requestedExecutionLevel level="requireAdministrator"' "$EXE"; then
  pass "manifest requireAdministrator embedded"
else
  fail "manifest requireAdministrator NOT found in exe"
fi

# 4. --help exits 0 and prints usage
help_out=$("$EXE" --help 2>&1); help_rc=$?
if [ "$help_rc" -eq 0 ] && printf '%s' "$help_out" | grep -q 'USAGE'; then
  pass "--help exit 0 with USAGE"
else
  fail "--help exit $help_rc (USAGE present: $(printf '%s' "$help_out" | grep -c USAGE))"
fi

# 5. --scan-only --dry-run exits 0 (no install, no GCC launch)
scan_out=$(timeout "$SCAN_TIMEOUT" "$EXE" --scan-only --dry-run --no-launch 2>&1); scan_rc=$?
if [ "$scan_rc" -eq 0 ] || [ "$scan_rc" -eq 2 ] || [ "$scan_rc" -eq 5 ]; then
  pass "--scan-only --dry-run exit $scan_rc (0 ok, 2 reboot pending, 5 incomplete; never 1 or timeout)"
else
  fail "--scan-only --dry-run exit $scan_rc (124 = timeout)"
  printf '%s\n' "$scan_out" | tail -20
fi

if [ "$fails" -eq 0 ]; then
  echo "RESULT: PASS (0 failures)"; exit 0
fi
echo "RESULT: FAIL ($fails failures)"; exit 1
