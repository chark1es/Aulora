//! One note that someone looks at or writes in.

use aulora_api::notes::{MAX_BODY, MAX_TITLE, Note, UpdateNote};
use aulora_client_chat::seen::Seen;
use aulora_client_notes::{Editing, Next, Text};

use crate::History;

/// Whether the server has what someone wrote. [`words::saving`](crate::words::saving) says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Saving {
    /// Nobody writes here.
    Nothing,
    Saved,
    /// It is saved after a pause in typing.
    Waiting,
    Sending,
    /// It is saved once there is a connection.
    Offline,
    /// Somebody else changed the same part. The person decides, with
    /// [`Notebook::keep_mine`](crate::Notebook::keep_mine) or
    /// [`Notebook::take_theirs`](crate::Notebook::take_theirs).
    Contested,
    /// An earlier start left another text of this note, and the two exclude each other. The person
    /// chooses, with [`Notebook::keep_this`](crate::Notebook::keep_this) or
    /// [`Notebook::take_earlier`](crate::Notebook::take_earlier).
    Earlier,
    Unnamed,
    TooLong {
        over: usize,
    },
    /// The server or the person's roles say no, for this reason.
    Refused(String),
    /// The note was deleted. See [`Notebook::as_new`](crate::Notebook::as_new).
    Gone,
    /// It isn't saved, and the device can't keep it.
    Unkept,
    /// The person took it back, and the device can't delete it. The next start would save it.
    Undeleted,
}

/// Also there for a note that nobody looks at, for as long as something in it isn't saved.
#[derive(Debug, Default)]
pub struct Page {
    pub(crate) views: usize,
    /// As the server had it when this device last asked.
    pub(crate) note: Option<Note>,
    /// It is from this device, and the server hasn't sent it since the start.
    pub(crate) recalled: bool,
    pub(crate) gone: bool,
    pub(crate) editing: Option<Editing>,
    /// The person is done, so this ends once it is saved.
    pub(crate) finishing: bool,
    /// A box was ticked, and nobody typed. That isn't worth a decision.
    pub(crate) quick: bool,
    pub(crate) contested: bool,
    /// The keyboard is in the middle of a word.
    pub(crate) composing: bool,
    pub(crate) sending: Option<UpdateNote>,
    /// The device was asked for the note, and hasn't answered.
    pub(crate) recalling: bool,
    /// Something is asked about it.
    pub(crate) loading: bool,
    /// The server has something newer than `note`, whatever the library says.
    pub(crate) stale: bool,
    /// When to ask again.
    pub(crate) load_at: Option<u64>,
    pub(crate) save_at: Option<u64>,
    /// How often others were faster.
    pub(crate) tries: u32,
    /// Why it can't be saved.
    pub(crate) problem: Option<String>,
    /// Why it can't be loaded.
    pub(crate) missing: Option<String>,
    /// When the device should keep what was typed.
    pub(crate) write_at: Option<u64>,
    /// Counts what was given to the device. The answer to the last one is `kept`.
    pub(crate) mark: u64,
    pub(crate) kept: Option<bool>,
    /// The device couldn't write the last time that it said something, and has what it had before.
    pub(crate) failed: bool,
    pub(crate) version: u64,
    pub(crate) history: Option<History>,
    /// So many views show the history.
    pub(crate) looks: usize,
}

impl Page {
    /// Nothing until it is here. It can be older than what the library says; see
    /// [`Notebook::is_behind`](crate::Notebook::is_behind).
    pub fn note(&self) -> Option<&Note> {
        self.note.as_ref()
    }

    /// The device is still looking whether it has the note. Until it is done, nobody knows whether
    /// the note is here.
    pub fn is_recalling(&self) -> bool {
        self.recalling
    }

    /// What to show as its title: what someone wrote here, or else the note's.
    pub fn title(&self) -> &str {
        match (&self.editing, &self.note) {
            (Some(editing), _) => &editing.text.title,
            (None, Some(note)) => &note.summary.title,
            (None, None) => "",
        }
    }

    /// The same for its text.
    pub fn body(&self) -> &str {
        match (&self.editing, &self.note) {
            (Some(editing), _) => &editing.text.body,
            (None, Some(note)) => &note.body,
            (None, None) => "",
        }
    }

    /// Goes up when [`Page::title`] or [`Page::body`] change, also by typing. A field has to
    /// take the new text over then, but for the one that someone typed in: another view of
    /// the same note would otherwise write its older text over this one.
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn is_writing(&self) -> bool {
        self.editing.is_some() && !self.finishing
    }

    /// Whether something in it isn't on the server.
    pub fn is_unsaved(&self) -> bool {
        self.editing.as_ref().is_some_and(Editing::is_changed)
    }

    /// Whether this device has everything that isn't saved, so that it survives a restart.
    pub fn is_kept(&self) -> bool {
        !self.is_unsaved() || (self.write_at.is_none() && self.kept == Some(true))
    }

