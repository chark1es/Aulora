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
}

impl Mark {
    /// Around the selection, or before each of its lines.
    fn sign(self) -> (&'static str, bool) {
        match self {
            Self::Bold => ("**", true),
            Self::Italic => ("*", true),
            Self::Code => ("`", true),
            Self::Heading => ("## ", false),
            Self::List => ("- ", false),
            Self::Ticks => ("- [ ] ", false),
            Self::Quote => ("> ", false),
        }
    }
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
    let (sign, around) = mark.sign();
    if around {
        surround(text, start, end, sign)
    } else {
        prefix(text, start, end, sign)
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

fn prefix(text: &str, start: usize, end: usize, sign: &str) -> Edit {
    let first = text[..start].rfind('\n').map_or(0, |at| at + 1);
    let last = text[end..].find('\n').map_or(text.len(), |at| end + at);
    let lines: Vec<&str> = text[first..last].split('\n').collect();
    let several = lines.len() > 1;
    let skipped = |line: &str| several && line.trim().is_empty();
    let marked = lines
        .iter()
        .all(|line| skipped(line) || line.starts_with(sign));
    let next: Vec<String> = lines
        .iter()
        .map(|line| match line.strip_prefix(sign) {
            _ if skipped(line) => (*line).into(),
            Some(rest) if marked => rest.into(),
            Some(_) => (*line).into(),
            None => format!("{sign}{line}"),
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
    fn a_place_inside_a_letter_breaks_nothing() {
        let edit = mark("ü", 1, 9, Mark::Bold);
        assert_eq!((edit.start, edit.end), (0, 2));
        assert_eq!(edit.with, "**ü**");
    }
}
