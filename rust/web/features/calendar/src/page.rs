//! One view of the calendar: what is above the days.
use crate::{
    days::days,
    face::{FIRST, Face, Wish},
    has,
};
use aulora_api::{
    access::{Addon, Permission},
    calendar::Refresh,
};
use aulora_client_connections::{calendar::View, day::local, words::as_of};
use aulora_web_client::Section;
use aulora_web_connections::{links, offset};
use aulora_web_identity::run;
use aulora_web_meetings::plan;
use aulora_web_shell::{Part, Place, Route, Shell, piece};
use aulora_web_ui::{IconButton, Show, icon, icons};
use aulora_web_workspace::workspace;
use leptos::prelude::*;

/// `dialogs` is the part that draws [`dialogs`](crate::dialogs).
pub fn page(shell: Shell, place: Place, dialogs: Part) -> AnyView {
    let face = Face::new(shell, place);
    provide_context(face);
    // It stays once it is here. What someone wrote before needs it at once.
    let used = Memo::new(move |before: Option<&bool>| {
        let wanted = face.wish.with(Option::is_some);
        before == Some(&true) || wanted || !face.draft.text.with(String::is_empty)
    });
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
                <Show when=move || face.can_write()>
                    <button
                        class="button primary"
                        type="button"
                        aria-haspopup="dialog"
                        on:click=move |_| face.wants(Wish::New(None))
                    >
                        {icon(icons::PLUS)} "New event"
                    </button>
                </Show>
                <Show when=|| has(Addon::ScheduledCalls) && workspace().can(Permission::ScheduleCalls)>
                    <button
                        class="button"
                        type="button"
                        aria-haspopup="dialog"
                        on:click=move |_| plan(face.morning(), None)
                    >
                        "Plan a meeting"
                    </button>
                </Show>
                <Show when=move || face.is_connected()>
                    <button
                        class="button"
                        type="button"
                        aria-haspopup="dialog"
                        on:click=move |_| face.wants(Wish::Calendars)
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
                    {accounts("Connected accounts")}
                </div>
            </Show>
            <Show when=move || face.is_connected()>{standing(face)}</Show>
            <Show when=move || used.get()>{piece(shell, dialogs, "row")}</Show>
            {days(face)}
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

/// The page where someone connects an account, or allows more.
pub fn accounts(words: &'static str) -> AnyView {
    let to = Route::Settings(Section::new("connections")).to_string();
    view! {
        <a class="button" href=to>
            {words}
        </a>
    }
    .into_any()
}
