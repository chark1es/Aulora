//! A longer text, such as a note or the description of a card, as data. Like
//! [`markup`](crate::markup), which reads what is inside a line, it never makes
//! HTML.
//!
//! The rules are those of 1.x (`packages/core/src/notes/markdown.ts`), so that
//! an imported note looks as it did: fenced code, headings, lists, quotes,
//! lines and paragraphs. New are lists inside lists, and boxes to tick.
use crate::{
    markup::{Section, Span, inline, sections},
    mentions::Names,
    text::prose,
};

#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    /// From 1 to 6.
    Heading {
        level: u8,
        text: Vec<Span>,
    },
    Paragraph(Vec<Span>),
    Code {
        language: Option<String>,
        text: String,
    },
    List {
        ordered: bool,
        items: Vec<Item>,
    },
    Quote(Vec<Span>),
    Divider,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub text: Vec<Span>,
    /// How far it is indented, from 0 to [`MAX_DEPTH`].
    pub depth: u8,
    pub tick: Option<Tick>,
}

/// A box to tick: `- [ ] water`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tick {
    pub done: bool,
    /// Where it stands in the text, for [`ticked`].
    pub at: usize,
}

pub const MAX_DEPTH: u8 = 5;

pub fn parse(text: &str) -> Vec<Piece> {
    let mut pieces = vec![];
    for section in sections(text) {
        match section {
            Section::Code { language, text } => pieces.push(Piece::Code { language, text }),
            Section::Prose { text, at } => lines(text, at, &mut pieces),
        }
    }
    pieces
}

/// The text after a box was ticked or cleared. `None` if there is no box at
/// `at`, because the text is another one by now.
pub fn ticked(text: &str, tick: Tick) -> Option<String> {
    let (before, after) = (text.get(..tick.at)?, text.get(tick.at + 1..)?);
    let mark = text.get(tick.at..=tick.at)?;
    let same = matches!(mark, "x" | "X") == tick.done && matches!(mark, " " | "x" | "X");
    let mark = if tick.done { " " } else { "x" };
    (same && before.ends_with('[') && after.starts_with(']'))
        .then(|| format!("{before}{mark}{after}"))
}

/// The same box in the text as it is `now`, for whoever chose it while they saw another one. It is
/// known by its line. `None` if that line isn't there any more, or if there is another number of
/// lines like it, so that nobody can say which of them was meant.
pub fn found_again(seen: &str, now: &str, tick: Tick) -> Option<Tick> {
    if seen == now {
        return Some(tick);
    }
    let start = seen.get(..tick.at)?.rfind('\n').map_or(0, |end| end + 1);
    let within = tick.at - start;
    // What stands before the box and after it. Whether it is ticked is a question of its own.
    let around = |line: &str| -> Option<(String, String)> {
        let mark = line.get(within..=within)?;
        let (before, after) = (line.get(..within)?, line.get(within + 1..)?);
        matches!(mark, " " | "x" | "X").then(|| (before.to_owned(), after.trim_end().to_owned()))
    };
    let own = around(seen[start..].split('\n').next()?)?;
    let places = |text: &str| -> Vec<usize> {
        let mut at = 0;
        let mut found = vec![];
        for line in text.split('\n') {
            if around(line).as_ref() == Some(&own) {
                found.push(at);
            }
            at += line.len() + 1;
        }
        found
    };
    let (before, after) = (places(seen), places(now));
    let number = before.iter().position(|at| *at == start)?;
    let at = (before.len() == after.len()).then(|| after[number] + within)?;
    Some(Tick { at, ..tick })
}

fn spans(text: &str) -> Vec<Span> {
    let mut spans = inline(text, &prose(text), &Names::default());
    name_links(&mut spans);
    spans
}

/// `[map](https://a.example)` reads as `map (https://a.example)`. The address
/// stays in sight, so that a name can't hide where a link leads.
fn name_links(spans: &mut [Span]) {
    for at in 0..spans.len() {
        let closed = matches!(
            spans.get(at + 1..at + 3),
            Some([Span::Link(_), Span::Text(after)]) if after.starts_with(')')
        );
        match &mut spans[at] {
            Span::Bold(inner) | Span::Italic(inner) => name_links(inner),
            Span::Text(text) if closed => {
                let Some(head) = text.strip_suffix("](") else {
                    continue;
                };
                let named = head.rsplit_once('[').filter(|(_, name)| !name.is_empty());
                if let Some((before, name)) = named {
                    *text = format!("{before}{name} (");
                }
            }
            _ => {}
        }
    }
}

