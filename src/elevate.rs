//! Elevation: if not admin, relaunch this exe via ShellExecuteW "runas" with the same arguments.

/// Quote one argument per CommandLineToArgvW rules.
pub fn quote_arg(a: &str) -> String {
    if !a.is_empty() && !a.chars().any(|c| c == ' ' || c == '\t' || c == '"') {
        return a.to_string();
    }
    let mut out = String::from("\"");
    let mut bs = 0usize;
    for c in a.chars() {
        match c {
            '\\' => bs += 1,
            '"' => {
                out.push_str(&"\\".repeat(bs * 2 + 1));
                out.push('"');
                bs = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(bs));
                bs = 0;
                out.push(c);
            }
        }
    }
    out.push_str(&"\\".repeat(bs * 2));
    out.push('"');
    out
}

/// Build the parameter string for the elevated copy (args exclude argv[0]).
pub fn build_args<S: AsRef<str>>(args: &[S]) -> String {
    args.iter().map(|a| quote_arg(a.as_ref())).collect::<Vec<_>>().join(" ")
}

/// Relaunch self elevated with the same args. Ok(()) = elevated copy started (caller should exit);
/// Err = UAC declined or launch failed.
#[cfg(windows)]
pub fn relaunch_as_admin() -> Result<(), String> {
    use windows::core::{w, HSTRING};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let params = build_args(&argv);
    let r = unsafe {
        ShellExecuteW(None, w!("runas"), &HSTRING::from(exe.as_os_str()), &HSTRING::from(params), None, SW_SHOWNORMAL)
    };
    if (r.0 as isize) > 32 { Ok(()) } else { Err(format!("ShellExecuteW runas failed (code {})", r.0 as isize)) }
}

#[cfg(not(windows))]
pub fn relaunch_as_admin() -> Result<(), String> { Err("not windows".into()) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plain_args_unquoted() {
        assert_eq!(build_args(&["--dry-run", "/scan"]), "--dry-run /scan");
    }
    #[test]
    fn empty_args_empty() {
        assert_eq!(build_args::<&str>(&[]), "");
        assert_eq!(quote_arg(""), "\"\"");
    }
    #[test]
    fn spaces_and_quotes_escaped() {
        assert_eq!(build_args(&["--log", r"C:\my dir\a.log"]), "--log \"C:\\my dir\\a.log\"");
        assert_eq!(quote_arg("a\"b"), "\"a\\\"b\"");
    }
    #[test]
    fn trailing_backslash_doubled() {
        assert_eq!(quote_arg("C:\\my dir\\"), "\"C:\\my dir\\\\\"");
    }
}
