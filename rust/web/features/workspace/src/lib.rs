//! The workspace: who is in it, its channels and roles, and the ways in.
//! The server's rights decide what is offered here. It checks each request
//! again.
#![cfg(target_family = "wasm")]
mod admin;
pub mod asked;
mod bans;
mod blocked;
mod categories;
mod channels;
mod dialogs;
mod emoji;
mod emoji_picker;
mod face;
mod features;
mod invites;
mod join;
mod log;
mod model;
mod naming;
mod order;
mod paint;
mod people;
mod permissions;
mod picker;
mod portrait;
mod roles;
mod text;
mod why;
pub use admin::{Admin, administration, comings, pages, places_with};
pub use dialogs::{LateDialog, choose_people, dialog, late};
pub use emoji::{EmojiParts, EmojiPicker, emojis};
pub use emoji_picker::{emoji_list, emoji_picker};
pub use face::{emblem, face};
pub use join::{Invitation, join};
pub use model::{MISSED, Standing, Workspace, chat_stream, workspace};
pub use naming::{Naming, Suggestions};
pub use order::LOOSE;
pub use paint::paint;
pub use people::{OwnStatus, People, Presence};
pub use picker::{Chosen, Finder, talk_to};
pub use portrait::portrait;
pub use text::{body, document, named};

use aulora_web_shell::{Part, Shell, later_in};
use aulora_web_ui::Show;
use leptos::{prelude::*, task::spawn_local};

/// When a day from a field for dates begins for whoever reads this.
fn day_begin(day: &str) -> Option<i64> {
    let date = js_sys::Date::new(&format!("{day}T00:00:00").into());
    let at = date.get_time();
    // An empty field gives a date that isn't one.
    at.is_finite().then_some(at as i64)
}

/// The last moment of that day. It can have 23 or 25 hours.
fn day_end(day: &str) -> Option<i64> {
    let date = js_sys::Date::new(&format!("{day}T23:59:59.999").into());
    let at = date.get_time();
    at.is_finite().then_some(at as i64)
}

/// Once, after `aulora_web_identity::begin`. `dialogs` is the part that draws
/// [`dialog`], and `join` the one that draws [`join`](join()).
pub fn begin(shell: Shell, dialogs: Part, join: Part, emojis: EmojiParts) {
    model::begin(shell, dialogs, join);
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
    // Until now the heading was that of the page that waits, and the browser's tab has it.
    Effect::new(move |_| {
        standing.with(|_| ());
        shell.retitle();
    });
    (move || match standing.get() {
        Standing::Member => view(),
        // Most accounts see this once.
        Standing::Outside => later_in(shell, workspace().join, None, |inside| {
            view! {
                <div class="page">
                    <h1>"Join the workspace"</h1>
                    {inside}
                </div>
            }
            .into_any()
        }),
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

/// Puts a text on the clipboard. Returns whether the browser allowed it.
async fn copied(text: &str) -> bool {
    let clipboard = window().navigator().clipboard();
    let written = wasm_bindgen_futures::JsFuture::from(clipboard.write_text(text)).await;
    written.is_ok()
}

/// Puts a text on the clipboard, and says so either way.
pub fn copy(shell: Shell, text: String) {
    spawn_local(async move {
        if copied(&text).await {
            shell.say("Copied");
        } else {
            shell.tell("This browser didn't allow copying.");
        }
    });
}
