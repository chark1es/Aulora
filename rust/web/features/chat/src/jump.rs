//! Going somewhere by its name: a channel, a person, a section, or a search for
//! messages. Ctrl+K opens it, or Cmd+K on a Mac.
use crate::{counts::counts, search::Search};
use aulora_api::{Id, access::ChannelKind};
use aulora_client_chat::mentions::suggest;
use aulora_web_shell::{Part, Route, Section, Shell, piece};
use aulora_web_ui::{Dialog, For, Icon, fresh_id, icon, icons};
use aulora_web_workspace::{Finder, talk_to, workspace};
use leptos::{ev::KeyboardEvent, prelude::*, task::spawn_local};
use std::{cell::Cell, cmp::Reverse};
use wasm_bindgen::JsCast;

const CHANNELS: usize = 8;
const SECTIONS: usize = 4;
const PEOPLE: usize = 5;

thread_local! {
    static OPEN: Cell<Option<RwSignal<bool>>> = const { Cell::new(None) };
}

/// Whether the dialog is open. Set it to open it.
pub(crate) fn opened() -> RwSignal<bool> {
    OPEN.get().expect("begin ran first")
}

fn is_mac() -> bool {
    let platform = window().navigator().platform().unwrap_or_default();
    platform.starts_with("Mac") || platform.starts_with("iP")
}

/// How the keys are written, and how a screen reader is told of them.
pub(crate) fn keys() -> (&'static str, &'static str) {
    if is_mac() {
        ("⌘K", "Meta+K")
    } else {
        ("Ctrl+K", "Control+K")
    }
}

pub(crate) fn begin() {
    let open = RwSignal::new(false);
    OPEN.set(Some(open));
    let mac = is_mac();
    let _ = window_event_listener_untyped("keydown", move |event| {
        let key: &KeyboardEvent = event.unchecked_ref();
        // On a Mac, Ctrl+K deletes the rest of a line.
        let (wanted, other) = if mac {
            (key.meta_key(), key.ctrl_key())
        } else {
            (key.ctrl_key(), key.meta_key())
        };
        let plain = wanted && !other && !key.shift_key() && !key.alt_key();
        // An editor can use the same keys for a link.
        if !plain || !key.key().eq_ignore_ascii_case("k") || event.default_prevented() {
            return;
        }
        // Only for people who are signed in, and never over another dialog.
        if workspace().me().with_untracked(Option::is_none) {
            return;
        }
        event.prevent_default();
        let busy = document().query_selector("dialog[open]").ok().flatten();
        if open.get_untracked() {
            open.set(false);
        } else if busy.is_none() {
            open.set(true);
        }
    });
}

/// Above every view. The dialog is a part, which is drawn once it is wanted.
pub fn above(shell: Shell, part: Part) -> AnyView {
    let open = opened();
    let wanted = Memo::new(move |before: Option<&bool>| before == Some(&true) || open.get());
    (move || wanted.get().then(|| piece(shell, part, "quiet"))).into_any()
}

#[derive(Clone, PartialEq)]
enum Goal {
    Route(Route),
    /// Their conversation, which may not exist yet.
    Person(Id),
    Messages(String),
}

#[derive(Clone, PartialEq)]
struct Entry {
    icon: Icon,
    name: String,
    kind: &'static str,
    goal: Goal,
}

/// Channels and conversations that can be opened, the latest first.
fn channels() -> Vec<Entry> {
    let workspace = workspace();
    let mut all: Vec<_> = workspace.channels().with(|channels| {
        let there = channels.values().filter(|channel| !channel.archived);
        there.cloned().collect()
    });
    all.sort_by_key(|channel| Reverse(counts().of(&channel.id).and_then(|one| one.last_at)));
    let entry = |channel: &aulora_api::access::Channel| {
        let (icon, kind) = match channel.kind {
            ChannelKind::Dm => (icons::PERSON, "conversation"),
            ChannelKind::GroupDm => (icons::PEOPLE, "conversation"),
            ChannelKind::Voice => (icons::SPEAKER, "voice channel"),
            ChannelKind::Announcement => (icons::ANNOUNCE, "channel"),
            _ if channel.private => (icons::LOCK, "private channel"),
            _ => (icons::HASH, "channel"),
        };
        Entry {
            icon,
            name: workspace.title(channel),
            kind,
            goal: Goal::Route(Route::Channel(channel.id.clone())),
        }
    };
    all.iter().map(entry).collect()
}

