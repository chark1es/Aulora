//! Every meeting that is still to come, by day, and those that are over.
use crate::{
    door::door,
    has,
    model::{Book, book},
    time::{date, moment, times},
};
use aulora_api::{
    Id,
    access::{Addon, Permission},
    meetings::{Meeting, MeetingStatus},
};
use aulora_client_connections::{day::Date, meeting::Past};
use aulora_web_shell::{Part, Route, Shell, piece};
use aulora_web_ui::{For, Show};
use aulora_web_workspace::workspace;
use leptos::{prelude::*, task::spawn_local};

/// Where a meeting takes place. Tracks it.
pub fn place(meeting: &Meeting) -> String {
    let Some(channel) = &meeting.channel else {
        return "A room of its own".into();
    };
    let found = workspace().channel(channel);
    found.map_or("A channel".into(), |channel| workspace().title(&channel))
}

pub fn list(shell: Shell, library: Part) -> AnyView {
    view! {
        <div class="page">
            <h1>"Meetings"</h1>
            <Show when=|| has(Addon::ScheduledCalls)>{planned(book())}</Show>
            <Show when=|| {
                has(Addon::Transcription) && workspace().can(Permission::ViewTranscripts)
            }>{piece(shell, library, "of-day")}</Show>
        </div>
    }
    .into_any()
}

fn planned(book: Book) -> AnyView {
    let days = Memo::new(move |_| {
        let now = book.now.get();
        let mut days: Vec<Date> = book
            .read(|planned| planned.next(now).map(|one| date(one.starts_at)).collect())
            .unwrap_or_default();
        days.dedup();
        days
    });
    let of_day = move |day: Date| {
        let now = book.now.get();
        book.read(|planned| {
            let there = planned.next(now).filter(|one| date(one.starts_at) == day);
            there.map(|one| one.id.clone()).collect::<Vec<Id>>()
        })
        .unwrap_or_default()
    };
    let loading = move || book.read(|_| ()).is_none() && book.closed.with(Option::is_none);
    let none = move || book.read(|_| ()).is_some() && days.with(Vec::is_empty);
    view! {
            <Show when=|| workspace().can(Permission::ScheduleCalls)>
                <p>
                    <button
                        class="button primary"
                        type="button"
                        on:click=move |_| crate::plan(None, None)
                    >
                        "Plan a meeting"
                    </button>
                </p>
            </Show>
            <p role="status">
                {move || {
                    if loading() {
                        "Loading…".to_owned()
                    } else if none() {
                        "Nothing is planned.".to_owned()
                    } else {
                        book.closed.get().unwrap_or_default()
                    }
                }}
            </p>
            <For each=move || days.get() key=|day| *day let(day)>
                <section class="of-day">
                    <h2>{move || day.near(date(book.now.get()))}</h2>
                    <ul role="list" class="rows">
                        <For each=move || of_day(day) key=Clone::clone let(id)>
                            {next(book, id)}
                        </For>
                    </ul>
                </section>
            </For>
            {past(book)}
    }
    .into_any()
}

fn next(book: Book, id: Id) -> AnyView {
    let link = Route::Meeting(id.clone()).to_string();
    let id = StoredValue::new(id);
    let read = move |what: fn(&Meeting) -> String| {
        let meeting = id.with_value(|id| book.meeting(id));
        meeting.as_ref().map_or(String::new(), what)
    };
    view! {
        <li class="row">
            <span class="meeting">
                <a href=link>{move || read(|meeting| meeting.title.clone())}</a>
                <span class="hint">
                    {move || read(|meeting| format!("{} · {}", times(meeting), place(meeting)))}
                </span>
            </span>
            <span class="answers">{door(book, id)}</span>
        </li>
    }
    .into_any()
}

/// Asks the server for them, a page at a time.
fn past(book: Book) -> AnyView {
    let shown = RwSignal::new(Past::default());
    let asked = RwSignal::new(false);
    let (busy, problem) = (RwSignal::new(false), RwSignal::new(None::<String>));
    let load = move || {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        let now = book.now.get_untracked();
        spawn_local(async move {
            let failed = loop {
                let question = shown.with_untracked(|shown| shown.question(now));
                let answer = book.shell.http().ask(&question).await;
                if shown.is_disposed() {
                    return;
                }
                match answer {
                    Err(failure) => break Some(failure.message),
                    Ok(page) => {
                        let again = shown.try_update(|shown| shown.take(page, now));
                        if again != Some(true) {
                            break None;
                        }
                    }
                }
            };
            busy.set(false);
            asked.set(true);
            problem.set(failed);
        });
    };
    let more = move || !asked.get() || problem.with(Option::is_some) || shown.with(Past::has_more);
    let row = move |one: Meeting| {
        let link = Route::Meeting(one.id.clone()).to_string();
        let cancelled = one.status == MeetingStatus::Cancelled;
        let at = one.starts_at;
        view! {
            <li class="row">
                <span class="meeting">
                    <a href=link>{one.title}</a>
                    <span class="hint">{move || moment(at, book.now.get())}</span>
                </span>
                <span class="hint">{if cancelled { "Cancelled" } else { "" }}</span>
            </li>
        }
    };
    let none = move || {
        asked.get() && shown.with(|shown| shown.all().is_empty()) && problem.with(Option::is_none)
    };
    view! {
        <section class="of-day">
            <h2>"Earlier"</h2>
            <Show when=none>
                <p>"There was none yet."</p>
            </Show>
            <ul role="list" class="rows" aria-label="Earlier meetings">
                <For each=move || shown.with(|shown| shown.all().to_vec()) key=|one: &Meeting| one.id.clone() children=row />
            </ul>
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
            <Show when=more>
                <button
                    class="button"
                    type="button"
                    disabled=move || busy.get()
                    on:click=move |_| load()
                >
                    {move || {
                        String::from(
                            if asked.get() { "Show more" } else { "Show earlier meetings" },
                        )
                    }}
                </button>
            </Show>
        </section>
    }
    .into_any()
}
