//! Version parsing/comparison. Never panics.
use std::cmp::Ordering;

#[derive(Debug, PartialEq, Eq)]
struct Parsed {
    nums: Vec<String>,   // digit strings, leading zeros stripped
    pre: Option<Vec<String>>, // Some(numbers after a pre-release word)
}

fn strip_zeros(s: &str) -> String {
    let t = s.trim_start_matches('0');
    if t.is_empty() { "0".into() } else { t.into() }
}

fn cmp_num(a: &str, b: &str) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

fn cmp_vec(a: &[String], b: &[String]) -> Ordering {
    let n = a.len().max(b.len());
    let zero = "0".to_string();
    for i in 0..n {
        let x = a.get(i).unwrap_or(&zero);
        let y = b.get(i).unwrap_or(&zero);
        let o = cmp_num(x, y);
        if o != Ordering::Equal { return o; }
    }
    Ordering::Equal
}

fn is_pre_word(w: &str) -> bool {
    matches!(w, "alpha" | "beta" | "rc" | "pre" | "preview" | "dev" | "test" | "nightly" | "snapshot" | "canary")
}

fn parse(v: &str) -> Parsed {
    let mut s = v.trim();
    if let Some(r) = s.strip_prefix(['v', 'V']) {
        if r.starts_with(|c: char| c.is_ascii_digit()) { s = r; }
    }
    // tokenize into digit runs and letter runs (ASCII only; others are separators)
    let mut toks: Vec<(bool, String)> = Vec::new();
    for c in s.chars() {
        let kind = if c.is_ascii_digit() { Some(true) } else if c.is_ascii_alphabetic() { Some(false) } else { None };
        match kind {
            None => toks.push((true, String::new())), // separator marker
            Some(k) => match toks.last_mut() {
                Some((lk, t)) if *lk == k && !t.is_empty() => t.push(c.to_ascii_lowercase()),
                _ => toks.push((k, c.to_ascii_lowercase().to_string())),
            },
        }
    }
    let toks: Vec<(bool, String)> = toks.into_iter().filter(|(_, t)| !t.is_empty()).collect();
    // Leading label words ("Version", "GCC") are skipped until the first number.
    // Numbers continue until a letter run that is not a pre-release word ("WHQL", "build").
    // A pre-release word after numbers starts the pre tail; numbers after it are kept.
    let mut nums: Vec<String> = Vec::new();
    let mut pre: Option<Vec<String>> = None;
    for (is_digit, t) in &toks {
        if *is_digit {
            match pre.as_mut() {
                Some(p) => p.push(strip_zeros(t)),
                None => nums.push(strip_zeros(t)),
            }
        } else if pre.is_none() && is_pre_word(t) {
            if !nums.is_empty() { pre = Some(Vec::new()); }
        } else if nums.is_empty() {
            continue;
        } else {
            break;
        }
    }
    Parsed { nums, pre }
}

pub fn cmp(a: &str, b: &str) -> Ordering {
    let (pa, pb) = (parse(a), parse(b));
    cmp_vec(&pa.nums, &pb.nums).then_with(|| match (&pa.pre, &pb.pre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(x), Some(y)) => cmp_vec(x, y),
    })
}

/// True when `latest` carries a version and is strictly greater than `installed`.
/// Unparseable `latest` (no digits) is never newer. Empty/unparseable `installed`
/// counts as older than any real `latest`.
pub fn is_newer(latest: &str, installed: &str) -> bool {
    !parse(latest).nums.is_empty() && cmp(latest, installed) == Ordering::Greater
}

