//! The list of channels and conversations.
use crate::{counts::counts, search::Search};
use aulora_api::{
    Id,
    access::{Category, Channel, ChannelKind, Permission},
};
use aulora_client_chat::unread::{describe, label};
use aulora_web_shell::Route;
use aulora_web_ui::{For, Show, fresh_id, icon, icons};
use aulora_web_workspace::{NewChannel, NewConversation, workspace};
use leptos::prelude::*;
use std::cell::Cell;

type Draw = fn(Id) -> AnyView;

thread_local! {
    static UNDER: Cell<Option<Draw>> = const { Cell::new(None) };
}

/// Draws something below each channel in the list, such as who is in its call. Call it
/// once, before anything is drawn.
pub fn under_channels(draw: Draw) {
    UNDER.set(Some(draw));
}

fn under(channel: Id) -> Option<AnyView> {
    UNDER.get().map(|draw| draw(channel))
}

/// One group of the list, with the IDs in their order.
#[derive(Clone, PartialEq)]
struct Group {
    title: String,
    channels: Vec<Id>,
}

fn groups() -> Vec<Group> {
    let workspace = workspace();
    let preferences = workspace.preferences().get();
    let listed = |channel: &Channel| {
        !channel.archived && !preferences.get(&channel.id).is_some_and(|p| p.hidden)
    };
    let pinned = |channel: &Channel| preferences.get(&channel.id).and_then(|p| p.pinned_at);
    let mut directs: Vec<Channel> = workspace.channels().with(|channels| {
        let directs = channels
            .values()
            .filter(|c| c.kind.is_direct() && listed(c));
        directs.cloned().collect()
    });
    let last = |channel: &Channel| counts().of(&channel.id).and_then(|one| one.last_at);
    directs.sort_by_key(|channel| {
        // Pinned ones first and in the order of pinning, then the latest.
        let pin = pinned(channel);
        (pin.is_none(), pin, std::cmp::Reverse(last(channel)))
    });
    let ids = |channels: &[Channel]| channels.iter().map(|c| c.id.clone()).collect();
    let mut groups = vec![];
    for (category, mut channels) in workspace.arranged() {
        channels.retain(listed);
        if channels.is_empty() && category.is_none() {
            continue;
        }
        groups.push(Group {
            title: category.map_or_else(|| "Channels".into(), |c: Category| c.name),
            channels: ids(&channels),
        });
    }
    groups.push(Group {
        title: "Conversations".into(),
        channels: ids(&directs),
    });
    let rest: Vec<Channel> = workspace
        .channels()
        .with(|channels| channels.values().filter(|c| !listed(c)).cloned().collect());
    if !rest.is_empty() {
        groups.push(Group {
            title: HIDDEN.into(),
            channels: ids(&rest),
        });
    }
    groups
}

const HIDDEN: &str = "Hidden and archived";

#[component]
fn Entry(id: Id) -> impl IntoView {
    let route = workspace().shell().route();
    let (own, counted, open) = (id.clone(), id.clone(), id.clone());
    let channel = Memo::new(move |_| workspace().channel(&own));
    let title = move || {
        channel
            .get()
            .map(|channel| workspace().title(&channel))
            .unwrap_or_default()
    };
    let unread = Memo::new(move |_| counts().of(&counted));
    let for_you = move || unread.with(|u| u.as_ref().map_or(0, |u| u.mentions + u.threads));
    let new = move || unread.with(|u| u.as_ref().is_some_and(|u| u.unread > 0));
    let current = Memo::new(move |_| {
        route.with(|route| {
            matches!(route,
                Some(Route::Channel(c) | Route::Message { channel: c, .. } | Route::Thread { channel: c, .. })
                if *c == open)
        })
    });
    let kind = Memo::new(move |_| {
        channel.with(|channel| {
            let channel = channel.as_ref()?;
            Some(match (channel.kind, channel.private) {
                (ChannelKind::Dm, _) => icons::PERSON,
                (ChannelKind::GroupDm, _) => icons::PEOPLE,
                (ChannelKind::Voice, _) => icons::SPEAKER,
                (ChannelKind::Announcement, _) => icons::ANNOUNCE,
                (_, true) => icons::LOCK,
                _ => icons::HASH,
            })
        })
    });
    let spoken = move || {
        let waiting = unread.with(|u| u.as_ref().and_then(describe));
        match waiting {
            Some(waiting) => format!("{}, {waiting}", title()),
            None => title(),
        }
    };
    view! {
        <a
            href=Route::Channel(id).to_string()
            class:unread=new
            aria-label=spoken
            aria-current=move || current.get().then_some("page")
        >
            <span class="kind">{move || kind.get().map(icon)}</span>
            <span class="title">{title}</span>
            <span class="badge" aria-hidden="true" hidden=move || for_you() == 0>
                {move || label(for_you())}
            </span>
        </a>
    }
}

#[component]
pub fn Directory() -> impl IntoView {
    let groups = Memo::new(move |_| groups());
    let (searching, talking, making) = (
        RwSignal::new(false),
        RwSignal::new(false),
        RwSignal::new(false),
    );
    let name = move || {
        let about = workspace().about();
        about.with(|about| about.as_ref().map(|about| about.name.clone()))
    };
    view! {
        <nav class="directory" aria-label="Channels">
            <p class="workspace">{name}</p>
            <button class="button" type="button" on:click=move |_| searching.set(true)>
                {icon(icons::SEARCH)} "Search messages"
            </button>
            <For
                each=move || groups.get()
                key=|group| (group.title.clone(), group.channels.clone())
                children=move |group| {
                    // Not by its place, which changes while the group stays.
                    let heading = fresh_id("group");
                    let entries = group
                        .channels
                        .into_iter()
                        .map(|id| view! { <li><Entry id=id.clone() />{under(id)}</li> })
                        .collect_view();
                    if group.title == HIDDEN {
                        view! {
                            <details>
                                <summary>{HIDDEN}</summary>
                                <ul role="list">{entries}</ul>
                            </details>
                        }
                            .into_any()
                    } else {
                        view! {
                            <h2 id=heading.clone()>{group.title}</h2>
                            <ul role="list" aria-labelledby=heading>
                                {entries}
                            </ul>
                        }
                            .into_any()
                    }
                }
            />
            <button class="button" type="button" on:click=move |_| talking.set(true)>
                {icon(icons::PLUS)} "New conversation"
            </button>
            <Show when=move || workspace().can(Permission::ManageChannels)>
                <button class="button" type="button" on:click=move |_| making.set(true)>
                    {icon(icons::PLUS)} "New channel"
                </button>
            </Show>
            <Search open=searching channel=None />
            <NewConversation open=talking />
            <NewChannel open=making />
        </nav>
    }
}
