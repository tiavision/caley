//! Display strings from mail (names, address lists, subjects) without the characters that only hide or reorder
//! text: a sender can write right-to-left overrides or invisible characters into them to disguise a name, an
//! address or a file name.

use std::borrow::Cow;

/// Whether `c` is dropped from a display string: C0 and C1 controls (tab, CR and LF become spaces instead), the
/// bidirectional formatting characters (U+202A–U+202E, U+2066–U+2069, U+200E, U+200F, U+061C) and the invisible
/// format characters with no use in a name or subject (U+200B, U+2060–U+2064, U+206A–U+206F, U+FEFF, U+00AD,
/// U+180E, U+FFF9–U+FFFB, the tag characters U+E0000–U+E007F). U+200C and U+200D (ZWNJ, ZWJ: emoji sequences,
/// Persian and Indic text) are kept; U+2028 and U+2029 become spaces.
fn hidden(c: char) -> bool {
    matches!(c,
        '\u{0}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{7f}'..='\u{9f}'
        | '\u{ad}' | '\u{61c}' | '\u{180e}'
        | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}'
        | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
}

fn spacing(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// `s` without the hidden characters ([`hidden`]), line breaks and tabs as spaces. Borrowed when there is nothing
/// to change.
pub fn clean(s: &str) -> Cow<'_, str> {
    if !s.chars().any(|c| hidden(c) || spacing(c)) {
        return Cow::Borrowed(s);
    }
    Cow::Owned(
        s.chars()
            .filter(|&c| !hidden(c))
            .map(|c| if spacing(c) { ' ' } else { c })
            .collect(),
    )
}

/// [`clean`] for an owned value.
pub fn clean_owned(s: String) -> String {
    match clean(&s) {
        Cow::Borrowed(_) => s,
        Cow::Owned(cleaned) => cleaned,
    }
}

/// [`clean`] for an optional value.
pub fn clean_opt(s: Option<&str>) -> Option<String> {
    s.map(|s| clean(s).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_bidi_controls_and_invisibles_but_keeps_joiners() {
        // "invoice" U+202E "fdp.exe" shows as "invoiceexe.pdf"
        assert_eq!(clean("invoice\u{202e}fdp.exe"), "invoicefdp.exe");
        assert_eq!(
            clean("Pay\u{200b}Pal \u{2066}Support\u{2069}\u{feff}"),
            "PayPal Support"
        );
        assert_eq!(clean("a\u{0}b\u{7}c\u{85}d\u{ad}e"), "abcde");
        assert_eq!(
            clean("line\r\nbreak\tand\u{2028}more"),
            "line  break and more"
        );
        assert_eq!(clean("tag\u{e0041}\u{e007f}s"), "tags");
        // ZWJ emoji and ZWNJ in Persian stay
        let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
        assert_eq!(clean(family), family);
        let persian = "\u{645}\u{6cc}\u{200c}\u{62e}\u{648}\u{627}\u{647}\u{645}";
        assert_eq!(clean(persian), persian);
        // nothing to change: borrowed
        assert!(matches!(clean("Plain Subject — ok"), Cow::Borrowed(_)));
    }
}