/// Windows driver version 32.0.16.2114 -> NVIDIA version 621.14.
pub fn nvidia_from_windows(v: &str) -> Option<String> {
    let parts: Vec<&str> = v.trim().split('.').collect();
    if parts.len() != 4 || parts.iter().any(|p| p.is_empty() || !p.bytes().all(|c| c.is_ascii_digit())) {
        return None;
    }
    let last = parts[2].chars().last()?;
    let p4 = parts[3];
    if p4.len() > 4 { return None; }
    let digits = format!("{last}{p4:0>4}");
    let (maj, min) = digits.split_at(3);
    let maj = maj.trim_start_matches('0');
    if maj.is_empty() { return None; }
    Some(format!("{maj}.{min}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Ordering::*;

    #[test] fn nv_basic() { assert_eq!(nvidia_from_windows("32.0.16.2114").as_deref(), Some("621.14")); }
    #[test] fn nv_560() { assert_eq!(nvidia_from_windows("32.0.15.6094").as_deref(), Some("560.94")); }
    #[test] fn nv_ws() { assert_eq!(nvidia_from_windows(" 31.0.15.5123 ").as_deref(), Some("551.23")); }
    #[test] fn nv_short() { assert_eq!(nvidia_from_windows("32.0.16"), None); }
    #[test] fn nv_long() { assert_eq!(nvidia_from_windows("32.0.16.2114.1"), None); }
    #[test] fn nv_empty() { assert_eq!(nvidia_from_windows(""), None); }
    #[test] fn nv_alpha() { assert_eq!(nvidia_from_windows("32.0.x.2114"), None); }
    #[test] fn nv_empty_part() { assert_eq!(nvidia_from_windows("32.0..2114"), None); }
    #[test] fn nv_p4_long() { assert_eq!(nvidia_from_windows("32.0.16.21145"), None); }
    #[test] fn nv_unicode() { assert_eq!(nvidia_from_windows("３２.0.16.2114"), None); }
    #[test] fn nv_padded() { assert_eq!(nvidia_from_windows("32.0.15.0994").as_deref(), Some("509.94")); }
    #[test] fn nv_leading_zero_major() { assert_eq!(nvidia_from_windows("32.0.10.0094"), None); }

    #[test] fn eq_trailing_zero() { assert_eq!(cmp("1.0", "1.0.0"), Equal); }
    #[test] fn unequal_len() { assert_eq!(cmp("1.2.3", "1.2"), Greater); }
    #[test] fn numeric_not_lex() { assert_eq!(cmp("1.10", "1.9"), Greater); }
    #[test] fn leading_zeros() { assert_eq!(cmp("1.02", "1.2"), Equal); }
    #[test] fn v_prefix() { assert_eq!(cmp("v1.2", "1.2"), Equal); }
    #[test] fn v_upper() { assert_eq!(cmp("V2.0", "1.9"), Greater); }
    #[test] fn whql_ignored() { assert_eq!(cmp("621.14 WHQL", "621.14"), Equal); }
    #[test] fn beta_less() { assert_eq!(cmp("1.2.3-beta", "1.2.3"), Less); }
    #[test] fn beta_numbers() { assert_eq!(cmp("1.2-beta2", "1.2-beta10"), Less); }
    #[test] fn rc_vs_beta_same_rank() { assert_eq!(cmp("1.0-rc1", "1.0-rc1"), Equal); }
    #[test] fn beta_newer_base() { assert_eq!(cmp("1.3-beta", "1.2"), Greater); }
    #[test] fn dates() { assert_eq!(cmp("2024-05-01", "2023-12-31"), Greater); }
    #[test] fn dates_dotted() { assert_eq!(cmp("2024.05.01", "2024.5.2"), Less); }
    #[test] fn big_numbers() { assert_eq!(cmp("99999999999999999999999.1", "99999999999999999999998.9"), Greater); }
    #[test] fn amd_ver() { assert_eq!(cmp("32.0.21045.20006", "32.0.21045.20007"), Less); }
    #[test] fn amd_chipset() { assert_eq!(cmp("8.09.28.1124", "7.99.1"), Greater); }
    #[test] fn empty_both() { assert_eq!(cmp("", ""), Equal); }
    #[test] fn empty_vs_ver() { assert_eq!(cmp("", "1.0"), Less); }
    #[test] fn garbage() { assert_eq!(cmp("abc", "xyz"), Equal); }
    #[test] fn unicode_no_panic() { let _ = cmp("１.２ ü", "é"); }
    #[test] fn commas_underscores() { assert_eq!(cmp("1_2_3", "1.2.3"), Equal); }
    #[test] fn digits_letters_glued() { assert_eq!(cmp("1.2.3a", "1.2.3"), Equal); }
    #[test] fn is_newer_true() { assert!(is_newer("621.14", "560.94")); }
    #[test] fn is_newer_equal_false() { assert!(!is_newer("1.0", "1.0.0")); }
    #[test] fn is_newer_older_false() { assert!(!is_newer("1.0", "1.1")); }
    #[test] fn antisymmetric() {
        for (a, b) in [("1.2", "1.10"), ("2-beta", "2"), ("", "0")] {
            assert_eq!(cmp(a, b), cmp(b, a).reverse());
        }
    }

    // GIGABYTE Control Center date-style versions: YY.MM.DD.NN
    #[test] fn gcc_month_11_over_10() { assert_eq!(cmp("26.11.05.01", "26.10.21.01"), Greater); }
    #[test] fn gcc_is_newer() { assert!(is_newer("26.11.05.01", "26.10.21.01")); }
    #[test] fn gcc_not_newer_reverse() { assert!(!is_newer("26.10.21.01", "26.11.05.01")); }
    #[test] fn gcc_equal_not_newer() { assert!(!is_newer("26.11.05.01", "26.11.05.01")); }
    #[test] fn gcc_day_vs_month_order() { assert_eq!(cmp("26.11.5.1", "26.10.21.1"), Greater); }
    #[test] fn gcc_day_not_lex() { assert_eq!(cmp("26.11.05.10", "26.11.05.9"), Greater); }
    #[test] fn gcc_build_increment() { assert_eq!(cmp("26.11.05.02", "26.11.05.01"), Greater); }
    #[test] fn gcc_year_rollover() { assert_eq!(cmp("27.01.01.01", "26.12.31.99"), Greater); }
    #[test] fn gcc_month_rollover() { assert_eq!(cmp("26.12.01.01", "26.11.30.99"), Greater); }
    #[test] fn gcc_padding_equal() { assert_eq!(cmp("26.11.05.01", "26.11.5.1"), Equal); }
    #[test] fn gcc_huge_build() { assert_eq!(cmp("26.11.05.99999999999999999999", "26.11.05.1"), Greater); }
    #[test] fn gcc_with_label() { assert_eq!(cmp("Version 26.11.05.01", "26.10.21.01"), Greater); }
    #[test] fn gcc_with_gigabyte_label() { assert!(is_newer("GCC 26.11.05.01", "GCC 26.10.21.01")); }
    #[test] fn gcc_label_trailing_word() { assert_eq!(cmp("26.11.05.01 build 7", "26.11.05.01"), Equal); }
    #[test] fn label_before_beta_number() { assert_eq!(cmp("beta 2.0", "2.0"), Equal); }
    #[test] fn label_only_is_empty() { assert_eq!(cmp("Version", ""), Equal); }
    #[test] fn beta_after_label() { assert_eq!(cmp("GCC 26.11.05.01-beta", "26.11.05.01"), Less); }
    #[test] fn beta_dot_separator() { assert_eq!(cmp("26.11.05.01.beta", "26.11.05.01"), Less); }

    // is_newer policy for junk
    #[test] fn junk_latest_never_newer() {
        for junk in ["", " ", "garbage", "....", "---", "v", "abc"] {
            assert!(!is_newer(junk, "26.10.21.01"), "junk latest {junk:?}");
            assert!(!is_newer(junk, ""), "junk latest {junk:?} vs empty");
        }
    }
    #[test] fn junk_installed_older_than_real() {
        assert!(is_newer("26.11.05.01", ""));
        assert!(is_newer("26.11.05.01", "unknown"));
        assert!(is_newer("26.11.05.01", "???"));
    }

    // junk input never panics and never yields a bogus ordering
    #[test] fn junk_inputs_no_panic() {
        let long_digits = "9".repeat(10_000);
        let long_dots = ".".repeat(10_000);
        let samples = [
            "", " ", "\0", "\n\t", "....", "---", "v", "V", "vv1", "v.1", "1..2", "．．", "２６.１１",
            "é", "🙂", "26.11.05.01\u{0}", "\u{feff}26.11.05.01", "a\u{301}1", long_digits.as_str(), long_dots.as_str(),
        ];
        for a in samples {
            for b in samples {
                let _ = cmp(a, b);
                let _ = is_newer(a, b);
            }
        }
    }
    #[test] fn zero_is_equal_to_empty() { assert_eq!(cmp("0", ""), Equal); assert_eq!(cmp("0.0.0", "00"), Equal); }
    #[test] fn unicode_digits_ignored() { assert_eq!(cmp("２６.１１", ""), Equal); }

    // Deterministic pseudo-random strings: antisymmetry and transitivity must hold.
    fn lcg_strings(seed: u64, n: usize) -> Vec<String> {
        const ALPHA: &[&str] = &["0", "1", "2", "9", ".", "-", " ", "v", "V", "a", "b", "r", "c", "e", "t", "beta", "rc", "pre", "x", "é"];
        let mut s = seed;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            let mut v = String::new();
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let len = (s >> 33) % 9;
            for _ in 0..len {
                s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                v.push_str(ALPHA[((s >> 33) as usize) % ALPHA.len()]);
            }
            out.push(v);
        }
        out
    }
    #[test] fn fuzz_antisymmetric() {
        let xs = lcg_strings(7, 300);
        for a in &xs {
            for b in &xs {
                assert_eq!(cmp(a, b), cmp(b, a).reverse(), "{a:?} vs {b:?}");
            }
        }
    }
    #[test] fn fuzz_transitive() {
        let xs = lcg_strings(42, 120);
        for a in &xs {
            for b in &xs {
                for c in &xs {
                    if cmp(a, b) != Greater && cmp(b, c) != Greater {
                        assert_ne!(cmp(a, c), Greater, "{a:?} <= {b:?} <= {c:?} but {a:?} > {c:?}");
                    }
                }
            }
        }
    }
    #[test] fn fuzz_is_newer_implies_cmp() {
        for a in &lcg_strings(9, 150) {
            for b in &lcg_strings(11, 150) {
                if is_newer(a, b) {
                    assert_eq!(cmp(a, b), Greater);
                    assert!(!parse(a).nums.is_empty());
                }
            }
        }
    }
}
