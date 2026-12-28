//! The way into a call: for the channel that is open, who is there and one
//! button. Joining asks for the microphone, and works without one.
use crate::{
    desk::{Desk, Place, of_channel},
    text,
};
use aulora_api::{Id, calls::Call};
use aulora_client_calls::{Off, Question, Session};
use aulora_web_shell::Route;
use aulora_web_ui::Dialog;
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

#[derive(Clone, PartialEq)]
struct Offer {
    channel: Id,
    text: String,
    button: Option<&'static str>,
    /// Show the way to the administration.
    admin: bool,
}

/// Where owners read why there are no calls.
pub fn administration() -> impl IntoView {
    view! { <a href=Route::Admin(None).to_string()>"Open the administration"</a> }
}

/// Whether this person can find out more there.
pub fn leads_to_administration(desk: Desk, off: Off) -> bool {
    off.is_explained_to_owners() && (desk.facts.owner)()
}

fn offer(desk: Desk, channel: Id, place: &Place) -> Option<Offer> {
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

pub fn strip(desk: Desk) -> impl IntoView {
    let route = desk.shell.route();
    let offer = Memo::new(move |_| {
        let channel = match route.get()? {
            Route::Channel(id)
            | Route::Message { channel: id, .. }
            | Route::Thread { channel: id, .. } => id,
            _ => return None,
        };
        let place = (desk.facts.channel)(&channel)?;
        offer(desk, channel, &place)
    });
    let channel = Memo::new(move |_| offer.with(|o| o.as_ref().map(|o| o.channel.clone())));
    // Built once for each channel, so that the button keeps the focus while
    // people come and go.
    move || {
        channel.get().map(|channel| {
            let (text, button) = (
                move || offer.with(|o| o.as_ref().map(|o| o.text.clone())),
                move || offer.with(|o| o.as_ref().and_then(|o| o.button)),
            );
            let admin = move || offer.with(|o| o.as_ref().is_some_and(|o| o.admin));
            let channel = StoredValue::new(channel);
            view! {
                <section class="call-strip" aria-label="Call of this channel">
                    <p>{text}</p>
                    <Show when=move || button().is_some()>
                        <button
                            class="button"
                            type="button"
                            disabled=move || is_busy(desk)
                            on:click=move |_| desk.join(of_channel(channel.get_value()))
                        >
                            {move || if is_busy(desk) { Some("Joining…") } else { button() }}
                        </button>
                    </Show>
                    <Show when=admin>{administration()}</Show>
                </section>
            }
        })
    }
}

pub fn is_busy(desk: Desk) -> bool {
    desk.loading.get() || desk.read(Session::is_joining) == Some(true)
}

/// Asks before a seat is taken from another device, or a call is left.
pub fn question(desk: Desk) -> impl IntoView {
    let open = RwSignal::new(false);
    let question = Memo::new(move |_| desk.read(|session| session.question().cloned()).flatten());
    Effect::new(move |_| open.set(question.with(Option::is_some)));
    // Closed by Escape or its own button.
    Effect::new(move |_| {
        if !open.get() && question.with_untracked(Option::is_some) {
            desk.act(|session, _| {
                session.dismiss();
                vec![]
            });
        }
    });
    let title = Signal::derive(move || {
        let title = match question.get() {
            Some(Question::Switch) => "Leave this call?",
            _ => "Move the call here?",
        };
        title.to_owned()
    });
    let body = move || {
        question.get().map(|question| {
            let (text, button) = match question {
                Question::Switch => (
                    "You're in another call. Joining this one leaves it.".to_owned(),
                    "Leave and join",
                ),
                Question::Elsewhere { channel, .. } => {
                    let place = channel.as_ref().and_then(desk.facts.channel);
                    let place = place.map_or(String::new(), |place| format!(" in {}", place.title));
                    (
                        format!("You're in a call{place} on another device or in another tab. It ends there."),
                        "Move it here",
                    )
                }
            };
            view! {
                <p>{text}</p>
                <button
                    class="button primary"
                    type="button"
                    on:click=move |_| desk.act(|session, _| session.agree())
                >
                    {button}
                </button>
            }
        })
    };
    view! { <Dialog open title>{body}</Dialog> }
}
