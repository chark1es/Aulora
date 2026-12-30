//! Guests who wait to be let in. The links that bring them are in `links`.
use crate::{
    has,
    model::{Book, on_change},
};
use aulora_api::{
    Id,
    access::Addon,
    guests::{AdmitGuest, DenyGuest, LobbyGuest},
};
use aulora_client_calls::invite::{Lobbies, made_by, waiting};
use aulora_web_calls::present;
use aulora_web_identity::run;
use aulora_web_ui::{For, Show};
use aulora_web_workspace::workspace;
use leptos::prelude::*;

/// Reads the guests of a call that this person answers for. Tracks them.
pub fn read(
    book: Book,
    call: Option<Id>,
    list: fn(&Lobbies, &Id, i64) -> Vec<LobbyGuest>,
) -> Vec<LobbyGuest> {
    let now = book.now.get();
    let Some(call) = call else { return vec![] };
    book.lobbies.with(|lobbies| list(lobbies, &call, now))
}

fn pending(book: Book, call: Option<Id>) -> Vec<LobbyGuest> {
    read(book, call, |lobbies, call, now| {
        lobbies.pending(call, now).cloned().collect()
    })
}

/// What a guest wrote about themselves.
pub fn who(guest: &LobbyGuest) -> String {
    match &guest.affiliation {
        Some(affiliation) => format!("{} ({affiliation})", guest.name),
        None => guest.name.clone(),
    }
}

fn asks(book: Book, guest: LobbyGuest) -> AnyView {
    let name = who(&guest);
    let id = StoredValue::new(guest.guest);
    // Whoever lets them in vouches for them, and may want to ask this person first.
    let link = guest.link_by.map(|by| {
        view! { <span class="hint">{move || made_by(&workspace().name(&by))}</span> }
    });
    view! {
        <li class="row">
            <span class="meeting">
                <span>{name.clone()}</span>
                {link}
            </span>
            <span class="answers">
                <button
                    class="button primary"
                    type="button"
                    aria-label=format!("Let in {name}")
                    on:click=move |_| {
                        run(book.shell, AdmitGuest { guest: id.get_value() }, |()| {});
                    }
                >
                    "Let in"
                </button>
                <button
                    class="button"
                    type="button"
                    aria-label=format!("Turn away {name}")
                    on:click=move |_| {
                        run(book.shell, DenyGuest { guest: id.get_value() }, |()| {});
                    }
                >
                    "Turn away"
                </button>
            </span>
        </li>
    }
    .into_any()
}

/// Who waits, with the answers. The number is said, and the list is there for whoever
/// goes on to it.
fn lobby(book: Book, call: Signal<Option<Id>>) -> AnyView {
    let guests = move || pending(book, call.get());
    let count = Memo::new(move |_| guests().len());
    view! {
        <div role="status">
            <Show when=move || { count.get() > 0 }>
                <p>{move || waiting(count.get())}</p>
            </Show>
        </div>
        <Show when=move || { count.get() > 0 }>
            <ul role="list" class="rows" aria-label="Guests who wait">
                <For each=guests key=|guest| guest.guest.clone() let(guest)>
                    {asks(book, guest)}
                </For>
            </ul>
            <p class="hint">"Guests type these names themselves. Nobody has checked them."</p>
        </Show>
    }
    .into_any()
}

/// Above every view, for the call that this person is in.
pub fn strip(book: Book) -> AnyView {
    let call = Signal::derive(present);
    let some = Memo::new(move |_| !pending(book, call.get()).is_empty());
    view! {
        <section class="guests-wait" aria-label="Guests" hidden=move || !some.get()>
            {lobby(book, call)}
        </section>
    }
    .into_any()
}

/// On the page of a meeting, for whoever answers for its guests without being in its
/// call.
pub fn of_meeting(book: Book, id: StoredValue<Id>) -> AnyView {
    let call = Memo::new(move |_| {
        let meeting = id.with_value(|id| book.meeting(id));
        let call = meeting.and_then(|meeting| meeting.call);
        call.filter(|call| has(Addon::GuestCalls) && present().as_ref() != Some(call))
    });
    on_change(move || {
        if let Some(call) = call.get() {
            book.ask_for_guests(call);
        }
    });
    lobby(book, call.into())
}
