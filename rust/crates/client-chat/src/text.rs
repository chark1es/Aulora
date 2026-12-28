//! Which part of a text is prose, and how long it is.
use aulora_api::chat::MAX_BODY;
use std::ops::Range;

/// Why a text can't be sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsendable {
    Empty,
    /// By this many UTF-16 units.
    TooLong(usize),
}

/// The server's idea of a blank.
fn is_blank(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

/// What of a draft to send or to save, as in 1.x: without the blanks at its
/// end. Completing a name leaves one. Those at the start can mean code. Keep
/// the draft as it was typed until the server has the text.
pub fn trimmed(draft: &str) -> &str {
    draft.trim_end_matches(is_blank)
}

/// The server's rule for a message without attachments. Give it what
/// [`trimmed`] left.
pub fn check(body: &str) -> Result<(), Unsendable> {
    let length = body.encode_utf16().count();
    if length > MAX_BODY {
        return Err(Unsendable::TooLong(length - MAX_BODY));
    }
    if body.chars().all(is_blank) {
        return Err(Unsendable::Empty);
    }
    Ok(())
}

/// Browsers count positions in UTF-16 units. One beyond the end is the end,
/// and one inside a character is the start of it.
pub fn from_utf16(text: &str, position: usize) -> usize {
    let mut units = 0;
    for (at, c) in text.char_indices() {
        units += c.len_utf16();
        if units > position {
            return at;
        }
    }
    text.len()
}

pub fn to_utf16(text: &str, byte: usize) -> usize {
    text[..byte].encode_utf16().count()
}

/// `@` or `#` for a button that writes it behind `before`, apart from the word there.
/// Otherwise it would name nobody.
pub fn apart(before: &str, mark: char) -> String {
    let joined = before.chars().next_back().is_some_and(|c| !is_blank(c));
    let space = if joined { " " } else { "" };
    format!("{space}{mark}")
}

/// What takes the place of `over` to make it a block of code on lines of its own, and the
/// caret in it, at the end of the code.
pub fn fenced(text: &str, over: Range<usize>) -> (String, usize) {
    let code = &text[over.clone()];
    // One of the code's own can't end the block then.
    let longest = code
        .split(|c: char| c != '`')
        .map(str::len)
        .max()
        .unwrap_or(0);
    let fence = "`".repeat(longest.saturating_add(1).max(3));
    let new_line = |needed: bool| if needed { "\n" } else { "" };
    let (before, after) = (&text[..over.start], &text[over.end..]);
    let above = new_line(!before.is_empty() && !before.ends_with('\n'));
    let below = new_line(!after.is_empty() && !after.starts_with('\n'));
    let start = format!("{above}{fence}\n{code}");
    let caret = start.len();
    let end = new_line(!code.ends_with('\n'));
    (format!("{start}{end}{fence}{below}"), caret)
}

pub(crate) fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// The text with everything in quotes, code and links replaced by spaces.
/// Every byte keeps its position. A name in there mentions nobody.
pub fn prose(body: &str) -> String {
    let text = blank(body, &quotes_and_fences(body));
    let text = blank(&text, &inline_code(&text));
    blank(&text, &links(&text))
}

fn blank(text: &str, ranges: &[Range<usize>]) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut copied = 0;
    for range in ranges {
        kept.push_str(&text[copied..range.start]);
        for byte in text[range.clone()].bytes() {
            kept.push(if byte == b'\n' { '\n' } else { ' ' });
        }
        copied = range.end;
    }
    kept.push_str(&text[copied..]);
    kept
}

/// The character of a fence, how often it stands there, and whether nothing
/// follows it.
fn fence(line: &str) -> Option<(u8, usize, bool)> {
    let start = line.trim_start_matches(' ');
    let mark = *start.as_bytes().first()?;
    if line.len() - start.len() > 3 || !matches!(mark, b'`' | b'~') {
        return None;
    }
    let length = start.bytes().take_while(|byte| *byte == mark).count();
    (length >= 3).then(|| (mark, length, start[length..].trim().is_empty()))
}

/// A quoted line can't open or close a fence of the text around it.
fn quotes_and_fences(body: &str) -> Vec<Range<usize>> {
    let mut open: Option<(u8, usize)> = None;
    let mut found = vec![];
    let mut at = 0;
    for line in body.split_inclusive('\n') {
        let whole = at..at + line.len();
        at = whole.end;
        let line = line.trim_end_matches(['\n', '\r']);
        let hidden = if line.trim_start().starts_with('>') {
            true
        } else {
            match (open, fence(line)) {
                (None, None) => false,
                (None, Some((mark, length, _))) => {
                    open = Some((mark, length));
                    true
                }
                (Some((mark, length)), marker) => {
                    if marker.is_some_and(|(m, l, bare)| m == mark && l >= length && bare) {
                        open = None;
                    }
                    true
                }
            }
        };
        if hidden {
            found.push(whole);
        }
    }
    found
}

