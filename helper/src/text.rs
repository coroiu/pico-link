//! Text preparation: the device renders ISO-8859-1 only (status `charset` 1),
//! so everything else is transliterated with `deunicode` before sending
//! (Andreas, D3). Latin-1 printable characters pass through untouched.

use crate::proto::MAX_TEXT_BYTES;

fn is_latin1_printable(c: char) -> bool {
    matches!(u32::from(c), 0x20..=0x7E | 0xA1..=0xFF) && c != '\u{AD}'
}

/// Transliterate to the Latin-1 repertoire, turn controls/newlines into a
/// space, and truncate to `cap` bytes at a char boundary.
#[must_use]
pub fn prepare(s: &str, cap: usize) -> String {
    let mut out = String::new();
    for c in s.chars() {
        let piece: String = if is_latin1_printable(c) {
            c.to_string()
        } else if c.is_control() || c.is_whitespace() || c == '\u{AD}' {
            " ".to_string()
        } else {
            deunicode::deunicode_char(c).unwrap_or("?").to_string()
        };
        if out.len() + piece.len() > cap {
            break;
        }
        out.push_str(&piece);
    }
    out.trim().to_string()
}

#[must_use]
pub fn prepare_title(s: &str) -> String {
    prepare(s, MAX_TEXT_BYTES)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latin1_passes_through() {
        assert_eq!(prepare_title("Caf\u{e9} \u{c5}ngstr\u{f6}m"), "Caf\u{e9} \u{c5}ngstr\u{f6}m");
    }
    #[test]
    fn non_latin_is_transliterated() {
        assert_eq!(prepare_title("\u{65e5}\u{672c}"), "Ri Ben");
        assert_eq!(prepare_title("\u{41f}\u{440}\u{438}\u{432}\u{435}\u{442}"), "Privet");
        assert_eq!(prepare_title("\u{141}\u{f3}d\u{17a}"), "L\u{f3}dz");
    }
    #[test]
    fn controls_become_space_and_trim() {
        assert_eq!(prepare_title("a\nb\tc\r"), "a b c");
    }
    #[test]
    fn truncates_at_char_boundary() {
        let s = "\u{e9}".repeat(100); // 200 bytes
        let p = prepare_title(&s);
        assert_eq!(p.len(), 128);
        assert!(p.chars().all(|c| c == '\u{e9}'));
        assert_eq!(prepare("abcdef", 3), "abc");
    }
    #[test]
    fn output_is_always_within_cap_after_expansion() {
        let s = "\u{65e5}".repeat(100); // each -> "Ri " style multi-byte ascii
        assert!(prepare_title(&s).len() <= 128);
    }
}
