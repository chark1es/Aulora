//! The screens with fields: a note while someone writes in it, and a name for something.

use aulora_account::{Accounts, Now as Clock};
use aulora_api::Id;
use aulora_client_notes::Which;
use aulora_notebook::{Doing, words};

use super::{
    Act, Name, Pane, Seen, Sure,
    acts::Change,
    desks::{Desk, Desks, Naming, Writing},
    listed,
};
use crate::{
    input::Held,
    paper::{Field, Page, Paper},
    rows::List,
    view::{Button, Sign, View},
};

impl Name {
    fn title(&self) -> &'static str {
        match self {
            Self::Note(_) => "New note",
            Self::Folder(None) => "New folder",
            Self::Folder(Some(_)) => "New folder inside this one",
            Self::Rename(_) => "Rename the folder",
            Self::Tag => "New tag",
            Self::EditTag(_) => "Change the tag",
        }
    }

    fn label(&self) -> &'static str {
        match self {
            Self::Note(_) => "Title",
            Self::Folder(_) | Self::Rename(_) => "Name of the folder",
            Self::Tag | Self::EditTag(_) => "Name of the tag",
        }
    }

    fn does(&self) -> &'static str {
        match self {
            Self::Note(_) | Self::Folder(_) | Self::Tag => "Create",
            Self::Rename(_) | Self::EditTag(_) => "Save",
        }
    }
}

impl Seen<'_> {
    pub(super) fn write_view(&self, note: &Id) -> View {
        // Its title is in a field, and changes there.
        let mut view = listed("Edit note", vec![], vec![]);
        view.shape.is_list = false;
        view.shape.paper = Some((self.account.number, Paper::Note(note.clone())));
        view
    }

    pub(super) fn name_view(&self, mut list: List<'_>, name: &Name) -> View {
        if let (Name::Tag | Name::EditTag(_), Some(naming)) = (name, &self.desk.naming) {
            list.heading("Color");
            // One from another client can be any color.
            let own = words::COLORS.iter().all(|(_, code)| *code != naming.color);
            let own = own.then_some(("As it is", naming.color.as_str()));
            for (words, code) in own.into_iter().chain(words::COLORS) {
                let act = self.act(Act::Color(code.to_owned()));
                let row = list.tap(&format!("color {code}"), words, "", act, "Choose");
                row.check = Some(naming.color == code);
                row.sign = Sign::One;
                row.color = Some(code.to_owned());
            }
        }
        if let Name::Note(which @ (Which::Folder(_) | Which::Tag(_))) = name {
            list.row("where", "It goes to", words::place(self.book, which));
        }
        let mut view = listed(name.title(), vec![], list.rows);
        view.shape.is_list = false;
        let paper = Paper::NoteName(name.clone());
        view.shape.paper = Some((self.account.number, paper));
        view
    }

    fn note_page(&self, id: &Id) -> Option<Page> {
        let page = self.book.page(id)?;
        let there = page.note().is_some() || page.is_unsaved();
        let refusal = self.refusal(Doing::Edit);
        let locked = !page.is_writing() || page.is_gone() || refusal.is_some();
        let nobody = Writing::default();
        let writing = self.desk.writing.get(id).unwrap_or(&nobody);
        let field = |label, held: &Held, known: &str| Field {
            label,
            fill: held.fill(known).filter(|_| there),
            // Whoever is in the middle of a word finishes it first.
            is_locked: locked && !held.is_composing(),
            ..Field::default()
        };
        let state = if !there {
            let why = page.problem().map(str::to_owned);
            Some((why.unwrap_or_else(|| self.waiting(id)), false))
        } else if page.is_unsaved() {
            self.saving(id)
        } else if page.is_gone() {
            Some(("Someone has deleted this note.".into(), true))
        } else {
            let refused = refusal.map(|why| (why, true));
            refused.or_else(|| self.saving(id))
        };
        let main = |act, label| Button::main(self.act(act), label);
        let other = |act, label| Button::other(self.act(act), label);
        let done = Act::Done(id.clone());
        let copy = Act::Copy(id.clone());
        let buttons = if page.is_gone() && page.is_unsaved() {
            let discard = self.ask(Sure::Discard(id.clone(), page.seen()));
            vec![
                main(Act::AsNew(id.clone()), "Make a new note of it"),
                other(copy, "Copy"),
                Button::danger(discard, "Discard"),
            ]
        } else if page.is_contested() {
            let conflict = Pane::Conflict(id.clone());
            vec![
                main(Act::Open(conflict), "Compare the versions"),
                other(done, "Done"),
            ]
        } else if locked {
            let copy = page.is_unsaved().then(|| other(copy, "Copy"));
            copy.into_iter().chain([other(done, "Done")]).collect()
        } else {
            let preview = Pane::Preview(id.clone());
            vec![main(done, "Done"), other(Act::Open(preview), "Preview")]
        };
        Some(Page {
            fields: vec![
                field("Title", &writing.title, page.title()),
                Field {
                    is_long: true,
                    state,
                    ..field("Text, with Markdown", &writing.body, page.body())
                },
            ],
            buttons,
            has_marks: !locked,
            // It has a title already, also if it is new.
            starts_in: (!locked).then_some(1),
        })
    }

    fn name_page(&self, naming: &Naming) -> Page {
        // One's own change can be here before its answer.
        let asks = match naming.change(self.book) {
            Change::Contested(words, _) if !naming.waits() => Some(words),
            _ => None,
        };
        let buttons = if naming.waits() {
            vec![]
        } else if asks.is_some() {
            vec![
                Button::other(self.act(Act::UseMine), "Use mine"),
                Button::other(self.act(Act::UseTheirs), "Use theirs"),
            ]
        } else {
            vec![Button::main(self.act(Act::Make), naming.name.does())]
        };
        let state = if naming.waits() {
            Some(("Saving…".into(), false))
        } else {
            let why = asks.or_else(|| naming.problem.clone());
            let done = naming
                .done
                .as_deref()
                .map(|name| (words::done(name), false));
            why.map(|why| (why, true)).or(done)
        };
        Page {
            fields: vec![Field {
                label: naming.name.label(),
                fill: naming.held.fill(&naming.text),
                state,
                ..Field::default()
            }],
            buttons,
            has_marks: false,
            starts_in: Some(0),
        }
    }
}

impl Desk {
    fn naming_of(&self, name: &Name) -> Option<&Naming> {
        self.naming.as_ref().filter(|naming| naming.name == *name)
    }
}

impl Desks {
    pub(super) fn page_of(
        &self,
        accounts: &Accounts,
        (account, paper): (u64, &Paper),
        now: Clock,
    ) -> Option<Page> {
        let desk = self.get(account)?;
        let seen = Seen {
            account: accounts.account(account)?,
            desk,
            book: desk.book(),
            now: desk.clock(accounts, now),
        };
        match paper {
            Paper::Note(note) => seen.note_page(note),
            Paper::NoteName(name) => Some(seen.name_page(desk.naming_of(name)?)),
            // They belong to other sections.
            Paper::Board(_)
            | Paper::Setting(..)
            | Paper::People(_)
            | Paper::Services(_)
            | Paper::Drive(_) => None,
        }
    }
}
