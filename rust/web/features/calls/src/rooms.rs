//! What the rest of the client knows of calls: how this person stands, and what draws who is in
//! the call of each channel. It belongs to the first screen, so that nobody else has to load
//! the part for calls. The part fills it in as soon as it is here.
use aulora_api::Id;
use leptos::prelude::*;
use std::cell::Cell;

/// How this person stands with calls.
#[derive(Clone, Copy)]
pub(crate) struct Own {
    /// The call that they are in.
    pub present: RwSignal<Option<Id>>,
    /// They are about to be in one.
    pub joining: RwSignal<bool>,
    /// Why nobody can join a call, once that is certain.
    pub off: RwSignal<Option<&'static str>>,
    /// The part has begun, so what is only drawn beside it can be drawn.
    pub begun: RwSignal<bool>,
    /// The planned meeting that they want to join, and its call. The part takes it.
    pub wish: RwSignal<Option<(Id, Option<Id>)>>,
}

type Occupants = fn(Id) -> AnyView;

#[derive(Clone, Copy)]
struct Rooms {
    own: Own,
    occupants: RwSignal<Option<Occupants>>,
}

thread_local! {
    static ROOMS: Cell<Option<Rooms>> = const { Cell::new(None) };
}

pub(crate) fn begin() {
    ROOMS.set(Some(Rooms {
        own: Own {
            present: RwSignal::new(None),
            joining: RwSignal::new(false),
            off: RwSignal::new(None),
            begun: RwSignal::new(false),
            wish: RwSignal::new(None),
        },
        occupants: RwSignal::new(None),
    }));
}

fn rooms() -> Rooms {
    ROOMS.get().expect("begin ran first")
}

pub(crate) fn own() -> Own {
    rooms().own
}

/// From now on this draws who is in the call of a channel.
pub(crate) fn draw_occupants(draw: Occupants) {
    rooms().occupants.set(Some(draw));
}

/// Below a channel in the list: who is in its call. Nothing if nobody is.
pub fn occupants(channel: Id) -> AnyView {
    let draw = rooms().occupants;
    (move || {
        let draw = draw.get()?;
        Some(untrack(|| draw(channel.clone())))
    })
    .into_any()
}
