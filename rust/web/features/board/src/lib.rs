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
mod strays;
mod tile;
mod tools;
mod words;

pub use panel::card;
pub use settings::settings;
pub use tools::tools;

use aulora_api::access::{Addon, Permission};
use aulora_web_shell::{Feature, Part, Place, Route, Shell, View, later};
use aulora_web_workspace::{for_members, workspace};
use leptos::prelude::*;

/// The list of all boards, and one of them. Whoever follows a link to a card
/// doesn't need the list, so each is a part of the client.
#[derive(Clone, Copy)]
pub struct Boards {
    /// Draws [`list`].
    pub list: Part,
    /// Draws [`board`].
    pub board: Part,
}

/// What a board loads. The open card weighs as much as all the rest, so it is a
/// part of its own. Most people only read most cards, so what changes one is
/// another, and few change a board itself.
#[derive(Clone, Copy)]
pub struct Inside {
    /// Draws [`card`](card()).
    pub card: Part,
    /// Draws [`tools`](tools()).
    pub tools: Part,
    /// Draws [`settings`](settings()).
    pub settings: Part,
}

/// All boards, and the search in them.
pub fn list(shell: Shell) -> AnyView {
    for_members(shell, move || boards::boards(shell))
}

/// One board, with the card that is open.
pub fn board(shell: Shell, place: Place, parts: Inside) -> AnyView {
    let (Route::Board(id) | Route::Card { board: id, .. }) = place.route.get_untracked() else {
        return ().into_any();
    };
    for_members(shell, move || {
        columns::board(shell, place, id.clone(), parts)
    })
}

/// Whether there are boards for this person now. A private one can still not be for them. Tracks
/// it.
fn may_see() -> bool {
    let about = workspace().about();
    let on = about.with(|about| {
        about
            .as_ref()
            .is_some_and(|about| about.addons.contains(&Addon::Kanban))
    });
    on && workspace().can(Permission::ViewKanban)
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
        Signal::derive(may_see)
    }

    fn view(&self, shell: Shell, place: Place) -> AnyView {
        let part = match place.route.get_untracked() {
            Route::Boards => self.list,
            _ => self.board,
        };
        later(shell, "Board", part, Some(place))
    }
}
