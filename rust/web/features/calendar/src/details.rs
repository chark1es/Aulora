//! Everything about one entry, and what someone can do with it.
use crate::{face::Face, form::Desk, page::accounts};
use aulora_api::{calendar::Event, meetings::Meeting};
use aulora_client_connections::{
    calendar::{Change, Entry, Key, Span, answer},
    words::length,
};
use aulora_web_connections::offset;
use aulora_web_shell::Route;
use aulora_web_ui::{Dialog, Show, once_drawn};
use leptos::{html, prelude::*};

/// Which entry they are about, and whether they are open.
#[derive(Clone, Copy)]
pub struct About {
    pub chosen: RwSignal<Option<Key>>,
    pub open: RwSignal<bool>,
}

pub fn details(face: Face, desk: Desk, about: About) -> AnyView {
    let found = Memo::new(move |_| {
        let key = about.chosen.get()?;
        face.entries
            .with(|all| all.iter().find(|entry| entry.key == key).cloned())
    });
    let asks = RwSignal::new(false);
    Effect::new(move |_| {
        about.chosen.track();
        if about.open.get() {
            asks.set(false);
        }
    });
    let title = Signal::derive(move || {
        found.with(|entry| {
            let title = entry.as_ref().map(|entry| entry.title.clone());
            title.unwrap_or_else(|| "It is gone".into())
        })
    });
    view! {
        <Dialog open=about.open title>
            {move || match found.get() {
                Some(entry) => entry_of(face, desk, &entry, asks, about.open),
                None => {
                    view! { <p>"This isn’t in the calendar on these days any more."</p> }.into_any()
                }
            }}
        </Dialog>
    }
    .into_any()
}

fn entry_of(
    face: Face,
    desk: Desk,
    entry: &Entry,
    asks: RwSignal<bool>,
    open: RwSignal<bool>,
) -> AnyView {
    let event = entry.event.clone().filter(|_| entry.meeting.is_none());
    let mut about = vec![entry.span.words(face.today.get(), &offset)];
    if let Span::Time(from, to) = entry.span {
        about.push(length(to - from));
    }
    if let Some(event) = &event {
        let name = face.calendars.with(|all| {
            let mut all = all.iter().flatten();
            let own = all.find(|one| one.id == event.calendar);
            own.map(|one| one.name.clone())
        });
        about.extend(name);
        about.extend(event.location.clone());
    }
    let text = match (&entry.meeting, &event) {
        (Some(meeting), _) => Some(meeting.description.clone()),
        (None, Some(event)) => event.description.clone(),
        (None, None) => None,
    };
    let text = text.filter(|text| !text.trim().is_empty());
    let guests = event.as_ref().map(|event| {
        let guests = event.guests.iter().map(|guest| {
            let name = guest.name.as_ref().unwrap_or(&guest.email);
            let organizer = if guest.organizer { ", organizer" } else { "" };
            let words = format!("{name}{organizer}: {}", answer(guest.answer));
            view! { <li>{words}</li> }
        });
        guests.collect::<Vec<_>>()
    });
    let guests = guests.filter(|guests| !guests.is_empty()).map(|guests| {
        view! {
            <section class="stack">
                <h3>"Guests"</h3>
                <ul role="list" aria-label="Guests">
                    {guests}
                </ul>
            </section>
        }
    });
    let actions = match (&entry.meeting, event) {
        (Some(meeting), _) => of_meeting(face, meeting, open),
        (None, Some(event)) => of_event(face, desk, event, asks, open),
        (None, None) => ().into_any(),
    };
    view! {
        <div class="stack">
            {about.into_iter().map(|words| view! { <p>{words}</p> }).collect_view()}
        </div>
        {text.map(|text| view! { <p class="bio">{text}</p> })}
        {guests}
        {actions}
    }
    .into_any()
}

fn of_meeting(face: Face, meeting: &Meeting, open: RwSignal<bool>) -> AnyView {
    let own = meeting.clone();
    // It changes with the time, and the rest has to stay for whoever is at the link.
    let door = move || face.door(&own).map(|words| view! { <p>{words}</p> });
    view! {
        {door}
        <div class="actions">
            <a
                class="button primary"
                href=Route::Meeting(meeting.id.clone()).to_string()
                on:click=move |_| open.set(false)
            >
                "Open the meeting"
            </a>
        </div>
    }
    .into_any()
}

fn of_event(
    face: Face,
    desk: Desk,
    event: Event,
    asks: RwSignal<bool>,
    open: RwSignal<bool>,
) -> AnyView {
    let change = Change::of(&event, face.access());
    let there = event.url.clone().filter(|url| url.starts_with("https://"));
    let others = event.guests.iter().any(|guest| !guest.own);
    let event = StoredValue::new(event);
    let edit = move |_| {
        open.set(false);
        event.with_value(|event| desk.change(event));
    };
    let delete = move |notify: bool| {
        open.set(false);
        event.with_value(|event| desk.delete(event, notify));
    };
    // The button that was pressed goes, so the focus needs another place.
    let frame = NodeRef::<html::Div>::new();
    let turn = move |on: bool| {
        asks.set(on);
        once_drawn(move || {
            if let Some(frame) = frame.try_get_untracked().flatten() {
                let _ = frame.focus();
            }
        });
    };
    let question = move || {
        view! {
            <p role="alert">"Delete this event from Google Calendar?"</p>
            <div class="actions">
                <Show when=move || others>
                    <button class="button danger" type="button" on:click=move |_| delete(true)>
                        "Delete and tell the guests"
                    </button>
                </Show>
                <button class="button danger" type="button" on:click=move |_| delete(false)>
                    {if others { "Delete without a mail" } else { "Delete it" }}
                </button>
                <button class="button" type="button" on:click=move |_| turn(false)>
                    "Keep it"
                </button>
            </div>
        }
        .into_any()
    };
    let usual = move || {
        let there = there.clone().map(|url| {
            view! {
                <a class="button" href=url target="_blank" rel="noreferrer">
                    "Open in Google Calendar"
                </a>
            }
        });
        view! {
            <div class="actions">
                <Show when=move || change == Change::Yes>
                    <button class="button primary" type="button" on:click=edit>
                        "Change"
                    </button>
                    <button class="button" type="button" on:click=move |_| turn(true)>
                        "Delete"
                    </button>
                </Show>
                {(change == Change::Allow)
                    .then(|| {
                        view! {
                            <span on:click=move |_| open.set(false)>
                                {accounts("Allow changes")}
                            </span>
                        }
                    })}
                {there}
            </div>
        }
        .into_any()
    };
    view! {
        {change.why_not().map(|why| view! { <p class="hint">{why}</p> })}
        <div class="stack" tabindex="-1" node_ref=frame>
            {move || if asks.get() { question() } else { usual() }}
        </div>
    }
    .into_any()
}
