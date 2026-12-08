#!/usr/bin/env python3
"""Phase 6 fix-up: compute the BIOS line in every mode, not only console.
The --json run had empty post_reboot_steps because bios_first_line was only
captured inside `if !quiet`. Runs ON the PC, in the source dir.
Reuses patch6.patch.
"""
import sys
sys.path.insert(0, '.')
from patch6 import patch

patch("main.rs", [
    (r"""    if !quiet {
        print!("{}", report::pc_summary(devices.len(), problems, &detected));
        { let l = bios::report_line(); if !l.is_empty() { let first = l.lines().next().unwrap_or("").to_string(); bios_first_line = first.clone(); log::info(&first); println!("{first}"); let rest: String = l.lines().skip(1).collect::<Vec<_>>().join("\n"); if !rest.trim().is_empty() { if let Ok(mut t) = BIOS_TAIL.lock() { *t = rest; } } } }
        if let Ok(inv) = pnpinv::inventory_all() {
""",
     r"""    // BIOS line is computed in every mode (console and --json): the final
    // report's post-reboot steps need it even when nothing is printed.
    { let l = bios::report_line(); if !l.is_empty() { let first = l.lines().next().unwrap_or("").to_string(); bios_first_line = first.clone(); log::info(&first); if !quiet { println!("{first}"); } let rest: String = l.lines().skip(1).collect::<Vec<_>>().join("\n"); if !rest.trim().is_empty() { if let Ok(mut t) = BIOS_TAIL.lock() { *t = rest; } } } }
    if !quiet {
        print!("{}", report::pc_summary(devices.len(), problems, &detected));
        if let Ok(inv) = pnpinv::inventory_all() {
""", 1),
])

print("PATCH6D APPLIED")
