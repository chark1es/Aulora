//! What the buttons and keys for Markdown do to a text. Each gives one
//! replacement, so that a text field can undo it as one step.

/// Replaces the bytes from `start` to `end`, then selects `select`, counted in
/// the new text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub with: String,
    pub select: (usize, usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Bold,
    Italic,
    Code,
    Heading,
    List,
    Ticks,
    Quote,
    /// `1. `, `2. ` and so on. It goes on from the line before.
    Numbers,
    /// `[words](https://)`
    Link,
}

/// Marks the selection, or takes the mark away if it is there. Positions are
/// bytes. One inside a letter is moved to its start.
pub fn mark(text: &str, start: usize, end: usize, mark: Mark) -> Edit {
    let whole = |at: usize| {
        let at = at.min(text.len());
        (0..=at)
            .rev()
            .find(|at| text.is_char_boundary(*at))
            .unwrap_or(0)
    };
    let (start, end) = (whole(start.min(end)), whole(start.max(end)));
    match mark {
        Mark::Bold => surround(text, start, end, "**"),
        Mark::Italic => surround(text, start, end, "*"),
        Mark::Code => surround(text, start, end, "`"),
        Mark::Heading => prefix(text, start, end, "## "),
        Mark::List => prefix(text, start, end, "- "),
        Mark::Ticks => prefix(text, start, end, "- [ ] "),
        Mark::Quote => prefix(text, start, end, "> "),
        Mark::Numbers => number(text, start, end),
        Mark::Link => link(text, start, end),
    }
}

fn surround(text: &str, start: usize, end: usize, sign: &str) -> Edit {
    let long = sign.len();
    let chosen = &text[start..end];
    let (before, after) = (&text[..start], &text[end..]);
    // `**` around a word is no `*` around it.
    let ends = |text: &str| {
        let rest = text.strip_suffix(sign);
        rest.is_some_and(|rest| !(sign == "*" && rest.ends_with('*')))
    };
    let starts = |text: &str| {
        let rest = text.strip_prefix(sign);
        rest.is_some_and(|rest| !(sign == "*" && rest.starts_with('*')))
    };
    if ends(before) && starts(after) {
        return Edit {
            start: start - long,
            end: end + long,
            with: chosen.into(),
            select: (start - long, end - long),
        };
    }
    Edit {
        start,
        end,
        with: format!("{sign}{chosen}{sign}"),
        select: (start + long, end + long),
    }
}

/// The whole lines that the selection touches.
fn lines_around(text: &str, start: usize, end: usize) -> (usize, usize) {
    let first = text[..start].rfind('\n').map_or(0, |at| at + 1);
    let last = text[end..].find('\n').map_or(text.len(), |at| end + at);
    (first, last)
}

/// Gives each line that has words a new text. `marked` says whether a line has
/// the mark already. If all have it, `without` takes it away.
fn each_line(
    text: &str,
    (start, end): (usize, usize),
    marked: impl Fn(&str) -> bool,
    without: impl Fn(&str) -> String,
    mut with: impl FnMut(&str) -> String,
) -> Edit {
    let (first, last) = lines_around(text, start, end);
    let lines: Vec<&str> = text[first..last].split('\n').collect();
    let several = lines.len() > 1;
    let skipped = |line: &str| several && line.trim().is_empty();
    let all = lines.iter().all(|line| skipped(line) || marked(line));
    let next: Vec<String> = lines
        .iter()
        .map(|line| match *line {
            line if skipped(line) => line.into(),
            line if all => without(line),
            line => with(line),
        })
        .collect();
    let with = next.join("\n");
    let stop = first + with.len();
    Edit {
        start: first,
        end: last,
        // One line: go on writing at its end. Several: they stay chosen.
        select: if several { (first, stop) } else { (stop, stop) },
        with,
    }
}

fn prefix(text: &str, start: usize, end: usize, sign: &str) -> Edit {
    let is_list = sign.starts_with('-');
    each_line(
        text,
        (start, end),
        |line| line.starts_with(sign),
        |line| line.strip_prefix(sign).unwrap_or(line).into(),
        |line| match numbered(line) {
            _ if line.starts_with(sign) => line.into(),
            // One list becomes the other.
            Some((_, rest)) if is_list => format!("{sign}{rest}"),
            _ => format!("{sign}{line}"),
        },
    )
}

/// The number that a line begins with, and what comes after it.
fn numbered(line: &str) -> Option<(u32, &str)> {
    let (number, rest) = line.split_once(['.', ')'])?;
    let digits = number.bytes().all(|digit| digit.is_ascii_digit());
    let number = number.parse().ok().filter(|_| digits)?;
    Some((number, rest.strip_prefix(' ')?))
}

fn number(text: &str, start: usize, end: usize) -> Edit {
    let (first, _) = lines_around(text, start, end);
    let above = text[..first].strip_suffix('\n').unwrap_or_default();
    let above = above.rsplit('\n').next().and_then(numbered);
    let mut last = above.map_or(0, |(number, _)| number);
    each_line(
        text,
        (start, end),
        |line| numbered(line).is_some(),
        |line| numbered(line).map_or(line, |(_, rest)| rest).into(),
        |line| {
            last = last.saturating_add(1);
            let bare = numbered(line).map(|(_, rest)| rest);
            let bare = bare.or_else(|| line.strip_prefix("- [ ] "));
            let bare = bare.or_else(|| line.strip_prefix("- "));
            format!("{last}. {}", bare.unwrap_or(line))
        },
    )
}

