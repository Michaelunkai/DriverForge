//! Minimal step-by-step Q-Flash (GIGABYTE/AORUS) instructions for a prepared BIOS file.

/// Builds the plain-text Q-Flash guide. `file` = BIOS file name on the USB stick,
/// `drive_hint` = folder/drive where it was prepared.
pub fn qflash_instructions(board: &str, installed: &str, latest: &str, file: &str, drive_hint: &str) -> String {
    let mut s = String::new();
    s.push_str(&format!("BIOS UPDATE READY - {board}: installed {installed} -> {latest}\n"));
    s.push_str(&format!("File: {file}  (prepared in {drive_hint})\n\n"));
    s.push_str("Keep the PC powered the whole time; do not switch it off during the update.

");
    s.push_str("TO INSTALL IT: save your work, then run\n\n      updatebios\n\n  It checks the file against GIGABYTE's checksum, flashes it, restarts the PC into Windows by itself\n  and shows the result after you sign in. Do not switch the PC off while it runs.\n\n");
    s.push_str("MANUAL ALTERNATIVE (Q-Flash, ~5 min, do NOT turn the PC off during it):\n");
    s.push_str(&format!("  1. Copy {file} to the ROOT of a USB stick formatted FAT32 (no sub-folder).\n"));
    s.push_str("  2. Leave the USB stick plugged in. Restart the PC.\n");
    s.push_str("  3. Press DEL repeatedly at the logo to enter BIOS.\n");
    s.push_str("  4. Press End at the logo for Q-Flash, or in BIOS press F8, or open the Tools tab and choose Q-Flash.\n");
    s.push_str("  5. Choose Update BIOS, pick the USB stick, select the file above.\n");
    s.push_str("  6. Confirm with Enter/Yes. Wait until it says done; the PC restarts by itself.\n");
    s.push_str("  7. Press DEL again, choose Load Optimized Defaults (F7), then F10 to save and exit.\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn qflash_text_has_all_steps_and_versions() {
        let t = qflash_instructions("X870E AORUS PRO", "F5", "F7", "X870EAP.F7", "F://bios");
        assert!(t.contains("F5 -> F7") && t.contains("X870EAP.F7") && t.contains("FAT32"));
        for n in 1..=7 { assert!(t.contains(&format!("  {n}. ")), "step {n}"); }
        assert!(t.contains("Q-Flash") && t.contains("DEL") && t.contains("F10"));
    }

    #[test]
    fn qflash_exactly_seven_steps_short() {
        let t = qflash_instructions("X870E AORUS PRO", "FB2a", "FB2e", "X870EAORUSPRO11.FB2e", "F://bios");
        assert!(t.contains("  7. ") && !t.contains("  8. "), "must be exactly 7 steps");
        let steps = t.lines().filter(|l| {
            let b = l.trim_start();
            b.len() > 2 && b.as_bytes()[0].is_ascii_digit() && &b[1..3] == ". "
        }).count();
        assert_eq!(steps, 7);
        assert!(t.contains("FB2a -> FB2e") && t.contains("X870EAORUSPRO11.FB2e") && t.contains("FAT32"));
        assert!(t.lines().count() < 25, "guide must stay minimal");
    }
}
