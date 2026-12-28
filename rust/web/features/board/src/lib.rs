//! Boards: the list of them, one board with its columns, and one card beside
//! it. What a move or a change means is decided in `aulora-client-board`, for
//! every client.
#![cfg(target_family = "wasm")]
mod adding;
mod boards;
mod card;
mod checklist;
mod columns;
mod comments;
mod drag;
mod facts;
mod filter;
mod menu;
mod model;
mod panel;
mod search;
mod settings;
mod tile;
mod words;

pub use panel::card;
pub use settings::settings;

use aulora_api::access::{Addon, Permission};
use aulora_web_shell::{Feature, Part, Place, Route, Shell, View};
use aulora_web_workspace::{for_members, workspace};
use leptos::prelude::*;

/// The open card weighs as much as all the rest, so it is a part of its own.
/// Few people change a board itself, so what they need for it is one too.
#[derive(Clone, Copy)]
pub struct Boards {
    /// Draws [`card`](card()).
    pub card: Part,
    /// Draws [`settings`](settings()).
    pub settings: Part,
}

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
                let parts = *self;
                for_members(shell, move || {
                    columns::board(shell, place, id.clone(), parts)
                })
            }
            _ => for_members(shell, move || boards::boards(shell)),
        }
    }
}