    /// The device has done all that it was given of this page. What somebody took back is deleted
    /// there then, and doesn't come back with the next start.
    pub(crate) fn is_written_down(&self) -> bool {
        self.write_at.is_none() && (self.mark == 0 || self.kept == Some(true))
    }

    /// This device can't keep what isn't saved, such as because its disk is full. Then it is
    /// nowhere but in memory.
    pub fn is_refused_here(&self) -> bool {
        self.kept == Some(false)
    }

    /// The device still has what somebody took back, and couldn't delete it. It is tried again.
    /// The app must not end silently before that, because the next start would save it.
    pub fn is_undeleted(&self) -> bool {
        self.failed && !self.is_unsaved()
    }

    /// Whether a view shows it.
    pub fn is_shown(&self) -> bool {
        self.views > 0
    }

    /// Someone deleted it.
    pub fn is_gone(&self) -> bool {
        self.gone
    }

    /// Whether the person has to choose between two texts before anything is sent.
    /// [`Page::conflict`] shows them.
    pub fn is_contested(&self) -> bool {
        self.contested
    }

    /// Whether the other one is their own, from before: see [`Saving::Earlier`].
    pub fn has_earlier(&self) -> bool {
        let editing = self.editing.as_ref();
        editing.is_some_and(|editing| editing.earlier().is_some())
    }

    /// The text that the person can choose instead of what is written here, while
    /// [`Page::is_contested`].
    pub(crate) fn other(&self) -> Option<Text> {
        let editing = self.editing.as_ref().filter(|_| self.contested)?;
        match editing.earlier() {
            Some(earlier) => Some(earlier.clone()),
            None => self.note.as_ref().map(Text::of),
        }
    }

    /// Stands for the texts that a question about this page is about: what is written here, and what
    /// it can be exchanged for. Take it when the question appears, and hand it over with the yes.
    pub fn seen(&self) -> Seen {
        let other = self.other();
        let other = other.as_ref().map(|text| (&text.title, &text.body));
        Seen::of(&(self.title(), self.body(), other))
    }

    /// Why the note, or what is new in it, can't be loaded. The server says it.
    pub fn problem(&self) -> Option<&str> {
        self.missing.as_deref()
    }

    /// Since [`Notebook::look_back`](crate::Notebook::look_back).
    pub fn history(&self) -> Option<&History> {
        self.history.as_ref()
    }

    /// Only what belongs to the page itself. The notebook knows the rest.
    pub(crate) fn saving(&self, online: bool) -> Saving {
        if self.is_undeleted() {
            return Saving::Undeleted;
        }
        let Some(editing) = &self.editing else {
            return Saving::Nothing;
        };
        if !editing.is_changed() {
            return Saving::Saved;
        }
        if self.kept == Some(false) {
            return Saving::Unkept;
        }
        if self.gone {
            return Saving::Gone;
        }
        if self.has_earlier() {
            return Saving::Earlier;
        }
        if self.contested {
            return Saving::Contested;
        }
        if editing.text.title.trim().is_empty() {
            return Saving::Unnamed;
        }
        if let Some(over) = self.too_long() {
            return Saving::TooLong { over };
        }
        if self.sending.is_some() {
            return Saving::Sending;
        }
        if let Some(why) = &self.problem {
            return Saving::Refused(why.clone());
        }
        if online {
            Saving::Waiting
        } else {
            Saving::Offline
        }
    }

    /// By how many characters the title or the text is.
    pub(crate) fn too_long(&self) -> Option<usize> {
        let text = &self.editing.as_ref()?.text;
        let over = |text: &str, most: usize| {
            // One with no more bytes than that needs no counting.
            let long = text.len() > most;
            let over = long.then(|| text.chars().count().saturating_sub(most));
            over.unwrap_or(0)
        };
        let title = over(text.title.trim(), MAX_TITLE);
        let most = title.max(over(&text.body, MAX_BODY));
        (most > 0).then_some(most)
    }

    /// What there is to send now, if anything.
    pub(crate) fn next(&self) -> Option<Next> {
        Some(self.editing.as_ref()?.next(self.note.as_ref()?))
    }

    /// Someone typed this.
    pub(crate) fn takes(&mut self, change: impl FnOnce(&mut Text)) {
        if let Some(editing) = &mut self.editing {
            let moved = editing.typed(self.note.as_ref(), change);
            // The field that someone typed in has to show the new text too then.
            self.version += 1 + u64::from(moved);
            self.weigh();
        }
    }

    /// Whether somebody else changed the same part, now that either text is another one, or an
    /// earlier start left something else.
    pub(crate) fn weigh(&mut self) {
        let both = self.editing.as_ref().zip(self.note.as_ref());
        let differs = both.is_some_and(|(editing, note)| editing.is_contested(note));
        self.contested = differs || self.has_earlier();
    }

    /// The lines that this person wrote and that aren't saved. Empty if there are none.
    pub(crate) fn own_words(&self) -> String {
        self.editing
            .as_ref()
            .map(Editing::own_words)
            .unwrap_or_default()
    }
}
