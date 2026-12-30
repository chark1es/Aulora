//! One meeting: when and where it is, who may come, its door, and what its hosts can
//! do about it.
use crate::{
    door::{door, waiting},
    guests, has,
    list::place as takes_place,
    model::{Book, Draft, book, on_change},
    time::{moment, zone},
};
use aulora_api::{
    Code, Id,
    access::{Addon, Permission},
    calendar::COPY_NOTICE,
    connections::{Access, Connections, Service, State},
    meetings::{
        CancelMeeting, CopyMeeting, GetMeeting, LockMeeting, Meeting, MeetingStatus, NoteOfMeeting,
    },
};
use aulora_client_connections::{
    day::MINUTE,
    meeting::{Door, NOTE_FOR_ALL, Note, is_over},
    words::length,
};
use aulora_web_identity::{act, run};
use aulora_web_shell::{Place, Route, failed};
use aulora_web_ui::{Confirm, Show, Toggle};
use aulora_web_workspace::workspace;
use leptos::{prelude::*, task::spawn_local};

pub fn page(place: Place, id: Id) -> AnyView {
    let book = book();
    let visible = place.visible;
    let id = StoredValue::new(id);
    // The stream has those that aren't over. The server knows the others.
    let other = RwSignal::new(None::<Meeting>);
    let refused = RwSignal::new(None::<String>);
    // The server couldn't say it now. It can in a moment.
    let unread = RwSignal::new(None::<String>);
    let live = move || id.with_value(|id| book.meeting(id));
    let meeting = Memo::new(move |was: Option<&Option<Meeting>>| {
        let known = live().or_else(|| other.get());
        // Until the server has answered, what was here stays.
        let was = || {
            let refused = refused.with(Option::is_some);
            was.cloned().flatten().filter(|_| !refused)
        };
        known.or_else(was)
    });
    let missing = Memo::new(move |_| {
        let known = book.read(|_| ()).is_some() || book.closed.with(Option::is_some);
        known && live().is_none()
    });
    let ask = move || {
        let question = GetMeeting {
            meeting: id.get_value(),
        };
        spawn_local(async move {
            let answer = book.shell.http().ask(&question).await;
            if unread.is_disposed() {
                return;
            }
            unread.set(None);
            match answer {
                Ok(found) => {
                    refused.set(None);
                    other.set(Some(found));
                }
                Err(failure) if matches!(failure.code, Code::Unavailable | Code::RateLimited) => {
                    unread.set(Some(failure.message));
                }
                Err(failure) => {
                    other.set(None);
                    refused.set(Some(failure.message));
                }
            }
        });
    };
    on_change(move || {
        // Also when it ends while someone looks at it.
        if missing.get() {
            ask();
        }
    });
    // After a new start of the page too.
    on_change(move || {
        let waits = id.with_value(|id| book.door(id));
        if visible.get() && matches!(waits, Some(Door::Waits { .. } | Door::Asked)) {
            book.wait_here(id.get_value());
        }
    });
    let title = Memo::new(move |_| {
        meeting.with(|meeting| {
            let title = meeting.as_ref().map(|meeting| meeting.title.clone());
            title.unwrap_or_else(|| "Meeting".into())
        })
    });
    on_change(move || {
        title.with(|_| ());
        if visible.get() {
            book.shell.retitle();
        }
    });
    let here = Memo::new(move |_| meeting.with(Option::is_some));
    view! {
        <div class="page">
            <p>
                <a href=Route::Meetings.to_string()>"All meetings"</a>
            </p>
            <h1>{move || title.get()}</h1>
            // Also over one that has just ended: what stands here is from before.
            {failed(book.shell, move || unread.get(), ask)}
            <Show
                when=move || here.get()
                fallback=move || {
                    let waits = move || unread.with(Option::is_none).then(|| "Loading…".to_owned());
                    view! {
                        <p role="status">{move || refused.get().or_else(waits)}</p>
                    }
                }
            >
                {about(book, id, meeting)}
            </Show>
        </div>
    }
    .into_any()
}

