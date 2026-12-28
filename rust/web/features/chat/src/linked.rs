//! What another feature draws under a message with a link that it knows. The chat only sees
//! that there is one. Everything else is in a part, so the first screen stays small.
use aulora_api::{Id, chat::Message};
use aulora_web_shell::{Draw, Part, Shared, Shell};
use leptos::{prelude::*, task::spawn_local};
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

/// Nothing until the part is here. The message itself doesn't wait for it.
#[component]
pub(crate) fn Under(shell: Shell, message: RwSignal<Message>) -> impl IntoView {
    provide_context(Linked { message });
    let draw = RwSignal::new(None::<Draw>);
    let part = outside().cards;
    spawn_local(async move {
        if let Some(found) = part().await {
            draw.try_set(Some(found));
        }
    });
    move || draw.get().map(|draw| untrack(|| draw(shell, None)))
}
