//! What another feature draws under a message with a link that it knows. The chat only sees
//! that there is one. Everything else is in a part, so the first screen stays small.
use aulora_api::{Id, chat::Message};
use aulora_web_shell::{Part, Shared, Shell, piece};
use leptos::prelude::*;
use std::cell::Cell;

/// In the context of that part.
#[derive(Clone, Copy)]
pub struct Linked {
    pub message: RwSignal<Message>,
}

#[derive(Clone, Copy)]
struct Outside {
    cards: Part,
    shared: Shared<Option<Id>>,
}

thread_local! {
    static OUTSIDE: Cell<Option<Outside>> = const { Cell::new(None) };
}

pub(crate) fn begin(cards: Part) {
    OUTSIDE.set(Some(Outside {
        cards,
        shared: Shared::new(None),
    }));
}

fn outside() -> Outside {
    OUTSIDE.get().expect("begin ran first")
}

/// The message of which an author has just shared a link, or taken that back.
pub fn shared() -> Signal<Option<Id>> {
    outside().shared.signal()
}

pub(crate) fn told(message: Id) {
    outside().shared.set(Some(message));
}

pub(crate) fn has_link(message: &Message) -> bool {
    let text = message.body.as_deref().unwrap_or_default();
    text.contains("https://github.com/")
}

/// Drawn like attachments: by a part that the shell loads, so the first screen has no code
/// for it.
pub(crate) fn under(shell: Shell, message: RwSignal<Message>) -> AnyView {
    provide_context(Linked { message });
    piece(shell, outside().cards, "github-cards")
}
