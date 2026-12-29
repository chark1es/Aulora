//! Notes: the library with its folders and tags, reading and writing a note,
//! and its history. The rules are in `aulora-client-notes`, for every client.
#![cfg(target_family = "wasm")]
mod actions;
mod history;
mod library;
mod note;
mod search;
mod shelf;
mod write;
pub use write::Changes;

use aulora_api::access::{Addon, Permission};
use aulora_web_shell::{Feature, Part, Place, Route, Shell, View, later};
use aulora_web_workspace::{for_members, workspace};
use leptos::prelude::*;

/// One note, with its editor and history, is a part of its own beside the
/// library. `note` is the one that draws [`one`].
pub struct Notes {
    pub note: Part,
}

impl Feature for Notes {
    fn name(&self) -> &'static str {
        "notes"
    }
    fn label(&self) -> Option<&'static str> {
        Some("Notes")
    }
    fn home(&self) -> Route {
        Route::Notes
    }
}

impl View for Notes {
    fn shown(&self, _: Shell) -> Signal<bool> {
        Signal::derive(may_see)
    }

    fn view(&self, shell: Shell, place: Place) -> AnyView {
        match place.route.get_untracked() {
            Route::Note(_) | Route::NoteHistory(_) => later(shell, "Notes", self.note, Some(place)),
            _ => for_members(shell, move || library::library(shell)),
        }
    }
}

/// Whether there are notes for this person now. Tracks it.
fn may_see() -> bool {
    let about = workspace().about();
    let on = about.with(|about| {
        about
            .as_ref()
            .is_some_and(|about| about.addons.contains(&Addon::Notes))
    });
    on && workspace().can(Permission::ViewNotes)
}

/// Draws one note or its history.
pub fn one(shell: Shell, place: Place) -> AnyView {
    for_members(shell, move || match place.route.get_untracked() {
        Route::NoteHistory(id) => history::history(shell, place, id),
        Route::Note(id) => note::note(shell, place, id),
        _ => ().into_any(),
    })
}
