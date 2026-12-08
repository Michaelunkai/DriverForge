//! Board identity (SMBIOS via WMI) and GIGABYTE support-page URL resolution.
#![allow(dead_code)]
use serde::Deserialize;
use wmi::WMIConnection;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Board {
    pub manufacturer: String,
    pub product: String,
    pub bios_version: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct BaseBoardRow {
    manufacturer: Option<String>,
    product: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct BiosRow {
    #[serde(rename = "SMBIOSBIOSVersion")]
    smbios_bios_version: Option<String>,
}

const GCC_PAGE: &str = "https://www.gigabyte.com/Consumer/Software/GIGABYTE-Control-Center";

/// Reads Win32_BaseBoard and Win32_BIOS. A missing BIOS row is not fatal; a missing
/// baseboard row is an error because identity cannot be established without it.
pub fn board() -> Result<Board, String> {
    let com = wmi::COMLibrary::new()
        .or_else(|_| unsafe { Ok::<_, wmi::WMIError>(wmi::COMLibrary::assume_initialized()) })
        .map_err(|e| format!("COM init failed: {e}"))?;
    let con = WMIConnection::new(com).map_err(|e| format!("WMI connect failed: {e}"))?;
    let base: Vec<BaseBoardRow> = con
        .raw_query("SELECT Manufacturer, Product FROM Win32_BaseBoard")
        .map_err(|e| format!("Win32_BaseBoard query failed: {e}"))?;
    let bios: Vec<BiosRow> = con
        .raw_query("SELECT SMBIOSBIOSVersion FROM Win32_BIOS")
        .unwrap_or_default();
    parse_board(base.into_iter().next(), bios.into_iter().next())
}

fn parse_board(base: Option<BaseBoardRow>, bios: Option<BiosRow>) -> Result<Board, String> {
    let base = base.ok_or_else(|| "Win32_BaseBoard returned no rows".to_string())?;
    let clean = |s: Option<String>| s.map(|v| v.trim().to_string()).unwrap_or_default();
    let board = Board {
        manufacturer: clean(base.manufacturer),
        product: clean(base.product),
        bios_version: clean(bios.and_then(|b| b.smbios_bios_version)),
    };
    if board.manufacturer.is_empty() && board.product.is_empty() {
        return Err("Win32_BaseBoard manufacturer and product are empty".into());
    }
    Ok(board)
}

/// True when the baseboard is a GIGABYTE/AORUS board. Any WMI failure counts as false.
pub fn is_gigabyte() -> bool {
    match board() {
        Ok(b) => is_gigabyte_board(&b),
        Err(_) => false,
    }
}

fn is_gigabyte_board(b: &Board) -> bool {
    let m = b.manufacturer.to_ascii_lowercase();
    m.contains("gigabyte") || b.product.to_ascii_lowercase().contains("aorus")
}

/// Support URLs for a GIGABYTE board: the board's driver/download page and the GCC page.
/// Returns an empty list for non-GIGABYTE boards or product names with no usable slug.
pub fn support_urls(b: &Board) -> Vec<String> {
    if !is_gigabyte_board(b) {
        return Vec::new();
    }
    let slug = product_slug(&b.product);
    if slug.is_empty() {
        return vec![GCC_PAGE.to_string()];
    }
    // "-rev-10" is the URL form the search index holds for X870E AORUS PRO rev 1.0
    // (qa/gcc/RESEARCH-S2.md); the plain slug is kept as a fallback.
    vec![
        format!("https://www.gigabyte.com/Motherboard/{slug}-rev-10/support#support-dl-driver"),
        format!("https://www.gigabyte.com/Motherboard/{slug}/support#support-dl-driver"),
        GCC_PAGE.to_string(),
    ]
}

/// Keeps ASCII letters, digits and '-'; spaces and '_' become '-'. Everything else is dropped,
/// so the result is safe to place in a URL path segment.
fn product_slug(product: &str) -> String {
    let mut out = String::new();
    for c in product.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if c == ' ' || c == '_' || c == '-' {
            if !out.ends_with('-') && !out.is_empty() {
                out.push('-');
            }
        }
    }
    out.trim_end_matches('-').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(m: &str, p: &str) -> Board {
        Board { manufacturer: m.into(), product: p.into(), bios_version: String::new() }
    }

    #[test]
    fn detects_gigabyte_by_manufacturer() {
        assert!(is_gigabyte_board(&b("Gigabyte Technology Co., Ltd.", "X870E AORUS PRO")));
    }

    #[test]
    fn detects_aorus_product_without_manufacturer() {
        assert!(is_gigabyte_board(&b("", "X870E AORUS PRO")));
    }

    #[test]
    fn rejects_other_vendors() {
        assert!(!is_gigabyte_board(&b("ASUSTeK COMPUTER INC.", "ROG STRIX X870E-E")));
        assert!(!is_gigabyte_board(&b("", "")));
    }

    #[test]
    fn slug_turns_product_into_path_segment() {
        assert_eq!(product_slug("X870E AORUS PRO"), "X870E-AORUS-PRO");
        assert_eq!(product_slug("  a__b  c "), "a-b-c");
        assert_eq!(product_slug("../etc/passwd?x"), "etcpasswdx");
        assert_eq!(product_slug("???"), "");
    }

    #[test]
    fn support_urls_for_gigabyte_board() {
        let urls = support_urls(&b("Gigabyte Technology Co., Ltd.", "X870E AORUS PRO"));
        assert_eq!(
            urls,
            vec![
                "https://www.gigabyte.com/Motherboard/X870E-AORUS-PRO-rev-10/support#support-dl-driver".to_string(),
                "https://www.gigabyte.com/Motherboard/X870E-AORUS-PRO/support#support-dl-driver".to_string(),
                GCC_PAGE.to_string(),
            ]
        );
    }

    #[test]
    fn support_urls_empty_for_other_vendor() {
        assert!(support_urls(&b("ASUSTeK COMPUTER INC.", "ROG")).is_empty());
    }

    #[test]
    fn support_urls_gcc_page_only_when_slug_empty() {
        assert_eq!(support_urls(&b("Gigabyte", "???")), vec![GCC_PAGE.to_string()]);
    }

    #[test]
    fn parse_board_requires_baseboard_row() {
        assert!(parse_board(None, None).is_err());
    }

    #[test]
    fn parse_board_trims_and_tolerates_missing_bios() {
        let base = BaseBoardRow {
            manufacturer: Some(" Gigabyte Technology Co., Ltd. ".into()),
            product: Some("X870E AORUS PRO".into()),
        };
        let got = parse_board(Some(base), None).unwrap();
        assert_eq!(got.manufacturer, "Gigabyte Technology Co., Ltd.");
        assert_eq!(got.product, "X870E AORUS PRO");
        assert_eq!(got.bios_version, "");
    }

    #[test]
    fn parse_board_rejects_all_empty() {
        let base = BaseBoardRow { manufacturer: None, product: Some("  ".into()) };
        assert!(parse_board(Some(base), None).is_err());
    }

    #[test]
    fn live_board_reads_from_wmi() {
        // Runs on the real machine: a WMI baseboard row must exist.
        let got = board().expect("Win32_BaseBoard readable");
        assert!(!got.product.is_empty());
    }
}
