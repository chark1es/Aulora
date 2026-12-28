//! Calls: who is in one, joining, ringing, and the bar above every view for as
//! long as a call lasts. The rules are in `aulora-client-calls`, and sound and
//! pictures in `aulora-web-call`.
//!
//! All of it is a part of the client that comes after the first screen. Only
//! [`begin`], [`above`], [`rail_end`], [`occupants`] and what other features ask belong to
//! the first screen, so nothing else here may be reached from there.
#![cfg(target_family = "wasm")]
mod bar;
mod desk;
mod devices;
mod join;
mod line;
mod moderate;
mod page;
mod person;
mod rail;
mod ring;
mod rooms;
mod seats;
mod small;
mod stage;
mod text;

pub use aulora_client_calls::moderate::Powers;
pub use aulora_web_call::{Covering, Filter, MakeCover, UNCOVERED, cover};
pub use desk::{Facts, INSIDE, Inside, Place as Room, begin, know};
pub use devices::devices;
pub use line::{Covers, Engine, Kit, Line, MakeWriter, Opening, Voices, engine, voice};
pub use moderate::moderate;
pub use rail::rail;
pub use rooms::occupants;
pub use small::small;
pub use stage::stage;

use aulora_api::Id;
use aulora_web_shell::{Feature, Part, Place, Route, Shell, View, overhead, overhead_when, piece};
use aulora_web_ui::Dialog;
use leptos::{prelude::*, task::spawn_local};

pub struct Calls {
    /// It draws [`stage`](stage()). It is for whoever is in a call, so it comes with the
    /// engine.
    pub stage: Part,
    /// It draws [`moderate`](moderate()), for whoever wants to do something about others.
    pub moderate: Part,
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
        page::page(shell, place, self.stage, self.moderate)
    }
}

/// Above every view: what rings, the present call, and the way into the call of
/// the channel that is open. A server without calls gets it too: it says so, and it
/// can have calls a moment later.
pub fn above(shell: Shell, part: Part) -> AnyView {
    let wish = rooms::own().wish;
    // Whoever wants to join doesn't wait until it comes by itself.
    let wanted = Memo::new(move |_| wish.with(Option::is_some));
    Effect::new(move |_| {
        if wanted.get() {
            spawn_local(async move {
                if part().await.is_none() {
                    wish.set(None);
                    shell.tell(MISSING);
                }
            });
        }
    });
    overhead_when(shell, part, wanted.into(), |place| {
        matches!(place, Route::Channel(_) | Route::Call(_))
    })
}

/// At the end of the rail. `part` draws [`rail`](rail()), and comes when [`above`] does.
pub fn rail_end(shell: Shell, part: Part) -> AnyView {
    overhead(shell, part, |place| {
        matches!(place, Route::Channel(_) | Route::Call(_))
    })
}

/// Said when something for calls couldn't be loaded.
pub(crate) const MISSING: &str =
    "The part of Aulora for calls couldn't be loaded. Check your connection and try again.";

// For the parts of other features. They don't need the part for calls.

/// Joins a planned meeting, and starts its call if this is the first person. `call` is
/// the one that the meeting names now. Everything that can be said or asked about it
/// is shown above every view.
pub fn join_meeting(meeting: Id, call: Option<Id>) {
    rooms::own().wish.set(Some((meeting, call)));
}

/// The call that this person is in. Tracks it.
pub fn present() -> Option<Id> {
    rooms::own().present.get()
}

/// Whether this person is about to be in a call. Tracks it.
pub fn is_joining() -> bool {
    let own = rooms::own();
    own.joining.get() || own.wish.with(Option::is_some)
}

/// Why nobody can join a call, once that is certain. Tracks it.
pub fn no_calls() -> Option<&'static str> {
    rooms::own().off.get()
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
        <Dialog open=desk.unveiling title="Your camera is off">
            <p>{move || desk.uncovered.get().sentence()}</p>
            <div class="actions">
                <button
                    class="button primary"
                    type="button"
                    on:click=move |_| desk.unveiling.set(false)
                >
                    "Leave it off"
                </button>
                <button class="button" type="button" on:click=move |_| desk.show_room()>
                    "Turn it on and show my room"
                </button>
            </div>
        </Dialog>
        <Dialog open=desk.arranging title="Sound and camera">
            {piece(shell, devices, "stack")}
        </Dialog>
    }
    .into_any()
}
