//! The way into a call: for the channel that is open, who is there and one
//! button. Joining asks for the microphone, and works without one.
use crate::{
    desk::{Desk, of_channel, on_change},
    text,
};
use aulora_api::{Id, calls::Call};
use aulora_client_calls::{Off, Question, Session};
use aulora_web_shell::Route;
use aulora_web_ui::{Dialog, Show, fresh_id};
use leptos::prelude::*;

/// The names of everyone in a call, as one text.
fn who(desk: Desk, call: &Call) -> String {
    let names: Vec<String> = call
        .participants
        .iter()
        .map(|row| text::name(desk, &row.user, row.guest.as_ref()))
        .collect();
    text::list(&names)
}

struct Offer {
    channel: Id,
    text: String,
    button: &'static str,
    /// Then the button is quiet, and says this.
    off: Option<Off>,
}

/// Where owners read why there are no calls.
pub fn administration() -> AnyView {
    view! { <a href=Route::Admin(None).to_string()>"Open the administration"</a> }.into_any()
}

/// Whether this person can find out more there.
pub fn leads_to_administration(desk: Desk, off: Off) -> bool {
    off.is_explained_to_owners() && (desk.facts.owner)()
}

/// For the channel that is open.
fn offer(desk: Desk) -> Option<Offer> {
    let channel = match desk.shell.route().get()? {
        Route::Channel(id)
        | Route::Message { channel: id, .. }
        | Route::Thread { channel: id, .. } => id,
        _ => return None,
    };
    let place = (desk.facts.channel)(&channel)?;
    let (inside, call) = desk.read(|session| {
        let call = session.of_channel(&channel).cloned();
        let inside = session
            .call()
            .is_some_and(|own| own.channel.as_ref() == Some(&channel));
        (inside, call)
    })?;
    if inside || !(place.voice || place.direct || call.is_some()) {
        return None;
    }
    let off = desk.off();
    if off.is_none() && !desk.is_on() {
        return None;
    }
    let (text, button) = match call {
        Some(call) if !call.participants.is_empty() => {
            let verb = if call.participants.len() == 1 {
                "is"
            } else {
                "are"
            };
            (format!("{} {verb} in the call.", who(desk, &call)), "Join")
        }
        _ if off.is_some() => (String::new(), if place.voice { "Join" } else { "Call" }),
        _ if place.voice => ("Nobody is in the call.".to_owned(), "Join"),
        _ => (String::new(), "Call"),
    };
    Some(Offer {
        channel,
        text,
        button,
        off,
    })
}

pub fn strip(desk: Desk) -> AnyView {
    let channel = Memo::new(move |_| offer(desk).map(|offer| offer.channel));
    // Built once for each channel, so that the button keeps the focus while
    // people come and go.
    view! { {move || channel.get().map(|_| of_open_channel(desk))} }.into_any()
}

fn of_open_channel(desk: Desk) -> AnyView {
    let off = move || offer(desk).and_then(|offer| offer.off);
    let sentence = move || off().map_or(String::new(), |off| off.sentence().to_owned());
    // Somebody pressed the quiet button.
    let asked = RwSignal::new(false);
    let told = move || asked.get() && off().is_some();
    let why = fresh_id("no-calls");
    let described = why.clone();
    view! {
        <section class="call-strip" aria-label="Call of this channel">
            <p>{move || offer(desk).map_or(String::new(), |offer| offer.text)}</p>
            <div role="status">
                <Show when=told>{move || sentence()}</Show>
            </div>
            <Show when=move || {
                told() && off().is_some_and(|off| leads_to_administration(desk, off))
            }>{administration()}</Show>
            <button
                class="button"
                type="button"
                disabled=move || is_busy(desk)
                aria-disabled=move || off().is_some().to_string()
                aria-describedby=described
                on:click=move |_| {
                    if off().is_some() {
                        asked.set(true);
                    } else if let Some(offer) = offer(desk) {
                        desk.join(of_channel(offer.channel));
                    }
                }
            >
                {move || {
                    let button = offer(desk).map_or("", |offer| offer.button);
                    String::from(if is_busy(desk) { "Joining…" } else { button })
                }}
            </button>
            <button class="button" type="button" on:click=move |_| desk.arranging.set(true)>
                "Devices"
            </button>
            // For whoever hears the page and only comes past the button.
            <span id=why hidden>
                {move || sentence()}
            </span>
        </section>
    }
    .into_any()
}

pub fn is_busy(desk: Desk) -> bool {
    desk.loading.get() || desk.read(Session::is_joining) == Some(true)
}

/// What is asked, and the name of the button that agrees.
fn asks(desk: Desk) -> (String, &'static str) {
    match desk.read(|session| session.question().cloned()).flatten() {
        Some(Question::Switch) => (
            "You're in another call. Joining this one leaves it.".to_owned(),
            "Leave and join",
        ),
        Some(Question::Elsewhere { channel, .. }) => {
            let place = channel.as_ref().and_then(desk.facts.channel);
            let place = place.map_or(String::new(), |place| format!(" in {}", place.title));
            (
                format!(
                    "You're in a call{place} on another device or in another tab. It ends there."
                ),
                "Move it here",
            )
        }
        Some(Question::InUse { count, .. }) => {
            let who = if count == 1 {
                "One person who isn't invited is".to_owned()
            } else {
                format!("{count} people who aren't invited are")
            };
            (
                format!("{who} in this channel's call. They're put out if you join."),
                "Join and put them out",
            )
        }
        None => (String::new(), ""),
    }
}

/// Asks before a seat is taken from another device, or a call is left.
pub fn question(desk: Desk) -> AnyView {
    let open = RwSignal::new(false);
    let asked = Memo::new(move |_| desk.read(|session| session.question().is_some()) == Some(true));
    on_change(move || open.set(asked.get()));
    // Closed by Escape or its own button.
    on_change(move || {
        if !open.get() && asked.get_untracked() {
            desk.act(|session, _| {
                session.dismiss();
                vec![]
            });
        }
    });
    let title = Signal::derive(move || {
        let title = desk.read(|session| match session.question() {
            Some(Question::Switch) => "Leave this call?",
            Some(Question::InUse { .. }) => "Put others out?",
            _ => "Move the call here?",
        });
        title.unwrap_or_default().to_owned()
    });
    view! {
        <Dialog open title>
            <p>{move || asks(desk).0}</p>
            <button
                class="button primary"
                type="button"
                on:click=move |_| desk.act(|session, _| session.agree())
            >
                {move || asks(desk).1.to_owned()}
            </button>
        </Dialog>
    }
    .into_any()
}