/// Those whom one has no conversation with yet. The others are in it.
fn people(finder: Finder) -> Vec<Entry> {
    let workspace = workspace();
    let own = workspace.shell().user().get();
    let mut known: Vec<Id> = workspace.channels().with(|channels| {
        let directs = channels.values().filter(|one| one.kind == ChannelKind::Dm);
        directs.flat_map(|one| one.people.clone()).collect()
    });
    known.extend(own);
    let mut found = finder.people.get();
    found.retain(|person| !known.contains(person));
    let entry = |person: Id| Entry {
        icon: icons::PERSON,
        name: workspace.name(&person),
        kind: "person",
        goal: Goal::Person(person),
    };
    found.into_iter().take(PEOPLE).map(entry).collect()
}

fn best(query: &str, all: Vec<Entry>, most: usize) -> Vec<Entry> {
    let places = suggest(query, all.iter().map(|one| one.name.as_str()), most);
    places.into_iter().map(|at| all[at].clone()).collect()
}

/// Draws the dialog.
pub fn jump(shell: Shell) -> AnyView {
    let open = opened();
    let searching = RwSignal::new(false);
    let words = RwSignal::new(String::new());
    view! {
        <Dialog open title="Go to">
            <Choices shell searching words />
        </Dialog>
        <Search open=searching channel=None words />
    }
    .into_any()
}

#[component]
fn Choices(shell: Shell, searching: RwSignal<bool>, words: RwSignal<String>) -> impl IntoView {
    let open = opened();
    let finder = Finder::new();
    let typed = finder.search;
    let sections = StoredValue::new(shell.sections());
    let all = Memo::new(move |_| {
        let query = typed.with(|typed| typed.trim().to_owned());
        let sections = sections.with_value(|sections| {
            let shown = sections.iter().filter(|section| section.shown.get());
            let entry = |section: &Section| Entry {
                icon: section.icon,
                name: section.label.to_owned(),
                kind: "section",
                goal: Goal::Route(section.home.clone()),
            };
            shown.map(entry).collect::<Vec<Entry>>()
        });
        if query.is_empty() {
            let mut all = channels();
            all.truncate(CHANNELS);
            all.extend(sections);
            return all;
        }
        let mut all = best(&query, channels(), CHANNELS);
        all.extend(best(&query, sections, SECTIONS));
        all.extend(people(finder));
        all.push(Entry {
            icon: icons::SEARCH,
            name: format!("Search messages for “{query}”"),
            kind: "",
            goal: Goal::Messages(query),
        });
        all
    });
    let chosen = RwSignal::new(0_usize);
    Effect::new(move |_| {
        typed.track();
        chosen.set(0);
    });
    let at = Memo::new(move |_| chosen.get().min(all.with(Vec::len).saturating_sub(1)));
    let go = move |at: usize| {
        let Some(entry) = all.with_untracked(|all| all.get(at).cloned()) else {
            return;
        };
        open.set(false);
        match entry.goal {
            Goal::Route(route) => shell.go(&route),
            Goal::Person(person) => spawn_local(async move {
                talk_to(vec![person]).await;
            }),
            Goal::Messages(text) => {
                words.set(text);
                searching.set(true);
            }
        }
    };
    let list = StoredValue::new(fresh_id("places"));
    let option = move |at: usize| list.with_value(|list| format!("{list}-{at}"));
    let key = move |event: KeyboardEvent| {
        let count = all.with_untracked(Vec::len);
        if count == 0 || event.is_composing() {
            return;
        }
        let now = at.get_untracked();
        match event.key().as_str() {
            "ArrowDown" => chosen.set((now + 1) % count),
            "ArrowUp" => chosen.set((now + count - 1) % count),
            "Enter" => go(now),
            _ => return,
        }
        event.prevent_default();
        let place = format!("#{}", option(at.get_untracked()));
        if let Ok(Some(row)) = document().query_selector(&place) {
            row.scroll_into_view_with_bool(false);
        }
    };
    let row = move |(own, entry): (usize, Entry)| {
        view! {
            <li
                id=option(own)
                role="option"
                aria-selected=move || (at.get() == own).to_string()
                on:mousedown=move |event| {
                    // The field keeps the focus until the dialog closes.
                    event.prevent_default();
                    go(own);
                }
            >
                {icon(entry.icon)}
                <span class="title">{entry.name}</span>
                <span class="hint">{entry.kind}</span>
            </li>
        }
    };
    view! {
        <div class="field">
            <input
                type="text"
                role="combobox"
                autocomplete="off"
                aria-label="Channel, person or section"
                placeholder="Channel, person or section"
                aria-expanded="true"
                aria-autocomplete="list"
                aria-controls=list.get_value()
                aria-activedescendant=move || option(at.get())
                prop:value=move || typed.get()
                on:input=move |event| typed.set(event_target_value(&event))
                on:keydown=key
            />
        </div>
        <ul role="listbox" class="names goals" aria-label="Where to go" id=list.get_value()>
            <For
                each=move || all.get().into_iter().enumerate()
                key=|(at, entry)| (*at, entry.name.clone(), entry.kind)
                children=row
            />
        </ul>
    }
}
