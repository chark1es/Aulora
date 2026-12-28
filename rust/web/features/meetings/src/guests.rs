//! Guests: the links that bring them, who waits to be let in, and who is there.
use crate::{
    Hosted, has,
    model::{Book, on_change},
    time::moment,
};
use aulora_api::{
    Id,
    access::Addon,
    guests::{
        AdmitGuest, CreateGuestLink, DEFAULT_USES, DenyGuest, GuestLink, GuestLinks, LobbyGuest,
        RemoveGuest, RevokeGuestLink,
    },
};
use aulora_client_calls::invite::{
    Lobbies, Stand, address, code, is_too_short, lifetimes, stand, uses, waiting,
};
use aulora_web_calls::present;
use aulora_web_identity::run;
use aulora_web_ui::{Choice, Dialog, For, Show, TextField};
use aulora_web_workspace::copy;
use leptos::{prelude::*, task::spawn_local};

fn random() -> [u8; 32] {
    let mut random = [0; 32];
    let crypto = window().crypto().expect("a browser of our time");
    crypto
        .get_random_values_with_u8_array(&mut random)
        .expect("32 bytes");
    random
}

/// Reads the guests of a call that this person answers for. Tracks them.
fn read(
    book: Book,
    call: Option<Id>,
    list: fn(&Lobbies, &Id, i64) -> Vec<LobbyGuest>,
) -> Vec<LobbyGuest> {
    let now = book.now.get();
    let Some(call) = call else { return vec![] };
    book.lobbies.with(|lobbies| list(lobbies, &call, now))
}

fn pending(book: Book, call: Option<Id>) -> Vec<LobbyGuest> {
    read(book, call, |lobbies, call, now| {
        lobbies.pending(call, now).cloned().collect()
    })
}

fn admitted(book: Book, call: Option<Id>) -> Vec<LobbyGuest> {
    read(book, call, |lobbies, call, now| {
        lobbies.admitted(call, now).cloned().collect()
    })
}

/// What a guest wrote about themselves.
fn who(guest: &LobbyGuest) -> String {
    match &guest.affiliation {
        Some(affiliation) => format!("{} ({affiliation})", guest.name),
        None => guest.name.clone(),
    }
}

fn asks(book: Book, guest: LobbyGuest) -> AnyView {
    let name = who(&guest);
    let id = StoredValue::new(guest.guest);
    view! {
        <li class="row">
            <span>{name.clone()}</span>
            <span class="answers">
                <button
                    class="button primary"
                    type="button"
                    aria-label=format!("Let in {name}")
                    on:click=move |_| {
                        run(book.shell, AdmitGuest { guest: id.get_value() }, |()| {});
                    }
                >
                    "Let in"
                </button>
                <button
                    class="button"
                    type="button"
                    aria-label=format!("Turn away {name}")
                    on:click=move |_| {
                        run(book.shell, DenyGuest { guest: id.get_value() }, |()| {});
                    }
                >
                    "Turn away"
                </button>
            </span>
        </li>
    }
    .into_any()
}

/// Who waits, with the answers. The number is said, and the list is there for whoever
/// goes on to it.
fn lobby(book: Book, call: Signal<Option<Id>>) -> AnyView {
    let guests = move || pending(book, call.get());
    let count = Memo::new(move |_| guests().len());
    view! {
        <div role="status">
            <Show when=move || { count.get() > 0 }>
                <p>{move || waiting(count.get())}</p>
            </Show>
        </div>
        <Show when=move || { count.get() > 0 }>
            <ul role="list" class="rows" aria-label="Guests who wait">
                <For each=guests key=|guest| guest.guest.clone() let(guest)>
                    {asks(book, guest)}
                </For>
            </ul>
            <p class="hint">"Guests type these names themselves. Nobody has checked them."</p>
        </Show>
    }
    .into_any()
}

/// Above every view, for the call that this person is in.
pub fn strip(book: Book) -> AnyView {
    let call = Signal::derive(present);
    let some = Memo::new(move |_| !pending(book, call.get()).is_empty());
    view! {
        <section class="guests-wait" aria-label="Guests" hidden=move || !some.get()>
            {lobby(book, call)}
        </section>
    }
    .into_any()
}