/// Who may come, by name. Tracks the names.
fn invited(meeting: &Meeting) -> String {
    if !meeting.invite_only {
        return "Everyone who can join the channel".into();
    }
    let people = meeting.people.iter().map(|id| workspace().name(id));
    let mut names: Vec<String> = people.collect();
    workspace().roles().with(|roles| {
        let held = roles.iter().filter(|role| meeting.roles.contains(&role.id));
        names.extend(held.map(|role| format!("everyone with the role {}", role.name)));
    });
    if names.is_empty() {
        "Only hosts and administrators".into()
    } else {
        names.join(", ")
    }
}

fn about(book: Book, id: StoredValue<Id>, meeting: Memo<Option<Meeting>>) -> AnyView {
    let read = move |what: fn(&Meeting) -> String| {
        meeting.with(|meeting| meeting.as_ref().map_or(String::new(), what))
    };
    let is = move |what: fn(&Meeting) -> bool| {
        meeting.with(|meeting| meeting.as_ref().is_some_and(what))
    };
    let when = move || {
        let now = book.now.get();
        meeting.with(|meeting| {
            let Some(meeting) = meeting else {
                return String::new();
            };
            let day = moment(meeting.starts_at, now);
            let long = meeting.duration_minutes;
            let long = long.map_or("open end".into(), |minutes| length(minutes * MINUTE));
            format!("{day} ({long})")
        })
    };
    let channel = move || {
        let channel = meeting.with(|meeting| meeting.as_ref()?.channel.clone());
        channel.map(|channel| Route::Channel(channel).to_string())
    };
    let over = Memo::new(move |_| {
        let now = book.now.get();
        meeting.with(|meeting| meeting.as_ref().is_none_or(|one| is_over(one, now)))
    });
    let hosts = Memo::new(move |_| is(|meeting| meeting.hosts) && !over.get());
    let invites = move || {
        !over.get() && has(Addon::GuestCalls) && workspace().can(Permission::CreateGuestLinks)
    };
    let in_the_stream = Memo::new(move |_| id.with_value(|id| book.meeting(id)).is_some());
    view! {
        <dl class="meeting-facts">
            <dt>"When"</dt>
            <dd>
                {when} " " <span class="hint">{zone().map(|zone| zone.replace('_', " "))}</span>
            </dd>
            <dt>"Where"</dt>
            <dd>
                <Show
                    when=move || channel().is_some()
                    fallback=move || view! { {move || read(takes_place)} }
                >
                    <a href=move || {
                        channel().unwrap_or_default()
                    }>{move || read(takes_place)}</a>
                </Show>
            </dd>
            <dt>"Invited"</dt>
            <dd>{move || read(invited)}</dd>
            <dt>"Planned by"</dt>
            <dd>{move || read(|meeting| workspace().name(&meeting.created_by))}</dd>
        </dl>
        <Show when=move || is(|meeting| !meeting.description.is_empty())>
            <p class="bio">{move || read(|meeting| meeting.description.clone())}</p>
        </Show>
        <div class="actions">
            <Show
                when=move || in_the_stream.get()
                fallback=move || {
                    view! {
                        <p class="hint">
                            {move || read(|meeting| {
                                let over = Door::Over.words(meeting, meeting.ends_at);
                                let cancelled = Door::Cancelled.words(meeting, meeting.ends_at);
                                let was = MeetingStatus::Cancelled;
                                if meeting.status == was { cancelled } else { over }
                            })}
                        </p>
                    }
                }
            >
                {door(book, id)}
            </Show>
        </div>
        <Show when=move || invites()>
            <p>
                <button
                    class="button"
                    type="button"
                    on:click=move |_| {
                        book.known.guests.set(Some(crate::Hosted::Meeting(id.get_value())));
                    }
                >
                    "Invite a guest"
                </button>
            </p>
        </Show>
        {note(book, id, meeting)}
        <Show when=move || !over.get()>{copy(book, id, meeting)}</Show>
        <Show when=move || hosts.get()>{host(book, id, meeting)}</Show>
        {guests::of_meeting(book, id)}
    }
    .into_any()
}

