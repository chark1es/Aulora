//! Whether a text really says `@everyone` or `@here`, by the rules of 1.x
//! (`packages/convex/convex/lib/broadcastMentions.ts`). The clients highlight
//! by the same rules.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Broadcast {
    pub everyone: bool,
    pub here: bool,
}

/// Looks outside of quotes, code and links, and only for whole words.
pub(super) fn find(body: &str) -> Broadcast {
    let text = without_links(&without_code(&prose(body)));
    Broadcast {
        everyone: names(&text, "everyone"),
        here: names(&text, "here"),
    }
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

/// Without quoted lines and fenced code. A quoted line can't open or close a
/// fence of the text around it.
fn prose(body: &str) -> String {
    let mut open: Option<(u8, usize)> = None;
    let mut kept = Vec::new();
    for line in body.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let keep = if line.trim_start().starts_with('>') {
            ""
        } else {
            match (open, fence(line)) {
                (None, None) => line,
                (None, Some((mark, length, _))) => {
                    open = Some((mark, length));
                    ""
                }
                (Some((mark, length)), found) => {
                    if found.is_some_and(|(m, l, bare)| m == mark && l >= length && bare) {
                        open = None;
                    }
                    ""
                }
            }
        };
        kept.push(keep);
    }
    kept.join("\n")
}

/// Without inline code. Only two equally long runs of backticks enclose some.
/// Any other run is text.
fn without_code(text: &str) -> String {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (at, _) in text.match_indices('`') {
        match runs.last_mut() {
            Some((start, length)) if *start + *length == at => *length += 1,
            _ => runs.push((at, 1)),
        }
    }
    let mut kept = String::with_capacity(text.len());
    let (mut copied, mut next) = (0, 0);
    while let Some(&(start, length)) = runs.get(next) {
        next += 1;
        let closing = runs[next..].iter().position(|run| run.1 == length);
        if let Some(skip) = closing {
            kept.push_str(&text[copied..start]);
            kept.push(' ');
            copied = runs[next + skip].0 + length;
            next += skip + 1;
        }
    }
    kept.push_str(&text[copied..]);
    kept
}

/// The length of the link at the start of the text, or zero.
fn link(text: &str) -> usize {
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

/// A name inside a link is part of the address and mentions nobody.
fn without_links(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut rest = text;
    let mut before: Option<char> = None;
    while let Some(c) = rest.chars().next() {
        let may_start = before.is_none_or(|c| c.is_whitespace() || "([{".contains(c));
        let length = if may_start { link(rest) } else { 0 };
        if length > 0 {
            kept.push(' ');
            before = rest[..length].chars().next_back();
            rest = &rest[length..];
        } else {
            kept.push(c);
            before = Some(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    kept
}

fn names(text: &str, name: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
    text.match_indices('@').any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let Some((start, rest)) = text[at + 1..].split_at_checked(name.len()) else {
            return false;
        };
        start.eq_ignore_ascii_case(name)
            && !before.is_some_and(|c| word(c) || c == '@')
            && !rest.chars().next().is_some_and(word)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list of `packages/convex/test/broadcast-regressions.test.ts`, which
    /// the clients of 1.x had to pass as well, and a few more.
    #[test]
    fn a_text_names_everyone_exactly_when_1x_said_so() {
        for (body, everyone, here) in [
            ("> Someone wrote @everyone", false, false),
            ("before\r\n  > @everyone\r\n@here", false, true),
            ("`@everyone` @here", false, true),
            ("``@everyone ` @here``", false, false),
            ("`@everyone", true, false),
            ("`code\n@everyone\ncode` @here", false, true),
            ("   ~~~js\n@everyone\n~~~\n@here", false, true),
            ("````\n```\n@everyone\n````\n@here", false, true),
            ("```\n> ```\n@everyone\n```\n@here", false, true),
            ("> ```\n@everyone", true, false),
            ("```\n@everyone\n``` trailing\n@here", false, false),
            ("é@everyone 中@here", true, true),
            ("*@EVERYONE* (@here)", true, true),
            ("foo@everyone @@here @everyone.com @hereafter", false, false),
            ("see https://example.org/@everyone", false, false),
            ("https://example.org/?q=@here", false, false),
            ("(https://example.org/@everyone) @here", false, true),
            ("x\r\n@everyone", true, false),
            ("@everyone.foo @here-after", false, false),
            ("@EVERYONE!", true, false),
            ("@here", false, true),
            ("", false, false),
            ("@", false, false),
            ("@everyon", false, false),
            ("@everyoné", false, false),
            ("    ```\n@everyone", true, false),
            ("HTTPS://example.org/@everyone", false, false),
            ("xhttps://example.org/ @here", false, true),
            ("https:// @here", false, true),
        ] {
            assert_eq!(find(body), Broadcast { everyone, here }, "{body:?}");
        }
    }
}
