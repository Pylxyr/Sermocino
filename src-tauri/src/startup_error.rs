//! The message shown when Sermocino can't start. There is no window yet at
//! that point, so it is a plain Windows message box.

use std::path::Path;

use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
use windows::core::HSTRING;

const TITLE: &str = "Sermocino couldn't start";

/// The text for the message box: the reason in plain sentences, then where to
/// look next.
pub fn failure_text(reason: &str, logs_dir: Option<&Path>) -> String {
    let mut chars = reason.chars();
    let mut reason: String = match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    };
    if !reason.ends_with('.') {
        reason.push('.');
    }
    let next_step = match logs_dir {
        Some(dir) => format!("The log in {} may have more details.", dir.display()),
        None => "Press Ctrl+C to copy this message if you ask for help.".to_owned(),
    };
    format!("Sermocino couldn't start.\n\n{reason}\n\n{next_step}")
}

/// Shows `text` in an error message box and waits for it to be closed.
pub fn show(text: &str) {
    // SAFETY: both strings are NUL-terminated HSTRINGs that outlive the call.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            &HSTRING::from(TITLE),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_names_the_reason_and_the_log_folder() {
        assert_eq!(
            failure_text(
                "environment variable APPDATA is not set",
                Some(Path::new(r"C:\L"))
            ),
            "Sermocino couldn't start.\n\nEnvironment variable APPDATA is not set.\n\nThe log in C:\\L may have more details."
        );
    }

    #[test]
    fn text_without_logs_says_how_to_get_help() {
        assert!(
            failure_text("x", None)
                .ends_with("\n\nPress Ctrl+C to copy this message if you ask for help.")
        );
    }
}
