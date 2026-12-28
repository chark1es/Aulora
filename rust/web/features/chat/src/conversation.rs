//! One channel or conversation on screen.
use crate::{
    actions::{ActionDialogs, Actions},
    channel_menu::ChannelMenu,
    counts::counts,
    here::Beside,
    parts,
    room::Room,
    row::row,
    thread::ThreadPanel,
    write::Writer,
};
use aulora_api::{Id, access::Permission, attachments, chat::MAX_ATTACHMENTS};
use aulora_web_attachments::Tray;
use aulora_web_shell::{Place, Route, Shell, piece};
use aulora_web_ui::{Show, Timeline};
use aulora_web_workspace::workspace;
use leptos::prelude::*;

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
    let actions = Actions::new(room, false);
    let node = actions.writing;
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
            <ActionDialogs actions />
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
        <div class="messages" on:contextmenu=move |event| actions.asked(line, &event)>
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
    let topic = move || room.channel().and_then(|channel| channel.topic);
    let menu = ChannelMenu::of_room(room);
    view! {
        <header>
            <a class="back" href=Route::Chat.to_string()>
                "All channels"
            </a>
            <h1>{move || title.get()}</h1>
            <p class="topic hint">{topic}</p>
            {menu.buttons(here)} {menu.dialogs()}
        </header>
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
