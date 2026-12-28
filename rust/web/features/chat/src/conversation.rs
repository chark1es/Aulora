//! One channel or conversation on screen.
use crate::{
    actions::{ActionDialogs, Actions},
    counts::counts,
    here::Beside,
    parts,
    room::Room,
    row::{card, row},
    search::Search,
    thread::ThreadPanel,
    write::Writer,
};
use aulora_api::{
    Id,
    access::{Cursor, HideChannel, JoinChannel, LeaveChannel, Permission, PinDirect, channel_link},
    attachments,
    chat::{MAX_ATTACHMENTS, Message, Pins},
};
use aulora_web_attachments::Tray;
use aulora_web_identity::run;
use aulora_web_shell::{Place, Route, Shell, piece};
use aulora_web_ui::{Dialog, IconButton, Show, Timeline, icon, icons};
use aulora_web_workspace::{ChannelPeople, ChannelSettings, copy, workspace};
use leptos::{html::Textarea, prelude::*, task::spawn_local};

pub fn conversation(shell: Shell, place: Place, id: Id) -> AnyView {
    let room = Room::new(shell, id, place.visible);
    let route = place.route;
    let thread = Memo::new(move |_| match route.get() {
        Route::Thread { root, .. } => Some(root),
        _ => None,
    });
    Effect::new(move |_| {
        if let Route::Message { message, .. } = route.get() {
            room.go_to(message);
        }
    });
    let title = Memo::new(move |_| {
        room.channel()
            .map(|channel| workspace().title(&channel))
            .unwrap_or_default()
    });
    Effect::new(move |_| {
        title.track();
        if place.visible.get() {
            shell.retitle();
        }
    });
    let actions = Actions::new();
    let node = NodeRef::<Textarea>::new();
    let here = RwSignal::new(false);
    let tray = Tray::new(
        attachments::Place::Channel(room.id()),
        MAX_ATTACHMENTS,
        None,
    );
    let attaches = Memo::new(move |_| {
        let channel = room.channel();
        channel.is_some_and(|channel| channel.permissions.has(Permission::AttachFiles))
    });
    // Closed by the server, or gone from the list of what one may see.
    let known = StoredValue::new(false);
    let gone = Memo::new(move |_| {
        let listed = room.channel().is_some();
        let lost = !listed && known.get_value();
        known.set_value(listed || lost);
        room.closed.get() || lost
    });
    let shown = move || {
        if gone.get() {
            return view! {
                <div class="page">
                    <h1>"Not available"</h1>
                    <p>"This channel doesn't exist, or you can't open it any more."</p>
                </div>
            }
            .into_any();
        }
        view! {
            <div
                class="room"
                class:split=move || thread.get().is_some()
                class:peopled=move || here.get() && thread.get().is_none()
            >
                <div
                    class="conversation"
                    on:drop=move |event| {
                        if attaches.get_untracked() {
                            tray.dropped(&event);
                        }
                    }
                >
                    {header(room, title, here)} {timeline(room, actions)}
                    <Writer room thread=None actions node tray />
                </div>
                {move || thread.get().map(|root| view! { <ThreadPanel room root /> })}
                // A thread takes its place, and it comes back after that.
                {move || {
                    (here.get() && thread.get().is_none())
                        .then(|| {
                            provide_context(Beside { room, open: here });
                            piece(room.shell, parts().here, "here")
                        })
                }}
            </div>
            <ActionDialogs
                room
                actions
                in_thread=false
                after_quote=Callback::new(move |()| {
                    if let Some(area) = node.get_untracked() {
                        let _ = area.focus();
                    }
                })
            />
        }
        .into_any()
    };
    shown.into_any()
}

fn timeline(room: Room, actions: Actions) -> impl IntoView {
    let line = room.main;
    let reader = room.shell.user();
    let jump = move || {
        // Offered while the first unread message isn't on screen.
        line.loaded.track();
        line.mark.track();
        let seen = line.rows.seen().get();
        let reader = reader.get()?;
        let first = line.first_unread(&reader)?;
        (line.unread_before() || seen.is_some_and(|seen| first < seen - 20)).then_some(())
    };
    view! {
        <div class="messages">
            <Show when=move || line.loaded.get() && room.behind.get()>
                <p class="hint" role="status">
                    "Newer messages may be missing. Aulora is asking for them."
                </p>
            </Show>
            <Show when=move || !line.loaded.get()>
                <p class="hint" role="status">
                    "Loading…"
                </p>
            </Show>
            <Show when=move || jump().is_some()>
                <button class="button jump" type="button" on:click=move |_| room.jump_to_first_unread()>
                    "Go to the first unread message"
                </button>
            </Show>
            <Timeline
                rows=line.rows
                label="Messages"
                row=move |number| row(room, line, actions, number)
            />
            <Show when=move || line.behind.get()>
                <button class="button jump end" type="button" on:click=move |_| line.newest()>
                    "Go to the newest message"
                </button>
            </Show>
        </div>
    }
}

