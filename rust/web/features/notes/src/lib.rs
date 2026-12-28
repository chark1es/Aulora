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

use aulora_api::access::{Addon, Permission};
use aulora_web_shell::{Feature, Place, Route, Shell, View};
use aulora_web_workspace::{for_members, workspace};
use leptos::prelude::*;

pub struct Notes;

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
        Signal::derive(|| {
            let about = workspace().about();
            let on = about.with(|about| {
                about
                    .as_ref()
                    .is_some_and(|about| about.addons.contains(&Addon::Notes))
            });
            on && workspace().can(Permission::ViewNotes)
        })
    }

    fn view(&self, shell: Shell, place: Place) -> AnyView {
        match place.route.get_untracked() {
            Route::Note(id) => for_members(shell, move || note::note(shell, place, id.clone())),
            Route::NoteHistory(id) => {
                for_members(shell, move || history::history(shell, place, id.clone()))
            }
            _ => for_members(shell, move || library::library(shell)),
        }
    }
}
