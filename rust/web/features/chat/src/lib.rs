//! Channels and conversations: reading, writing, threads, pins and search.
//! Drafts, unsent messages and the search index are stored in this browser.
#![cfg(target_family = "wasm")]
mod actions;
mod arrange;
mod channel_menu;
mod conversation;
mod correct;
mod counts;
mod dialogs;
mod directory;
mod here;
mod jump;
mod line;
mod linked;
mod outbox;
mod parcel;
mod reactors;
mod room;
mod row;
mod search;
mod shelf;
mod thread;
mod when;
mod write;
pub use directory::under_channels;

pub use dialogs::dialog;
pub use here::here;
pub use jump::{above, jump};
pub use linked::{Linked, shared};
pub use parcel::waiting;

use aulora_web_shell::{Badge, Feature, Part, Place, Route, Shell, View, piece};
use aulora_web_workspace::for_members;
use directory::Directory;
use leptos::{prelude::*, task::spawn_local};
use std::cell::Cell;

/// What is loaded when somebody opens it.
#[derive(Clone, Copy)]
pub struct Parts {
    /// Draws [`threads`].
    pub threads: Part,
    /// Runs [`fill`].
    pub fill: Part,
    /// Draws [`jump`](jump()).
    pub jump: Part,
    /// Draws [`here`](here()).
    pub here: Part,
    /// Draws [`dialog`].
    pub dialogs: Part,
    /// Draws what is under a message with a link to GitHub, from [`Linked`].
    pub cards: Part,
    /// Draws [`waiting`]. It has to be the same part as that of a tray.
    pub waiting: Part,
}

thread_local! {
    static PARTS: Cell<Option<Parts>> = const { Cell::new(None) };
}

fn parts() -> Parts {
    PARTS.get().expect("begin ran first")
}

/// Once, after the workspace's `begin`.
pub fn begin(shell: Shell, parts: Parts) {
    PARTS.set(Some(parts));
    room::begin();
    linked::begin();
    jump::begin();
    counts::begin();
    outbox::begin(shell);
    search::begin(shell);
    // The start page has one below the channels. It can come while the connection is made.
    let path = window().location().pathname();
    if matches!(path.as_deref(), Ok("/" | "/chat")) {
        spawn_local(async move {
            let _ = (parts.threads)().await;
        });
    }
}

/// The threads that someone follows. Only for the part, as the next one.
pub fn threads(shell: Shell) -> AnyView {
    view! { <thread::ThreadList shell /> }.into_any()
}

/// Goes on filling the index for the search.
pub fn fill() {
    search::index().fill();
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
            // The heading holds its place. Opening a channel needs nothing of the rest.
            <section aria-labelledby="threads-title">
                <h2 id="threads-title">"Your threads"</h2>
                {piece(shell, parts().threads, "stack")}
            </section>
        </div>
    }
    .into_any()
}
