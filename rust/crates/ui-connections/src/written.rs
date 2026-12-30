//! A field whose text the account keeps, for all tabs that show it and over a restart.

use aulora_ui_gpui::Field;
use gpui::{App, Entity, SharedString};

use crate::model::Model;

pub struct Written {
    pub field: Field,
    name: String,
    /// What the field and the draft both had last.
    known: Option<SharedString>,
}

impl Written {
    pub fn new(field: Field, name: String) -> Self {
        Self {
            field,
            name,
            known: None,
        }
    }

    /// Asks the device what it has. Call it once, when the page opens.
    pub fn open(&self, model: &Entity<Model>, cx: &mut App) {
        let name = self.name.clone();
        model.update(cx, |model, cx| {
            model.drive(cx, |services, accounts, now| {
                services.open_draft(accounts, &name, now)
            });
        });
    }

    /// Someone typed here.
    pub fn typed(&mut self, model: &Entity<Model>, cx: &mut App) {
        let mut value = self.field.value(cx);
        // Only text that was compared with the draft once can replace it.
        if self.known.is_none() && value.is_empty() || self.known.as_ref() == Some(&value) {
            return;
        }
        if self.known.is_none() {
            // The device can have said what was there before these letters are reported.
            let services = model.read(cx).services(cx);
            let there = services.and_then(|services| services.draft(&self.name));
            let there = there.filter(|there| !there.is_empty() && **there != *value);
            let both = there.map(|there| format!("{there}\n\n{value}"));
            if let Some(both) = both {
                value = both.into();
                self.field.set_value(value.clone(), cx);
            }
        }
        self.known = Some(value.clone());
        let (name, text) = (self.name.clone(), value.to_string());
        model.update(cx, |model, cx| {
            model.drive(cx, |services, accounts, now| {
                services.typed(accounts, &name, text, now)
            });
        });
    }

    /// The draft may be another one: it was read, sent, or written in another tab.
    pub fn follow(&mut self, model: &Entity<Model>, cx: &mut App) {
        let services = model.read(cx).services(cx);
        let draft = services.and_then(|services| services.draft(&self.name));
        let Some(draft) = draft.map(|draft| SharedString::from(draft.to_owned())) else {
            return;
        };
        let value = self.field.value(cx);
        // A letter that was typed right now comes first. It is reported in a moment.
        let untouched = match &self.known {
            Some(known) => *known == value,
            None => value.is_empty(),
        };
        if untouched && value != draft {
            self.field.set_value(draft.clone(), cx);
        }
        if untouched {
            self.known = Some(draft);
        }
    }
}
