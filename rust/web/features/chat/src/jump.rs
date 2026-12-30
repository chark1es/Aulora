//! Going somewhere by its name: a channel, a person, a section, or a search for
//! messages. Ctrl+K opens it, or Cmd+K on a Mac.
use crate::{counts::counts, parts, search::Search};
use aulora_api::{Id, access::ChannelKind};
use aulora_client_chat::mentions::suggest;
use aulora_web_client::Link;
use aulora_web_shell::{Route, Section, Shell, piece};
use aulora_web_ui::{Dialog, For, Icon, composes, fresh_id, icon, icons};
use aulora_web_workspace::{Finder, Standing, talk_to, workspace};
use leptos::{ev::KeyboardEvent, prelude::*, task::spawn_local};
use std::{cell::Cell, cmp::Reverse, time::Duration};
use wasm_bindgen::JsCast;

const CHANNELS: usize = 8;
const SECTIONS: usize = 4;
const PEOPLE: usize = 5;
/// So long Enter waits for what the server knows. A refused list never comes.
const PATIENCE: Duration = Duration::from_secs(5);

/// What the field and the list have in common. The field is in the first screen, so that
/// nothing that is typed gets lost, and the list is in a part.
#[derive(Clone, Copy)]
struct Jump {
    open: RwSignal<bool>,
    typed: RwSignal<String>,
    /// The list hears of a key first, once it is here. `true` means that it was used up.
    key: StoredValue<Option<Callback<KeyboardEvent, bool>>>,
    /// The ID of the marked entry.
    marked: RwSignal<Option<String>>,
    /// The ID of the list.
    list: StoredValue<String>,
    /// The search in messages, where one can go too.
    searching: RwSignal<bool>,
    words: RwSignal<String>,
}

thread_local! {
    static JUMP: Cell<Option<Jump>> = const { Cell::new(None) };
}

fn state() -> Jump {
    JUMP.get().expect("begin ran first")
}

/// Whether the dialog is open. Set it to open it.
pub(crate) fn opened() -> RwSignal<bool> {
    state().open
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
    JUMP.set(Some(Jump {
        open,
        typed: RwSignal::new(String::new()),
        key: StoredValue::new(None),
        marked: RwSignal::new(None),
        list: StoredValue::new(fresh_id("places")),
        searching: RwSignal::new(false),
        words: RwSignal::new(String::new()),
    }));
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
        // As soon as the button is there, which can be before the page knows what someone may
        // do. Only for people who are signed in, and never over another dialog.
        let account = workspace().shell().account();
        if account.with_untracked(Option::is_none)
            || workspace().standing().get_untracked() == Standing::Outside
        {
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

/// Above every view.
pub fn above(shell: Shell) -> AnyView {
    let Jump {
        open,
        searching,
        words,
        ..
    } = state();
    view! {
        <Dialog open title="Go to">
            <Field shell />
        </Dialog>
        <Search open=searching channel=None words />
    }
    .into_any()
}

#[component]
fn Field(shell: Shell) -> impl IntoView {
    let jump = state();
    // Each time it begins with an empty field.
    jump.typed.set(String::new());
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
                aria-controls=jump.list.get_value()
                aria-activedescendant=move || jump.marked.get()
                prop:value=move || jump.typed.get()
                on:input=move |event| jump.typed.set(event_target_value(&event))
                on:keydown=move |event| {
                    let key = jump.key.get_value();
                    if key.and_then(|key| key.try_run(event.clone())) == Some(true) {
                        event.prevent_default();
                    }
                }
            />
        </div>
        {piece(shell, parts().jump, "goals")}
    }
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
    let mut found = finder.found();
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

/// The part: the list below the field.
pub fn jump(shell: Shell) -> AnyView {
    view! { <Choices shell /> }.into_any()
}

#[component]
fn Choices(shell: Shell) -> impl IntoView {
    let jump = state();
    let (open, typed) = (jump.open, jump.typed);
    let finder = Finder::of(typed);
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
    // Enter came before the server had said what it knows by that name.
    let waits = RwSignal::new(false);
    // Whether nothing better can come than what is there. Nothing comes without a connection,
    // and no channels for somebody outside the workspace.
    let is_all = move || {
        let workspace = workspace();
        let known = workspace.has_all_channels()
            || workspace.standing().get() == Standing::Outside
            || shell.link().get() == Link::Offline;
        finder.is_settled() && known
    };
    Effect::new(move |_| {
        typed.track();
        chosen.set(0);
        waits.set(false);
    });
    let at = Memo::new(move |_| chosen.get().min(all.with(Vec::len).saturating_sub(1)));
    let go = move |at: usize| {
        let Some(entry) = all.with_untracked(|all| all.get(at).cloned()) else {
            return;
        };
        waits.set(false);
        open.set(false);
        match entry.goal {
            Goal::Route(route) => shell.go(&route),
            Goal::Person(person) => spawn_local(async move {
                talk_to(vec![person]).await;
            }),
            Goal::Messages(text) => {
                jump.words.set(text);
                jump.searching.set(true);
            }
        }
    };
    let option = move |at: usize| jump.list.with_value(|list| format!("{list}-{at}"));
    let key = move |event: KeyboardEvent| {
        let count = all.with_untracked(Vec::len);
        if count == 0 || composes(&event) {
            return false;
        }
        let now = at.get_untracked();
        match event.key().as_str() {
            "ArrowDown" => chosen.set((now + 1) % count),
            "ArrowUp" => chosen.set((now + count - 1) % count),
            "Enter" => {
                // Nothing but the search in messages is there yet. Right after the start the page
                // doesn't even know its own channels.
                let is_alone = count == 1;
                if is_alone && !untrack(is_all) {
                    // A key that is held down doesn't begin the wait anew.
                    if !waits.get_untracked() {
                        waits.set(true);
                    }
                } else {
                    go(now);
                }
            }
            _ => return false,
        }
        let place = format!("#{}", option(at.get_untracked()));
        if let Ok(Some(row)) = document().query_selector(&place) {
            row.scroll_into_view_with_bool(false);
        }
        true
    };
    jump.key.set_value(Some(Callback::new(key)));
    Effect::new(move |_| {
        if waits.get() && is_all() {
            go(at.get_untracked());
        }
    });
    Effect::new(move |_| {
        if !waits.get() {
            return;
        }
        let end = move || go(at.get_untracked());
        if let Ok(timer) = set_timeout_with_handle(end, PATIENCE) {
            on_cleanup(move || timer.clear());
        }
    });
    Effect::new(move |_| jump.marked.set(Some(option(at.get()))));
    on_cleanup(move || {
        jump.key.set_value(None);
        jump.marked.set(None);
    });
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
        <ul role="listbox" class="names goals" aria-label="Where to go" id=jump.list.get_value()>
            <For
                each=move || all.get().into_iter().enumerate()
                key=|(at, entry)| (*at, entry.name.clone(), entry.kind)
                children=row
            />
        </ul>
    }
}
