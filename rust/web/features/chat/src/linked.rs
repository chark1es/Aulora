//! What another feature draws under a message with a link that it knows. The chat only sees
//! that there is one. Everything else is in a part, so the first screen stays small.
use crate::parts;
use aulora_api::{Id, chat::Message};
use aulora_web_shell::{Shared, Shell, piece};
use leptos::prelude::*;
use std::cell::Cell;

/// In the context of that part.
#[derive(Clone, Copy)]
pub struct Linked {
    pub message: RwSignal<Message>,
}

thread_local! {
    static SHARED: Cell<Option<Shared<Option<Id>>>> = const { Cell::new(None) };
}

pub(crate) fn begin() {
    SHARED.set(Some(Shared::new(None)));
}

fn own() -> Shared<Option<Id>> {
    SHARED.get().expect("begin ran first")
}

/// The message of which an author has just shared a link, or taken that back.
pub fn shared() -> Signal<Option<Id>> {
    own().signal()
}

pub(crate) fn told(message: Id) {
    own().set(Some(message));
}

pub(crate) fn has_link(message: &Message) -> bool {
    let text = message.body.as_deref().unwrap_or_default();
    text.contains("https://github.com/")
}

/// Drawn like attachments: by a part that the shell loads, so the first screen has no code
/// for it.
pub(crate) fn under(shell: Shell, message: RwSignal<Message>) -> AnyView {
    provide_context(Linked { message });
    piece(shell, parts().cards, "github-cards")
}
