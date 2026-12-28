//! The dialogs above every view. What is in them is loaded when they are opened.
use crate::{
    Dialogs,
    model::{Book, Draft, on_change},
};
use aulora_web_shell::piece;
use aulora_web_ui::Dialog;
use leptos::prelude::*;

/// Whether something is asked for, as what a dialog opens and closes.
fn open<T: Send + Sync + 'static>(asked: RwSignal<Option<T>>) -> RwSignal<bool> {
    // It can be asked for before this is here.
    let open = RwSignal::new(asked.with_untracked(Option::is_some));
    on_change(move || open.set(asked.with(Option::is_some)));
    on_change(move || {
        // Closed by Escape or its own button.
        if !open.get() && asked.with_untracked(Option::is_some) {
            asked.set(None);
        }
    });
    open
}

pub fn dialogs(book: Book, parts: Dialogs) -> AnyView {
    let changes = move || {
        book.draft
            .with(|draft| matches!(draft, Some(Draft::Change(_))))
    };
    let title = Signal::derive(move || {
        String::from(if changes() {
            "Change the meeting"
        } else {
            "Plan a meeting"
        })
    });
    let (planning, guests) = (open(book.draft), open(book.known.guests));
    view! {
        <Dialog open=planning title>
            {piece(book.shell, parts.form, "stack")}
        </Dialog>
        <Dialog open=guests title="Guests">
            {piece(book.shell, parts.links, "stack")}
        </Dialog>
    }
    .into_any()
}
