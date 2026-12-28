//! The workspace: who is in it, its channels and roles, and the ways in.
//! The server's rights decide what is offered here. It checks each request
//! again.
#![cfg(target_family = "wasm")]
mod admin;
mod channels;
mod emoji;
mod emoji_picker;
mod join;
mod model;
mod naming;
mod people;
mod permissions;
mod picker;
mod roles;
mod server;
mod text;
pub use admin::Admin;
pub use channels::{ChannelPeople, ChannelSettings, NewChannel};
pub use emoji::{EmojiParts, EmojiPicker, emojis};
pub use emoji_picker::{emoji_list, emoji_picker};
pub use join::Invitation;
pub use model::{Standing, Workspace, chat_stream, workspace};
pub use naming::{Naming, Suggestions};
pub use people::{People, Presence};
pub use picker::{Finder, NewConversation, PeoplePicker, talk_to};
pub use text::{body, document, named};

use aulora_web_shell::Shell;
use aulora_web_ui::Show;
use leptos::{prelude::*, task::spawn_local};

/// Once, after `aulora_web_identity::begin`.
pub fn begin(shell: Shell, emojis: EmojiParts) {
    model::begin(shell);
    emoji::begin(shell, emojis);
}

/// Above every view.
pub fn above(_: Shell) -> AnyView {
    view! {
        <Show when=move || {
            aulora_web_identity::unfinished() && workspace().is_owner()
        }>
            <p class="notice">
                "Nobody else can join yet, because this server can't send mail. "
                <a href="/admin/mail">"Set it up"</a>
            </p>
        </Show>
    }
    .into_any()
}

/// Draws something for members, and the way in for everyone else.
pub fn for_members(shell: Shell, view: impl Fn() -> AnyView + Send + Sync + 'static) -> AnyView {
    let standing = workspace().standing();
    // A memo, so that a view isn't built again for the same standing.
    let standing = Memo::new(move |_| standing.get());
    (move || match standing.get() {
        Standing::Member => view(),
        Standing::Outside => join::join(shell),
        Standing::Unknown => view! {
            <div class="page">
                <h1>"Aulora"</h1>
                <p role="status">"Loading…"</p>
            </div>
        }
        .into_any(),
    })
    .into_any()
}

/// Puts a text on the clipboard, and says so either way.
pub fn copy(shell: Shell, text: String) {
    spawn_local(async move {
        let clipboard = window().navigator().clipboard();
        let written = wasm_bindgen_futures::JsFuture::from(clipboard.write_text(&text)).await;
        if written.is_ok() {
            shell.say("Copied");
        } else {
            shell.tell("This browser didn't allow copying.");
        }
    });
}
