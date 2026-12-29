//! A thread beside its channel, and the list of the threads that someone
//! follows.
use crate::{
    actions::{ActionDialogs, Actions},
    counts::counts,
    line::Line,
    room::Room,
    row::{card, row},
    write::Writer,
};
use aulora_api::{
    Id,
    access::Permission,
    chat::{Anchor, FollowThread, Followed, GetThread, Message, SeeThreads, ThreadPage, Threads},
};
use aulora_web_client::Link;
use aulora_web_identity::{act, run};
use aulora_web_shell::{Route, Shell};
use aulora_web_ui::{Show, Timeline, fresh_id};
use leptos::{prelude::*, task::spawn_local};

#[component]
pub fn ThreadPanel(room: Room, root: Id) -> impl IntoView {
    let shell = room.shell;
    let line = Line::new(shell, room.id(), Some(root.clone()));
    let id = StoredValue::new(root);
    let following = RwSignal::new(false);
    room.root.set(None);
    room.thread.set(Some(line));
    let target = StoredValue::new(room.target.try_update_value(Option::take).flatten());
    let loading = StoredValue::new(false);
    let load = move || {
        if loading.get_value() {
            return;
        }
        loading.set_value(true);
        line.expect();
        room.root_heard.set_value(false);
        let reply = target.get_value();
        let from = match (&reply, line.first()) {
            (Some(reply), _) => Anchor::Around(reply.seq),
            // Someone reads further up.
            (None, Some(first)) if line.behind.get_untracked() => Anchor::Around(first.seq),
            _ => Anchor::Newest,
        };
        let question = GetThread {
            thread: id.get_value(),
            from,
            limit: None,
        };
        spawn_local(async move {
            let found = shell.http().ask(&question).await;
            if !line.alive() {
                return;
            }
            loading.set_value(false);
            match found {
                Ok(found) => {
                    target.set_value(None);
                    following.set(found.following);
                    line.show(found.replies);
                    // One from an event is as new or newer.
                    if !room.root_heard.get_value() {
                        room.root.set(Some(found.root));
                    }
                    let row = reply.and_then(|reply| line.row_of(&reply.id));
                    if let Some(row) = row {
                        line.rows.focus(row);
                    }
                }
                Err(failure) => {
                    line.gave_up();
                    // What is here stays, and is only not the newest.
                    if line.loaded.get_untracked() {
                        shell.tell(failure.message);
                    } else {
                        line.problem.set(Some(failure.message));
                    }
                }
            }
        });
    };
    load();
    let link = shell.link();
    Effect::new(move |_| {
        // It couldn't be loaded, such as without a connection.
        let online = link.get() == Link::Online;
        if online && !line.loaded.get_untracked() && line.problem.with_untracked(Option::is_some) {
            load();
        }
    });
    Effect::new(move |before: Option<u32>| {
        let now = room.renewed.get();
        if before.is_some_and(|before| before != now) {
            load();
        }
        now
    });
    on_cleanup(move || {
        // Another thread can be open already.
        if room
            .thread
            .try_get_untracked()
            .flatten()
            .is_some_and(|t| !t.alive() || t.is(&line))
        {
            room.thread.try_set(None);
        }
    });
    let first = room.root;
    // A memo, so that a reaction to the first message leaves the composer alone.
    let there = Memo::new(move |_| first.with(Option::is_some));
    // What was mentioned here is seen once its end has stayed on screen.
    let told = StoredValue::new(0_i64);
    let loaded = Memo::new(move |_| line.loaded.get());
    room.when_read(line, loaded, move |seq| {
        if seq > told.get_value() {
            told.set_value(seq);
            room.see_thread(id.get_value(), seq);
        }
    });
    let actions = Actions::new(room, true);
    let node = actions.writing;
    // What waits for its files goes on without this view. What wasn't sent ends with it.
    let tray = RwSignal::new(room.parcels.tray(room));
    on_cleanup(move || {
        if let Some(tray) = tray.try_get_untracked() {
            tray.end();
        }
    });
    let attaches = Memo::new(move |_| {
        let channel = room.channel();
        channel.is_some_and(|channel| channel.permissions.has(Permission::AttachFiles))
    });
    let close = move |_| {
        shell.go(&Route::Channel(room.id()));
    };
    let follow = move |_| {
        let (thread, now) = (id.get_value(), !following.get_untracked());
        spawn_local(async move {
            let command = FollowThread {
                thread,
                following: now,
            };
            if act(shell, &command).await.is_some() {
                following.try_set(now);
            }
        });
    };
    // Several channels can be in the page, each with its thread.
    let title = fresh_id("thread");
    view! {
        <section
            class="thread conversation"
            aria-labelledby=title.clone()
            on:drop=move |event| {
                if attaches.get_untracked() {
                    tray.get_untracked().dropped(&event);
                }
            }
        >
            <header>
                <h2 id=title.clone()>"Thread"</h2>
                <button
                    class="button"
                    type="button"
                    aria-pressed=move || following.get().to_string()
                    on:click=follow
                >
                    {move || if following.get() { "Following" } else { "Follow" }}
                </button>
                <button class="button" type="button" on:click=close>
                    "Close thread"
                </button>
            </header>
            <div class="messages" on:contextmenu=move |event| actions.asked(line, &event)>
                <Show when=move || line.problem.with(Option::is_some)>
                    <p class="problem" role="alert">
                        {move || line.problem.get()}
                    </p>
                    <button class="button" type="button" on:click=move |_| load()>
                        "Try again"
                    </button>
                </Show>
                <Show when=move || !line.loaded.get() && line.problem.with(Option::is_none)>
                    <p class="hint" role="status">
                        "Loading…"
                    </p>
                </Show>
                {move || {
                    first
                        .get()
                        .map(|message| {
                            view! {
                                <div class="root">
                                    <FirstMessage message />
                                </div>
                            }
                        })
                }}
                <Timeline
                    rows=line.rows
                    label="Replies"
                    row=move |number| row(room, line, actions, number)
                />
            </div>
            <Show when=move || there.get()>
                <Writer room thread=Some(id.get_value()) actions node tray />
            </Show>
            <ActionDialogs actions />
        </section>
    }
}

