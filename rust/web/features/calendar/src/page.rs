//! One view of the calendar: what is above the days, and the dialogs.
use crate::{
    days::days,
    details::{accounts, details},
    face::{FIRST, Face},
    form::{Desk, dialog, kept},
};
use aulora_api::calendar::{Calendar, Refresh, Role, Select};
use aulora_client_connections::{calendar::View, day::local, words::as_of};
use aulora_web_connections::{links, offset};
use aulora_web_identity::run;
use aulora_web_shell::{Place, Shell};
use aulora_web_ui::{Dialog, For, IconButton, Show, Toggle, icon, icons};
use leptos::prelude::*;

pub fn page(shell: Shell, place: Place) -> AnyView {
    let face = Face::new(shell, place);
    let desk = Desk::new(face);
    let calendars = RwSignal::new(false);
    let title = move || face.view.get().title(face.on.get(), FIRST);
    let step = move |by: i32| {
        let to = face.view.get_untracked().step(face.on.get_untracked(), by);
        face.on.set(to);
    };
    let views = View::ALL.map(|view| {
        view! {
            <button
                class="button"
                type="button"
                aria-pressed=move || (face.view.get() == view).to_string()
                on:click=move |_| face.view.set(view)
            >
                {view.name()}
            </button>
        }
    });
    let unconnected = move || !face.is_connected() && links().all().is_some();
    view! {
        <div class="calendar">
            <header>
                <h1>"Calendar"</h1>
                <Show when=move || desk.can_write()>
                    <button
                        class="button primary"
                        type="button"
                        aria-haspopup="dialog"
                        on:click=move |_| desk.write(None)
                    >
                        {icon(icons::PLUS)} "New event"
                    </button>
                </Show>
                <Show when=move || face.is_connected()>
                    <button
                        class="button"
                        type="button"
                        aria-haspopup="dialog"
                        on:click=move |_| calendars.set(true)
                    >
                        "Calendars"
                    </button>
                </Show>
            </header>
            <div class="row">
                <p class="range" role="status">
                    {title}
                </p>
                <div class="actions">
                    <IconButton
                        icon=icons::LEFT
                        label="Previous"
                        on_click=Callback::new(move |()| step(-1))
                    />
                    <button
                        class="button"
                        type="button"
                        on:click=move |_| face.on.set(face.today.get_untracked())
                    >
                        "Today"
                    </button>
                    <IconButton
                        icon=icons::RIGHT
                        label="Next"
                        on_click=Callback::new(move |()| step(1))
                    />
                </div>
                <div class="actions" role="group" aria-label="Show">
                    {views.into_iter().collect_view()}
                </div>
            </div>
            <Show when=unconnected>
                <div class="row">
                    <p class="hint">
                        "Connect Google Calendar to see your events beside the meetings."
                    </p>
                    {accounts(face, "Connected accounts")}
                </div>
            </Show>
            <Show when=move || face.is_connected()>{standing(face)}</Show>
            {kept(desk)}
            {days(face, Callback::new(move |at| desk.write(Some(at))))}
            {details(face, desk)}
            {dialog(desk)}
            <Dialog open=calendars title="Calendars">
                {settings(face, calendars)}
            </Dialog>
        </div>
    }
    .into_any()
}

/// How old it is, and what is missing.
fn standing(face: Face) -> AnyView {
    let age = move || {
        if face.is_asking() && face.read_at().is_none() {
            return "Loading…".to_owned();
        }
        as_of(face.read_at(), face.now.get(), &offset)
    };
    let missing = move || {
        let range = face.range.get();
        let today = face.today.get();
        face.list(|list| {
            if list.more {
                let words = "There is more than fits here. Look at fewer days to see all of it.";
                return Some(words.to_owned());
            }
            let since = list.since.filter(|since| *since > range.0)?;
            let day = local(since, &offset).0.short(today);
            Some(format!("Events before {day} aren’t read from Google."))
        })
        .flatten()
    };
    let odd = move || {
        let odd = face.list(|list| list.events.iter().any(|event| event.incomplete));
        odd == Some(true)
    };
    view! {
        <div class="row">
            <p class="hint">{age}</p>
            <button
                class="button"
                type="button"
                on:click=move |_| {
                    let shell = face.shell;
                    // The stream says when there is something new.
                    run(shell, Refresh {}, move |()| shell.say("Asking Google…"));
                }
            >
                {icon(icons::REFRESH)} "Ask Google now"
            </button>
        </div>
        <p class="problem" role="alert">
            {move || face.problem.get()}
        </p>
        <Show when=move || missing().is_some()>
            <p class="hint">{missing}</p>
        </Show>
        <Show when=odd>
            <p class="hint">
                "Some repeating events have rules that Aulora doesn’t know, so other times are \
                 missing here."
            </p>
        </Show>
    }
    .into_any()
}

/// Which calendars are shown.
fn settings(face: Face, open: RwSignal<bool>) -> AnyView {
    let one = move |one: Calendar| {
        let id = one.id.clone();
        let own = one.id.clone();
        let find = move |read: fn(&Calendar) -> bool| {
            face.calendars.with(|all| {
                let mut all = all.iter().flatten();
                all.find(|one| one.id == own).is_some_and(read)
            })
        };
        let find = StoredValue::new(find);
        let on = Signal::derive(move || find.with_value(|find| find(|one| one.selected)));
        let new =
            move || find.with_value(|find| find(|one| one.selected && one.synced_at.is_none()));
        view! {
            <li>
                <Toggle
                    label=one.name.clone()
                    checked=on
                    on_change=Callback::new(move |selected: bool| {
                        let calendar = id.clone();
                        run(face.shell, Select { calendar, selected }, move |()| face.refresh());
                    })
                />
                {(one.role == Role::FreeBusy)
                    .then(|| {
                        view! {
                            <p class="hint">
                                "It only says when someone is busy, which Aulora can’t show yet."
                            </p>
                        }
                    })}
                <Show when=new>
                    <p class="hint">"It is being read from Google for the first time."</p>
                </Show>
            </li>
        }
    };
    let all = move || face.calendars.get().unwrap_or_default();
    view! {
        <ul role="list" class="stack" aria-label="Calendars">
            <For each=all key=|one| (one.id.clone(), one.name.clone()) let(calendar)>
                {one(calendar)}
            </For>
        </ul>
        <p on:click=move |_| open.set(false)>{accounts(face, "Connected accounts")}</p>
    }
    .into_any()
}