enum Line<'a> {
    Blank,
    Heading(u8, &'a str),
    Divider,
    Quote(&'a str),
    Item { ordered: bool, text: &'a str },
    Words,
}

fn read(line: &str) -> Line<'_> {
    let words = line.trim();
    if words.is_empty() {
        return Line::Blank;
    }
    let level = line.bytes().take_while(|byte| *byte == b'#').count();
    if (1..=6).contains(&level) && line[level..].starts_with(char::is_whitespace) {
        let text = line[level..].trim();
        // Closing marks are decoration.
        let text = text.trim_end_matches('#').trim_end();
        return Line::Heading(u8::try_from(level).unwrap_or(6), text);
    }
    if words.len() >= 3
        && ["-", "*", "_"]
            .iter()
            .any(|mark| words.trim_start_matches(mark).is_empty())
    {
        return Line::Divider;
    }
    if let Some(text) = words.strip_prefix('>') {
        return Line::Quote(text.strip_prefix(char::is_whitespace).unwrap_or(text));
    }
    let digits = words.bytes().take_while(u8::is_ascii_digit).count();
    let (ordered, rest) = if digits > 0 {
        (true, words[digits..].strip_prefix(['.', ')']))
    } else {
        (false, words.strip_prefix(['-', '*', '+']))
    };
    // A mark alone at the end of a line is an empty item, as while typing.
    match rest {
        Some(text) if text.starts_with(char::is_whitespace) => Line::Item {
            ordered,
            text: text.trim_start(),
        },
        Some("") if line.ends_with(char::is_whitespace) => Line::Item { ordered, text: "" },
        _ => Line::Words,
    }
}

/// What was read, and isn't finished yet.
enum Open {
    Nothing,
    Paragraph(String),
    Quote(String),
    List { ordered: bool, items: Vec<Item> },
}

impl Open {
    fn finish(&mut self, pieces: &mut Vec<Piece>) {
        let words = |text: &str| Some(spans(text.trim())).filter(|spans| !spans.is_empty());
        pieces.extend(match std::mem::replace(self, Self::Nothing) {
            Self::Nothing => None,
            Self::Paragraph(text) => words(&text).map(Piece::Paragraph),
            Self::Quote(text) => words(&text).map(Piece::Quote),
            Self::List { ordered, items } => Some(Piece::List { ordered, items }),
        });
    }
}

/// `start` is where this begins in the whole text.
fn lines(text: &str, start: usize, pieces: &mut Vec<Piece>) {
    let mut open = Open::Nothing;
    let mut next = start;
    for whole in text.split_inclusive('\n') {
        let at = next;
        next += whole.len();
        let line = whole.trim_end_matches(['\n', '\r']);
        match read(line) {
            Line::Blank => open.finish(pieces),
            Line::Heading(level, text) => {
                open.finish(pieces);
                let text = spans(text);
                pieces.push(Piece::Heading { level, text });
            }
            Line::Divider => {
                open.finish(pieces);
                pieces.push(Piece::Divider);
            }
            Line::Quote(text) => {
                if !matches!(open, Open::Quote(_)) {
                    open.finish(pieces);
                    open = Open::Quote(String::new());
                }
                if let Open::Quote(all) = &mut open {
                    all.push_str(text);
                    all.push('\n');
                }
            }
            Line::Item { ordered, text } => {
                // A numbered list inside a plain one begins a list of its own.
                if !matches!(&open, Open::List { ordered: own, .. } if *own == ordered) {
                    open.finish(pieces);
                    let items = vec![];
                    open = Open::List { ordered, items };
                }
                if let Open::List { items, .. } = &mut open {
                    let deepest = items.last().map_or(0, |last: &Item| last.depth + 1);
                    items.push(item(line, text, at, deepest.min(MAX_DEPTH)));
                }
            }
            Line::Words => {
                if !matches!(open, Open::Paragraph(_)) {
                    open.finish(pieces);
                    open = Open::Paragraph(String::new());
                }
                if let Open::Paragraph(all) = &mut open {
                    all.push_str(line);
                    all.push('\n');
                }
            }
        }
    }
    open.finish(pieces);
}

/// `text` is the end of `line`, which begins at `at`.
fn item(line: &str, text: &str, at: usize, deepest: u8) -> Item {
    let indent: usize = line
        .chars()
        .take_while(|c| c.is_whitespace())
        .map(|c| if c == '\t' { 2 } else { 1 })
        .sum();
    let depth = u8::try_from(indent / 2).unwrap_or(u8::MAX).min(deepest);
    let done = match text.get(..3) {
        Some("[ ]") => Some(false),
        Some("[x]" | "[X]") => Some(true),
        _ => None,
    };
    // `[x](address)` or `[x]y` isn't a box.
    let done = done.filter(|_| text[3..].is_empty() || text[3..].starts_with(char::is_whitespace));
    let trailing = line.len() - line.trim_end().len();
    let begin = at + line.len() - trailing - text.trim_end().len();
    let tick = done.map(|done| Tick {
        done,
        at: begin + 1,
    });
    let text = if tick.is_some() { &text[3..] } else { text };
    Item {
        text: spans(text.trim()),
        depth,
        tick,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<Span> {
        vec![Span::Text(text.into())]
    }
    fn paragraph(text: &str) -> Piece {
        Piece::Paragraph(words(text))
    }
    fn entry(depth: u8, text: &str) -> Item {
        Item {
            text: words(text),
            depth,
            tick: None,
        }
    }
    fn list(ordered: bool, items: &[&str]) -> Piece {
        Piece::List {
            ordered,
            items: items.iter().map(|text| entry(0, text)).collect(),
        }
    }

    #[test]
    fn a_named_link_shows_its_name_and_where_it_leads() {
        let text = |text: &str| Span::Text(text.into());
        let link = Span::Link("https://a.example/x".into());
        for (note, expected) in [
            (
                "See [the map](https://a.example/x), then go.",
                vec![text("See the map ("), link.clone(), text("), then go.")],
            ),
            (
                "**[map](https://a.example/x)**",
                vec![Span::Bold(vec![text("map ("), link.clone(), text(")")])],
            ),
            // Without a name, or without an end, it is what was written.
            (
                "[](https://a.example/x)",
                vec![text("[]("), link.clone(), text(")")],
            ),
            ("[map](https://a.example/x", vec![text("[map]("), link]),
            ("[map](nowhere)", vec![text("[map](nowhere)")]),
        ] {
            assert_eq!(parse(note), [Piece::Paragraph(expected)], "{note}");
        }
    }

    #[test]
    fn a_note_has_the_parts_that_it_had_in_1_x() {
        let note = "# Title\n\nA paragraph with **bold** and `code`.\n\n- one\n- two\n\n\
                    > quoted\n> twice\n\n---\n\n1. first\n2. second";
        let expected = [
            Piece::Heading {
                level: 1,
                text: words("Title"),
            },
            Piece::Paragraph(vec![
                Span::Text("A paragraph with ".into()),
                Span::Bold(words("bold")),
                Span::Text(" and ".into()),
                Span::Code("code".into()),
                Span::Text(".".into()),
            ]),
            list(false, &["one", "two"]),
            Piece::Quote(words("quoted\ntwice")),
            Piece::Divider,
            list(true, &["first", "second"]),
        ];
        assert_eq!(parse(note), expected);
        // As a file from Windows.
        assert_eq!(parse(&note.replace('\n', "\r\n")), expected);
    }

    #[test]
    fn code_keeps_its_lines_and_what_looks_like_marks() {
        assert_eq!(
            parse("before\n```ts\n# no title\n- no item\n```\nafter"),
            [
                paragraph("before"),
                Piece::Code {
                    language: Some("ts".into()),
                    text: "# no title\n- no item".into(),
                },
                paragraph("after"),
            ]
        );
    }

    #[test]
    fn marks_need_their_space_and_their_number() {
        for text in [
            "#title",
            "####### seven",
            "-item",
            "1.5 km",
            "--",
            "**a",
            "a > b",
        ] {
            assert_eq!(parse(text), [paragraph(text)], "{text}");
        }
        let heading = |level, text| Piece::Heading {
            level,
            text: words(text),
        };
        assert_eq!(parse("###### six ##"), [heading(6, "six")]);
        // Nothing has to be empty between them.
        assert_eq!(
            parse("## a\nb\n- c\n2) d\n***"),
            [
                heading(2, "a"),
                paragraph("b"),
                list(false, &["c"]),
                list(true, &["d"]),
                Piece::Divider
            ]
        );
    }

    #[test]
    fn a_list_can_be_inside_another() {
        let items = |text: &str| match &parse(text)[..] {
            [Piece::List { items, .. }] => items.clone(),
            other => panic!("{text:?} is {other:?}"),
        };
        assert_eq!(
            items("- a\n  - b\n\t\t- c\n- d"),
            [entry(0, "a"), entry(1, "b"), entry(2, "c"), entry(0, "d")]
        );
        // Never deeper than one step below the one before.
        assert_eq!(
            items("    - a\n            - b"),
            [entry(0, "a"), entry(1, "b")]
        );
        assert!(items("- ")[0].text.is_empty());
    }

    #[test]
    fn a_box_is_ticked_where_it_stands() {
        let note = "Für den Weg:\r\n\n- [ ] water \n  * [x] map\n1. [X] tent\n- [x](no) - [ ]";
        let ticks = |text: &str| -> Vec<Tick> {
            parse(text)
                .iter()
                .filter_map(|piece| match piece {
                    Piece::List { items, .. } => Some(items),
                    _ => None,
                })
                .flatten()
                .filter_map(|item| item.tick)
                .collect()
        };
        let found = ticks(note);
        let done: Vec<bool> = found.iter().map(|tick| tick.done).collect();
        assert_eq!(done, [false, true, true]);
        let once = ticked(note, found[0]).unwrap();
        assert_eq!(once, note.replacen("[ ] water", "[x] water", 1));
        let twice = ticked(&once, ticks(&once)[1]).unwrap();
        assert_eq!(twice, once.replacen("[x] map", "[ ] map", 1));
        // The text is another one by now.
        assert_eq!(ticked(&once, found[0]), None);
        assert_eq!(ticked("ü", Tick { done: false, at: 1 }), None);
        assert_eq!(ticked("", found[0]), None);
    }

    #[test]
    fn a_box_is_found_again_after_others_have_written() {
        let seen = "Für den Weg\n- [ ] water\n- [ ] map";
        let map = Tick {
            done: false,
            at: seen.rfind("[ ]").unwrap() + 1,
        };
        let after = |now: &str| {
            let tick = found_again(seen, now, map)?;
            ticked(now, tick)
        };
        assert_eq!(after(seen).unwrap(), "Für den Weg\n- [ ] water\n- [x] map");
        // Another one of the same form stands at the old place now.
        let above = "Für den Weg\n- [ ] ropes\n- [ ] water\n- [ ] map";
        assert_eq!(after(above).unwrap(), above.replace("[ ] map", "[x] map"));
        let other = "Für den Weg\n- [ ] ropes\n- [ ] map";
        assert_eq!(after(other).unwrap(), other.replace("[ ] map", "[x] map"));
        // It is another task, it is gone, somebody was quicker, or it is there twice.
        for now in [
            "Für den Weg\n- [ ] water\n- [ ] mop",
            "Für den Weg\n- [ ] water",
            "Für den Weg\n- [ ] water\n- [x] map",
            "Für den Weg\n- [ ] map\n- [ ] map",
        ] {
            assert_eq!(after(now), None, "{now}");
        }
        // Of two that are the same, the second one stays the second one.
        let twice = "- [ ] map\n- [ ] map";
        let second = Tick {
            done: false,
            at: 13,
        };
        let now = format!("Now\n{twice}");
        let found = found_again(twice, &now, second).unwrap();
        assert_eq!(ticked(&now, found).unwrap(), "Now\n- [ ] map\n- [x] map");
    }

    #[test]
    fn markup_of_a_page_is_only_text() {
        let script = "<script>alert(1)</script>";
        assert_eq!(parse(script), [paragraph(script)]);
        assert!(parse(" \n\n").is_empty() && parse("").is_empty());
    }

    #[test]
    fn no_text_breaks_it() {
        for text in [
            "#",
            "# ",
            ">",
            "> ",
            "-",
            "- [",
            "- [x",
            "- [ ]",
            "- [ ]é",
            "é- [ ] a",
            "1",
            "1.",
            "9999999999999999999. a",
            "```",
            "\u{3000}- a",
            "- \u{3000}[ ] a",
            "\r",
            "- é\u{a0}",
        ] {
            for piece in parse(text) {
                let Piece::List { items, .. } = piece else {
                    continue;
                };
                for tick in items.iter().filter_map(|item| item.tick) {
                    assert!(ticked(text, tick).is_some(), "{text:?}");
                }
            }
        }
    }
}