/// Only two equally long runs of backticks enclose code. Any other is text.
fn inline_code(text: &str) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = vec![];
    for (at, _) in text.match_indices('`') {
        match runs.last_mut() {
            Some(run) if run.end == at => run.end += 1,
            _ => runs.push(at..at + 1),
        }
    }
    let mut found = vec![];
    let mut next = 0;
    while let Some(run) = runs.get(next) {
        next += 1;
        if let Some(skip) = runs[next..].iter().position(|r| r.len() == run.len()) {
            found.push(run.start..runs[next + skip].end);
            next += skip + 1;
        }
    }
    found
}

/// The length of the address at the start of the text, or zero.
pub(crate) fn link(text: &str) -> usize {
    for scheme in ["https://", "http://"] {
        let Some((start, rest)) = text.split_at_checked(scheme.len()) else {
            continue;
        };
        if start.eq_ignore_ascii_case(scheme) {
            let end = rest.find(|c: char| c.is_whitespace() || "<>\"'`".contains(c));
            return match end.unwrap_or(rest.len()) {
                0 => 0,
                length => scheme.len() + length,
            };
        }
    }
    0
}

pub(crate) fn starts_word(before: Option<char>) -> bool {
    before.is_none_or(|c| c.is_whitespace() || "([{".contains(c))
}

fn links(text: &str) -> Vec<Range<usize>> {
    let mut found = vec![];
    let mut at = 0;
    let mut before = None;
    while let Some(c) = text[at..].chars().next() {
        let length = if starts_word(before) {
            link(&text[at..])
        } else {
            0
        };
        if length > 0 {
            found.push(at..at + length);
            at += length;
            before = text[..at].chars().next_back();
        } else {
            at += c.len_utf8();
            before = Some(c);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_prose_is_left_and_every_byte_keeps_its_place() {
        for (body, prose_of) in [
            ("a @b", "a @b"),
            ("> é\nb", "    \nb"),
            ("a `é` b", "a      b"),
            ("``a ` b`` c", "          c"),
            ("`a", "`a"),
            ("see https://a.example/é, b", "see                       b"),
            ("```\na\n```\nb", "   \n \n   \nb"),
        ] {
            let found = prose(body);
            assert_eq!(found.len(), body.len(), "{body:?}");
            // A link takes the comma with it here, as on the server.
            assert_eq!(found.trim_end(), prose_of.trim_end(), "{body:?}");
        }
    }

    #[test]
    fn blanks_at_the_end_arent_sent() {
        for (draft, body) in [
            ("hi @Theo Park ", "hi @Theo Park"),
            ("  code \n\n", "  code"),
            ("a\u{a0}\u{feff}", "a"),
            ("a  b", "a  b"),
            (" \u{feff}\n", ""),
        ] {
            assert_eq!(trimmed(draft), body, "{draft:?}");
        }
        assert_eq!(check(trimmed(" \n ")), Err(Unsendable::Empty));
        // They don't make a text too long either.
        let long = format!("{}  ", "a".repeat(MAX_BODY));
        assert_eq!(check(trimmed(&long)), Ok(()));
    }

    #[test]
    fn a_text_must_say_something_and_fit() {
        assert_eq!(check(" \u{feff}\n"), Err(Unsendable::Empty));
        assert_eq!(check("a"), Ok(()));
        // Two units each, as the server counts them.
        assert_eq!(check(&"😀".repeat(MAX_BODY / 2)), Ok(()));
        let long = "😀".repeat(MAX_BODY / 2 + 1);
        assert_eq!(check(&long), Err(Unsendable::TooLong(2)));
    }

    #[test]
    fn a_mark_from_a_button_stands_apart() {
        for (before, with) in [("", "@"), ("hi", " @"), ("hi ", "@"), ("hi\n", "@")] {
            assert_eq!(apart(before, '@'), with, "{before:?}");
        }
    }

    #[test]
    fn code_gets_lines_of_its_own() {
        for (text, over, done, code_ends) in [
            ("", 0..0, "```\n\n```", 4),
            ("see", 3..3, "see\n```\n\n```", 8),
            ("a b c", 2..3, "a \n```\nb\n```\n c", 8),
            ("a\nb\nc", 2..4, "a\n```\nb\n```\nc", 8),
            ("```", 0..3, "````\n```\n````", 8),
        ] {
            let (with, caret) = fenced(text, over.clone());
            let whole = [&text[..over.start], &with, &text[over.end..]].concat();
            assert_eq!(whole, done, "{text:?}");
            assert_eq!(over.start + caret, code_ends, "{text:?}");
        }
    }

    #[test]
    fn positions_convert_both_ways() {
        let text = "é😀b";
        for (units, byte) in [(0, 0), (1, 2), (3, 6), (4, 7)] {
            assert_eq!(from_utf16(text, units), byte);
            assert_eq!(to_utf16(text, byte), units);
        }
        assert_eq!(from_utf16(text, 2), 2);
        assert_eq!(from_utf16(text, 99), text.len());
    }
}
