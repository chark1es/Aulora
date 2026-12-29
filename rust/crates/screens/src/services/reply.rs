//! An answer to an invitation, until it is sent. Only its note is written.

use aulora_api::calendar::{Answer, Event, Reach};
use aulora_client_connections::{calendar::title, invite};
use aulora_connections::Wish;

/// Something of the answer that isn't a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    Answer(Answer),
    /// Which times of a series it is for.
    Reach(Reach),
    /// Whether Google mails the organizer.
    Notify(bool),
}

pub(crate) struct Replying {
    pub event: Event,
    pub answer: Answer,
    pub reach: Reach,
    pub note: String,
    pub notify: bool,
    /// The name of its draft, which has the note.
    pub draft: String,
    /// The note that Google has.
    before: String,
}

impl Replying {
    /// The note from before stays, unless someone changes it. `kept` is what somebody has written
    /// and not sent.
    pub fn new(event: Event, answer: Answer, draft: String, kept: &str) -> Self {
        let before = invite::own(&event).and_then(|own| own.note.clone());
        let before = before.unwrap_or_default();
        let note = if kept.is_empty() { &before } else { kept };
        Self {
            note: note.to_owned(),
            draft,
            before,
            event,
            answer,
            reach: Reach::One,
            // Nobody gets a mail before somebody says so.
            notify: false,
        }
    }

    /// Whether its note would be lost.
    pub fn is_touched(&self) -> bool {
        self.note != self.before
    }

    /// What the draft has to be. The note that is there already is nothing to come back to.
    pub fn kept(&self) -> &str {
        if self.is_touched() { &self.note } else { "" }
    }

    pub fn put(&mut self, reply: Reply) {
        match reply {
            Reply::Answer(answer) => self.answer = answer,
            Reply::Reach(reach) => self.reach = reach,
            Reply::Notify(on) => self.notify = on,
        }
    }

    /// What to send, or nothing if the note is too long.
    pub fn wish(&self) -> Option<Wish> {
        let event = &self.event;
        Some(Wish::Respond {
            calendar: event.calendar.clone(),
            event: event.event.clone(),
            version: event.version.clone(),
            series_version: event.series_version.clone(),
            title: title(event).to_owned(),
            reach: self.reach,
            at: invite::at(event),
            answer: self.answer,
            note: invite::note(&self.note)?,
            notify: self.notify,
        })
    }
}
