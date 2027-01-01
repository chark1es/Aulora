//! The settings: on this device, for the workspace, and which devices there are.
use crate::{
    choose::{place, summary},
    device::{ON_IPHONE, State},
    engine::unix,
    goal,
    rules::{self, Sound},
    start::CallSound,
};
use aulora_api::notifications::{Devices, Dnd, PushDevice, RevokeDevice};
use aulora_client_notices::{Content, Cue, Edit, Scope, Sounds};
use aulora_web_identity::{moment, run};
use aulora_web_shell::{Place, Route, Shell, failed};
use aulora_web_ui::{Choice, For, Show, TextField, Toggle};
use leptos::{prelude::*, task::spawn_local};

const HOUR: i64 = 60 * 60 * 1000;
const DAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
const CONTENTS: [(&str, &str, Content); 3] = [
    ("full", "Everything", Content::Full),
    ("who", "Only who and where", Content::Who),
    ("nothing", "Only that there is something", Content::Nothing),
];
const SILENCES: [(&str, &str, Dnd); 3] = [
    ("broadcasts", "Only @everyone and @here", Dnd::Broadcasts),
    ("calls", "Everything but calls", Dnd::AllButCalls),
    ("everything", "Everything", Dnd::Everything),
];

type Options = Vec<(String, String)>;

fn options<T>(all: &[(&str, &str, T)]) -> Options {
    let all = all.iter();
    all.map(|(id, name, _)| ((*id).to_owned(), (*name).to_owned()))
        .collect()
}

/// Everything about notices, without a heading of its own.
pub fn settings(shell: Shell, _: Option<Place>) -> AnyView {
    view! {
        {away(shell)}
        {device()}
        {sounds()}
        {quiet()}
        {workspace(shell)}
        {channels(shell)}
        {devices(shell)}
        // Loads the rules if nobody did yet, and says so if that fails. Until then the page has
        // what is stored in this browser.
        {rules::once(shell, || ().into_any())}
    }
    .into_any()
}

/// Whether the server may wake this browser.
fn away(shell: Shell) -> AnyView {
    let words = || match rules::state() {
        State::Unknown => "Looking…",
        State::Lost => "Aulora couldn't find out whether the server wakes this browser.",
        State::Off => "Off. This browser says nothing while no page of Aulora is open.",
        State::Working => "One moment…",
        State::On => {
            "On. The server wakes this browser with an empty message, so the browser's maker learns nothing of what it is about."
        }
        State::Blocked => {
            "This browser blocks notifications of this site. Allow them in the browser's settings for this page, then load it again."
        }
        State::Install => ON_IPHONE,
        State::Unsupported => "This browser has no notifications for closed pages.",
        State::NoKey => "The operator of this server has not set this up.",
    };
    view! {
        <section aria-labelledby="notices-away">
            <h2 id="notices-away">"When Aulora is closed"</h2>
            <p role="status">{words}</p>
            <Show
                when=|| rules::state() == State::Lost
                fallback=|| {
                    view! {
                        <p class="problem" role="alert">
                            {rules::problem}
                        </p>
                    }
                }
            >
                {failed(shell, rules::problem, move || rules::look_again(shell))}
            </Show>
            <Show when=|| rules::state() == State::Off>
                <button
                    class="button primary"
                    type="button"
                    on:click=move |_| rules::turn_on(shell)
                >
                    "Turn on notifications"
                </button>
            </Show>
            <Show when=|| rules::state() == State::On>
                <button class="button" type="button" on:click=move |_| rules::turn_off(shell)>
                    "Turn off notifications"
                </button>
            </Show>
        </section>
    }
    .into_any()
}