/// The message that a thread is about, above its replies.
#[component]
fn FirstMessage(message: Message) -> impl IntoView {
    if message.deleted_at.is_some() {
        return view! { <p class="gone">"Message deleted"</p> }.into_any();
    }
    let (text, mentions) = (message.body.unwrap_or_default(), message.mentions);
    view! {
        <div class="head">
            <crate::row::Author user=message.author />
            <time datetime=crate::when::iso(message.at)>{crate::when::short(message.at)}</time>
        </div>
        <div class="text">{move || aulora_web_workspace::body(&text, &mentions)}</div>
    }
    .into_any()
}

/// The threads that this account follows, mentions first. The start page has the heading.
#[component]
pub fn ThreadList(shell: Shell) -> impl IntoView {
    let found = RwSignal::new(None::<ThreadPage>);
    let problem = RwSignal::new(None::<String>);
    let round = StoredValue::new(0_u32);
    let load = move |more: bool| {
        let before = found.with_untracked(|f| f.as_ref().and_then(|f| f.next.clone()));
        let before = before.filter(|_| more);
        round.update_value(|r| *r += 1);
        let own = round.get_value();
        spawn_local(async move {
            let page = shell.http().ask(&Threads { before }).await;
            if round.try_get_value() != Some(own) {
                return;
            }
            match page {
                Ok(page) if more => found.update(|held| {
                    if let Some(held) = held {
                        held.items.extend(page.items);
                        held.next = page.next;
                    }
                }),
                Ok(page) => {
                    problem.set(None);
                    found.set(Some(page));
                }
                Err(failure) => problem.set(Some(failure.message)),
            }
        });
    };
    let changed = counts().threads_changed();
    let link = shell.link();
    Effect::new(move |_| {
        changed.track();
        if link.get() == Link::Online {
            load(false);
        }
    });
    let open = Callback::new(move |root: Id| {
        let channel = found.with_untracked(|found| {
            let items = &found.as_ref()?.items;
            let one = items.iter().find(|one| one.root.id == root)?;
            Some(one.root.channel.clone())
        });
        if let Some(channel) = channel {
            shell.go(&Route::Thread { channel, root });
        }
    });
    let row = move |one: Followed| {
        let place = aulora_web_workspace::workspace();
        let place = place.channel(&one.root.channel).map(|c| place.title(&c));
        view! {
            <li class:for-me=one.mentioned>
                {one.mentioned.then(|| view! { <span class="tag">"Mentions you"</span> })}
                {card(&one.root, place, open)}
            </li>
        }
    };
    let unseen = move || {
        found.with(|found| {
            let found = found.as_ref()?;
            let unseen = found.items.iter().filter(|one| one.mentioned);
            let last = unseen.filter_map(|one| Some(one.root.replies.as_ref()?.last_at));
            last.max()
        })
    };
    view! {
        <div>
            <p class="problem">{move || problem.get()}</p>
            // The same words in the same place as before this part was here.
            <Show when=move || found.with(Option::is_none) && problem.with(Option::is_none)>
                <p class="hint" role="status">
                    "Loading…"
                </p>
            </Show>
            <Show when=move || unseen().is_some()>
                <button
                    class="button"
                    type="button"
                    on:click=move |_| {
                        if let Some(until) = unseen() {
                            run(shell, SeeThreads { until }, |()| {});
                        }
                    }
                >
                    "Mark all as seen"
                </button>
            </Show>
            {move || {
                let found = found.get()?;
                Some(if found.items.is_empty() {
                    view! { <p>"Threads that you reply in or are mentioned in show up here."</p> }
                        .into_any()
                } else {
                    view! {
                        <ul role="list" class="rows">
                            {found.items.into_iter().map(row).collect_view()}
                        </ul>
                    }
                        .into_any()
                })
            }}
            <Show when=move || found.with(|f| f.as_ref().is_some_and(|f| f.next.is_some()))>
                <button class="button" type="button" on:click=move |_| load(true)>
                    "Show more"
                </button>
            </Show>
        </div>
    }
}
