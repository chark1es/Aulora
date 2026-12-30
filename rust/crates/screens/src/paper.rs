//! A screen on which someone writes a text that stays, such as a note or the title of a card.
//! It has one field or several. Others can change the same text meanwhile: see
//! [`input`](crate::input).
//!
//! The buttons and everything else that can change while someone types are in the [`Page`] and
//! not in the shape of the screen, because another shape is another screen, and that would
//! take the field away in the middle of a word.

use std::ops::Range;

use aulora_account::{Do, Now};

use aulora_api::Id;
pub use aulora_client_notes::Mark as Format;

use crate::{
    Client, board,
    input::{Change, Fill, Held},
    naming::Offer,
    notes::Name,
    view::Button,
};

/// What is written on a screen. Every section has its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Paper {
    Board(board::Text),
    /// The title and the text of a note.
    Note(Id),
    /// What a new note, a folder or a tag is called.
    NoteName(Name),
    /// Fields of a page of settings.
    Setting(aulora_settings::Page, Vec<aulora_settings::Field>),
    /// Something about people, or a channel that someone makes.
    People(crate::people::Text),
    /// Something that is planned, or that goes to another service.
    Services(crate::services::Text),
    /// Something about a file.
    Drive(crate::drive::Text),
}

/// The buttons for Markdown, with their names.
pub const FORMATS: [(Format, &str); 9] = [
    (Format::Bold, "Bold"),
    (Format::Italic, "Italic"),
    (Format::Heading, "Heading"),
    (Format::List, "List"),
    (Format::Numbers, "Numbered list"),
    (Format::Ticks, "To-do list"),
    (Format::Quote, "Quote"),
    (Format::Code, "Code"),
    (Format::Link, "Link"),
];

/// One field of a screen: the account, what is written there, and which of its fields.
pub type At<'a> = (u64, &'a Paper, usize);

/// What the screen shows now, except for its title, its status and its rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    /// Always the same ones on one screen.
    pub fields: Vec<Field>,
    pub buttons: Vec<Button>,
    /// Whether to offer [`FORMATS`] above the keyboard, for the last field.
    pub has_marks: bool,
    /// The field that someone begins in, with the keyboard open and the caret at its end.
    /// Follow the first one that comes after the screen was opened, and no other, also not
    /// after a rotation. Nothing while nobody can write.
    pub starts_in: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Field {
    pub label: &'static str,
    /// Put this into the field, and then report it with [`Client::wrote_page`]. Nothing while it
    /// has the right text already.
    pub fill: Option<Fill>,
    /// It has several lines, and a new one doesn't save it.
    pub is_long: bool,
    /// Only digits are of use.
    pub is_number: bool,
    /// Nobody may write here any more, but it can be selected and copied.
    pub is_locked: bool,
    /// Whether it is saved, and whether that needs this person. A screen reader reads each
    /// change.
    pub state: Option<(String, bool)>,
    /// What somebody else wrote in the same place, or this person before. Show it whole.
    pub theirs: Option<String>,
    /// Names for what someone is typing. [`Client::take_offer`] takes one.
    pub offers: Vec<Offer>,
}

/// What a field has, as the app reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Typing {
    pub text: String,
    /// What is selected, or an empty part where the caret is, in UTF-16 units.
    pub chosen: Range<usize>,
    /// The keyboard is still composing a word.
    pub is_composing: bool,
}

impl Client {
    /// What the screen of [`Shape::paper`](crate::view::Shape::paper) shows. Ask again after
    /// every call. Nothing if there is no such text any more.
    pub fn page(&self, account: u64, paper: &Paper, now: Now) -> Option<Page> {
        self.accounts.account(account)?;
        let part = self.sections.on(paper);
        part.page(&self.accounts, (account, paper), now)
    }

    /// The app has built the screen, and its fields are empty. Call it before the first
    /// [`Client::page`] for them, also after a rotation.
    pub fn page_is_new(&mut self, account: u64, paper: &Paper) {
        let part = self.sections.on_mut(paper);
        let mut field = 0;
        while let Some(held) = part.held((account, paper, field)) {
            held.emptied();
            field += 1;
        }
    }

    /// The field has this now, because someone typed it or because of a [`Field::fill`].
    pub fn wrote_page(&mut self, at: At<'_>, typing: Typing, now: Now) -> Vec<Do> {
        if self.is_leaving(at.0) {
            return vec![];
        }
        let part = self.sections.on_mut(at.1);
        let outcome = part.wrote(&mut self.accounts, at, typing, now);
        let mut out = self.take(outcome);
        self.settled(&mut out, now);
        out
    }

    /// Only the caret or the selection moved, in UTF-16 units.
    pub fn chose(&mut self, at: At<'_>, chosen: Range<usize>) {
        if let Some(held) = self.held(at) {
            held.chose(chosen);
        }
    }

    /// Someone chose one of [`FORMATS`]. The app puts the change into its field as if someone had
    /// typed it, so that the system can undo it, and then reports it with [`Client::wrote_page`].
    /// Nothing in the middle of a word that the keyboard composes.
    pub fn mark(&mut self, at: At<'_>, format: Format) -> Option<Change> {
        self.held(at)?.mark(format)
    }

    fn held(&mut self, at: At<'_>) -> Option<&mut Held> {
        self.sections.on_mut(at.1).held(at)
    }

    /// Someone chose one of [`Field::offers`], by its name.
    pub fn take_offer(&mut self, at: At<'_>, name: &str, now: Now) -> Vec<Do> {
        if self.is_leaving(at.0) {
            return vec![];
        }
        let part = self.sections.on_mut(at.1);
        let outcome = part.take_offer(&mut self.accounts, at, name, now);
        let mut out = self.take(outcome);
        self.settled(&mut out, now);
        out
    }
}
