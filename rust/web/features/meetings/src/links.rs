//! The links that bring guests, and the guests who are in a call. It is a part of its own,
//! for whoever opens it.
use crate::{
    Hosted,
    guests::{read, who},
    model::Book,
    time::moment,
};
use aulora_api::{
    Id,
    guests::{
        CreateGuestLink, DEFAULT_USES, GuestLink, GuestLinks, LobbyGuest, RemoveGuest,
        RevokeGuestLink,
    },
};
use aulora_client_calls::invite::{
    Stand, address, code, is_too_short, is_worth_copying, lifetimes, stand, uses,
};
use aulora_web_identity::run;
use aulora_web_ui::{Choice, For, Show, TextField};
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

fn admitted(book: Book, call: Option<Id>) -> Vec<LobbyGuest> {
    read(book, call, |lobbies, call, now| {
        lobbies.admitted(call, now).cloned().collect()
    })
}

/// For the call or meeting that was chosen, inside the dialog.
pub fn links(book: Book) -> AnyView {
    // It can be closed again before this part is here.
    let Some(hosted) = book.known.guests.get_untracked() else {
        return ().into_any();
    };
    let hosted = StoredValue::new(hosted);
    let call = Signal::derive(move || {
        hosted.with_value(|hosted| match hosted {
            Hosted::Meeting(id) => book.meeting(id)?.call,
            Hosted::Channel { call, .. } => Some(call.clone()),
        })
    });
    let all = RwSignal::new(Vec::<GuestLink>::new());
    // The new link and its address, until it is over. Only this page ever had the code.
    let fresh = RwSignal::new(None::<(GuestLink, String)>);
    let asked = StoredValue::new(0_u32);
    let load = move || {
        // A command can have its answer after this dialog is gone.
        let question = hosted.try_with_value(|hosted| match hosted {
            Hosted::Meeting(id) => GuestLinks {
                call: None,
                meeting: Some(id.clone()),
            },
            Hosted::Channel { call, .. } => GuestLinks {
                call: Some(call.clone()),
                meeting: None,
            },
        });
        let Some(question) = question else { return };
        let number = asked.try_update_value(|last| {
            *last += 1;
            *last
        });
        spawn_local(async move {
            // Whoever doesn't answer for the guests of a call may still make a link,
            // and answers for them from then on.
            if let Ok(found) = book.shell.http().ask(&question).await
                // An older answer can come last. It knows nothing of what was asked for since.
                && asked.try_get_value() == number
            {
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
    let revoked = Callback::new(move |link: Id| {
        // Its list says it only later, or not at all.
        if fresh.with_untracked(|fresh| fresh.as_ref().is_some_and(|(own, _)| own.id == link)) {
            fresh.set(None);
        }
        load();
    });
    view! {
        <p>
            "Whoever has a link can ask to join without an account. Someone in the call lets them in."
        </p>
        {new_link(book, hosted, all, fresh, made)}
        <Show when=linked>
            <h3>"Links"</h3>
            <ul role="list" class="rows" aria-label="Links">
                <For
                    each=move || all.get()
                    key=|link| (link.id.clone(), link.revoked, link.paused, link.uses)
                    let(link)
                >
                    {one_link(book, link, revoked)}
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

fn one_link(book: Book, link: GuestLink, revoked: Callback<Id>) -> AnyView {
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
        let command = RevokeGuestLink { link: link.clone() };
        run(book.shell, command, move |()| {
            // The dialog can be closed by now.
            revoked.try_run(link);
        });
    };
    view! {
        <li class="row">
            <span class="meeting">
                <span>{label}</span>
                <span class="hint">{words}</span>
            </span>
            <Show when=move || stands.get().can_be_revoked()>
                <button class="button" type="button" aria-label=about.clone() on:click=revoke>
                    "Revoke"
                </button>
            </Show>
        </li>
    }
    .into_any()
}

/// Makes a link and shows it once.
fn new_link(
    book: Book,
    hosted: StoredValue<Hosted>,
    all: RwSignal<Vec<GuestLink>>,
    fresh: RwSignal<Option<(GuestLink, String)>>,
    made: Callback<()>,
) -> AnyView {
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
    let link = Memo::new(move |_| {
        let now = book.now.get();
        fresh.with(|fresh| {
            let (link, address) = fresh.as_ref()?;
            let offers = all.with(|all| is_worth_copying(link, all, now));
            offers.then(|| address.clone())
        })
    });
    let (busy, problem) = (RwSignal::new(false), RwSignal::new(None::<String>));
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if busy.get_untracked() {
            return;
        }
        // It was for somebody else, and must not be copied for this one if this fails.
        fresh.set(None);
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
                Ok(new) => {
                    let origin = window().location().origin().unwrap_or_default();
                    fresh.try_set(Some((new, address(&origin, &code))));
                    made.try_run(());
                }
                Err(failure) => {
                    problem.try_set(Some(failure.message));
                }
            }
        });
    };
    view! {
        // `uses` says what is wrong. The browser would say it instead, and keep that from `submit`.
        <form on:submit=submit novalidate=true>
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