fn device() -> AnyView {
    let content = Signal::derive(|| {
        let own = rules::settings().content;
        let found = CONTENTS.iter().find(|(.., content)| *content == own);
        found.map_or("full", |found| found.0).to_owned()
    });
    let set_content = |word: String| {
        if let Some((.., content)) = CONTENTS.iter().find(|(id, ..)| *id == word) {
            rules::set(|own| own.content = *content);
        }
    };
    view! {
        <section aria-labelledby="notices-device">
            <h2 id="notices-device">"In this browser"</h2>
            <Toggle
                label="Show notifications"
                checked=Signal::derive(|| rules::settings().on)
                on_change=|on: bool| rules::set(|own| own.on = on)
            />
            <Show when=|| !rules::settings().on>
                <p class="hint">
                    "While this is off, open pages show and play nothing, also no calls."
                </p>
            </Show>
            <Choice
                label="What they show"
                options=Signal::derive(|| options(&CONTENTS))
                value=content
                on_change=set_content
            />
            <p class="hint">
                "While Aulora is closed they never say more than that there is something."
            </p>
            <Toggle
                label="Number in the title of the page"
                checked=Signal::derive(|| rules::settings().badge)
                on_change=|on: bool| rules::set(|own| own.badge = on)
            />
        </section>
    }
    .into_any()
}

fn switch(sounds: &mut Sounds, sound: Sound) -> &mut bool {
    match sound {
        Sound::Notice(Cue::Message) => &mut sounds.message,
        Sound::Notice(Cue::Mention) => &mut sounds.mention,
        Sound::Notice(Cue::Ring) => &mut sounds.ring,
        Sound::Call(CallSound::Joined) => &mut sounds.joined,
        Sound::Call(CallSound::Left) => &mut sounds.left,
        Sound::Call(CallSound::Connected) => &mut sounds.connected,
    }
}

fn sounds() -> AnyView {
    // Named as in the desktop app.
    let rows = [
        ("Messages", Sound::Notice(Cue::Message)),
        ("Mentions", Sound::Notice(Cue::Mention)),
        ("Incoming call", Sound::Notice(Cue::Ring)),
        ("Call connects", Sound::Call(CallSound::Connected)),
        ("Someone joins", Sound::Call(CallSound::Joined)),
        ("Someone leaves", Sound::Call(CallSound::Left)),
    ];
    let row = |(name, sound): (&'static str, Sound)| {
        let on = move || *switch(&mut rules::settings().sounds, sound);
        let set = move |on: bool| rules::set(|own| *switch(&mut own.sounds, sound) = on);
        let listen = format!("Listen to the sound for: {name}");
        view! {
            <li class="row">
                <Toggle label=name checked=Signal::derive(on) on_change=set />
                <button
                    class="button"
                    type="button"
                    aria-label=listen
                    disabled=|| !rules::is_here() || rules::settings().sounds.volume == 0
                    on:click=move |_| rules::play(sound)
                >
                    "Listen"
                </button>
            </li>
        }
    };
    let volumes = Signal::derive(|| {
        let mut all = vec![0, 25, 50, 70, 100];
        let own = rules::settings().sounds.volume;
        if !all.contains(&own) {
            all.push(own);
            all.sort_unstable();
        }
        let name = |volume: &u8| match volume {
            0 => "Silent".to_owned(),
            volume => format!("{volume}%"),
        };
        all.iter()
            .map(|volume| (volume.to_string(), name(volume)))
            .collect::<Vec<(String, String)>>()
    });
    let set_volume = |word: String| {
        if let Ok(volume) = word.parse() {
            rules::set(|own| own.sounds.volume = volume);
        }
    };
    view! {
        <section aria-labelledby="notices-sounds">
            <h2 id="notices-sounds">"Sounds in this browser"</h2>
            <ul role="list" class="rows">
                {rows.map(row).collect_view()}
            </ul>
            <Choice
                label="Volume"
                options=volumes
                value=Signal::derive(|| rules::settings().sounds.volume.to_string())
                on_change=set_volume
            />
            <p class="hint">
                "A browser plays nothing before the first click or key on the page."
            </p>
        </section>
    }
    .into_any()
}

/// Until 8 in the morning, today or tomorrow.
fn morning() -> i64 {
    let day = js_sys::Date::new_0();
    if day.get_hours() >= 8 {
        day.set_date(day.get_date() + 1);
    }
    day.set_hours(8);
    day.set_minutes(0);
    day.set_seconds(0);
    day.get_time() as i64
}

