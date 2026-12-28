//! Channels and conversations: reading, writing, threads, pins and search.
//! Drafts, unsent messages and the search index are stored in this browser.
#![cfg(target_family = "wasm")]
mod actions;
mod arrange;
mod channel_menu;
mod conversation;
mod counts;
mod directory;
mod line;
mod linked;
mod outbox;
mod room;
mod row;
mod search;
mod shelf;
mod thread;
mod when;
mod write;

pub use linked::{Linked, shared};

use aulora_web_shell::{Badge, Feature, Part, Place, Route, Shell, View};
use aulora_web_workspace::for_members;
use directory::Directory;
use leptos::prelude::*;
use thread::ThreadList;

/// Once, after the workspace's `begin`. `cards` is the part that draws what is under a
/// message with a link to GitHub.
pub fn begin(shell: Shell, cards: Part) {
    room::begin();
    linked::begin(cards);
    counts::begin();
    outbox::begin(shell);
    search::begin(shell);
}

pub struct Chat;

impl Feature for Chat {
    fn name(&self) -> &'static str {
        "chat"
    }
    fn label(&self) -> Option<&'static str> {
        Some("Chat")
    }
    fn home(&self) -> Route {
        Route::Chat
    }
}

impl View for Chat {
    fn badge(&self, _: Shell) -> Signal<Badge> {
        conversation::badge()
    }

    fn pane(&self, _: Shell) -> Option<AnyView> {
        Some(view! { <Directory /> }.into_any())
    }

    fn view(&self, shell: Shell, place: Place) -> AnyView {
        let id = match place.route.get_untracked() {
            Route::Channel(id)
            | Route::Message { channel: id, .. }
            | Route::Thread { channel: id, .. } => id,
            _ => return for_members(shell, move || home(shell)),
        };
        for_members(shell, move || {
            conversation::conversation(shell, place, id.clone())
        })
    }
}

fn home(shell: Shell) -> AnyView {
    view! {
        <div class="page">
            <h1>"Chat"</h1>
            // Wide pages have the same list beside this.
            <div class="narrow">
                <Directory />
            </div>
            <ThreadList shell />
        </div>
    }
    .into_any()
}
