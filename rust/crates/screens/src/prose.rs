//! A longer text with Markdown, such as a note or the description of a card, as rows of a
//! list. What counts as Markdown is in `aulora-client-chat`.

use aulora_client_chat::{
    document::Tick,
    rows::{Row, rows},
};

use crate::text::{Look, Mark, draw_spans};

/// How a row looks whose words are a piece of a longer text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prose {
    pub kind: Kind,
    /// It is the rest of a long piece that began in the row before, so there is no space
    /// between them.
    pub goes_on: bool,
    /// How parts of the words look. An outer one comes before those inside it.
    pub marks: Vec<Mark>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// From 1 to 6.
    Heading(u8),
    Paragraph,
    /// Keep its lines and blanks as they are.
    Code,
    /// Draw this before its words: a dot, or its number. It is empty if there is a box to tick
    /// instead.
    Item(String),
    Quote,
    /// A line from one side to the other, without words.
    Divider,
    /// A line in a comparison of two texts. Its look must not only be a color.
    Added,
    Removed,
}

/// One row before it is in a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub words: String,
    pub prose: Prose,
    pub depth: u8,
    pub tick: Option<Tick>,
}

impl Prose {
    pub fn plain(kind: Kind) -> Self {
        Self {
            kind,
            goes_on: false,
            marks: vec![],
        }
    }

    pub fn is_heading(&self) -> bool {
        matches!(self.kind, Kind::Heading(_))
    }

    /// The addresses in it, each once.
    pub fn links(&self) -> Vec<&str> {
        let mut links = vec![];
        for mark in &self.marks {
            if let Look::Link(address) = &mark.look
                && !links.contains(&address.as_str())
            {
                links.push(address);
            }
        }
        links
    }

    /// What a screen reader says for these words. What is only drawn has to be said.
    pub(crate) fn spoken(&self, words: &str) -> String {
        let words = if words.trim().is_empty() && self.kind != Kind::Divider {
            "an empty line"
        } else {
            words
        };
        match &self.kind {
            Kind::Item(mark) if mark.starts_with(|c: char| c.is_ascii_digit()) => {
                format!("{mark} {words}")
            }
            Kind::Quote => format!("Quote: {words}"),
            Kind::Code if !self.goes_on => format!("Code: {words}"),
            Kind::Added => format!("Added: {words}"),
            Kind::Removed => format!("Removed: {words}"),
            _ => words.to_owned(),
        }
    }
}

/// The whole text. A long paragraph or piece of code is several rows, so that a phone only
/// draws what is in view.
pub(crate) fn lines(text: &str) -> Vec<Line> {
    rows(text).into_iter().map(line).collect()
}

fn line(row: Row) -> Line {
    let (mut goes_on, mut depth, mut tick) = (false, 0, None);
    let (kind, (words, marks)) = match row {
        Row::Heading(level, spans) => (Kind::Heading(level), draw_spans(&spans)),
        Row::Paragraph(spans, first) => {
            goes_on = !first;
            (Kind::Paragraph, draw_spans(&spans))
        }
        Row::Code(text, first, _) => {
            goes_on = !first;
            (Kind::Code, (text, vec![]))
        }
        Row::Item {
            number,
            text,
            depth: own,
            tick: found,
        } => {
            (depth, tick) = (own, found);
            let mark = match (found, number) {
                (Some(_), _) => String::new(),
                (None, Some(number)) => format!("{number}."),
                (None, None) => "•".into(),
            };
            (Kind::Item(mark), draw_spans(&text))
        }
        Row::Quote(spans) => (Kind::Quote, draw_spans(&spans)),
        Row::Divider => (Kind::Divider, (String::new(), vec![])),
    };
    Line {
        words,
        prose: Prose {
            kind,
            goes_on,
            marks,
        },
        depth,
        tick,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_becomes_rows_that_can_be_heard_too() {
        let text = "# Trip\n\nBring **maps**.\n\n1. one\n   1. two\n\n- [x] rope\n- tent\n\n> soon\n\n\
                    ---\n\n```\nlet a;\n```";
        let lines = lines(text);
        let spoken: Vec<String> = lines
            .iter()
            .map(|line| line.prose.spoken(&line.words))
            .collect();
        let wanted = [
            "Trip",
            "Bring maps.",
            "1. one",
            "1. two",
            "rope",
            "tent",
            "Quote: soon",
            "",
            "Code: let a;",
        ];
        assert_eq!(spoken, wanted);
        assert!(lines[0].prose.is_heading());
        let bold = Mark {
            from: 6,
            to: 10,
            look: Look::Bold,
        };
        assert_eq!(lines[1].prose.marks, [bold]);
        assert_eq!((lines[2].depth, lines[3].depth), (0, 1));
        assert!(lines[4].tick.is_some_and(|tick| tick.done));
        assert_eq!(lines[5].prose.kind, Kind::Item("•".into()));
    }

    #[test]
    fn links_are_named_once() {
        let line = lines("https://a.example **https://b.example** https://a.example").remove(0);
        assert_eq!(
            line.prose.links(),
            ["https://a.example", "https://b.example"]
        );
    }
}
