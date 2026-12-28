//! Choosing an issue or pull request for another feature, such as a card on a board.
use crate::{
    hub::hub,
    list::{List, foot},
};
use aulora_api::{
    connections::Service,
    github::{Filter, Item, Items, Kind},
};
use aulora_client_connections::github::spoken;
use aulora_web_client::Section;
use aulora_web_connections::{Picks, links};
use aulora_web_shell::{Route, Shell};
use aulora_web_ui::{Choice, Show};
use leptos::prelude::*;

/// Whoever opens it provides [`Picks`].
pub fn pick(shell: Shell) -> AnyView {
    let Some(picks) = use_context::<Picks>() else {
        return ().into_any();
    };
    let links = links();
    // Everything of the hub belongs to one account.
    let grant = Memo::new(move |_| links.grant(Service::Github));
    let known = Memo::new(move |_| links.all().is_some());
    (move || {
        if grant.with(Option::is_some) {
            return untrack(|| choices(shell, picks));
        }
        let words = if known.get() {
            "Connect your GitHub account to choose something from it.".to_owned()
        } else {
            links.problem().unwrap_or_else(|| "Loading…".into())
        };
        let to = Route::Settings(Section::new("connections")).to_string();
        view! {
            <p role="status">{words}</p>
            <p>
                <a class="button" href=to>
                    "Connected accounts"
                </a>
            </p>
        }
        .into_any()
    })
    .into_any()
}

fn choices(shell: Shell, picks: Picks) -> AnyView {
    let hub = hub();
    let repository = RwSignal::new(String::new());
    let names = Signal::derive(move || {
        let mut names: Vec<String> = hub.repositories.with(|all| {
            let all = all.values().flat_map(|pages| pages.items());
            all.map(|one| one.name.clone()).collect()
        });
        names.sort_by_key(|name| name.to_lowercase());
        let none = (String::new(), "Choose a repository".to_owned());
        let names = names.into_iter().map(|name| (name.clone(), name));
        std::iter::once(none).chain(names).collect::<Vec<_>>()
    });
    let waiting = move || {
        let queue = hub.queue.get().map(|queue| queue.items);
        let items = queue.into_iter().flatten().map(|one| one.item).collect();
        rows(picks, "What waits for you", items)
    };
    let chosen = move || {
        let name = repository.get();
        (!name.is_empty()).then(|| untrack(|| of(shell, picks, &name)))
    };
    view! {
        <p class="problem" role="alert">
            {move || hub.problem.get()}
        </p>
        <Choice
            label="Repository"
            options=names
            value=repository
            on_change=Callback::new(move |name| repository.set(name))
        />
        {chosen}
        <Show when=move || repository.with(String::is_empty)>{waiting}</Show>
    }
    .into_any()
}

/// What is open in one repository.
fn of(shell: Shell, picks: Picks, repository: &str) -> AnyView {
    [
        (Kind::Issue, "Open issues"),
        (Kind::Pull, "Open pull requests"),
    ]
    .map(|(kind, title)| {
        let list = List::<Item>::new();
        let name = StoredValue::new(repository.to_owned());
        let load = move |page: u32| {
            let fetch = Items {
                repository: name.get_value(),
                kind,
                filter: Filter::Open,
                page,
            };
            list.load(shell, page, fetch);
        };
        load(1);
        let more = Signal::derive(move || list.has_more() || list.problem.with(Option::is_some));
        let next = move || load(list.pages.with_untracked(|pages| pages.next().unwrap_or(1)));
        view! {
            {move || rows(picks, title, list.items())}
            {foot(list.busy, list.problem, more, next)}
        }
    })
    .collect_view()
    .into_any()
}

fn rows(picks: Picks, title: &'static str, items: Vec<Item>) -> Option<AnyView> {
    if items.is_empty() {
        return None;
    }
    let rows = items.into_iter().map(|one| {
        let words = spoken(&one);
        let place = format!(" {}#{}", one.repository, one.number);
        let (title, url) = (one.title, one.url);
        view! {
            <li>
                <button
                    class="place"
                    type="button"
                    aria-label=words
                    on:click=move |_| picks.0.run(url.clone())
                >
                    {title}
                    <span class="hint">{place}</span>
                </button>
            </li>
        }
    });
    let rows = rows.collect_view();
    let all = view! {
        <h3>{title}</h3>
        <ul role="list" aria-label=title>
            {rows}
        </ul>
    };
    Some(all.into_any())
}