fn quiet() -> AnyView {
    let now = || match rules::quiet_until() {
        Some(until) => format!("Quiet until {}.", moment(until)),
        None => "Not quiet now.".to_owned(),
    };
    let paused = || {
        let until = rules::settings().paused_until;
        until.is_some_and(|until| until > unix())
    };
    let hours = untrack(rules::settings).hours;
    let from = RwSignal::new(goal::written(hours.from));
    let to = RwSignal::new(goal::written(hours.to));
    // They count as soon as both are times.
    Effect::new(move |before: Option<()>| {
        let times = goal::clock(&from.get()).zip(goal::clock(&to.get()));
        if let (Some(()), Some((from, to))) = (before, times) {
            rules::set(|own| (own.hours.from, own.hours.to) = (from, to));
        }
    });
    let bad = move || goal::clock(&from.get()).is_none() || goal::clock(&to.get()).is_none();
    let day = |(at, name): (usize, &'static str)| {
        view! {
            <Toggle
                label=name
                checked=Signal::derive(move || rules::settings().hours.days >> at & 1 == 1)
                on_change=move |_: bool| rules::set(|own| own.hours.days ^= 1 << at)
            />
        }
    };
    let pause = |until: Option<i64>| rules::set(|own| own.paused_until = until);
    view! {
        <section aria-labelledby="notices-quiet">
            <h2 id="notices-quiet">"Quiet times in this browser"</h2>
            <p role="status">{now}</p>
            <div class="actions">
                <button
                    class="button"
                    type="button"
                    on:click=move |_| pause(Some(unix() + HOUR))
                >
                    "Pause for an hour"
                </button>
                <button class="button" type="button" on:click=move |_| pause(Some(morning()))>
                    "Pause until 8 in the morning"
                </button>
                <Show when=paused>
                    <button class="button" type="button" on:click=move |_| pause(None)>
                        "End the pause"
                    </button>
                </Show>
            </div>
            <Toggle
                label="Quiet hours"
                checked=Signal::derive(|| rules::settings().hours.on)
                on_change=|on: bool| rules::set(|own| own.hours.on = on)
            />
            <Show when=|| rules::settings().hours.on>
                <TextField label="From" kind="time" value=from />
                <TextField label="Until" kind="time" value=to />
                <p class="problem" role="alert">
                    {move || bad().then_some("Both need a time.")}
                </p>
                <fieldset class="choices">
                    <legend>"They begin on"</legend>
                    {DAYS.into_iter().enumerate().map(day).collect_view()}
                </fieldset>
            </Show>
            <Toggle
                label="Calls ring in quiet times"
                checked=Signal::derive(|| rules::settings().calls_ring)
                on_change=|on: bool| rules::set(|own| own.calls_ring = on)
            />
            <p class="hint">
                "Messages still count in quiet times. While Aulora is closed, the browser may show that there is something, without a sound."
            </p>
        </section>
    }
    .into_any()
}

fn workspace(shell: Shell) -> AnyView {
    let silences = Signal::derive(|| {
        let own = rules::choices().map(|choices| choices.dnd());
        let found = SILENCES.iter().find(|(.., dnd)| Some(*dnd) == own);
        found.map_or("", |found| found.0).to_owned()
    });
    let set_silences = |word: String| {
        if let Some((.., dnd)) = SILENCES.iter().find(|(id, ..)| *id == word) {
            rules::choose(Edit::Dnd(*dnd));
        }
    };
    let wanted = |no: fn(&aulora_client_notices::Choices) -> bool| {
        Signal::derive(move || rules::choices().is_some_and(|choices| !no(&choices)))
    };
    view! {
        <section aria-labelledby="notices-workspace">
            <h2 id="notices-workspace">"In this workspace, on all your devices"</h2>
            {place(shell, Scope::Workspace)}
            <Show when=|| rules::choices().is_some_and(|choices| choices.is_known())>
                <Toggle
                    label="Reviews that wait for me on GitHub"
                    checked=wanted(|choices| choices.no_reviews())
                    on_change=|on: bool| rules::choose(Edit::NoReviews(!on))
                />
                <Toggle
                    label="Services that have to be connected again"
                    checked=wanted(|choices| choices.no_connections())
                    on_change=|on: bool| rules::choose(Edit::NoConnections(!on))
                />
                <Choice
                    label="Do not disturb silences"
                    options=Signal::derive(|| options(&SILENCES))
                    value=silences
                    on_change=set_silences
                />
                <p class="hint">"Do not disturb itself is your status, in your profile."</p>
            </Show>
        </section>
    }
    .into_any()
}

