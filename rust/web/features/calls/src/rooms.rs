//! What the rest of the client shows of calls: who is in the call of each channel, and how
//! this person stands. It belongs to the first screen, so that nobody else has to load the
//! part for calls to know it. The part fills it in as soon as it is here.
use crate::desk::Facts;
use aulora_api::{Id, calls::Participant};
use aulora_web_ui::{For, Show};
use leptos::prelude::*;
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
};

/// Somebody in a call, as far as the list shows it.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct Seat {
    user: Id,
    guest: Option<String>,
    identity: String,
    muted: bool,
    shares: bool,
}

impl Seat {
    pub fn of(row: &Participant) -> Self {
        Self {
            user: row.user.clone(),
            guest: row.guest.clone(),
            identity: row.identity.clone(),
            muted: row.silenced || row.media.muted,
            shares: row.media.sharing,
        }
    }
}

type Seats = BTreeMap<Id, Vec<Seat>>;

#[derive(Clone, Copy)]
struct Rooms {
    facts: Facts,
    seats: RwSignal<Seats>,
    /// Who speaks in the call that this person is in. Of the others nobody knows it.
    voices: RwSignal<BTreeSet<String>>,
    own: Own,
}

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

thread_local! {
    static ROOMS: Cell<Option<Rooms>> = const { Cell::new(None) };
}

pub(crate) fn begin(facts: Facts) {
    ROOMS.set(Some(Rooms {
        facts,
        seats: RwSignal::new(Seats::new()),
        voices: RwSignal::new(BTreeSet::new()),
        own: Own {
            present: RwSignal::new(None),
            joining: RwSignal::new(false),
            off: RwSignal::new(None),
            begun: RwSignal::new(false),
            wish: RwSignal::new(None),
        },
    }));
}

fn rooms() -> Rooms {
    ROOMS.get().expect("begin ran first")
}

pub(crate) fn own() -> Own {
    rooms().own
}

/// Nobody hears of the same again.
fn put<T: PartialEq + Send + Sync + 'static>(shown: RwSignal<T>, now: T) {
    if shown.with_untracked(|shown| *shown != now) {
        shown.set(now);
    }
}

pub(crate) fn fill(seats: Seats) {
    put(rooms().seats, seats);
}

pub(crate) fn stand(present: Option<Id>, joining: bool, off: Option<&'static str>) {
    let own = own();
    put(own.present, present);
    put(own.joining, joining);
    put(own.off, off);
}

pub(crate) fn speak(voices: BTreeSet<String>) {
    put(rooms().voices, voices);
}

/// Below a channel in the list: who is in its call. Nothing if nobody is.
pub fn occupants(channel: Id) -> AnyView {
    let rooms = rooms();
    let seats = Memo::new(move |_| {
        let seats = rooms.seats.with(|all| all.get(&channel).cloned());
        seats.unwrap_or_default()
    });
    view! {
        <Show when=move || seats.with(|seats| !seats.is_empty())>
            <ul role="list" class="occupants" aria-label="People in its call">
                <For each=move || seats.get() key=Clone::clone let(seat)>
                    {occupant(rooms, seat)}
                </For>
            </ul>
        </Show>
    }
    .into_any()
}

fn occupant(rooms: Rooms, seat: Seat) -> AnyView {
    let Seat {
        user,
        guest,
        identity,
        muted,
        shares,
    } = seat;
    let speaks = Memo::new(move |_| rooms.voices.with(|all| all.contains(&identity)));
    let name = move || match &guest {
        Some(typed) => format!("{typed} (guest)"),
        None => (rooms.facts.person)(&user),
    };
    let words = move || {
        let words = [
            (muted, "Muted"),
            (!muted && speaks.get(), "Speaking"),
            (shares, "Shares a screen"),
        ];
        let words = words.into_iter().filter(|(is, _)| *is);
        words.map(|(_, word)| word).collect::<Vec<_>>().join(", ")
    };
    view! {
        <li class:speaking=move || speaks.get()>
            <span>{name}</span>
            " "
            <span class="hint">{words}</span>
        </li>
    }
    .into_any()
}
