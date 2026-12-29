//! An answer to an invitation, until it is sent.

use aulora_api::calendar::{Answer, Event, Reach};
use aulora_client_connections::{
    calendar::{Key, title},
    invite,
};
use aulora_connections::{Wish, reply_draft};
use aulora_ui_gpui::Field;
use gpui::{App, Context, SharedString, Subscription};

use crate::parts::Look;

pub struct Reply {
    /// The entry that it is about.
    pub key: Key,
    pub answer: Answer,
    pub reach: Reach,
    pub note: Field,
    pub notify: bool,
    pub problem: Option<SharedString>,
    /// The name of its draft, which has the note.
    pub draft: String,
    /// The note that Google has.
    before: String,
    /// What the draft and the field both had last.
    known: String,
    _follows: Subscription,
}

impl Reply {
    /// The note from before stays, unless someone changes it. `kept` is what somebody has written
    /// and not sent.
    pub fn new<T: 'static>(
        look: &Look,
        key: Key,
        event: &Event,
        answer: Answer,
        kept: Option<String>,
        cx: &mut Context<T>,
        changed: impl Fn(&mut T, &mut Context<T>) + 'static,
    ) -> Self {
        let note = Field::line(look.id("reply.note"), "Note for everyone, optional", cx);
        let before = invite::own(event).and_then(|own| own.note.clone());
        let before = before.unwrap_or_default();
        let known = kept.unwrap_or_default();
        let shown = if known.is_empty() { &before } else { &known };
        note.set_value(shown.clone(), cx);
        Self {
            draft: reply_draft(&key),
            before,
            known,
            _follows: note.observe(cx, changed),
            key,
            answer,
            reach: Reach::One,
            note,
            // Nobody gets a mail before somebody says so.
            notify: false,
            problem: None,
        }
    }

    /// What the draft has to be now, if that is something else.
    pub fn typed(&mut self, cx: &App) -> Option<String> {
        let note = self.note.value(cx).to_string();
        // The note that is there already is nothing to come back to.
        let text = if note == self.before {
            String::new()
        } else {
            note
        };
        let is_other = text != self.known;
        self.known.clone_from(&text);
        is_other.then_some(text)
    }

    /// The draft is another one: it was written in another window. Says whether it is over there.
    pub fn follow(&mut self, draft: &str, cx: &mut App) -> bool {
        if draft == self.known {
            return false;
        }
        let had = if self.known.is_empty() {
            &self.before
        } else {
            &self.known
        };
        if *self.note.value(cx) == **had && !draft.is_empty() {
            self.note.set_value(draft.to_owned(), cx);
        }
        draft.clone_into(&mut self.known);
        draft.is_empty()
    }

    pub fn has_words(&self) -> bool {
        !self.known.is_empty()
    }

    /// What to send, or nothing if the note is too long.
    pub fn wish(&self, event: &Event, cx: &App) -> Option<Wish> {
        Some(Wish::Respond {
            calendar: event.calendar.clone(),
            event: event.event.clone(),
            version: event.version.clone(),
            series_version: event.series_version.clone(),
            title: title(event).to_owned(),
            reach: self.reach,
            at: invite::at(event),
            answer: self.answer,
            note: invite::note(&self.note.value(cx))?,
            notify: self.notify,
        })
    }
}
