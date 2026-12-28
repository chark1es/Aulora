//! An answer to an invitation, until it is sent.

use aulora_api::calendar::{Answer, Event, Reach};
use aulora_client_connections::{
    calendar::{Key, title},
    invite,
};
use aulora_connections::Wish;
use aulora_ui_gpui::Field;
use gpui::{App, Context, SharedString};

use crate::parts::Look;

pub struct Reply {
    /// The entry that it is about.
    pub key: Key,
    pub answer: Answer,
    pub reach: Reach,
    pub note: Field,
    pub notify: bool,
    pub problem: Option<SharedString>,
}

impl Reply {
    /// The note from before stays, unless someone changes it.
    pub fn new<T: 'static>(
        look: &Look,
        key: Key,
        event: &Event,
        answer: Answer,
        cx: &mut Context<T>,
    ) -> Self {
        let note = Field::line(look.id("reply.note"), "Note for everyone, optional", cx);
        let before = invite::own(event).and_then(|own| own.note.clone());
        note.set_value(before.unwrap_or_default(), cx);
        Self {
            key,
            answer,
            reach: Reach::One,
            note,
            // Nobody gets a mail before somebody says so.
            notify: false,
            problem: None,
        }
    }

    /// What to send, or nothing if the note is too long.
    pub fn wish(&self, event: &Event, cx: &App) -> Option<Wish> {
        Some(Wish::Respond {
            calendar: event.calendar.clone(),
            event: event.event.clone(),
            version: event.version.clone(),
            title: title(event).to_owned(),
            reach: self.reach,
            at: invite::at(event),
            answer: self.answer,
            note: invite::note(&self.note.value(cx))?,
            notify: self.notify,
        })
    }
}
