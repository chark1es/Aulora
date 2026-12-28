//! Who is in the call of each channel, for the list of channels.
use crate::{desk::Facts, rooms};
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
struct Hall {
    facts: Facts,
    seats: RwSignal<Seats>,
    /// Who speaks in the call that this person is in. Of the others nobody knows it.
    voices: RwSignal<BTreeSet<String>>,
}

thread_local! {
    static HALL: Cell<Option<Hall>> = const { Cell::new(None) };
}

/// Once, for as long as the page.
pub(crate) fn begin(facts: Facts) {
    HALL.set(Some(Hall {
        facts,
        seats: RwSignal::new(Seats::new()),
        voices: RwSignal::new(BTreeSet::new()),
    }));
    rooms::draw_occupants(occupants);
}

fn hall() -> Hall {
    HALL.get().expect("begin ran first")
}

/// Nobody hears of the same again.
fn put<T: PartialEq + Send + Sync + 'static>(shown: RwSignal<T>, now: T) {
    if shown.with_untracked(|shown| *shown != now) {
        shown.set(now);
    }
}

pub(crate) fn fill(seats: Seats) {
    put(hall().seats, seats);
}

pub(crate) fn stand(present: Option<Id>, joining: bool, off: Option<&'static str>) {
    let own = rooms::own();
    put(own.present, present);
    put(own.joining, joining);
    put(own.off, off);
}

pub(crate) fn speak(voices: BTreeSet<String>) {
    put(hall().voices, voices);
}

fn occupants(channel: Id) -> AnyView {
    let hall = hall();
    let seats = Memo::new(move |_| {
        let seats = hall.seats.with(|all| all.get(&channel).cloned());
        seats.unwrap_or_default()
    });
    view! {
        <Show when=move || seats.with(|seats| !seats.is_empty())>
            <ul role="list" class="occupants" aria-label="People in its call">
                <For each=move || seats.get() key=Clone::clone let(seat)>
                    {occupant(hall, seat)}
                </For>
            </ul>
        </Show>
    }
    .into_any()
}

fn occupant(hall: Hall, seat: Seat) -> AnyView {
    let Seat {
        user,
        guest,
        identity,
        muted,
        shares,
    } = seat;
    let speaks = Memo::new(move |_| hall.voices.with(|all| all.contains(&identity)));
    let name = move || match &guest {
        Some(typed) => format!("{typed} (guest)"),
        None => (hall.facts.person)(&user),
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
