//! The formatting of a message, as data. Nothing here makes HTML, so a text
//! can't bring markup of its own into a page.
//!
//! Blocks are fenced code and paragraphs. Inside a paragraph, in this order:
//! code, links, bold, italic, and the names that the message mentions. A mark
//! without its partner is plain text. The rules are those of 1.x
//! (`packages/core/src/chat/rich-text.ts`).
use crate::{
    mentions::{Named, Names},
    text::{is_word, link, prose, starts_word},
};

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Code {
        language: Option<String>,
        text: String,
    },
    Paragraph(Vec<Span>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Span {
    Text(String),
    Code(String),
    Bold(Vec<Span>),
    Italic(Vec<Span>),
    /// Always `http` or `https`.
    Link(String),
    /// The text as written, with its mark.
    Name {
        text: String,
        named: Named,
    },
}

/// The addresses in these blocks, each once and in their order.
pub fn links(blocks: &[Block]) -> Vec<String> {
    fn add(spans: &[Span], found: &mut Vec<String>) {
        for span in spans {
            match span {
                Span::Link(address) if !found.contains(address) => found.push(address.clone()),
                Span::Bold(inner) | Span::Italic(inner) => add(inner, found),
                Span::Link(_) | Span::Text(_) | Span::Code(_) | Span::Name { .. } => {}
            }
        }
    }
    let mut found = vec![];
    for block in blocks {
        if let Block::Paragraph(spans) = block {
            add(spans, &mut found);
        }
    }
    found
}

const FENCE: &str = "```";

pub fn parse(text: &str, names: &Names) -> Vec<Block> {
    let mut blocks = vec![];
    for section in sections(text) {
        match section {
            Section::Code { language, text } => blocks.push(Block::Code { language, text }),
            Section::Prose { text, .. } => paragraph(&mut blocks, text, names),
        }
    }
    blocks
}

/// A text cut at its fenced code.
pub(crate) enum Section<'a> {
    Code {
        language: Option<String>,
        text: String,
    },
    /// Everything between, which can be empty. `at` is where it begins.
    Prose { text: &'a str, at: usize },
}

pub(crate) fn sections(text: &str) -> Vec<Section<'_>> {
    let mut found = vec![];
    let mut rest = text;
    let mut searched = 0;
    // A fence is three backticks, a language, and everything up to the next.
    while let Some(fence) = rest[searched..].find(FENCE) {
        let start = searched + fence;
        let inside = &rest[start + FENCE.len()..];
        let line = inside.find('\n').unwrap_or(inside.len());
        let head = &inside[..line];
        let (language, body) = if head.contains('`') {
            match head.find(FENCE) {
                // On one line.
                Some(end) if !head[..end].contains('`') => ("", 0..end),
                _ => {
                    searched = start + 1;
                    continue;
                }
            }
        } else {
            let from = (line + 1).min(inside.len());
            match inside[from..].find(FENCE) {
                Some(end) => (head.trim(), from..from + end),
                None => break,
            }
        };
        found.push(Section::Prose {
            text: &rest[..start],
            at: text.len() - rest.len(),
        });
        let after = body.end + FENCE.len();
        let code = &inside[body];
        found.push(Section::Code {
            language: (!language.is_empty()).then(|| language.into()),
            text: code.strip_suffix('\n').unwrap_or(code).into(),
        });
        rest = &inside[after..];
        searched = 0;
    }
    found.push(Section::Prose {
        text: rest,
        at: text.len() - rest.len(),
    });
    found
}

fn paragraph(blocks: &mut Vec<Block>, text: &str, names: &Names) {
    let text = text.trim_matches('\n');
    if !text.is_empty() {
        blocks.push(Block::Paragraph(inline(text, &prose(text), names)));
    }
}

pub(crate) fn inline(text: &str, masked: &str, names: &Names) -> Vec<Span> {
    let mut spans = vec![];
    let mut plain = String::new();
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        if let Some((span, length)) = special(text, masked, at, c, names) {
            if !plain.is_empty() {
                spans.push(Span::Text(std::mem::take(&mut plain)));
            }
            spans.push(span);
            at += length;
        } else {
            plain.push(c);
            at += c.len_utf8();
        }
    }
    if !plain.is_empty() {
        spans.push(Span::Text(plain));
    }
    spans
}

/// What starts at this byte, and its length.
fn special(text: &str, masked: &str, at: usize, c: char, names: &Names) -> Option<(Span, usize)> {
    let rest = &text[at..];
    let fresh = starts_word(text[..at].chars().next_back());
    let inner = |from: usize, to: usize| inline(&text[from..to], &masked[from..to], names);
    match c {
        '`' => {
            let end = rest[1..].find('`').filter(|end| *end > 0)?;
            Some((Span::Code(rest[1..=end].into()), end + 2))
        }
        'h' | 'H' if fresh => {
            let found = &rest[..link(rest)];
            let clean = found.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']']);
            // Only the scheme is left of `https://...`.
            let whole = !clean.is_empty() && !clean.ends_with("://");
            whole.then(|| (Span::Link(clean.into()), clean.len()))
        }
        '*' if rest.starts_with("**") => {
            let end = rest[2..].find("**").filter(|end| *end > 0)?;
            Some((Span::Bold(inner(at + 2, at + 2 + end)), end + 4))
        }
        '*' | '_' if fresh => {
            let end = closing(rest, c)?;
            Some((Span::Italic(inner(at + 1, at + end)), end + 1))
        }
        '@' | '#' => {
            let (named, length) = names.tag(text, masked, at)?;
            let text = rest[..length].into();
            Some((Span::Name { text, named }, length))
        }
        _ => None,
    }
}

