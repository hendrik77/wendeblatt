//! Text from untrusted sources (scanner responses) made safe to print and log.

/// Makes `raw` safe for terminals and logs: control characters (including ESC and
/// newlines), Unicode format characters such as bidirectional overrides and zero
/// width characters are replaced by `?`, and the result is cut to `max_chars`
/// characters in total (an ellipsis marks a cut). Used for every string a device controls
/// before it reaches a message (CRV-08).
pub fn printable(raw: &str, max_chars: usize) -> String {
    let cut = raw.chars().nth(max_chars).is_some();
    let keep = if cut {
        max_chars.saturating_sub(1)
    } else {
        max_chars
    };
    let mut out: String = raw
        .chars()
        .take(keep)
        .map(|c| if is_unsafe(c) { '?' } else { c })
        .collect();
    if cut {
        out.push('…');
    }
    out
}

fn is_unsafe(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{200b}'..='\u{200f}'   // zero width and direction marks
                | '\u{2028}'..='\u{202e}' // line/paragraph separators, bidi embeddings
                | '\u{2060}'..='\u{206f}' // word joiner, invisible operators, bidi isolates
                | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}'
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_is_kept() {
        assert_eq!(
            printable("EPSON ET-3750 (Büro)", 80),
            "EPSON ET-3750 (Büro)"
        );
    }

    #[test]
    fn control_and_format_characters_are_replaced() {
        assert_eq!(
            printable("a\u{1b}]0;x\u{7}b\nc\u{202e}d\u{200b}", 80),
            "a?]0;x?b?c?d?"
        );
    }

    #[test]
    fn long_text_is_cut_with_an_ellipsis() {
        let cut = printable(&"x".repeat(100), 10);
        assert_eq!(cut.chars().count(), 10);
        assert!(cut.ends_with('…'));
        assert_eq!(printable("exactly10!", 10), "exactly10!");
    }
}
