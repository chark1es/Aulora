//! Calls: who is in one, joining, ringing, and the bar above every view for as
//! long as a call lasts. The rules are in `aulora-client-calls`, and sound and
//! pictures in `aulora-web-call`.
//!
//! All of it is a part of the client that comes after the first screen. Only
//! [`begin`], [`above`], [`rail_end`] and [`occupants`] belong to the first screen, so nothing else
//! here may be reached from there.
#![cfg(target_family = "wasm")]
mod bar;
mod desk;
mod devices;
mod join;
mod line;
mod page;
mod person;
mod rail;
mod ring;
mod rooms;
mod small;
mod stage;
mod text;
mod tone;

pub use aulora_client_calls::moderate::Powers;
pub use aulora_web_call::Filter;
pub use desk::{Facts, Place as Room, begin};
pub use devices::devices;
pub use line::{Engine, Kit, Line, Opening, engine};
pub use rail::rail;
pub use rooms::occupants;
pub use small::small;
pub use stage::stage;

use aulora_api::Id;
use aulora_client_calls::{Off, Target, devices::ROOM_SHOWS};
use aulora_web_shell::{Feature, Part, Place, Route, Shell, View, overhead, piece};
use aulora_web_ui::Dialog;
use leptos::prelude::*;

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
/// the channel that is open. A server without calls gets it too: it says so, and it
/// can have calls a moment later.
pub fn above(shell: Shell, part: Part) -> AnyView {
    overhead(shell, part, |place| {
        matches!(place, Route::Channel(_) | Route::Call(_))
    })
}

/// At the end of the rail. `part` draws [`rail`](rail()), and comes when [`above`] does.
pub fn rail_end(shell: Shell, part: Part) -> AnyView {
    overhead(shell, part, |place| {
        matches!(place, Route::Channel(_) | Route::Call(_))
    })
}

// For the parts of other features. Like everything here, it belongs to a part.

/// Joins a planned meeting, and starts its call if this is the first person. `call` is
/// the one that the meeting names now. Everything that can be said or asked about it
/// is shown above every view.
pub fn join_meeting(meeting: Id, call: Option<Id>) {
    desk::desk().join(Target::Meeting { meeting, call });
}

/// The call that this person is in. Tracks it.
pub fn present() -> Option<Id> {
    desk::desk()
        .read(|session| session.call().map(|call| call.id.clone()))
        .flatten()
}

/// Whether this person is about to be in a call. Tracks it.
pub fn is_joining() -> bool {
    join::is_busy(desk::desk())
}

/// Why nobody can join a call, once that is certain. Tracks it.
pub fn no_calls() -> Option<&'static str> {
    desk::desk().off().map(Off::sentence)
}

/// What [`above`] draws. Reach it only from its part. `devices` is the part that draws
/// [`devices`](devices()), for whoever opens it, and `small` the one that draws
/// [`small`](small()), for whoever is in a call.
pub fn everywhere(shell: Shell, devices: Part, small: Part) -> AnyView {
    let desk = desk::desk();
    view! {
        {ring::incoming(desk)}
        {bar::notice(desk)}
        {bar::bar(desk, small)}
        {join::strip(desk)}
        {join::question(desk)}
        <Dialog open=desk.unveiling title="Show your room?">
            <p>{ROOM_SHOWS}</p>
            <div class="actions">
                <button
                    class="button primary"
                    type="button"
                    on:click=move |_| desk.unveiling.set(false)
                >
                    "Leave it off"
                </button>
                <button class="button" type="button" on:click=move |_| desk.show_room()>
                    "Turn on the camera anyway"
                </button>
            </div>
        </Dialog>
        <Dialog open=desk.arranging title="Sound and camera">
            {piece(shell, devices, "stack")}
        </Dialog>
    }
    .into_any()
}