/// On the page of a meeting, for whoever answers for its guests without being in its
/// call.
pub fn of_meeting(book: Book, id: StoredValue<Id>) -> AnyView {
    let call = Memo::new(move |_| {
        let meeting = id.with_value(|id| book.meeting(id));
        let call = meeting.and_then(|meeting| meeting.call);
        call.filter(|call| has(Addon::GuestCalls) && present().as_ref() != Some(call))
    });
    on_change(move || {
        if let Some(call) = call.get() {
            book.ask_for_guests(call);
        }
    });
    lobby(book, call.into())
}

/// The links for a call or a meeting, and the guests who are in it.
pub fn dialog(book: Book) -> AnyView {
    let open = RwSignal::new(false);
    let shown = book.known.guests;
    on_change(move || open.set(shown.with(Option::is_some)));
    on_change(move || {
        // Closed by Escape or its own button.
        if !open.get() && shown.with_untracked(Option::is_some) {
            shown.set(None);
        }
    });
    view! {
        <Dialog open title="Guests">
            {shown.get_untracked().map(|hosted| links(book, hosted))}
        </Dialog>
    }
    .into_any()
}

fn links(book: Book, hosted: Hosted) -> AnyView {
    let hosted = StoredValue::new(hosted);
    let call = Signal::derive(move || {
        hosted.with_value(|hosted| match hosted {
            Hosted::Meeting(id) => book.meeting(id)?.call,
            Hosted::Channel { call, .. } => Some(call.clone()),
        })
    });
    let all = RwSignal::new(Vec::<GuestLink>::new());
    let load = move || {
        let question = hosted.with_value(|hosted| match hosted {
            Hosted::Meeting(id) => GuestLinks {
                call: None,
                meeting: Some(id.clone()),
            },
            Hosted::Channel { call, .. } => GuestLinks {
                call: Some(call.clone()),
                meeting: None,
            },
        });
        spawn_local(async move {
            // Whoever doesn't answer for the guests of a call may still make a link,
            // and answers for them from then on.
            if let Ok(found) = book.shell.http().ask(&question).await {
                all.try_set(found);
            }
        });
    };
    load();
    let guests = move || admitted(book, call.get());
    let there = Memo::new(move |_| !guests().is_empty());
    let linked = move || all.with(|all| !all.is_empty());
    let made = Callback::new(move |()| {
        load();
        if let Some(call) = call.get_untracked() {
            book.ask_for_guests(call);
        }
    });
    view! {
        <p>
            "Whoever has a link can ask to join without an account. Someone in the call lets them in."
        </p>
        {new_link(book, hosted, made)}
        <Show when=linked>
            <h3>"Links"</h3>
            <ul role="list" class="rows" aria-label="Links">
                <For
                    each=move || all.get()
                    key=|link| (link.id.clone(), link.revoked, link.uses)
                    let(link)
                >
                    {one_link(book, link, load)}
                </For>
            </ul>
            <p class="hint">"Guests who are in the call stay when their link is revoked."</p>
        </Show>
        <Show when=move || there.get()>
            <h3>"In the call"</h3>
            <ul role="list" class="rows" aria-label="Guests in the call">
                <For each=guests key=|guest| guest.guest.clone() let(guest)>
                    {
                        let name = who(&guest);
                        let id = StoredValue::new(guest.guest);
                        view! {
                            <li class="row">
                                <span>{name.clone()}</span>
                                <button
                                    class="button danger"
                                    type="button"
                                    aria-label=format!("Remove {name}")
                                    on:click=move |_| {
                                        let guest = id.get_value();
                                        run(book.shell, RemoveGuest { guest }, |()| {});
                                    }
                                >
                                    "Remove"
                                </button>
                            </li>
                        }
                    }
                </For>
            </ul>
        </Show>
    }
    .into_any()
}