/// Where a single mark at the start of the text is closed: at the end of a
/// word, on the same line.
fn closing(text: &str, mark: char) -> Option<usize> {
    let line = text.split('\n').next().unwrap_or(text);
    if line[1..].chars().next().is_none_or(char::is_whitespace) {
        return None;
    }
    line.match_indices(mark)
        .map(|(at, _)| at)
        .filter(|at| *at > 1)
        .find(|at| {
            let before = line[..*at].chars().next_back();
            let after = line[at + 1..].chars().next();
            !before.is_some_and(char::is_whitespace) && !after.is_some_and(is_word)
        })
}

/// The text without its marks, for one line of a list.
pub fn plain(blocks: &[Block]) -> String {
    fn add(spans: &[Span], out: &mut String) {
        for span in spans {
            match span {
                Span::Text(text) | Span::Code(text) | Span::Link(text) => out.push_str(text),
                Span::Name { text, .. } => out.push_str(text),
                Span::Bold(inner) | Span::Italic(inner) => add(inner, out),
            }
        }
    }
    let mut out = String::new();
    for block in blocks {
        if !out.is_empty() {
            out.push(' ');
        }
        match block {
            Block::Code { text, .. } => out.push_str(text),
            Block::Paragraph(spans) => add(spans, &mut out),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::Id;

    fn text(text: &str) -> Span {
        Span::Text(text.into())
    }
    fn code(text: &str) -> Span {
        Span::Code(text.into())
    }
    fn address(text: &str) -> Span {
        Span::Link(text.into())
    }
    fn line(body: &str) -> Vec<Span> {
        match &parse(body, &Names::default())[..] {
            [Block::Paragraph(spans)] => spans.clone(),
            other => panic!("{body:?} is {other:?}"),
        }
    }

    #[test]
    fn marks_need_a_partner() {
        for (body, spans) in [
            (
                "a **b** c",
                vec![text("a "), Span::Bold(vec![text("b")]), text(" c")],
            ),
            (
                "*a b* _c_",
                vec![
                    Span::Italic(vec![text("a b")]),
                    text(" "),
                    Span::Italic(vec![text("c")]),
                ],
            ),
            (
                "**a *b* c**",
                vec![Span::Bold(vec![
                    text("a "),
                    Span::Italic(vec![text("b")]),
                    text(" c"),
                ])],
            ),
            ("`**a**`", vec![code("**a**")]),
            ("**a", vec![text("**a")]),
            ("* a *", vec![text("* a *")]),
            ("snake_case_name", vec![text("snake_case_name")]),
            ("*a\nb*", vec![text("*a\nb*")]),
            ("``", vec![text("``")]),
            ("2 * 3 * 4", vec![text("2 * 3 * 4")]),
        ] {
            assert_eq!(line(body), spans, "{body:?}");
        }
    }

    #[test]
    fn every_link_is_found_once_also_between_marks() {
        let text = "https://a.test **and *https://b.test/x* too** `https://code.test`\n\n\
            ```\nhttps://block.test\n```\nhttps://a.test";
        let found = links(&parse(text, &Names::default()));
        assert_eq!(found, ["https://a.test", "https://b.test/x"]);
    }

    #[test]
    fn links_end_before_the_punctuation() {
        assert_eq!(
            line("(see https://a.example/b?c=d)."),
            [
                text("(see "),
                address("https://a.example/b?c=d"),
                text(").")
            ]
        );
        assert_eq!(
            line("https://a.example/, x"),
            [address("https://a.example/"), text(", x")]
        );
        for body in [
            "javascript:alert(1)",
            "xhttps://a.example",
            "https://",
            "https://...",
        ] {
            assert_eq!(line(body), [text(body)]);
        }
    }

    #[test]
    fn fenced_code_is_a_block_of_its_own() {
        let block = |language: Option<&str>, text: &str| Block::Code {
            language: language.map(Into::into),
            text: text.into(),
        };
        let words = |words: &str| Block::Paragraph(vec![text(words)]);
        for (body, blocks) in [
            (
                "a\n```rust\nlet x;\n```\nb",
                vec![words("a"), block(Some("rust"), "let x;"), words("b")],
            ),
            ("```a```", vec![block(None, "a")]),
            ("```\n**a**\n\n```", vec![block(None, "**a**\n")]),
            ("```\nopen", vec![words("```\nopen")]),
            ("", vec![]),
        ] {
            assert_eq!(parse(body, &Names::default()), blocks, "{body:?}");
        }
    }

    #[test]
    fn only_what_the_message_mentions_is_a_name() {
        let mira = Id::new("u1").unwrap();
        let names = Names {
            people: vec![(mira.clone(), "Mira Solen".into())],
            ..Names::default()
        };
        let name = Span::Name {
            text: "@mira solen".into(),
            named: Named::People(vec![mira]),
        };
        assert_eq!(
            parse("**@mira solen** @theo", &names),
            [Block::Paragraph(vec![
                Span::Bold(vec![name]),
                text(" @theo")
            ])]
        );
        assert_eq!(
            plain(&parse("**@mira solen**\n`x`", &names)),
            "@mira solen x"
        );
    }

    #[test]
    fn no_text_breaks_it() {
        for body in [
            "`", "*", "**", "****", "_", "é*é*", "```é", "``````", "@", "#", "h", "*é", "`é`é",
        ] {
            let _ = parse(body, &Names::default());
        }
    }
}
