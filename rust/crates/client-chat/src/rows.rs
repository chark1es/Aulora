//! A longer text as the rows of a list, for apps that only draw what is in view.

use crate::{
    document::{Piece, Tick, parse},
    markup::{Block, Span, plain},
};

/// A paragraph or a piece of code that is longer than this many bytes becomes several rows.
const LONG: usize = 2_000;

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// Its level is from 1 to 6.
    Heading(u8, Vec<Span>),
    /// False if it goes on from the row before.
    Paragraph(Vec<Span>, bool),
    /// Whether it begins and ends the code.
    Code(String, bool, bool),
    Item {
        /// In a list that has numbers.
        number: Option<usize>,
        text: Vec<Span>,
        depth: u8,
        tick: Option<Tick>,
    },
    Quote(Vec<Span>),
    Divider,
}

/// The words without their marks.
pub fn words(spans: &[Span]) -> String {
    plain(&[Block::Paragraph(spans.to_vec())])
}

pub fn rows(text: &str) -> Vec<Row> {
    let mut rows = vec![];
    for piece in parse(text) {
        match piece {
            Piece::Heading { level, text } => rows.push(Row::Heading(level, text)),
            Piece::Paragraph(spans) => {
                let parts = parts(spans).into_iter().enumerate();
                rows.extend(parts.map(|(at, part)| Row::Paragraph(part, at == 0)));
            }
            Piece::Code { text, .. } => rows.extend(code(&text)),
            Piece::List { ordered, items } => {
                // One number for each depth. A deeper list begins again.
                let mut numbers: Vec<usize> = vec![];
                for item in items {
                    let depth = usize::from(item.depth);
                    numbers.resize(depth + 1, 0);
                    numbers[depth] += 1;
                    rows.push(Row::Item {
                        number: ordered.then(|| numbers[depth]),
                        text: item.text,
                        depth: item.depth,
                        tick: item.tick,
                    });
                }
            }
            Piece::Quote(spans) => rows.push(Row::Quote(spans)),
            Piece::Divider => rows.push(Row::Divider),
        }
    }
    rows
}

/// Texts without any Markdown, each under its name.
pub fn plain_rows<'a>(texts: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<Row> {
    let rows = texts.into_iter().flat_map(|(name, text)| {
        let name = Row::Heading(4, vec![Span::Text(name.into())]);
        std::iter::once(name).chain(code(text))
    });
    rows.collect()
}

/// Parts of a long paragraph, broken where it has a line break of its own.
fn parts(spans: Vec<Span>) -> Vec<Vec<Span>> {
    let mut parts = vec![];
    let mut part: Vec<Span> = vec![];
    let mut long = 0;
    for span in spans {
        let Span::Text(text) = &span else {
            long += words(std::slice::from_ref(&span)).len();
            part.push(span);
            continue;
        };
        let mut rest = text.as_str();
        while long + rest.len() > LONG {
            let from = LONG.saturating_sub(long);
            let from = rest.ceil_char_boundary(from);
            let Some(at) = rest[from..].find('\n') else {
                break;
            };
            let (own, next) = (&rest[..from + at], &rest[from + at + 1..]);
            part.push(Span::Text(own.into()));
            parts.push(std::mem::take(&mut part));
            (long, rest) = (0, next);
        }
        if !rest.is_empty() {
            long += rest.len();
            part.push(Span::Text(rest.into()));
        }
    }
    if !part.is_empty() || parts.is_empty() {
        parts.push(part);
    }
    parts
}

fn code(text: &str) -> Vec<Row> {
    let mut parts = vec![String::new()];
    for line in text.split('\n') {
        if parts.last().is_some_and(|part| part.len() > LONG) {
            parts.push(String::new());
        }
        if let Some(part) = parts.last_mut() {
            if !part.is_empty() {
                part.push('\n');
            }
            // An empty line needs its height.
            part.push_str(if line.is_empty() { " " } else { line });
        }
    }
    let last = parts.len() - 1;
    let parts = parts.into_iter().enumerate();
    parts
        .map(|(at, part)| Row::Code(part, at == 0, at == last))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Vec<Span> {
        vec![Span::Text(text.into())]
    }

    #[test]
    fn a_plain_text_keeps_what_looks_like_markdown() {
        let own = "# One\n```\n  * two\n```\n\nthree";
        assert_eq!(
            plain_rows([("LICENSE", own), ("NOTICE", "four")]),
            [
                Row::Heading(4, text("LICENSE")),
                Row::Code("# One\n```\n  * two\n```\n \nthree".into(), true, true),
                Row::Heading(4, text("NOTICE")),
                Row::Code("four".into(), true, true),
            ]
        );
    }

    #[test]
    fn a_document_becomes_rows() {
        let found = rows("# Trip\n\nBring maps.\n\n1. one\n2. two\n\n- [x] rope\n\n---\n\n> soon");
        let item = |number, words: &str, tick| Row::Item {
            number,
            text: text(words),
            depth: 0,
            tick,
        };
        let Some(Row::Item {
            tick: Some(tick), ..
        }) = found.get(4)
        else {
            panic!("a box: {found:?}");
        };
        assert!(tick.done);
        let wanted = [
            Row::Heading(1, text("Trip")),
            Row::Paragraph(text("Bring maps."), true),
            item(Some(1), "one", None),
            item(Some(2), "two", None),
            item(None, "rope", Some(*tick)),
            Row::Divider,
            Row::Quote(text("soon")),
        ];
        assert_eq!(found, wanted);
    }

    #[test]
    fn long_texts_come_in_parts_and_lose_nothing() {
        let line = "a line of a long text, with é in it";
        let long = [line; 1000].join("\n");
        let found = rows(&long);
        assert!(found.len() > 10);
        let whole = found.iter().map(|row| match row {
            Row::Paragraph(spans, _) => words(spans),
            other => panic!("{other:?}"),
        });
        let whole: Vec<String> = whole.collect();
        assert!(whole.iter().all(|part| part.len() < LONG + line.len() + 2));
        // Without marks, a break is a blank.
        assert_eq!(whole.join(" "), long.replace('\n', " "));
        let found = rows(&format!("```\n{long}\n```"));
        assert!(found.len() > 10);
        assert!(matches!(found[0], Row::Code(_, true, false)));
        assert!(matches!(found[found.len() - 1], Row::Code(_, false, true)));
    }
}