/// What people write about it together. It is a note like any other.
fn note(book: Book, id: StoredValue<Id>, meeting: Memo<Option<Meeting>>) -> AnyView {
    let way = Memo::new(move |_| {
        let may = |what| workspace().can(what);
        let sees = has(Addon::Notes) && may(Permission::ViewNotes);
        let makes = may(Permission::CreateNotes);
        meeting.with(|meeting| Note::of(meeting.as_ref()?, sees, makes))
    });
    let open = move |note: Id| book.shell.go(&Route::Note(note));
    let press = move |_| match way.get_untracked() {
        Some(Note::Open(note)) => open(note),
        Some(Note::Make) => {
            let meeting = id.get_value();
            run(book.shell, NoteOfMeeting { meeting }, open);
        }
        None => {}
    };
    view! {
        <Show when=move || way.with(Option::is_some)>
            <p>
                <button class="button" type="button" on:click=press>
                    {move || way.with(|way| way.as_ref().map(Note::words))}
                </button>
            </p>
            <Show when=move || way.with(|way| *way == Some(Note::Make))>
                <p class="hint">{NOTE_FOR_ALL}</p>
            </Show>
        </Show>
    }
    .into_any()
}

/// What only hosts can do.
fn host(book: Book, id: StoredValue<Id>, meeting: Memo<Option<Meeting>>) -> AnyView {
    let cancelling = RwSignal::new(false);
    let locked = Signal::derive(move || {
        meeting.with(|meeting| meeting.as_ref().is_some_and(|meeting| meeting.locked))
    });
    let lock = Callback::new(move |locked: bool| {
        let meeting = id.get_value();
        run(book.shell, LockMeeting { meeting, locked }, |()| {});
    });
    let cancel = Callback::new(move |()| {
        let meeting = id.get_value();
        run(book.shell, CancelMeeting { meeting }, |()| {});
    });
    view! {
        {waiting(book, id)}
        <Toggle label="Closed door: nobody new gets in without asking" checked=locked on_change=lock />
        <div class="actions">
            <button
                class="button"
                type="button"
                on:click=move |_| {
                    if let Some(meeting) = meeting.get_untracked() {
                        book.draft.set(Some(Draft::Change(Box::new(meeting))));
                    }
                }
            >
                "Change"
            </button>
            <button class="button danger" type="button" on:click=move |_| cancelling.set(true)>
                "Cancel the meeting"
            </button>
        </div>
        <Confirm
            open=cancelling
            title="Cancel this meeting?"
            text="If its call is running, it ends for everyone. A cancelled meeting can't be brought back."
            action="Cancel the meeting"
            on_yes=cancel
        />
    }
    .into_any()
}

/// A copy in the person's own calendar, for whoever has let Aulora change it.
fn copy(book: Book, id: StoredValue<Id>, meeting: Memo<Option<Meeting>>) -> AnyView {
    let ready = RwSignal::new(false);
    on_change(move || {
        if !has(Addon::Calendar) {
            ready.set(false);
            return;
        }
        spawn_local(async move {
            let Ok(all) = book.shell.http().ask(&Connections {}).await else {
                return;
            };
            ready.try_set(all.iter().any(|one| {
                one.service == Service::GoogleCalendar
                    && one.state == State::Active
                    && one.access == Some(Access::Write)
            }));
        });
    });
    let copied = Signal::derive(move || {
        meeting.with(|meeting| meeting.as_ref().is_some_and(|meeting| meeting.copied))
    });
    let change = Callback::new(move |on: bool| {
        let zone = on.then(|| zone().unwrap_or_else(|| "UTC".into()));
        let meeting = id.get_value();
        spawn_local(async move {
            let there = act(book.shell, &CopyMeeting { meeting, zone }).await;
            if there == Some(false) && on {
                book.shell
                    .tell("There is no calendar for it. Connect yours and allow changes.");
            }
        });
    });
    view! {
        <Show when=move || ready.get()>
            <Toggle label="In my Google Calendar" checked=copied on_change=change />
            <p class="hint">{COPY_NOTICE}</p>
        </Show>
    }
    .into_any()
}
