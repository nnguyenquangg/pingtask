//! task-tracker: OS chat notifications → AI-extracted tasks.

pub mod analyzer;
pub mod board;
pub mod choice;
pub mod source;
pub mod store;

/// Current unix time in seconds.
pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Today's date in the user's local time zone, `YYYY-MM-DD`.
pub fn local_today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// Removes control characters (ESC sequences, C1 codes) that untrusted text could use to
/// drive the terminal, and invisible bidi / zero-width marks that could spoof how a title
/// reads; keeps newlines and tabs, and the zero-width (non-)joiners that emoji sequences
/// and Persian/Indic scripts need.
pub fn sanitize(s: &str) -> String {
    s.chars()
        .filter(|c| matches!(c, '\n' | '\t') || !(c.is_control() || is_invisible(*c)))
        .collect::<String>()
        .trim()
        .to_string()
}

fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{034F}' | '\u{061C}' | '\u{180E}' | '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}' | '\u{E0000}'..='\u{E007F}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_strips_terminal_escapes() {
        assert_eq!(
            sanitize("\u{1b}]52;c;ZXZpbA==\u{7}hi\u{9b}2J\nthere\u{2068}"),
            "]52;c;ZXZpbA==hi2J\nthere"
        );
    }

    #[test]
    fn sanitize_strips_bidi_and_zero_width() {
        assert_eq!(
            sanitize("pay\u{202E}gpj.exe\u{200B}\u{E0041}"),
            "paygpj.exe"
        );
    }

    #[test]
    fn sanitize_keeps_joiners() {
        assert_eq!(sanitize("👨\u{200D}💻"), "👨\u{200D}💻");
    }

    #[test]
    fn local_today_is_iso() {
        let d = local_today();
        assert_eq!(d.len(), 10);
        assert_eq!(&d[4..5], "-");
    }
}
