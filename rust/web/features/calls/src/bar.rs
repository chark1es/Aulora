//! The present call, above every view for as long as it lasts, and why it is
//! over.
use crate::{
    desk::{Desk, Trouble},
    text,
};
use aulora_client_calls::{Link, Session, Target};
use aulora_web_shell::Route;
use leptos::{html::Button, prelude::*};

pub fn bar(desk: Desk) -> impl IntoView {
    let here = Memo::new(move |_| desk.read(|session| session.link().is_some()) == Some(true));
    (move || here.get().then(|| present(desk).into_any())).into_any()
}

/// Who speaks now, by name. The bar is small, so it names two.
fn speaking(desk: Desk) -> Option<String> {
    let speaks = |identity: &str| desk.voices.with(|voices| voices.contains_key(identity));
    let names: Vec<String> = desk
        .read(|session| {
            let rows = session
                .call()
                .into_iter()
                .flat_map(|call| &call.participants);
            rows.filter(|row| speaks(&row.identity))
                .map(|row| (row.user.clone(), row.guest.clone()))
                .collect::<Vec<_>>()
        })?
        .iter()
        .take(2)
        .map(|(user, guest)| text::name(desk, user, guest.as_ref()))
        .collect();
    (!names.is_empty()).then(|| format!("{} speaking", text::list(&names)))
}

fn present(desk: Desk) -> impl IntoView {
    let shell = desk.shell;
    let mute = NodeRef::<Button>::new();
    // The button that was clicked is gone, and the focus would start over.
    Effect::new(move |_| {
        if mute.get().is_none() {
            return;
        }
        request_animation_frame(move || {
            let page = document();
            let lost = page.active_element().is_none_or(|e| e.tag_name() == "BODY");
            if let Some(button) = mute.get_untracked().filter(|_| lost) {
                let _ = button.focus();
            }
        });
    });
    let title = Memo::new(move |_| {
        desk.read(|session| session.call().cloned())
            .flatten()
            .map(|call| (call.id.clone(), text::title(desk, &call)))
    });
    let link = Memo::new(move |_| desk.read(Session::link).flatten());
    Effect::new(move |before: Option<Option<Link>>| {
        let now = link.get();
        match (before.flatten(), now) {
            (Some(Link::Connecting), Some(Link::Up)) => shell.say("You're in the call."),
            (Some(Link::Lost), Some(Link::Up)) => shell.say("The call goes on."),
            _ => {}
        }
        now
    });
    let state = move || match link.get() {
        Some(Link::Connecting) => "Connecting…".to_owned(),
        Some(Link::Lost) => "Reconnecting…".to_owned(),
        _ => speaking(desk).unwrap_or_else(|| {
            desk.clock.track();
            let began = desk.read(|session| session.call().map(|call| call.started_at));
            let now = shell.live().server_time();
            began
                .flatten()
                .map_or(String::new(), |began| text::duration(now - began))
        }),
    };
    let media = Memo::new(move |_| desk.read(Session::media).unwrap_or_default());
    let silenced = Memo::new(move |_| desk.read(Session::is_silenced) == Some(true));
    let speaks = Memo::new(move |_| desk.read(|session| session.rights().speak) == Some(true));
    let transcribed = Memo::new(move |_| {
        desk.read(|session| session.call().is_some_and(|call| call.transcript.is_some()))
            == Some(true)
    });
    let quiet = move || media.with(|media| media.muted || media.deafened);
    let alone = Memo::new(move |_| {
        let now = desk.clock.get();
        desk.read(|session| session.alone_left(now)).flatten()
    });
    // Said once and not every second.
    let warned = Memo::new(move |_| alone.get().is_some());
    view! {
        <section class="call-bar" aria-label="Call">
            <p class="call-place">
                {move || {
                    title
                        .get()
                        .map(|(id, title)| {
                            view! { <a href=Route::Call(id).to_string()>{title}</a> }
                        })
                }}
                <span class="hint">{state}</span>
            </p>
            <Show when=move || transcribed.get()>
                <span class="tag">"Being transcribed"</span>
            </Show>
            <Show
                when=move || speaks.get() && !silenced.get()
                fallback=move || {
                    view! {
                        <span class="tag">
                            {move || {
                                if silenced.get() {
                                    "A moderator has muted you"
                                } else {
                                    "You can listen here"
                                }
                            }}
                        </span>
                    }
                }
            >
                <button
                    class="button"
                    type="button"
                    node_ref=mute
                    aria-pressed=move || quiet().to_string()
                    on:click=move |_| desk.mute(!quiet())
                >
                    "Mute"
                </button>
            </Show>
            <button
                class="button"
                type="button"
                aria-pressed=move || media.with(|media| media.deafened).to_string()
                on:click=move |_| desk.deafen(!media.with_untracked(|media| media.deafened))
            >
                "Deafen"
            </button>
            <button
                class="button danger"
                type="button"
                on:click=move |_| desk.act(|session, _| session.leave())
            >
                "Leave"
            </button>
        </section>
        {move || desk.trouble.get().map(|trouble| problem(desk, trouble))}
        <div role="status">
            <Show when=move || warned.get()>
                <p class="notice">
                    "You're alone here, so the call ends soon. "
                    <span aria-hidden="true">
                        {move || alone.get().map(|left| text::duration(left.cast_signed()))}
                    </span>
                    " "
                    <button
                        class="button"
                        type="button"
                        on:click=move |_| desk.act(|session, _| session.stay())
                    >
                        "Stay"
                    </button>
                </p>
            </Show>
        </div>
    }
}

fn problem(desk: Desk, trouble: Trouble) -> impl IntoView {
    let (text, button) = text::trouble(trouble);
    view! {
        <p class="notice" role="alert">
            {text}
            " "
            <button class="button" type="button" on:click=move |_| desk.try_again()>
                {button}
            </button>
        </p>
    }
}

/// Why this person isn't in the call any more, or couldn't get in.
pub fn notice(desk: Desk) -> impl IntoView {
    let notice = Memo::new(move |_| {
        let notice = desk.read(|session| session.notice().cloned()).flatten()?;
        Some(text::notice(desk, &notice))
    });
    // Only where trying again makes sense, and it is one click.
    let back = Memo::new(move |_| {
        desk.read(|session| {
            let lost = matches!(session.notice(), Some(aulora_client_calls::Notice::Lost));
            session.left().filter(|_| lost).cloned()
        })
        .flatten()
    });
    view! {
        <div role="status">
            {move || {
                notice
                    .get()
                    .map(|text| {
                        view! {
                            <p class="notice">
                                {text} " "
                                {move || {
                                    back.get()
                                        .map(|call| {
                                            view! {
                                                <button
                                                    class="button"
                                                    type="button"
                                                    on:click=move |_| {
                                                        desk.join(Target::Call(call.clone()));
                                                    }
                                                >
                                                    "Join again"
                                                </button>
                                                " "
                                            }
                                        })
                                }}
                                <button
                                    class="button"
                                    type="button"
                                    on:click=move |_| {
                                        desk.act(|session, _| {
                                            session.dismiss();
                                            vec![]
                                        });
                                    }
                                >
                                    "Dismiss"
                                </button>
                            </p>
                        }
                    })
            }}
            <Show when=move || desk.missing.get()>
                <p class="notice">
                    "The part of Aulora for calls couldn't be loaded. Check your connection and try again."
                </p>
            </Show>
        </div>
    }
}