fn header(room: Room, title: Memo<String>, here: RwSignal<bool>) -> impl IntoView {
    let shell = room.shell;
    let (menu, pins, people, settings, searching) = (
        RwSignal::new(false),
        RwSignal::new(false),
        RwSignal::new(false),
        RwSignal::new(false),
        RwSignal::new(false),
    );
    let topic = move || room.channel().and_then(|channel| channel.topic);
    let direct = move || {
        room.channel()
            .is_some_and(|channel| channel.kind.is_direct())
    };
    let manages = move || {
        !direct()
            && room
                .channel()
                .is_some_and(|c| c.permissions.has(Permission::ManageChannels))
    };
    let own = move || {
        workspace()
            .preferences()
            .with(|p| p.get(&room.id()).cloned())
    };
    let hidden = move || own().is_some_and(|own| own.hidden);
    let pinned = move || own().is_some_and(|own| own.pinned_at.is_some());
    let joined = move || room.channel().is_some_and(|channel| channel.joined);
    let private = move || room.channel().is_some_and(|channel| channel.private);
    let close = move || menu.set(false);
    let share = move |_| {
        close();
        if let Ok(origin) = window().location().origin() {
            copy(shell, channel_link(&origin, &room.id()));
        }
    };
    view! {
        <header>
            <a class="back" href=Route::Chat.to_string()>
                "All channels"
            </a>
            <h1>{move || title.get()}</h1>
            <p class="topic hint">{topic}</p>
            <IconButton
                icon=icons::SEARCH
                label="Search here"
                on_click=Callback::new(move |()| searching.set(true))
                dialog=true
            />
            <button
                class="icon-button"
                type="button"
                aria-label="Who is here"
                data-tip="Who is here"
                aria-pressed=move || here.get().to_string()
                on:click=move |_| here.update(|here| *here = !*here)
            >
                {icon(icons::PEOPLE)}
            </button>
            <IconButton
                icon=icons::MORE
                label="Channel menu"
                on_click=Callback::new(move |()| menu.set(true))
                dialog=true
            />
            <Dialog open=menu title=title>
                <div class="stack">
                    <button class="button" type="button" on:click=move |_| { close(); searching.set(true) }>
                        "Search in this channel"
                    </button>
                    <button class="button" type="button" on:click=move |_| { close(); pins.set(true) }>
                        "Pinned messages"
                    </button>
                    <button class="button" type="button" on:click=move |_| { close(); people.set(true) }>
                        "People"
                    </button>
                    <button class="button" type="button" on:click=move |_| { close(); room.mark_all_read() }>
                        "Mark as read"
                    </button>
                    <button class="button" type="button" on:click=share>
                        "Copy link"
                    </button>
                    <Show when=direct>
                        <button
                            class="button"
                            type="button"
                            on:click=move |_| {
                                close();
                                let command = PinDirect { channel: room.id(), pinned: !pinned() };
                                run(shell, command, |()| {});
                            }
                        >
                            {move || if pinned() { "Unpin from the list" } else { "Pin to the list" }}
                        </button>
                    </Show>
                    <button
                        class="button"
                        type="button"
                        on:click=move |_| {
                            close();
                            let command = HideChannel { channel: room.id(), hidden: !hidden() };
                            run(shell, command, |()| {});
                        }
                    >
                        {move || if hidden() { "Show in the list" } else { "Hide from the list" }}
                    </button>
                    <Show when=move || !direct() && (joined() || !private())>
                        <button
                            class="button"
                            type="button"
                            on:click=move |_| {
                                close();
                                let channel = room.id();
                                if joined() {
                                    run(shell, LeaveChannel { channel }, |()| {});
                                } else {
                                    run(shell, JoinChannel { channel }, |()| {});
                                }
                            }
                        >
                            {move || if joined() { "Leave" } else { "Join" }}
                        </button>
                    </Show>
                    <Show when=manages>
                        <button class="button" type="button" on:click=move |_| { close(); settings.set(true) }>
                            "Channel settings"
                        </button>
                    </Show>
                </div>
            </Dialog>
            <Search open=searching channel=Some(room.id()) />
            <PinList open=pins room />
            <ChannelPeople open=people channel=room.id() />
            <ChannelSettings open=settings channel=room.id() />
        </header>
    }
}

#[component]
fn PinList(open: RwSignal<bool>, room: Room) -> impl IntoView {
    let shell = room.shell;
    let found = RwSignal::new(Vec::<Message>::new());
    let next = RwSignal::new(None::<Cursor>);
    let problem = RwSignal::new(None::<String>);
    let loaded = RwSignal::new(false);
    let load = move |before: Option<Cursor>| {
        let more = before.is_some();
        let channel = room.id();
        spawn_local(async move {
            let page = shell.http().ask(&Pins { channel, before }).await;
            if !room.main.alive() {
                return;
            }
            match page {
                Ok(page) => {
                    found.update(|found| {
                        if !more {
                            found.clear();
                        }
                        found.extend(page.items);
                    });
                    next.set(page.next);
                    problem.set(None);
                    loaded.set(true);
                }
                Err(failure) => problem.set(Some(failure.message)),
            }
        });
    };
    Effect::new(move |_| {
        if open.get() {
            loaded.set(false);
            load(None);
        }
    });
    let show = Callback::new(move |id: Id| {
        open.set(false);
        room.go_to(id);
    });
    view! {
        <Dialog open title="Pinned messages">
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
            <Show when=move || loaded.get() && found.with(Vec::is_empty)>
                <p>"Nothing is pinned here."</p>
            </Show>
            <ul role="list" class="rows">
                {move || {
                    found
                        .with(|found| {
                            found
                                .iter()
                                .map(|message| view! { <li>{card(message, None, show)}</li> })
                                .collect_view()
                        })
                }}
            </ul>
            <Show when=move || next.with(Option::is_some)>
                <button class="button" type="button" on:click=move |_| load(next.get_untracked())>
                    "Show more"
                </button>
            </Show>
        </Dialog>
    }
}

/// What the rail shows for all channels together.
pub fn badge() -> Signal<aulora_web_shell::Badge> {
    Signal::derive(|| {
        let total = counts().total();
        aulora_web_shell::Badge {
            for_you: total.for_you,
            activity: total.activity,
        }
    })
}