fn one_link(
    book: Book,
    link: GuestLink,
    load: impl Fn() + Copy + Send + Sync + 'static,
) -> AnyView {
    let link = StoredValue::new(link);
    let stands = Memo::new(move |_| {
        let now = book.now.get();
        link.with_value(|link| stand(link, now))
    });
    let words = move || {
        let now = book.now.get();
        link.with_value(|link| {
            let used = format!("{} of {} let in", link.uses, link.max_uses);
            let until = moment(link.expires_at, now);
            match stands.get() {
                Stand::Works => format!("{used}, works until {until}"),
                other => format!("{}, {used}", other.word()),
            }
        })
    };
    let label = link.with_value(|link| link.label.clone());
    let label = label.unwrap_or_else(|| "Without a name".into());
    let about = format!("Revoke the link: {label}");
    let revoke = move |_| {
        let link = link.with_value(|link| link.id.clone());
        run(book.shell, RevokeGuestLink { link }, move |()| load());
    };
    view! {
        <li class="row">
            <span class="meeting">
                <span>{label}</span>
                <span class="hint">{words}</span>
            </span>
            <Show when=move || stands.get() == Stand::Works>
                <button class="button" type="button" aria-label=about.clone() on:click=revoke>
                    "Revoke"
                </button>
            </Show>
        </li>
    }
    .into_any()
}

/// Makes a link and shows it once. Only this page ever had the code.
fn new_link(book: Book, hosted: StoredValue<Hosted>, made: Callback<()>) -> AnyView {
    let now = book.shell.live().server_time();
    let meeting = untrack(|| {
        hosted.with_value(|hosted| match hosted {
            Hosted::Meeting(id) => book.meeting(id),
            Hosted::Channel { .. } => None,
        })
    });
    let choices = lifetimes(meeting.as_ref(), now);
    let life = RwSignal::new(choices[0].0);
    let options = Signal::derive(move || {
        let all = choices.iter();
        all.map(|(life, words)| (life.to_string(), (*words).to_owned()))
            .collect::<Vec<_>>()
    });
    let short = move || {
        let life = life.get();
        meeting
            .as_ref()
            .is_some_and(|meeting| is_too_short(meeting, now, life))
    };
    let label = RwSignal::new(String::new());
    let count = RwSignal::new(DEFAULT_USES.to_string());
    let link = RwSignal::new(None::<String>);
    let (busy, problem) = (RwSignal::new(false), RwSignal::new(None::<String>));
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if busy.get_untracked() {
            return;
        }
        let max_uses = match uses(&count.get_untracked()) {
            Ok(max_uses) => max_uses,
            Err(message) => return problem.set(Some(message.into())),
        };
        let (channel, meeting) = hosted.with_value(|hosted| match hosted {
            Hosted::Meeting(id) => (None, Some(id.clone())),
            Hosted::Channel { channel, .. } => (Some(channel.clone()), None),
        });
        let code = code(random());
        let label = label.get_untracked().trim().to_owned();
        let command = CreateGuestLink {
            code: code.clone(),
            channel,
            meeting,
            label: (!label.is_empty()).then_some(label),
            life_ms: Some(life.get_untracked()),
            max_uses: Some(max_uses),
        };
        problem.set(None);
        busy.set(true);
        let live = book.shell.live();
        spawn_local(async move {
            let done = live.run(&command).await;
            busy.try_set(false);
            match done {
                Ok(_) => {
                    let origin = window().location().origin().unwrap_or_default();
                    link.try_set(Some(address(&origin, &code)));
                    made.run(());
                }
                Err(failure) => {
                    problem.try_set(Some(failure.message));
                }
            }
        });
    };
    view! {
        <form on:submit=submit>
            <Choice
                label="The link works for"
                options
                value=Signal::derive(move || life.get().to_string())
                on_change=Callback::new(move |now: String| {
                    if let Ok(now) = now.parse() {
                        life.set(now);
                    }
                })
            />
            <Show when=short>
                <p class="hint" role="status">
                    "It stops working before the meeting opens."
                </p>
            </Show>
            <TextField label="How many guests it lets in" kind="number" value=count />
            <TextField
                label="Name of the link (optional)"
                value=label
                required=false
                hint="Only members see it."
            />
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
            <button class="button primary" type="submit" disabled=move || busy.get()>
                "Make a link"
            </button>
        </form>
        <div role="status">
            {move || {
                link.get()
                    .map(|address| {
                        let own = address.clone();
                        view! {
                            <p>"Copy it now. It isn't shown again."</p>
                            <p>
                                <code>{address}</code>
                            </p>
                            <button
                                class="button"
                                type="button"
                                on:click=move |_| copy(book.shell, own.clone())
                            >
                                "Copy the link"
                            </button>
                        }
                    })
            }}
        </div>
    }
    .into_any()
}
