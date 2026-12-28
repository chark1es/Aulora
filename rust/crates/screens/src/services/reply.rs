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
}

impl Replying {
    /// The note from before stays, unless someone changes it.
    pub fn new(event: Event, answer: Answer) -> Self {
        let note = invite::own(&event).and_then(|own| own.note.clone());
        Self {
            event,
            answer,
            reach: Reach::One,
            note: note.unwrap_or_default(),
            // Nobody gets a mail before somebody says so.
            notify: false,
        }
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
            title: title(event).to_owned(),
            reach: self.reach,
            at: invite::at(event),
            answer: self.answer,
            note: invite::note(&self.note)?,
            notify: self.notify,
        })
    }
}
