//! The exact text handling of 1.x, which ran on JavaScript's `atob` and `trim`.
use base64::{
    Engine, alphabet,
    engine::{
        DecodePaddingMode,
        general_purpose::{GeneralPurpose, GeneralPurposeConfig, URL_SAFE_NO_PAD},
    },
};
use zeroize::Zeroizing;

const FORGIVING: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_allow_trailing_bits(true)
        .with_decode_padding_mode(DecodePaddingMode::RequireNone),
);

/// Either base64 alphabet, with or without padding, as 1.x accepted it.
pub(crate) fn decode(value: &str) -> Option<Vec<u8>> {
    if !value.is_ascii() {
        return None;
    }
    // Reserved up front so that growing cannot leave a copy behind.
    let mut text = Zeroizing::new(String::with_capacity(value.len() + 4));
    text.extend(value.chars().map(|c| match c {
        '-' => '+',
        '_' => '/',
        other => other,
    }));
    while !text.len().is_multiple_of(4) {
        text.push('=');
    }
    text.retain(|c| !matches!(c, '\t' | '\n' | '\x0c' | '\r' | ' '));
    if text.len().is_multiple_of(4) {
        for _ in 0..2 {
            if text.ends_with('=') {
                text.pop();
            }
        }
    }
    FORGIVING.decode(text.as_bytes()).ok()
}

pub(crate) fn encode_url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// JavaScript's `trim`, which differs from Rust's on U+0085 and U+FEFF.
pub(crate) fn trim(value: &str) -> &str {
    value.trim_matches(|c| {
        matches!(c, '\t'..='\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}'
            | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
    })
}

/// A JSON string literal, identical to `JSON.stringify` for valid Unicode.
pub(crate) fn json(value: &str) -> String {
    serde_json::Value::from(value).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_like_atob() {
        for (text, bytes) in [
            ("", Some(vec![])),
            ("AAEC", Some(vec![0, 1, 2])),
            ("-_8", Some(vec![0xfb, 0xff])),
            ("+/8=", Some(vec![0xfb, 0xff])),
            // atob ignores leftover bits and ASCII whitespace.
            ("AB", Some(vec![0])),
            ("AA\nEC", None),
            ("AAE C AAEC", None),
            ("A", None),
            ("AA=A", None),
            ("é", None),
        ] {
            assert_eq!(decode(text), bytes, "{text:?}");
        }
        assert_eq!(decode("AAEC\n\n\n\n"), Some(vec![0, 1, 2]));
    }

    #[test]
    fn trims_like_javascript() {
        assert_eq!(trim("\u{feff} \t key \n"), "key");
        assert_eq!(trim("\u{85}key\u{85}"), "\u{85}key\u{85}");
    }
}