const ADDRESS: &str = "https://";

/// Makes a link of the selection. On a link, leaves only its words.
fn link(text: &str, start: usize, end: usize) -> Edit {
    if let Some((from, to, name)) = link_around(text, start, end) {
        return Edit {
            start: from,
            end: to,
            with: name.into(),
            select: (from, from + name.len()),
        };
    }
    let chosen = &text[start..end];
    let is_address = ["https://", "http://"]
        .iter()
        .any(|scheme| chosen.starts_with(scheme));
    if is_address && !chosen.contains(char::is_whitespace) {
        // What is missing is the name.
        return Edit {
            start,
            end,
            with: format!("[]({chosen})"),
            select: (start + 1, start + 1),
        };
    }
    let name = if chosen.is_empty() { "text" } else { chosen };
    let at = start + name.len() + 3;
    Edit {
        start,
        end,
        with: format!("[{name}]({ADDRESS})"),
        select: (at, at + ADDRESS.len()),
    }
}

/// The link that the whole selection is in: its place and its name.
fn link_around(text: &str, start: usize, end: usize) -> Option<(usize, usize, &str)> {
    text.match_indices("](").find_map(|(middle, _)| {
        let from = text[..middle].rfind('[')?;
        let to = middle + text[middle..].find(')')? + 1;
        let whole = !text[from..to].contains('\n');
        // Beside it is not in it.
        let inside = if start == end {
            from < start && start < to
        } else {
            from <= start && end <= to
        };
        (whole && inside).then(|| (from, to, &text[from + 1..middle]))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `|` stands at both ends of the selection.
    fn after(drawn: &str, sign: Mark) -> String {
        let start = drawn.find('|').unwrap();
        let end = drawn.rfind('|').unwrap();
        let text = drawn.replace('|', "");
        let end = if end == start { start } else { end - 1 };
        let edit = mark(&text, start, end, sign);
        let mut next = format!("{}{}{}", &text[..edit.start], edit.with, &text[edit.end..]);
        let (from, to) = edit.select;
        next.insert(to, '|');
        if from != to {
            next.insert(from, '|');
        }
        next
    }

    #[test]
    fn a_mark_goes_around_and_away_again() {
        for (before, sign, expected) in [
            ("a |word| here", Mark::Bold, "a **|word|** here"),
            ("a **|word|** here", Mark::Bold, "a |word| here"),
            ("a **|word|** here", Mark::Italic, "a ***|word|*** here"),
            ("a |", Mark::Code, "a `|`"),
            ("|ünal|", Mark::Italic, "*|ünal|*"),
        ] {
            assert_eq!(after(before, sign), expected, "{before} {sign:?}");
        }
    }

    #[test]
    fn a_mark_goes_before_each_line() {
        for (before, sign, expected) in [
            ("mi|lk", Mark::List, "- milk|"),
            ("- mi|lk", Mark::List, "milk|"),
            ("|", Mark::Ticks, "- [ ] |"),
            (
                "x\n|milk\n\neg|gs\ny",
                Mark::Ticks,
                "x\n|- [ ] milk\n\n- [ ] eggs|\ny",
            ),
            ("|> a\nb|", Mark::Quote, "|> a\n> b|"),
            ("|> a\n> b|", Mark::Quote, "|a\nb|"),
        ] {
            assert_eq!(after(before, sign), expected, "{before} {sign:?}");
        }
    }

    #[test]
    fn numbers_go_on_from_the_line_before() {
        for (before, sign, expected) in [
            ("mi|lk", Mark::Numbers, "1. milk|"),
            ("1. mi|lk", Mark::Numbers, "milk|"),
            ("9. milk\neg|gs", Mark::Numbers, "9. milk\n10. eggs|"),
            ("|a\n\nb|", Mark::Numbers, "|1. a\n\n2. b|"),
            ("|1. a\n2) b|", Mark::Numbers, "|a\nb|"),
            ("|4. a\nb|", Mark::Numbers, "|1. a\n2. b|"),
            // One kind of list becomes the other.
            ("|- a\n- [ ] b|", Mark::Numbers, "|1. a\n2. b|"),
            ("|1. a\n2. b|", Mark::List, "|- a\n- b|"),
            ("1.5 km|", Mark::List, "- 1.5 km|"),
        ] {
            assert_eq!(after(before, sign), expected, "{before} {sign:?}");
        }
    }

    #[test]
    fn a_link_is_made_and_taken_away() {
        for (before, expected) in [
            ("a |map| here", "a [map](|https://|) here"),
            ("a |", "a [text](|https://|)"),
            ("|https://a.example/x|", "[|](https://a.example/x)"),
            ("a [m|ap](https://a.example) b", "a |map| b"),
            ("|[map](https://a.example)|", "|map|"),
            // Beside a link, and in brackets that are none.
            (
                "[map](https://a.example)|",
                "[map](https://a.example)[text](|https://|)",
            ),
            ("[a\n](b) |c|", "[a\n](b) [c](|https://|)"),
        ] {
            assert_eq!(after(before, Mark::Link), expected, "{before}");
        }
    }

    #[test]
    fn a_place_inside_a_letter_breaks_nothing() {
        let edit = mark("ü", 1, 9, Mark::Bold);
        assert_eq!((edit.start, edit.end), (0, 2));
        assert_eq!(edit.with, "**ü**");
    }
}
