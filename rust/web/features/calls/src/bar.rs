//! The present call, above every view for as long as it lasts, and why it is
//! over.
use crate::{
    desk::{Desk, can_share, on_change},
    text,
};
use aulora_client_calls::{Link, Notice, Session, Target, UNRUNG, scribe::Scribing};
use aulora_web_call::Trouble;
use aulora_web_shell::{Part, Route};
use aulora_web_ui::{Show, icon, icons};
use leptos::{ev::KeyboardEvent, html::Button, prelude::*, task::spawn_local};
use wasm_bindgen::JsCast;
use web_sys::HtmlElement;

pub fn bar(desk: Desk, small: Part) -> AnyView {
    let here = move || desk.read(|session| session.link().is_some()) == Some(true);
    view! {
        <Show when=here fallback=move || after(desk)>
            {present(desk, small)}
        </Show>
    }
    .into_any()
}

/// Where the transcript of the present or the last call is, for whoever may read it.
fn written(desk: Desk) -> Option<Route> {
    let (_, transcript) = desk.written.get()?;
    (desk.facts.reads)().then_some(Route::Transcript(transcript))
}

/// The transcript of the call that is over, until someone puts this away.
fn after(desk: Desk) -> AnyView {
    let open = move |_| {
        if let Some(route) = untrack(|| written(desk)) {
            desk.written.set(None);
            desk.shell.go(&route);
        }
    };
    view! {
        <Show when=move || written(desk).is_some()>
            <section class="call-bar" aria-label="Last call">
                <p class="call-place" role="status">
                    "Your last call was transcribed."
                </p>
                <button class="button" type="button" on:click=open>
                    "Open the transcript"
                </button>
                <button class="button" type="button" on:click=move |_| desk.written.set(None)>
                    "Close"
                </button>
            </section>
        </Show>
    }
    .into_any()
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

/// Beside the place of the call: how its connection is, or who speaks, or for how
/// long it has been going on.
fn state(desk: Desk) -> String {
    match desk.read(Session::link).flatten() {
        Some(Link::Connecting) => "Connecting…".to_owned(),
        Some(Link::Lost) => "Reconnecting…".to_owned(),
        _ => speaking(desk).unwrap_or_else(|| text::lasts(desk)),
    }
}

/// These read the session where they are used, and keep nothing: each kind of
/// thing that is kept has its own code.
fn present(desk: Desk, small: Part) -> AnyView {
    let shell = desk.shell;
    let mute = NodeRef::<Button>::new();
    let hold = NodeRef::<Button>::new();
    // The button that was clicked is gone, and the focus would start over.
    on_change(move || {
        if mute.get().is_none() {
            return;
        }
        request_animation_frame(move || {
            let page = document();
            let lost = || {
                let element = page.active_element();
                element.is_none_or(|element| element.tag_name() == "BODY")
            };
            // The call can be over by now.
            let held = hold.try_get_untracked().flatten();
            let button = held.or_else(|| mute.try_get_untracked().flatten());
            if let Some(button) = button.filter(|_| lost()) {
                let _ = button.focus();
            }
            // On a wide page the one in the rail is there instead, and a hidden one takes no
            // focus.
            let other = page.query_selector("[data-call=mute]").ok().flatten();
            let other = other.and_then(|other| other.dyn_into::<HtmlElement>().ok());
            if let Some(other) = other.filter(|_| lost()) {
                let _ = other.focus();
            }
        });
    });
    Effect::new(move |before: Option<Option<Link>>| {
        let now = desk.read(Session::link).flatten();
        match (before.flatten(), now) {
            (Some(Link::Connecting), Some(Link::Up)) => shell.say("You're in the call."),
            (Some(Link::Lost), Some(Link::Up)) => shell.say("The call goes on."),
            _ => {}
        }
        now
    });
    let call = move || desk.read(|session| session.call().cloned()).flatten();
    let is = move |what: fn(&Session) -> bool| desk.read(what) == Some(true);
    let quiet = move || is(|session| session.media().muted || session.media().deafened);
    let deaf = move || is(|session| session.media().deafened);
    let films = move || desk.wants_camera();
    // Until the first picture is sent, it is only asked for.
    let seen = move || is(|session| session.media().camera);
    let shares = move || is(|session| session.media().sharing);
    let runs = move || is(|session| session.transcript().is_some());
    let out = move || desk.scribing.get() == Scribing::KeptOut;
    let alone = move || {
        let now = desk.clock.get();
        desk.read(|session| session.alone_left(now)).flatten()
    };
    view! {
        <section class="call-bar" aria-label="Call">
            <p class="call-place">
                <Show when=move || call().is_some()>
                    <a href=move || {
                        call().map_or(String::new(), |call| Route::Call(call.id).to_string())
                    }>
                        {move || call().map_or(String::new(), |call| text::title(desk, &call))}
                    </a>
                </Show>
                <span class="hint">{move || state(desk)}</span>
            </p>
            <Show when=runs>
                <span class="tag" data-transcribed="">
                    {move || desk.scribing.get().tag().to_owned()}
                </span>
            </Show>
            <Show
                when=move || is(|session| session.rights().speak && !session.is_silenced())
                fallback=move || {
                    view! {
                        <span class="tag">
                            {move || {
                                let text = if is(Session::is_silenced) {
                                    "A moderator has muted you"
                                } else {
                                    "You can listen here"
                                };
                                text.to_owned()
                            }}
                        </span>
                    }
                }
            >
                <Show when=move || desk.can_hold()>{holding(desk, hold)}</Show>
                <button
                    class="button in-rail"
                    type="button"
                    node_ref=mute
                    aria-pressed=move || quiet().to_string()
                    on:click=move |_| desk.mute(!quiet())
                >
                    {move || icon(if quiet() { icons::MIC_OFF } else { icons::MIC })}
                    "Mute"
                </button>
            </Show>
            <button
                class="button in-rail"
                type="button"
                aria-pressed=move || deaf().to_string()
                on:click=move |_| desk.deafen(!deaf())
            >
                {icon(icons::HEADPHONES)}
                "Deafen"
            </button>
            <Show when=move || runs() && desk.scribing.get() != Scribing::Off>
                <button
                    class="button"
                    type="button"
                    aria-pressed=move || out().to_string()
                    on:click=move |_| desk.keep_out(!out())
                >
                    "Keep my voice out"
                </button>
            </Show>
            <Show when=move || is(|session| session.rights().camera)>
                <button
                    class="button"
                    type="button"
                    aria-pressed=move || films().to_string()
                    aria-busy=move || desk.opening.get().to_string()
                    on:click=move |_| desk.turn_camera(!films())
                >
                    {move || icon(if seen() { icons::VIDEO } else { icons::VIDEO_OFF })}
                    "Camera"
                </button>
            </Show>
            <Show when=move || is(|session| session.rights().share) && can_share()>
                <button
                    class="button"
                    type="button"
                    aria-pressed=move || shares().to_string()
                    on:click=move |_| desk.share(!shares())
                >
                    {icon(icons::SCREEN)}
                    "Share screen"
                </button>
            </Show>
            <Show when=desk.facts.transcribes>
                <button
                    class="button"
                    type="button"
                    aria-pressed=move || runs().to_string()
                    on:click=move |_| desk.transcribe()
                >
                    {icon(icons::NOTES)}
                    "Transcribe"
                </button>
            </Show>
            <Show when=move || written(desk).is_some()>
                <a
                    class="button"
                    href=move || written(desk).map_or(String::new(), |route| route.to_string())
                >
                    "Open the transcript"
                </a>
            </Show>
            <Show when=move || {
                call().is_some_and(|call| (desk.facts.invites)(&call.id, call.channel.as_ref()))
            }>
                <button
                    class="button"
                    type="button"
                    on:click=move |_| {
                        if let Some(call) = call() {
                            (desk.facts.invite)(call.id, call.channel);
                        }
                    }
                >
                    {icon(icons::PEOPLE)}
                    "Guests"
                </button>
            </Show>
            {once_here(desk, small)}
            <button class="button" type="button" on:click=move |_| desk.arranging.set(true)>
                {icon(icons::SETTINGS)}
                "Devices"
            </button>
            <button
                class="button danger"
                type="button"
                on:click=move |_| desk.act(|session, _| session.leave())
            >
                {icon(icons::HANGUP)}
                "Leave"
            </button>
        </section>
        {move || {
            desk.trouble
                .get()
                .map(|trouble| {
                    let (text, button) = trouble.words();
                    problem(desk, text, &[(button, Desk::try_again)])
                })
        }}
        {move || {
            desk.silence
                .get()
                .map(|silence| {
                    let (text, button) = silence.words();
                    problem(desk, text, &[(button, Desk::listen_again)])
                })
        }}
        {move || desk.picture.get().map(|trouble| unseen(desk, trouble))}
        <div role="status">
            {move || {
                desk.saving
                    .get()
                    .map(|step| {
                        view! {
                            <p class="notice">
                                {step.sentence()} " "
                                <button
                                    class="button"
                                    type="button"
                                    on:click=move |_| desk.undo_saving()
                                >
                                    "Undo"
                                </button> " "
                                <button
                                    class="button"
                                    type="button"
                                    on:click=move |_| desk.saving.set(None)
                                >
                                    "Dismiss"
                                </button>
                            </p>
                        }
                    })
            }}
        </div>
        <div role="status">{move || desk.scribing.get().sentence().map(|text| {
            let again = matches!(desk.scribing.get(), Scribing::Stopped(why) if why.can_try_again());
            view! {
                <p class="notice" data-transcribed="">
                    {text}
                    {again.then(|| view! {
                        " "
                        <button class="button" type="button" on:click=move |_| desk.write_again()>
                            "Try again"
                        </button>
                    })}
                </p>
            }
        })}</div>
        <div role="status">
            <Show when=move || is(|session| session.call().is_some_and(|call| call.unrung))>
                <p class="notice">{UNRUNG}</p>
            </Show>
            // Said once and not every second.
            <Show when=move || alone().is_some()>
                <p class="notice">
                    "You're alone here, so the call ends soon. "
                    <span aria-hidden="true">
                        {move || {
                            alone()
                                .map_or(
                                    String::new(),
                                    |left| text::duration(left.cast_signed()),
                                )
                        }}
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
    .into_any()
}

/// Draws a part as soon as it is here. The call goes on without it, so nothing is said if
/// it doesn't come.
fn once_here(desk: Desk, part: Part) -> AnyView {
    let draw = RwSignal::new(None);
    spawn_local(async move {
        if let Some(found) = part().await {
            // The call can be over by now.
            draw.try_set(Some(found));
        }
    });
    (move || draw.get().map(|draw| untrack(|| draw(desk.shell, None)))).into_any()
}

/// Talks for as long as it is held, with a finger, the mouse or a key. The space bar does
/// the same wherever it means nothing else.
fn holding(desk: Desk, node: NodeRef<Button>) -> AnyView {
    let is_key = |event: &KeyboardEvent| matches!(event.key().as_str(), " " | "Enter");
    view! {
        <button
            class="button hold"
            type="button"
            node_ref=node
            aria-pressed=move || desk.held.get().to_string()
            title="Or hold the space bar"
            on:pointerdown=move |event| {
                if event.button() == 0 {
                    desk.talk(true);
                }
            }
            on:pointerup=move |_| desk.talk(false)
            on:pointercancel=move |_| desk.talk(false)
            on:pointerleave=move |_| desk.talk(false)
            on:contextmenu=move |event| event.prevent_default()
            on:keydown=move |event| {
                if is_key(&event) {
                    // Or it would be a click as well.
                    event.prevent_default();
                    desk.talk(true);
                }
            }
            on:keyup=move |event| {
                if is_key(&event) {
                    event.prevent_default();
                    desk.talk(false);
                }
            }
            on:blur=move |_| desk.talk(false)
            on:click=move |event| {
                // Some help programs can only click. For them it goes on and off.
                if event.detail() == 0 {
                    desk.talk(!desk.held.get_untracked());
                }
            }
        >
            "Hold to talk"
        </button>
    }
    .into_any()
}

/// A button by its name, and what it does.
type Way = (&'static str, fn(Desk));

/// What is wrong, and what each button does about it.
fn problem(desk: Desk, text: &'static str, ways: &[Way]) -> AnyView {
    let ways: Vec<AnyView> = ways
        .iter()
        .map(|&(name, act)| {
            view! {
                " "
                <button class="button" type="button" on:click=move |_| act(desk)>
                    {name}
                </button>
            }
            .into_any()
        })
        .collect();
    view! {
        <p class="notice" role="alert">
            {text}
            {ways}
        </p>
    }
    .into_any()
}

/// One can also do without a picture, so these go away.
fn unseen(desk: Desk, trouble: Trouble) -> AnyView {
    let (text, button) = trouble.picture_words();
    let act: fn(Desk) = match trouble {
        Trouble::Still => Desk::restart_camera,
        Trouble::Lost => Desk::change_camera,
        Trouble::ShareRefused | Trouble::ShareFailed | Trouble::ShareEnded => {
            |desk| desk.share(true)
        }
        _ => |desk| desk.turn_camera(true),
    };
    let mut ways: Vec<Way> = vec![(button, act)];
    if trouble == Trouble::Still {
        ways.push(("Use another one", Desk::change_camera));
    }
    ways.push(("Dismiss", |desk| desk.picture.set(None)));
    problem(desk, text, &ways)
}

/// Why this person isn't in the call any more, or couldn't get in.
pub fn notice(desk: Desk) -> AnyView {
    // The same words again are not said again.
    let notice = Memo::new(move |_| {
        let notice = desk.read(|session| session.notice().cloned()).flatten();
        notice.map_or(String::new(), |notice| text::notice(desk, &notice))
    });
    // Only where trying again makes sense, and it is one click.
    let lost = move || {
        desk.read(|session| {
            matches!(session.notice(), Some(Notice::Lost)) && session.left().is_some()
        }) == Some(true)
    };
    view! {
        <div role="status">
            <Show when=move || !notice.with(String::is_empty)>
                <p class="notice">
                    {move || notice.get()} " " <Show when=lost>
                        <button
                            class="button"
                            type="button"
                            on:click=move |_| {
                                let left = desk.read(|session| session.left().cloned());
                                if let Some(call) = left.flatten() {
                                    desk.join(Target::Call(call));
                                }
                            }
                        >
                            "Join again"
                        </button>
                        " "
                    </Show>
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
            </Show>
            <Show when=move || desk.missing.get()>
                <p class="notice">
                    {crate::MISSING}
                </p>
            </Show>
        </div>
    }
    .into_any()
}
