//! The way into a call: for the channel that is open, who is there and one
//! button. Joining asks for the microphone, and works without one.
use crate::{
    desk::{Desk, of_channel, on_change},
    text,
};
use aulora_api::{Id, calls::Call};
use aulora_client_calls::{Off, Question, Session};
use aulora_web_shell::Route;
use aulora_web_ui::{Dialog, Show};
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
    button: Option<&'static str>,
    /// Show the way to the administration.
    admin: bool,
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
    if let Some(off) = desk.off() {
        return Some(Offer {
            channel,
            text: off.sentence().to_owned(),
            button: None,
            admin: leads_to_administration(desk, off),
        });
    }
    if !desk.is_on() {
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
        _ if place.voice => ("Nobody is in the call.".to_owned(), "Join"),
        _ => (String::new(), "Call"),
    };
    Some(Offer {
        channel,
        text,
        button: Some(button),
        admin: false,
    })
}

pub fn strip(desk: Desk) -> AnyView {
    let channel = Memo::new(move |_| offer(desk).map(|offer| offer.channel));
    // Built once for each channel, so that the button keeps the focus while
    // people come and go.
    view! { {move || channel.get().map(|_| of_open_channel(desk))} }.into_any()
}

fn of_open_channel(desk: Desk) -> AnyView {
    let button = move || offer(desk).and_then(|offer| offer.button);
    view! {
        <section class="call-strip" aria-label="Call of this channel">
            <p>{move || offer(desk).map_or(String::new(), |offer| offer.text)}</p>
            <Show when=move || button().is_some()>
                <button
                    class="button"
                    type="button"
                    disabled=move || is_busy(desk)
                    on:click=move |_| {
                        if let Some(offer) = offer(desk) {
                            desk.join(of_channel(offer.channel));
                        }
                    }
                >
                    {move || {
                        let text = if is_busy(desk) { Some("Joining…") } else { button() };
                        text.unwrap_or_default().to_owned()
                    }}
                </button>
            </Show>
            <Show when=move || {
                offer(desk).is_some_and(|offer| offer.admin)
            }>{administration()}</Show>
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
        let switch = desk.read(|session| matches!(session.question(), Some(Question::Switch)));
        let title = if switch == Some(true) {
            "Leave this call?"
        } else {
            "Move the call here?"
        };
        title.to_owned()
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
