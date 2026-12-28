//! Calls: who is in one, joining, ringing, and the bar above every view for as
//! long as a call lasts. The rules are in `aulora-client-calls`, and sound and
//! pictures in `aulora-web-call`.
//!
//! All of it is a part of the client that comes after the first screen. Only
//! [`begin`] and [`above`] belong to the first screen, so nothing else here may
//! be reached from there.
#![cfg(target_family = "wasm")]
mod bar;
mod desk;
mod join;
mod line;
mod page;
mod ring;
mod stage;
mod text;
mod tone;

pub use desk::{Facts, Place as Room, begin};
pub use line::{Engine, Line, Open, Opening, engine};
pub use stage::stage;

use aulora_api::Id;
use aulora_web_client::Link;
use aulora_web_shell::{Draw, Feature, Part, Place, Route, Shell, View, pause};
use leptos::{prelude::*, task::spawn_local};
use std::time::Duration;

/// Leaves the network to the first screen, unless that has something of a call.
const LATER: Duration = Duration::from_secs(3);

/// `stage` is the part that draws [`stage`](stage()). It is for whoever is in a
/// call, so it comes with the engine.
pub struct Calls {
    pub stage: Part,
}

impl Feature for Calls {
    fn name(&self) -> &'static str {
        "calls"
    }
    fn label(&self) -> Option<&'static str> {
        None
    }
    fn home(&self) -> Route {
        Route::Call(Id::new("call").expect("a valid ID"))
    }
}

impl View for Calls {
    fn view(&self, shell: Shell, place: Place) -> AnyView {
        page::page(shell, place, self.stage)
    }
}

/// Above every view: what rings, the present call, and the way into the call of
/// the channel that is open. It has nothing to say while its part is on its way,
/// and asks again with the next connection if that fails. A server without calls
/// gets it too: it says so, and it can have calls a moment later.
pub fn above(shell: Shell, part: Part) -> AnyView {
    let draw = RwSignal::new(None::<Draw>);
    let link = shell.link();
    Effect::new(move |_| {
        if link.get() == Link::Online && draw.with_untracked(Option::is_none) {
            let soon = shell.route().with_untracked(|route| {
                let place = route.as_ref().map(Route::view);
                matches!(place, Some(Route::Channel(_) | Route::Call(_)))
            });
            spawn_local(async move {
                if !soon {
                    pause(LATER).await;
                }
                if let Some(found) = part().await {
                    draw.try_set(Some(found));
                }
            });
        }
    });
    (move || draw.get().map(|draw| untrack(|| draw(shell, None)))).into_any()
}

/// What [`above`] draws. Reach it only from its part.
pub fn everywhere(_: Shell) -> AnyView {
    let desk = desk::desk();
    view! {
        {ring::incoming(desk)}
        {bar::notice(desk)}
        {bar::bar(desk)}
        {join::strip(desk)}
        {join::question(desk)}
    }
    .into_any()
}
