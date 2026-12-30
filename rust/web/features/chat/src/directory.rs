//! The list of channels and conversations. A group folds, which this browser
//! remembers for the account.
use crate::{
    arrange::{Arranging, Thing},
    channel_menu::ChannelMenu,
    counts::counts,
    jump,
    search::Search,
};
use aulora_api::{
    Id,
    access::{Channel, ChannelKind, Permission},
};
use aulora_client_chat::unread::{describe, label};
use aulora_web_shell::{Draft, Route};
use aulora_web_ui::{For, Menu, MenuItem, Show, fresh_id, icon, icons};
use aulora_web_workspace::{LOOSE, LateDialog, OwnStatus, late, workspace};
use leptos::{ev::MouseEvent, html::Nav, prelude::*};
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

fn under(channel: &Id) -> Option<AnyView> {
    UNDER.get().map(|draw| draw(channel.clone()))
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Kind {
    /// Channels without a category.
    Loose,
    Category(Id),
    Directs,
    Hidden,
}

impl Kind {
    /// By this, the browser remembers that it is folded.
    fn key(&self) -> &str {
        match self {
            Self::Loose => "channels",
            Self::Category(id) => id.as_str(),
            Self::Directs => "conversations",
            Self::Hidden => "hidden",
        }
    }
}

/// One group of the list, with the IDs in their order.
#[derive(Clone, PartialEq)]
struct Group {
    kind: Kind,
    title: String,
    channels: Vec<Id>,
}

/// The keys of the folded groups, with a space between two. They are stored like
/// a draft, and so encrypted and only for this account.
#[derive(Clone, Copy)]
struct Folds(Draft);

impl Folds {
    fn has(&self, key: &str) -> bool {
        self.0
            .text
            .with(|text| text.split_whitespace().any(|own| own == key))
    }

    fn fold(&self, key: &str, folded: bool) {
        if untrack(|| self.has(key)) == folded {
            return;
        }
        self.0.text.update(|text| {
            // Also over the gap that a draft has where this browser said late what it had.
            let kept = text.split_whitespace().filter(|own| *own != key);
            let kept: Vec<&str> = kept.chain(folded.then_some(key)).collect();
            *text = kept.join(" ");
        });
    }
}

fn groups() -> Vec<Group> {
    let workspace = workspace();
    let preferences = workspace.preferences().get();
    let listed = |channel: &Channel| workspace.is_listed(channel);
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
        let (kind, title) = match category {
            Some(category) => (Kind::Category(category.id), category.name),
            None => (Kind::Loose, LOOSE.into()),
        };
        groups.push(Group {
            kind,
            title,
            channels: ids(&channels),
        });
    }
    groups.push(Group {
        kind: Kind::Directs,
        title: "Conversations".into(),
        channels: ids(&directs),
    });
    let rest: Vec<Channel> = workspace
        .channels()
        .with(|channels| channels.values().filter(|c| !listed(c)).cloned().collect());
    if !rest.is_empty() {
        groups.push(Group {
            kind: Kind::Hidden,
            title: "Hidden and archived".into(),
            channels: ids(&rest),
        });
    }
    groups
}

/// Whether the open view is about this channel.
fn is_open(id: &Id) -> bool {
    workspace().shell().route().with(|route| {
        matches!(route,
            Some(Route::Channel(c) | Route::Message { channel: c, .. } | Route::Thread { channel: c, .. })
            if c == id)
    })
}

fn manages(id: &Id) -> bool {
    let channel = workspace().channel(id);
    channel.is_some_and(|channel| {
        !channel.kind.is_direct() && channel.permissions.has(Permission::ManageChannels)
    })
}

/// How to move something without a mouse, for screen readers.
const KEYS: &str = "Alt+ArrowUp Alt+ArrowDown";

