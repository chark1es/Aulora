//! The way into a meeting, and who stands at its door.
use crate::model::Book;
use aulora_api::{
    Id,
    meetings::{AdmitEarly, AdmitWaiting, DeclineWaiting, Meeting, Waiting, WaitingKind},
};
use aulora_client_connections::meeting::Door;
use aulora_web_calls::{is_joining, no_calls, present};
use aulora_web_identity::run;
use aulora_web_shell::Route;
use aulora_web_ui::{For, Show};
use aulora_web_workspace::workspace;
use leptos::prelude::*;

/// How things stand at the door, and the one button that does something about it.
pub fn door(book: Book, id: StoredValue<Id>) -> AnyView {
    let meeting = move || id.with_value(|id| book.meeting(id));
    let door = Memo::new(move |_| id.with_value(|id| book.door(id)));
    let inside = Memo::new(move |_| {
        let call = meeting().and_then(|meeting| meeting.call);
        call.filter(|call| present().as_ref() == Some(call))
    });
    let words = move || {
        let now = book.now.get();
        let words = door.get().zip(meeting());
        words.map_or(String::new(), |(door, meeting)| door.words(&meeting, now))
    };
    // Nobody can go in without calls, but everything else still works.
    let shut = move || no_calls().filter(|_| door.get() == Some(Door::Join));
    let button = move || door.get().and_then(Door::button).unwrap_or_default();
    let name = move || {
        let title = meeting().map_or(String::new(), |meeting| meeting.title);
        format!("{}: {title}", button())
    };
    let goes_in = move || door.get() == Some(Door::Join) && is_joining();
    view! {
        <p class="hint">{move || words()}</p>
        {move || {
            inside
                .get()
                .map(|call| {
                    view! {
                        <a class="button" href=Route::Call(call).to_string()>
                            "Back to the call"
                        </a>
                    }
                })
        }}
        <Show when=move || inside.with(Option::is_none) && shut().is_some()>
            <p class="hint">{move || shut().unwrap_or_default().to_owned()}</p>
        </Show>
        <Show when=move || {
            inside.with(Option::is_none) && shut().is_none() && !button().is_empty()
        }>
            <button
                class="button"
                class:primary=move || door.get() == Some(Door::Join)
                type="button"
                aria-label=name
                disabled=goes_in
                on:click=move |_| book.press(id.get_value())
            >
                {move || button().to_owned()}
            </button>
        </Show>
    }
    .into_any()
}

fn admit(book: Book, one: Waiting) {
    let Waiting { meeting, user, .. } = one;
    run(book.shell, AdmitWaiting { meeting, user }, |()| {});
}

/// Somebody at a door, with the answers that a host can give.
fn row(
    book: Book,
    one: Waiting,
    words: impl Fn(&str) -> String + Send + Sync + 'static,
) -> AnyView {
    let user = one.user.clone();
    let name = move || workspace().name(&user);
    let name = Signal::derive(name);
    let knocks = one.kind == WaitingKind::Knock;
    let one = StoredValue::new(one);
    view! {
        <li class="row">
            <span>{move || words(&name.get())}</span>
            <span class="answers">
                <button
                    class="button primary"
                    type="button"
                    aria-label=move || format!("Let in {}", name.get())
                    on:click=move |_| admit(book, one.get_value())
                >
                    "Let in"
                </button>
                {knocks
                    .then(|| {
                        view! {
                            <button
                                class="button"
                                type="button"
                                aria-label=move || format!("Turn away {}", name.get())
                                on:click=move |_| {
                                    let Waiting { meeting, user, .. } = one.get_value();
                                    run(book.shell, DeclineWaiting { meeting, user }, |()| {});
                                }
                            >
                                "Turn away"
                            </button>
                        }
                    })}
            </span>
        </li>
    }
    .into_any()
}

/// Who has knocked at any door that this person answers, above every view.
pub fn strip(book: Book) -> AnyView {
    let knocks = move || {
        let now = book.now.get();
        book.read(|planned| {
            let of = |meeting: &Meeting| {
                let waiting: Vec<Waiting> = planned.waiting(&meeting.id, now).cloned().collect();
                waiting
            };
            let all = planned.next(now).flat_map(of);
            all.filter(|one| one.kind == WaitingKind::Knock)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
    };
    let there = Memo::new(move |_| !knocks().is_empty());
    view! {
        <div role="status">
            <Show when=move || there.get()>
                <ul role="list" class="rows at-the-door" aria-label="At the door">
                    <For
                        each=knocks
                        key=|one| (one.meeting.clone(), one.user.clone(), one.requested_at)
                        let(one)
                    >
                        {
                            let meeting = one.meeting.clone();
                            row(
                                book,
                                one,
                                move |name| {
                                    let title = book
                                        .meeting(&meeting)
                                        .map_or(String::new(), |meeting| meeting.title);
                                    format!("{name} asks to join {title}.")
                                },
                            )
                        }
                    </For>
                </ul>
            </Show>
        </div>
    }
    .into_any()
}

/// Everybody at one door, on the page of the meeting. Only hosts see anyone.
pub fn waiting(book: Book, id: StoredValue<Id>) -> AnyView {
    let there = move || {
        let now = book.now.get();
        let there = |id: &Id| -> Option<Vec<Waiting>> {
            book.read(|planned| planned.waiting(id, now).cloned().collect())
        };
        id.with_value(there).unwrap_or_default()
    };
    let some = Memo::new(move |_| !there().is_empty());
    let early = Memo::new(move |_| {
        let early = |one: &Waiting| one.kind == WaitingKind::Early;
        there().iter().any(early)
    });
    view! {
        <Show when=move || some.get()>
            <h2>"At the door"</h2>
            <ul role="list" class="rows" aria-label="Waiting">
                <For each=there key=|one| (one.user.clone(), one.requested_at) let(one)>
                    {
                        let early = one.kind == WaitingKind::Early;
                        row(
                            book,
                            one,
                            move |name| {
                                if early {
                                    format!("{name} waits for it to open.")
                                } else {
                                    format!("{name} asks to join.")
                                }
                            },
                        )
                    }
                </For>
            </ul>
        </Show>
        <Show when=move || early.get()>
            <button
                class="button"
                type="button"
                on:click=move |_| {
                    let meeting = id.get_value();
                    run(book.shell, AdmitEarly { meeting }, |_| {});
                }
            >
                "Let in everyone who is early"
            </button>
        </Show>
    }
    .into_any()
}
