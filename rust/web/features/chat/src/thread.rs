//! A thread beside its channel, and the list of the threads that someone
//! follows.
use crate::{
    actions::{ActionDialogs, Actions},
    counts::counts,
    line::Line,
    room::{Room, page_shown},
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
use aulora_web_shell::{Route, Shell, failed};
use aulora_web_ui::{For, Show, Timeline, fresh_id};
use leptos::{prelude::*, task::spawn_local};
use std::{hash::Hash, time::Duration};

#[component]
pub fn ThreadPanel(room: Room, root: Id) -> impl IntoView {
    let shell = room.shell;
    let line = Line::new(shell, room.id(), Some(root.clone()));
    let id = StoredValue::new(root);
    let following = line.following;
    room.root.set(None);
    room.thread.set(Some(line));
    let target = StoredValue::new(room.target.try_update_value(Option::take).flatten());
    let last = StoredValue::new(0_u32);
    let load = move || {
        let ask = line.expect();
        last.set_value(ask);
        line.followed.set_value(None);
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
            // It was asked again since, such as after a snapshot. This can be older.
            if last.try_get_value() != Some(ask) {
                return;
            }
            // Someone can have gone elsewhere in it meanwhile.
            let is_awaited = line.awaits(ask);
            match found {
                Ok(found) => {
                    target.set_value(None);
                    // Somebody can have chosen it since the question, or replied.
                    following.set(line.followed.get_value().unwrap_or(found.following));
                    // One from an event is as new or newer.
                    if !room.root_heard.get_value() {
                        room.root.set(Some(found.root));
                    }
                    if !is_awaited {
                        return;
                    }
                    line.show(found.replies);
                    let row = reply.and_then(|reply| line.row_of(&reply.id));
                    if let Some(row) = row {
                        line.rows.focus(row);
                    }
                }
                Err(_) if !is_awaited => {}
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
                line.follows(now);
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

/// How long to wait before the list is asked for again, so that a lively channel asks once.
const REFRESH: Duration = Duration::from_secs(1);

/// Everything that a row of the list shows. One that is the same stays as it is.
fn looks(one: &Followed) -> impl Hash + use<> {
    let root = &one.root;
    let replies = root.replies.as_ref().map(|replies| replies.count);
    let changes = (root.edited_at, root.deleted_at);
    (root.id.clone(), changes, replies, one.mentioned)
}

/// The threads that this account follows, mentions first. The start page has the heading.
#[component]
pub fn ThreadList(shell: Shell) -> impl IntoView {
    let found = RwSignal::new(None::<ThreadPage>);
    let problem = RwSignal::new(None::<String>);
    let round = StoredValue::new(0_u32);
    // Whether the list is being brought up to date, and whether something has happened since.
    let busy = StoredValue::new((false, false));
    let again = RwSignal::new(0_u32);
    // Whether the last question was about the next page.
    let asked_more = StoredValue::new(false);
    let load = move |more: bool| {
        asked_more.set_value(more);
        let (next, held) = found.with_untracked(|found| {
            let found = found.as_ref();
            found.map_or((None, 0), |f| (f.next.clone(), f.items.len()))
        });
        round.update_value(|r| *r += 1);
        let own = round.get_value();
        busy.set_value((true, false));
        spawn_local(async move {
            // It is as long afterwards as it was.
            let wanted = if more { 0 } else { held };
            let mut before = next.filter(|_| more);
            let mut items: Vec<Followed> = vec![];
            let page = loop {
                match shell.http().ask(&Threads { before }).await {
                    Ok(page) => {
                        items.extend(page.items);
                        before = page.next;
                        if before.is_none() || items.len() >= wanted {
                            break Ok(before);
                        }
                    }
                    Err(failure) => break Err(failure),
                }
            };
            let since = busy.try_update_value(|busy| std::mem::take(busy).1);
            if since == Some(true) {
                again.update(|n| *n = n.wrapping_add(1));
            }
            if round.try_get_value() != Some(own) {
                return;
            }
            if page.is_ok() {
                problem.set(None);
            }
            match page {
                Ok(next) if more => found.update(|held| {
                    if let Some(held) = held {
                        let is_new = |one: &Followed| {
                            held.items.iter().all(|own| own.root.id != one.root.id)
                        };
                        items.retain(is_new);
                        held.items.extend(items);
                        held.next = next;
                    }
                }),
                Ok(next) => found.set(Some(ThreadPage { items, next })),
                Err(failure) => problem.set(Some(failure.message)),
            }
        });
    };
    let changed = counts().threads_changed();
    let (link, route) = (shell.link(), shell.route());
    // This page stays in the background while someone is elsewhere.
    let here = Memo::new(move |_| {
        let is_open = route.with(|route| *route == Some(Route::Chat));
        is_open && page_shown().get() && link.get() == Link::Online
    });
    // Each new message moves on, and each change of one that has replies.
    let activity = Memo::new(move |_| counts().activity());
    Effect::new(move |before: Option<bool>| {
        changed.track();
        again.track();
        let _ = activity.get();
        let here = here.get();
        if here && before != Some(true) {
            load(false);
        } else if here {
            let was_busy = busy.try_update_value(|busy| {
                let was = busy.0;
                *busy = (true, was);
                was
            });
            if was_busy == Some(false) {
                set_timeout(
                    move || {
                        if round.try_get_value().is_some() {
                            load(false);
                        }
                    },
                    REFRESH,
                );
            }
        }
        here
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
    // Whoever loses a channel sees nothing of it any more, also before this is asked again.
    let shown = move || {
        let mut all = found.with(|found| Some(found.as_ref()?.items.clone()))?;
        all.retain(|one| {
            let channel = aulora_web_workspace::workspace().channel(&one.root.channel);
            channel.is_some_and(|own| own.permissions.has(Permission::ReadHistory))
        });
        Some(all)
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
            {failed(shell, move || problem.get(), move || load(asked_more.get_value()))}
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
            <Show when=move || shown().is_some_and(|all| all.is_empty())>
                <p>"Threads that you reply in or are mentioned in show up here."</p>
            </Show>
            <Show when=move || shown().is_some_and(|all| !all.is_empty())>
                <ul role="list" class="rows">
                    <For each=move || shown().unwrap_or_default() key=looks let(one)>
                        {row(one)}
                    </For>
                </ul>
            </Show>
            <Show when=move || found.with(|f| f.as_ref().is_some_and(|f| f.next.is_some()))>
                <button class="button" type="button" on:click=move |_| load(true)>
                    "Show more"
                </button>
            </Show>
        </div>
    }
}
