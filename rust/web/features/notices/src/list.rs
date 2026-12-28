//! For you: everything that waits for this person, and the way to each of it.
//!
//! The rules have the list, so it is the same on every device. Few pages show it, so this is a
//! part of its own.
use crate::{goal, rules};
use aulora_client_notices::{Entry, Inbox, Kind, Place as Goal};
use aulora_web_identity::moment;
use aulora_web_shell::{Place, Shell};
use aulora_web_ui::{For, Show, once_drawn};
use aulora_web_workspace::for_members;
use leptos::prelude::*;
use wasm_bindgen::JsCast;

/// The ID of its heading, the heading, and what belongs to it.
type Part = (&'static str, &'static str, fn(&Entry) -> bool);

/// New ones first, then what waits on GitHub, then the rest.
const PARTS: [Part; 3] = [
    ("for-you-new", "New", |one| {
        one.new && one.kind != Kind::Review
    }),
    ("for-you-github", "GitHub", |one| one.kind == Kind::Review),
    ("for-you-earlier", "Earlier", |one| {
        !one.new && one.kind != Kind::Review
    }),
];

pub fn for_you(shell: Shell, _: Option<Place>) -> AnyView {
    for_members(shell, move || {
        view! {
            <div class="page">
                <h1>"For you"</h1>
                {rules::once(shell, list)}
            </div>
        }
        .into_any()
    })
}

fn list() -> AnyView {
    // Only now the rules ask for the words of messages.
    rules::list(true);
    on_cleanup(|| rules::list(false));
    let inbox = Memo::new(|_| rules::inbox().unwrap_or_default());
    let any = move || inbox.with(|all| all.entries.iter().any(|one| one.new && one.can_be_seen));
    let state = move || {
        inbox.with(|all| match all.as_of {
            Some(at) => {
                let at = moment(at);
                format!("You're offline. This is how it was: {at}.")
            }
            None if !all.entries.is_empty() => String::new(),
            None if all.loading => "Loading…".into(),
            None => "Nothing waits for you.".into(),
        })
    };
    let older = move || {
        let (loading, offline) = inbox.with(|all| (all.loading_threads, all.as_of.is_some()));
        if !loading && !offline {
            rules::older();
        }
    };
    view! {
        <p role="status">{state}</p>
        <Show when=move || inbox.with(|all| !all.entries.is_empty())>
            <div class="actions">
                // It stays when it has nothing to do, so that nobody loses their place.
                <button
                    class="button"
                    type="button"
                    aria-disabled=move || (!any()).then_some("true")
                    on:click=move |_| {
                        if any() {
                            rules::see(None);
                        }
                    }
                >
                    "Mark all as seen"
                </button>
            </div>
        </Show>
        {PARTS.map(|(id, name, wanted)| part(inbox, id, name, wanted)).into_iter().collect_view()}
        <Show when=move || inbox.with(|all| all.more_threads)>
            <div class="actions">
                <button
                    class="button"
                    type="button"
                    aria-disabled=move || {
                        inbox
                            .with(|all| all.loading_threads || all.as_of.is_some())
                            .then_some("true")
                    }
                    on:click=move |_| older()
                >
                    {move || {
                        if inbox.with(|all| all.loading_threads) {
                            "Loading…"
                        } else {
                            "Load older threads"
                        }
                    }}
                </button>
            </div>
        </Show>
    }
    .into_any()
}

fn part(
    inbox: Memo<Inbox>,
    id: &'static str,
    name: &'static str,
    wanted: fn(&Entry) -> bool,
) -> AnyView {
    // Only which ones and in what order. Each row follows its own entry, so it stays as it is,
    // with the focus in it, while others change.
    let own = Memo::new(move |_| {
        inbox.with(|all| {
            let own = all.entries.iter().filter(|one| wanted(one));
            own.map(|one| one.id.clone()).collect::<Vec<_>>()
        })
    });
    view! {
        <Show when=move || own.with(|own| !own.is_empty())>
            <section aria-labelledby=id>
                <h2 id=id>{name}</h2>
                <ul role="list" class="rows">
                    <For each=move || own.get() key=Clone::clone let(entry)>
                        {row(inbox, entry)}
                    </For>
                </ul>
            </section>
        </Show>
    }
    .into_any()
}

/// The address of an entry, and whether it leads away from Aulora.
fn way(place: &Goal) -> (Option<String>, bool) {
    match place {
        // GitHub leads from here to an issue too.
        Goal::Review { repository, number } => (
            Some(format!("https://github.com/{repository}/pull/{number}")),
            true,
        ),
        _ => (goal::route(place).map(|route| route.to_string()), false),
    }
}

/// When, how many, and whether it is muted.
fn facts(entry: &Entry) -> String {
    let count = match entry.kind {
        Kind::Thread if entry.count == 1 => Some("1 reply".into()),
        Kind::Thread if entry.count > 1 => Some(format!("{} replies", entry.count)),
        Kind::Message if entry.count > 1 => Some(format!("{} new messages", entry.count)),
        _ => None,
    };
    let all = [
        entry.at.map(moment),
        entry.when.map(|at| format!("Starts: {}", moment(at))),
        count,
        (entry.quiet && entry.kind != Kind::File).then(|| "Muted".into()),
    ];
    let all: Vec<String> = all.into_iter().flatten().collect();
    all.join(" · ")
}

fn row(inbox: Memo<Inbox>, id: String) -> AnyView {
    let own = id.clone();
    let entry =
        Memo::new(move |_| inbox.with(|all| all.entries.iter().find(|one| one.id == own).cloned()));
    let of = move |what: fn(&Entry) -> String| entry.with(|one| one.as_ref().map(what));
    let title = move || of(|one| one.title.clone());
    let text = move || of(|one| one.text.clone().unwrap_or_default());
    let away = move || entry.with(|one| one.as_ref().is_some_and(|one| way(&one.place).1));
    let link = format!("for-you-{id}");
    let named = link.clone();
    let names = StoredValue::new((id.clone(), link.clone()));
    let open = move |_| {
        // The chat has marks of its own, which follow once it was read there.
        let chat = |one: &Entry| matches!(one.kind, Kind::Message | Kind::Mention | Kind::Thread);
        if entry.with_untracked(|one| one.as_ref().is_some_and(|one| one.new && !chat(one))) {
            rules::see(Some(id.clone()));
        }
    };
    let see = move || {
        let (id, link) = names.get_value();
        rules::see(Some(id));
        // The row goes to another part of the list, and the keyboard goes along.
        once_drawn(move || focus(&link));
    };
    view! {
        <li class="row">
            <div>
                <a
                    id=link
                    href=move || entry.with(|one| one.as_ref().and_then(|one| way(&one.place).0))
                    target=move || away().then_some("_blank")
                    rel=move || away().then_some("noopener noreferrer")
                    on:click=open
                >
                    {title}
                </a>
                {move || {
                    text()
                        .filter(|text| !text.is_empty())
                        .map(|text| view! { <p>{text}</p> })
                }}
                <p class="hint">{move || of(facts)}</p>
            </div>
            <Show when=move || {
                entry.with(|one| one.as_ref().is_some_and(|one| one.new && one.can_be_seen))
            }>
                <button
                    class="button"
                    type="button"
                    aria-describedby=named.clone()
                    on:click=move |_| see()
                >
                    "Mark as seen"
                </button>
            </Show>
        </li>
    }
    .into_any()
}

fn focus(id: &str) {
    let found = document().get_element_by_id(id);
    if let Some(found) = found.and_then(|found| found.dyn_into::<web_sys::HtmlElement>().ok()) {
        let _ = found.focus();
    }
}