#[component]
fn Entry(id: Id) -> impl IntoView {
    let (own, counted, open, moved) = (id.clone(), id.clone(), id.clone(), id.clone());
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
    let current = Memo::new(move |_| is_open(&open));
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
            draggable="false"
            class:unread=new
            aria-label=spoken
            aria-keyshortcuts=move || manages(&moved).then_some(KEYS)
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

/// One channel in its group.
#[component]
fn Line(id: Id, arranging: Arranging, #[prop(into)] folded: Signal<bool>) -> impl IntoView {
    let own = StoredValue::new(id.clone());
    let thing = StoredValue::new(Thing::Channel(id.clone()));
    // A folded group still shows what is open and what waits for the reader.
    let away = Memo::new(move |_| {
        folded.get()
            && own.with_value(|id| {
                let waits = counts().of(id).and_then(|unread| describe(&unread));
                waits.is_none() && !is_open(id)
            })
    });
    // The view takes the ID before it reads this.
    let name = id.to_string();
    view! {
        <li
            data-channel=name
            hidden=move || away.get()
            class:dragged=move || thing.with_value(|own| arranging.holds(own))
            class:drop-before=move || thing.with_value(|own| arranging.is_before(own))
            on:pointerdown=move |event| {
                if untrack(|| own.with_value(manages)) {
                    thing.with_value(|own| arranging.press(own, &event));
                }
            }
            on:keydown=move |event| {
                if untrack(|| own.with_value(manages)) {
                    thing.with_value(|own| arranging.key(own, &event));
                }
            }
            on:click=move |event| {
                if arranging.just_dropped() {
                    event.prevent_default();
                }
            }
        >
            <Entry id=id.clone() />
            {under(&id)}
        </li>
    }
}

#[component]
fn GroupView(kind: Kind, all: Memo<Vec<Group>>, arranging: Arranging, folds: Folds) -> AnyView {
    let own = StoredValue::new(kind.clone());
    let group = Memo::new(move |_| {
        all.with(|all| own.with_value(|own| all.iter().find(|one| one.kind == *own).cloned()))
    });
    let title = move || group.with(|group| group.as_ref().map(|group| group.title.clone()));
    let channels = move || {
        let held = group.with(|group| group.as_ref().map(|group| group.channels.clone()));
        held.unwrap_or_default()
    };
    if kind == Kind::Hidden {
        return view! {
            <details>
                <summary>{title}</summary>
                <ul role="list">
                    <For each=channels key=Clone::clone let(id)>
                        <li data-channel=id.to_string()>
                            <Entry id=id.clone() />
                            {under(&id)}
                        </li>
                    </For>
                </ul>
            </details>
        }
        .into_any();
    }
    let folded = Memo::new(move |_| own.with_value(|own| folds.has(own.key())));
    // Not by its place, which changes while the group stays.
    let heading = fresh_id("group");
    let place = match &kind {
        Kind::Loose => Some(String::new()),
        Kind::Category(id) => Some(id.to_string()),
        Kind::Directs | Kind::Hidden => None,
    };
    let category = StoredValue::new(match kind {
        Kind::Category(id) => Some(id),
        _ => None,
    });
    let has_place = place.is_some();
    let thing = StoredValue::new(category.get_value().map(Thing::Category));
    let moves = move || category.with_value(Option::is_some) && manages_all();
    let held = move |ask: fn(&Arranging, &Thing) -> bool| {
        thing.with_value(|own| own.as_ref().is_some_and(|own| ask(&arranging, own)))
    };
    view! {
        <div
            class="channel-group"
            data-category=place
            class:dragged=move || held(Arranging::holds)
            // Behind the last category comes what isn't one.
            class:drop-before=move || {
                held(Arranging::is_before) || (!has_place && arranging.is_last())
            }
            class:drop-end=move || {
                has_place && category.with_value(|own| arranging.is_at_end(own.as_ref()))
            }
        >
            <h2
                id=heading.clone()
                on:pointerdown=move |event| {
                    if untrack(moves) {
                        thing
                            .with_value(|own| {
                                if let Some(own) = own {
                                    arranging.press(own, &event);
                                }
                            });
                    }
                }
                on:keydown=move |event| {
                    if untrack(moves) {
                        thing
                            .with_value(|own| {
                                if let Some(own) = own {
                                    arranging.key(own, &event);
                                }
                            });
                    }
                }
            >
                <button
                    class="fold"
                    type="button"
                    aria-expanded=move || (!folded.get()).to_string()
                    aria-keyshortcuts=move || moves().then_some(KEYS)
                    on:click=move |_| {
                        if !arranging.just_dropped() {
                            own.with_value(|own| folds.fold(own.key(), !folded.get_untracked()));
                        }
                    }
                >
                    {title}
                </button>
            </h2>
            <ul role="list" aria-labelledby=heading>
                <For each=channels key=Clone::clone let(id)>
                    <Line id arranging folded />
                </For>
            </ul>
        </div>
    }
    .into_any()
}

fn manages_all() -> bool {
    workspace().can(Permission::ManageChannels)
}

#[component]
pub fn Directory() -> impl IntoView {
    let shell = workspace().shell();
    let groups = Memo::new(move |_| groups());
    let (searching, talking, making) = (
        RwSignal::new(false),
        RwSignal::new(false),
        RwSignal::new(false),
    );
    let (shown_keys, spoken_keys) = jump::keys();
    let name = move || {
        let about = workspace().about();
        about.with(|about| about.as_ref().map(|about| about.name.clone()))
    };
    let folds = Folds(Draft::new(shell, "list".into(), "folded".into()));
    let list = NodeRef::<Nav>::new();
    let arrived = Callback::new(move |category: Option<Id>| {
        let kind = category.map_or(Kind::Loose, Kind::Category);
        folds.fold(kind.key(), false);
    });
    let arranging = Arranging::new(list, arrived);
    let menu = Menu::default();
    let moved = Callback::new(move |id| arranging.follow(&Thing::Channel(id)));
    let channel_menu = ChannelMenu::of_list(menu, moved);
    // The category that a dialog is about, or that gets a new channel.
    let (category, within) = (RwSignal::new(None::<Id>), RwSignal::new(None::<Id>));
    let (changing, deleting) = (RwSignal::new(false), RwSignal::new(false));
    let asked = move |event: MouseEvent| {
        if let Some(line) = Menu::asked(&event, "[data-channel]") {
            if let Some(id) = line.get_attribute("data-channel").and_then(Id::new) {
                channel_menu.open(id, &event, &line);
            }
            return;
        }
        let Some(heading) = Menu::asked(&event, "[data-category] h2") else {
            return;
        };
        let group = heading.parent_element();
        let id = group.and_then(|group| Id::new(group.get_attribute("data-category")?));
        let Some(id) = id else { return };
        let title = heading.text_content().unwrap_or_default();
        let folded = untrack(|| folds.has(id.as_str()));
        let mut items = vec![
            MenuItem::new(if folded { "Unfold" } else { "Fold" }, {
                let id = id.clone();
                move || folds.fold(id.as_str(), !folded)
            })
            .icon(icons::LIST),
        ];
        if untrack(manages_all) {
            let step = |name: &str, down: bool| {
                let own = Thing::Category(id.clone());
                let icon = if down { icons::DOWN } else { icons::UP };
                MenuItem::new(name, move || arranging.step(&own, down)).icon(icon)
            };
            let steps = [step("Move up", false), step("Move down", true)];
            category.set(Some(id.clone()));
            let make = move || {
                within.set(category.get_untracked());
                making.set(true);
            };
            items.push(MenuItem::new("New channel here", make).icon(icons::PLUS));
            items.extend(steps);
            let change = move || changing.set(true);
            items.push(MenuItem::new("Category settings", change).icon(icons::SETTINGS));
            let delete = MenuItem::new("Delete", move || deleting.set(true));
            items.push(delete.icon(icons::TRASH).danger(true));
        }
        menu.open(&event, &heading, title, items);
    };
    view! {
        <nav class="directory" aria-label="Channels" node_ref=list on:contextmenu=asked>
            <p class="workspace">{name}</p>
            <OwnStatus />
            <button
                class="button"
                type="button"
                aria-haspopup="dialog"
                aria-keyshortcuts=spoken_keys
                on:click=move |_| jump::opened().set(true)
            >
                {icon(icons::RIGHT)}
                "Go to "
                <kbd aria-hidden="true">{shown_keys}</kbd>
            </button>
            <button class="button" type="button" on:click=move |_| searching.set(true)>
                {icon(icons::SEARCH)} "Search messages"
            </button>
            <For each=move || groups.get() key=|group| group.kind.clone() let(group)>
                <GroupView kind=group.kind all=groups arranging folds />
            </For>
            <button class="button" type="button" on:click=move |_| talking.set(true)>
                {icon(icons::PLUS)} "New conversation"
            </button>
            <Show when=manages_all>
                <button
                    class="button"
                    type="button"
                    on:click=move |_| {
                        within.set(None);
                        making.set(true);
                    }
                >
                    {icon(icons::PLUS)} "New channel"
                </button>
            </Show>
            <Search open=searching channel=None />
            {late(LateDialog::NewConversation { open: talking })}
            {late(LateDialog::NewChannel { open: making, within })}
            {menu.draw()}
            {channel_menu.dialogs()}
            {move || {
                category
                    .get()
                    .map(|category| {
                        late(LateDialog::Category {
                            open: changing,
                            deleting,
                            category,
                        })
                    })
            }}
        </nav>
    }
}
