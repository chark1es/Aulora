//! The account-free guest page, a separate program from the signed-in client.
//!
//! It shares the origin, so it keeps itself apart: no member cookie on its
//! requests, nothing that outlives the tab, no service worker, and nothing of the client's
//! views or data code linked in. It draws without a renderer, because it has to
//! come fast to somebody who has never seen Aulora. The rules and the words of a
//! visit are in `aulora-client-calls`.
//!
//! The devices and the call itself are a file of their own, which is loaded while
//! the guest types their name: see [`part`].
#![cfg(target_family = "wasm")]
mod choices;
mod devices;
mod dom;
mod lobby;
mod part;
mod room;
mod store;

use aulora_client_calls::guest::{End, Invitation, invitation};
use aulora_web_client::{Gate, Http, check};
use dom::{Screen, window};
use wasm_bindgen::{JsValue, prelude::*};

#[wasm_bindgen(start)]
pub fn start() {
    aulora_web_client::notice_crashes();
    // Another link in the address bar changes only what is behind the `#`, and the page stays.
    dom::on(&window(), "hashchange", |_| {
        let _ = window().location().reload();
    });
    wasm_bindgen_futures::spawn_local(visit());
}

/// The code of the link, which leaves the address bar, the history and any
/// screenshot at once. Browsers never send what stands behind the `#`. The tab
/// keeps it until it was used, or a reload would lose the invitation.
///
/// The address can have half of one. Then there is no code, and [`store::is_broken`] remembers it
/// for as long as there is another visit to choose.
fn code() -> Option<String> {
    let window = window();
    let place = window.location();
    let fragment = place.hash().unwrap_or_default();
    if let (Ok(history), Ok(path)) = (window.history(), place.pathname()) {
        let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(&path));
    }
    let found = invitation(&fragment);
    if found == Invitation::Missing {
        return store::code();
    }
    store::forget_code();
    store::forget_broken();
    match found {
        Invitation::Whole(code) => {
            store::keep_code(code);
            Some(code.to_owned())
        }
        _ => {
            if store::token().is_some() {
                store::keep_broken();
            }
            None
        }
    }
}

/// Somebody has opened half a link while the tab still has a visit with another one. Whether they
/// go on with that one. Nobody does that only because the new one is broken: they would take the
/// old meeting for the new one.
async fn goes_back(http: Http) -> bool {
    if let Some(before) = store::token()
        && lobby::goes_on(http, &before).await
    {
        Screen::new(End::NoCode.title())
            .say(End::NoCode.text())
            .say("You still wait to be let in with the invitation before, or are in its call.")
            .ask("Go back to the one before")
            .await;
        store::forget_broken();
        return true;
    }
    store::forget_broken();
    store::forget_token();
    false
}

/// Somebody has opened this link while the tab still has a visit with another one. Whether they
/// stay with that one. A link is only kept until it was used or given up, so this asks again after
/// a reload in the middle of it.
async fn stays(http: Http, code: &str) -> bool {
    let Some(before) = store::token().filter(|_| !store::began_with(code)) else {
        return false;
    };
    if lobby::goes_on(http, &before).await {
        let screen = Screen::new("You opened another invitation").say(
            "You still wait to be let in with the one before, or are in its call. You can only do one at a time here.",
        );
        if !screen
            .choose("Open the new one", "Stay with the one before")
            .await
        {
            return true;
        }
    }
    lobby::give_up(http, &before).await;
    false
}

async fn visit() {
    let mut code = code();
    // After a reload the visit goes on, although the address has no code any more.
    if code.is_none() && store::token().is_none() {
        return over(End::NoCode);
    }
    let http = Http::anonymous();
    loop {
        match check(&http, env!("CARGO_PKG_VERSION")).await {
            Gate::Open(_) => break,
            Gate::OldServer => {
                let text = "Ask its operator to upgrade it to 2.0.";
                return Screen::new("This server runs Aulora 1.x").say(text).show();
            }
            Gate::OldClient { .. } => {
                let screen = Screen::new("This page is too old for the server");
                return screen
                    .say("Reload it, or open the link again.")
                    .reload()
                    .show();
            }
            Gate::Offline | Gate::Unknown => {
                let screen = Screen::new("The server can't be reached");
                let screen = screen.say("Check your connection and try again.");
                screen.ask("Try again").await;
            }
        }
    }
    if store::is_broken() && !goes_back(http).await {
        return over(End::NoCode);
    }
    if let Some(other) = &code
        && stays(http, other).await
    {
        store::forget_code();
        code = None;
    }
    loop {
        let token = match (store::token(), &code) {
            (Some(token), _) => {
                lobby::come_back();
                token
            }
            (None, Some(code)) => match lobby::ask(http, code).await {
                Ok(token) => {
                    store::forget_code();
                    token
                }
                Err(end) => {
                    store::forget_code();
                    return over(end);
                }
            },
            (None, None) => return over(End::Left),
        };
        let end = lobby::wait(http, token).await;
        // It opens nothing any more. What the browser is called stays, because the
        // server uses it to keep somebody out who was removed.
        store::forget_token();
        let Some(end) = end else { continue };
        let Some(code) = code.as_ref().filter(|_| end.can_ask_again()) else {
            return over(end);
        };
        if end == End::PutOut {
            // They read it at once, and the button comes if it leads somewhere.
            over(end);
            if !lobby::still_works(http, code).await {
                return;
            }
        }
        let screen = Screen::new(end.title()).say(end.text());
        screen.ask("Ask again").await;
    }
}

fn over(end: End) {
    Screen::new(end.title()).say(end.text()).show();
}
