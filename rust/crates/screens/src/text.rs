//! The formatting of a message, as a phone draws it: the text without its marks, and which
//! parts of it look different. What counts as formatting is in `aulora-client-chat`.

use aulora_account::Lists;
use aulora_api::{Id, chat::Mentions};
use aulora_client_chat::{Block, Names, Span, markup, mentions::Named, text::to_utf16};

use crate::naming;

/// A part of a text, counted in UTF-16 units, as both phones do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    pub from: usize,
    pub to: usize,
    pub look: Look,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Look {
    Bold,
    Italic,
    Code,
    /// Always `http` or `https`.
    Link(String),
    /// Someone or something that the message names. `mine` if it is whoever reads it.
    Name {
        mine: bool,
    },
}

struct Paper<'a> {
    text: String,
    /// The length of `text` in UTF-16 units.
    units: usize,
    marks: Vec<Mark>,
    me: &'a Id,
}

impl Paper<'_> {
    fn write(&mut self, text: &str) {
        self.text.push_str(text);
        self.units += to_utf16(text, text.len());
    }

    fn mark(&mut self, look: Look, write: impl FnOnce(&mut Self)) {
        // Outside before inside, so that what is inside is drawn over it.
        let at = self.marks.len();
        let from = self.units;
        self.marks.push(Mark {
            from,
            to: from,
            look,
        });
        write(self);
        self.marks[at].to = self.units;
    }

    fn spans(&mut self, spans: &[Span]) {
        for span in spans {
            match span {
                Span::Text(text) => self.write(text),
                Span::Code(text) => self.mark(Look::Code, |paper| paper.write(text)),
                Span::Bold(inner) => self.mark(Look::Bold, |paper| paper.spans(inner)),
                Span::Italic(inner) => self.mark(Look::Italic, |paper| paper.spans(inner)),
                Span::Link(address) => {
                    self.mark(Look::Link(address.clone()), |paper| paper.write(address));
                }
                Span::Name { text, named } => {
                    let mine = match named {
                        Named::People(people) => people.contains(self.me),
                        Named::Everyone | Named::Here => true,
                        _ => false,
                    };
                    self.mark(Look::Name { mine }, |paper| paper.write(text));
                }
            }
        }
    }
}

/// What a message names, under the names that they have now.
fn names(lists: &Lists, mentions: &Mentions) -> Names {
    let mut names = naming::names(lists, Some(&mentions.users), false);
    names
        .channels
        .retain(|(id, _)| mentions.channels.contains(id));
    names
        .categories
        .retain(|(id, _)| mentions.categories.contains(id));
    // Also one that nobody may mention any more.
    let roles = lists.roles().iter();
    let roles = roles.filter(|role| mentions.roles.contains(&role.id));
    Names {
        roles: roles
            .map(|role| (role.id.clone(), role.name.clone()))
            .collect(),
        everyone: mentions.everyone,
        here: mentions.here,
        ..names
    }
}

/// The text of a message to draw, and its marks. An outer one comes before those inside it.
pub(crate) fn draw(lists: &Lists, me: &Id, body: &str, mentions: &Mentions) -> (String, Vec<Mark>) {
    let mut paper = Paper {
        text: String::new(),
        units: 0,
        marks: vec![],
        me,
    };
    for block in markup::parse(body, &names(lists, mentions)) {
        if !paper.text.is_empty() {
            paper.write("\n");
        }
        match block {
            Block::Code { text, .. } => paper.mark(Look::Code, |paper| paper.write(&text)),
            Block::Paragraph(spans) => paper.spans(&spans),
        }
    }
    (paper.text, paper.marks)
}

/// The addresses in a text, each once, for a list of what to do with it.
pub(crate) fn links(body: &str) -> Vec<String> {
    fn add(spans: Vec<Span>, out: &mut Vec<String>) {
        for span in spans {
            match span {
                Span::Link(address) if !out.contains(&address) => out.push(address),
                Span::Bold(inner) | Span::Italic(inner) => add(inner, out),
                _ => {}
            }
        }
    }
    let mut out = vec![];
    for block in markup::parse(body, &Names::default()) {
        if let Block::Paragraph(spans) = block {
            add(spans, &mut out);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(body: &str) -> (String, Vec<(usize, usize, Look)>) {
        let me = Id::new("mira").unwrap();
        let lists = Lists::new(me.clone());
        let mentions = Mentions {
            here: true,
            ..Mentions::default()
        };
        let (text, marks) = draw(&lists, &me, body, &mentions);
        let marks = marks.into_iter().map(|one| (one.from, one.to, one.look));
        (text, marks.collect())
    }

    #[test]
    fn marks_go_and_what_they_mean_stays() {
        let (text, marks) = drawn("🌲 **go *now* ok** to `x_y`");
        assert_eq!(text, "🌲 go now ok to x_y");
        // The tree counts as two.
        let all = [
            (3, 12, Look::Bold),
            (6, 9, Look::Italic),
            (16, 19, Look::Code),
        ];
        assert_eq!(marks, all);
        assert_eq!(drawn("2 * 3 * 4"), ("2 * 3 * 4".into(), vec![]));
    }

    #[test]
    fn code_stands_on_lines_of_its_own() {
        let (text, marks) = drawn("Try\n```rust\nlet a = **b**;\n```\nnow");
        assert_eq!(text, "Try\nlet a = **b**;\nnow");
        assert_eq!(marks, [(4, 18, Look::Code)]);
    }

    #[test]
    fn links_and_names_stand_out() {
        let (text, marks) = drawn("@here see **https://a.example/b**.");
        assert_eq!(text, "@here see https://a.example/b.");
        let link = Look::Link("https://a.example/b".into());
        let all = [
            (0, 5, Look::Name { mine: true }),
            (10, 29, Look::Bold),
            (10, 29, link),
        ];
        assert_eq!(marks, all);
        let body = "https://a.example **https://b.example** https://a.example `https://c.example`";
        assert_eq!(links(body), ["https://a.example", "https://b.example"]);
    }
}
