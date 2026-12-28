//! Boards: the list of them, one board with its columns, and moving cards by
//! pointer, keys and menu. What a move means is decided in
//! `aulora-client-board`, for every client.
#![cfg(target_family = "wasm")]
mod boards;
mod columns;
mod drag;
mod filter;
mod model;
mod tile;

use aulora_api::access::{Addon, Permission};
use aulora_web_shell::{Feature, Place, Route, Shell, View};
use aulora_web_workspace::{for_members, workspace};
use leptos::prelude::*;

pub struct Boards;

impl Feature for Boards {
    fn name(&self) -> &'static str {
        "board"
    }
    fn label(&self) -> Option<&'static str> {
        Some("Board")
    }
    fn home(&self) -> Route {
        Route::Boards
    }
}

impl View for Boards {
    fn shown(&self, _: Shell) -> Signal<bool> {
        Signal::derive(|| {
            let about = workspace().about();
            let on = about.with(|about| {
                about
                    .as_ref()
                    .is_some_and(|about| about.addons.contains(&Addon::Kanban))
            });
            on && workspace().can(Permission::ViewKanban)
        })
    }

    fn view(&self, shell: Shell, place: Place) -> AnyView {
        match place.route.get_untracked() {
            Route::Board(id) | Route::Card { board: id, .. } => {
                for_members(shell, move || columns::board(shell, place, id.clone()))
            }
            _ => for_members(shell, move || boards::boards(shell)),
        }
    }
}