/// Only those that differ from the workspace. The menu of each channel has the choices.
fn channels(shell: Shell) -> AnyView {
    let own = Memo::new(move |_| {
        let now = shell.live().server_time();
        let all = rules::channels().into_iter();
        let own = all.filter_map(|(id, title)| {
            let chosen = rules::chosen(&Scope::Channel(id.clone()))?;
            Some((id, title, summary(&chosen, now)?))
        });
        let mut own = own.collect::<Vec<_>>();
        own.sort_by_key(|(_, title, _)| title.to_lowercase());
        own
    });
    view! {
        <section aria-labelledby="notices-channels">
            <h2 id="notices-channels">"Channels and conversations"</h2>
            <p class="hint">"The menu of each one says how much you hear of it."</p>
            <ul role="list" class="rows">
                <For each=move || own.get() key=Clone::clone let(row)>
                    <li class="row">
                        <a href=Route::Channel(row.0).to_string()>{row.1}</a>
                        <span class="hint">{row.2}</span>
                    </li>
                </For>
            </ul>
        </section>
    }
    .into_any()
}

fn devices(shell: Shell) -> AnyView {
    let found = RwSignal::new(None::<Vec<PushDevice>>);
    let problem = RwSignal::new(None::<String>);
    // Each change asks again, and an answer to an older question comes too late.
    let round = StoredValue::new(0_u32);
    let load = move || {
        let next = |round: &mut u32| {
            *round += 1;
            *round
        };
        // A command can have its answer after this view is gone.
        let Some(own) = round.try_update_value(next) else {
            return;
        };
        spawn_local(async move {
            let answer = shell.http().ask(&Devices {}).await;
            if round.try_get_value() != Some(own) {
                return;
            }
            match answer {
                Ok(devices) => {
                    problem.set(None);
                    found.set(Some(devices));
                }
                Err(failure) => problem.set(Some(failure.message)),
            }
        });
    };
    Effect::new(move |_| {
        rules::changed();
        load();
    });
    let row = move |one: PushDevice| {
        let name = one.name.unwrap_or_else(|| "Unnamed device".into());
        let stop = format!("Stop waking {name}");
        let id = one.id;
        let remove = move |_| {
            if one.current {
                rules::turn_off(shell);
            } else {
                run(shell, RevokeDevice { device: id.clone() }, move |()| load());
            }
        };
        view! {
            <li class="row">
                <div>
                    <strong>{name}</strong>
                    <p class="hint">
                        {one.platform} " · last used " {moment(one.seen_at)}
                        {(!one.push).then_some(" · has to sign in again first")}
                    </p>
                </div>
                {one.current.then(|| view! { <span class="tag">"This one"</span> })}
                <button class="button" type="button" aria-label=stop on:click=remove>
                    "Remove"
                </button>
            </li>
        }
    };
    let none = move || found.with(|found| found.as_ref().is_some_and(Vec::is_empty));
    view! {
        <section aria-labelledby="notices-devices">
            <h2 id="notices-devices">"Devices that the server wakes"</h2>
            <p class="hint">"A device that is removed stays signed in."</p>
            <ul role="list" class="rows">
                {move || found.get().unwrap_or_default().into_iter().map(row).collect_view()}
            </ul>
            <Show when=none>
                <p>"None yet."</p>
            </Show>
            {failed(shell, move || problem.get(), load)}
        </section>
    }
    .into_any()
}
