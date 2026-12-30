//! Everything about one entry, and what someone can do with it.
use crate::{
    face::Face,
    form::{Desk, reaches},
    page::accounts,
};
use aulora_api::{
    calendar::{Answer, Event, MAIL_NOTICE, Reach},
    meetings::Meeting,
};
use aulora_client_connections::{
    calendar::{Asked, CHANGED, Change, Entry, Key, Span},
    invite::{self, Invite},
    words::length,
};
use aulora_web_client::page_of;
use aulora_web_connections::offset;
use aulora_web_shell::Route;
use aulora_web_ui::{Dialog, Show, TextField, Toggle, once_drawn};
use leptos::{html, prelude::*};

/// Which entry they are about, and whether they are open.
#[derive(Clone, Copy)]
pub struct About {
    pub chosen: RwSignal<Option<Key>>,
    pub open: RwSignal<bool>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Doing {
    Look,
    Delete,
    Reply(Answer),
}

/// What someone does with the entry. It outlives a change of the entry, so that a note isn't
/// lost while someone writes it.
#[derive(Clone, Copy)]
struct Own {
    doing: RwSignal<Doing>,
    reach: RwSignal<Reach>,
    note: RwSignal<String>,
    notify: RwSignal<bool>,
    /// The note is too long.
    problem: RwSignal<bool>,
    /// The state of the event that the question before deleting is about.
    asked: RwSignal<Option<Asked>>,
    /// It was another one before somebody had said yes.
    changed: RwSignal<bool>,
}

pub fn details(face: Face, desk: Desk, about: About) -> AnyView {
    let found = Memo::new(move |_| {
        let key = about.chosen.get()?;
        face.entries
            .with(|all| all.iter().find(|entry| entry.key == key).cloned())
    });
    let own = Own {
        doing: RwSignal::new(Doing::Look),
        reach: RwSignal::new(Reach::One),
        note: RwSignal::new(String::new()),
        notify: RwSignal::new(false),
        problem: RwSignal::new(false),
        asked: RwSignal::new(None),
        changed: RwSignal::new(false),
    };
    Effect::new(move |_| {
        about.chosen.with(|_| ());
        if about.open.get() {
            own.doing.set(Doing::Look);
            own.changed.set(false);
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
                Some(entry) => entry_of(face, desk, &entry, own, about.open),
                None => {
                    view! { <p>"This isn’t in the calendar on these days any more."</p> }.into_any()
                }
            }}
        </Dialog>
    }
    .into_any()
}

fn entry_of(face: Face, desk: Desk, entry: &Entry, own: Own, open: RwSignal<bool>) -> AnyView {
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
            let words = invite::guest(guest);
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
        (None, Some(event)) => of_event(face, desk, event, own, open),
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

fn of_event(face: Face, desk: Desk, event: Event, own: Own, open: RwSignal<bool>) -> AnyView {
    let change = Change::of(&event, face.access());
    let asked = Invite::of(&event, face.access());
    let said = invite::own(&event).map(|own| own.answer);
    let there = event.url.clone().and_then(page_of);
    let others = invite::has_guests(&event);
    let asked_now = Asked::of(&event);
    let is_other = own
        .asked
        .with_untracked(|asked| asked.as_ref() != Some(&asked_now));
    if own.doing.get_untracked() == Doing::Delete && is_other {
        // A yes is only about the event that was in the question.
        own.doing.set(Doing::Look);
        own.changed.set(true);
    }
    let event = StoredValue::new(event);
    let edit = move |_| {
        open.set(false);
        event.with_value(|event| desk.change(event));
    };
    let delete = move |notify: bool| {
        open.set(false);
        event.with_value(|event| desk.delete(event, own.reach.get_untracked(), notify));
    };
    // The button that was pressed goes, so the focus needs another place.
    let frame = NodeRef::<html::Div>::new();
    let turn = move |doing: Doing| {
        own.doing.set(doing);
        own.problem.set(false);
        own.changed.set(false);
        once_drawn(move || {
            if let Some(frame) = frame.try_get_untracked().flatten() {
                let _ = frame.focus();
            }
        });
    };
    let answer = move |answer: Answer| {
        if !matches!(own.doing.get_untracked(), Doing::Reply(_)) {
            own.note.set(event.with_value(|event| desk.note(event)));
            own.reach.set(Reach::One);
            own.notify.set(false);
            return turn(Doing::Reply(answer));
        }
        own.doing.set(Doing::Reply(answer));
    };
    // Whoever closes this, or the page, finds the note again.
    Effect::new(move |_| {
        let note = own.note.get();
        if matches!(own.doing.get_untracked(), Doing::Reply(_)) {
            event.with_value(|event| desk.noted(event, &note));
        }
    });
    let send = move |submit: leptos::ev::SubmitEvent| {
        submit.prevent_default();
        let Doing::Reply(answer) = own.doing.get_untracked() else {
            return;
        };
        let (reach, notify) = (own.reach.get_untracked(), own.notify.get_untracked());
        let sent = event.with_value(|event| {
            own.note
                .with_untracked(|note| desk.respond(event, answer, reach, note, notify))
        });
        own.problem.set(!sent);
        if sent {
            open.set(false);
        }
    };
    // The answers stay where they are, whatever else is done.
    let chosen = Memo::new(move |_| match own.doing.get() {
        Doing::Reply(answer) => Some(answer),
        _ => said,
    });
    let answers = move || {
        let buttons = invite::ANSWERS.map(|(one, words)| {
            view! {
                <button
                    class="button"
                    type="button"
                    aria-pressed=move || (chosen.get() == Some(one)).to_string()
                    on:click=move |_| answer(one)
                >
                    {words}
                </button>
            }
        });
        view! {
            <section class="stack">
                <h3>"Do you come?"</h3>
                {if asked == Invite::Yes {
                    view! { <div class="actions">{buttons}</div> }.into_any()
                } else {
                    view! {
                        <p class="hint">"Allow changes first to answer here."</p>
                        {(change != Change::Allow)
                            .then(|| {
                                view! {
                                    <span on:click=move |_| open.set(false)>
                                        {accounts("Allow changes")}
                                    </span>
                                }
                            })}
                    }
                        .into_any()
                }}
            </section>
        }
    };
    let choice = move |all: Vec<Reach>| {
        reaches(
            &all,
            move || own.reach.get(),
            move |reach| own.reach.set(reach),
        )
    };
    let replying = move || {
        let all = event.with_value(|event| invite::answerable(event).to_vec());
        view! {
            <form class="stack" on:submit=send>
                {choice(all)}
                <TextField label="Note for everyone, optional" value=own.note required=false />
                <Toggle
                    label=invite::TELL_ORGANIZER
                    checked=own.notify
                    on_change=Callback::new(move |on: bool| own.notify.set(on))
                />
                <Show when=move || !own.notify.get()>
                    <p class="hint">{MAIL_NOTICE}</p>
                </Show>
                <p class="problem" role="alert">
                    {move || own.problem.get().then_some(invite::NOTE_TOO_LONG)}
                </p>
                <div class="actions">
                    <button class="button primary" type="submit">
                        "Send the answer"
                    </button>
                    <button class="button" type="button" on:click=move |_| turn(Doing::Look)>
                        "Cancel"
                    </button>
                </div>
            </form>
        }
        .into_any()
    };
    let question = move || {
        let all = event.with_value(|event| event.reaches.clone());
        let is_series = !all.is_empty();
        view! {
            {choice(all)}
            <p role="alert">
                {move || {
                    let reach = own.reach.get();
                    invite::delete(is_series.then_some(reach))
                }}
            </p>
            <Show when=move || others>
                <p class="hint">{MAIL_NOTICE}</p>
            </Show>
            <div class="actions">
                <Show when=move || others>
                    <button class="button danger" type="button" on:click=move |_| delete(true)>
                        "Delete and tell the guests"
                    </button>
                </Show>
                <button class="button danger" type="button" on:click=move |_| delete(false)>
                    {if others { "Delete without a mail" } else { "Delete it" }}
                </button>
                <button class="button" type="button" on:click=move |_| turn(Doing::Look)>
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
                    <button
                        class="button"
                        type="button"
                        on:click=move |_| {
                            own.reach.set(Reach::One);
                            own.asked.set(Some(event.with_value(Asked::of)));
                            turn(Doing::Delete);
                        }
                    >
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
    // Another answer must not draw the note again.
    let shown = Memo::new(move |_| match own.doing.get() {
        Doing::Look => 0,
        Doing::Delete => 1,
        Doing::Reply(_) => 2,
    });
    view! {
        {(asked != Invite::No).then(answers)}
        {change.why_not().map(|why| view! { <p class="hint">{why}</p> })}
        {move || {
            let changed = own.changed.get();
            changed.then(|| view! { <p class="problem" role="alert">{CHANGED}</p> })
        }}
        <div class="stack" tabindex="-1" node_ref=frame>
            {move || match shown.get() {
                0 => usual(),
                1 => question(),
                _ => replying(),
            }}
        </div>
    }
    .into_any()
}
