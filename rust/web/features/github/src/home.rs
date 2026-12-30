//! What waits for the reader, and the repositories beside it.
use crate::{hub::hub, item, items::row, repository, short};
use aulora_api::github::{Installation, RefreshQueue, Repository};
use aulora_client_connections::{
    github::{matches, queue, reason},
    words::as_of,
};
use aulora_web_client::page_of;
use aulora_web_connections::offset;
use aulora_web_identity::run;
use aulora_web_shell::{Route, Shell, failed};
use aulora_web_ui::{For, Show, TextField, empty, icon, icons};
use aulora_web_workspace::copy;
use leptos::prelude::*;

/// The reader's repositories, by whom they belong to. It stands beside every page of
/// GitHub, and on the first one if there is no room for that.
pub fn list(shell: Shell) -> AnyView {
    let hub = hub();
    let words = RwSignal::new(String::new());
    let route = shell.route();
    let count = move || {
        let kept = hub.queue.get();
        let groups = kept.map(|kept| {
            let groups = queue(&kept.items);
            groups.iter().map(|(_, items)| items.len()).sum::<usize>()
        });
        groups.filter(|count| *count > 0)
    };
    let link = move |one: Repository| {
        let to = repository(&one.name)?;
        let here = to.clone();
        let mut about = one.name.clone();
        if one.private {
            about.push_str(", private");
        }
        if one.archived {
            about.push_str(", archived");
        }
        Some(view! {
            <li>
                <a
                    href=to.to_string()
                    aria-label=about.clone()
                    title=about
                    aria-current=move || {
                        route.with(|route| route.as_ref() == Some(&here)).then_some("page")
                    }
                >
                    {short(&one)}
                </a>
            </li>
        })
    };
    let group = move |owner: Installation| {
        let id = owner.id;
        let name = owner.account.clone();
        let some = move || {
            let words = words.get();
            hub.repositories.with(|all| {
                let all = all.get(&id).map(|pages| pages.items()).unwrap_or_default();
                let fits = all.iter().filter(|one| matches(one, &words));
                fits.cloned().collect::<Vec<_>>()
            })
        };
        let more = move || {
            hub.repositories
                .with(|all| all.get(&id).and_then(|one| one.next()))
        };
        view! {
            <section>
                <h2>{name.clone()}</h2>
                {owner
                    .suspended
                    .then(|| view! { <p class="hint">"GitHub has paused Aulora’s access here."</p> })}
                <ul role="list" aria-label=format!("Repositories of {name}")>
                    <For each=some key=|one| one.name.clone() let(one)>
                        {link(one)}
                    </For>
                </ul>
                <Show when=move || more().is_some_and(|page| page > 1)>
                    <button
                        class="button"
                        type="button"
                        aria-label=format!("Show more repositories of {name}")
                        disabled=move || hub.is_busy(Some(id))
                        on:click=move |_| {
                            if let Some(page) = more() {
                                hub.load(id, page);
                            }
                        }
                    >
                        "Show more"
                    </button>
                </Show>
            </section>
        }
        .into_any()
    };
    let owners = move || hub.owners.with(|owners| owners.items().to_vec());
    let none = move || {
        hub.owners
            .with(aulora_client_connections::github::Pages::is_empty)
    };
    let next = move || {
        hub.owners
            .with(|owners| owners.next().filter(|_| owners.is_begun()))
    };
    view! {
        <nav class="directory" aria-label="Repositories">
            <a
                href=Route::GitHub.to_string()
                aria-current=move || {
                    route.with(|route| *route == Some(Route::GitHub)).then_some("page")
                }
            >
                "For you"
                {move || count().map(|count| format!(" ({count})"))}
            </a>
            <TextField label="Find a repository" value=words required=false />
            <For each=owners key=|owner| owner.id let(owner)>
                {group(owner)}
            </For>
            <p class="hint" role="status">
                {move || (hub.is_busy(None)).then_some("Loading…")}
            </p>
            <p class="problem" role="alert">
                {move || hub.problem.get()}
            </p>
            <Show when=none>
                <p class="hint">
                    "Aulora can’t see any repository yet. Install its GitHub App where yours are."
                </p>
            </Show>
            <Show when=move || hub.problem.with(Option::is_some)>
                <button
                    class="button"
                    type="button"
                    disabled=move || hub.is_busy(None)
                    on:click=move |_| hub.retry()
                >
                    "Try again"
                </button>
            </Show>
            // Also while something else doesn't come, however long that lasts.
            <Show when=move || {
                let has_problem = hub.problem.with(Option::is_some);
                next().is_some() && !(has_problem && hub.misses_owners())
            }>
                <button
                    class="button"
                    type="button"
                    disabled=move || hub.is_busy(None)
                    on:click=move |_| hub.load_owners(untrack(next).unwrap_or(1))
                >
                    "Show more owners"
                </button>
            </Show>
            {move || {
                hub.install
                    .get()
                    .and_then(page_of)
                    .map(|url| {
                        view! {
                            <a href=url target="_blank" rel="noreferrer">
                                {icon(icons::EXTERNAL)} " Choose repositories at GitHub"
                            </a>
                        }
                    })
            }}
        </nav>
    }
    .into_any()
}

/// Comments that GitHub didn't take. Whoever opens their page finds the words in the field.
fn refused(shell: Shell) -> Option<AnyView> {
    let hub = hub();
    let mut all = hub.going.get();
    all.retain(|one| one.refused.is_some());
    if all.is_empty() {
        return None;
    }
    let rows = all.into_iter().map(|one| {
        let place = format!("{}#{}", one.repository, one.number);
        let link = item(&one.repository, one.kind, one.number).map(|to| {
            view! { <a href=to.to_string()>{place.clone()}</a> }
        });
        let (id, body) = (one.id, one.body);
        let text = body.clone();
        view! {
            <li class="stack">
                <p>{link} " " <span class="hint">{one.refused}</span></p>
                <p class="bio">{text}</p>
                <div class="actions">
                    <button
                        class="button"
                        type="button"
                        aria-label=format!("Copy the comment on {place}")
                        on:click=move |_| copy(shell, body.clone())
                    >
                        "Copy"
                    </button>
                    <button
                        class="button"
                        type="button"
                        aria-label=format!("Discard the comment on {place}")
                        on:click=move |_| hub.forget(&id)
                    >
                        "Discard"
                    </button>
                </div>
            </li>
        }
    });
    let rows = rows.collect_view();
    let title = "Comments that didn’t arrive";
    let all = view! {
        <section class="stack">
            <h2>{title}</h2>
            <ul role="list" aria-label=title>
                {rows}
            </ul>
        </section>
    };
    Some(all.into_any())
}

pub fn home(shell: Shell) -> AnyView {
    let hub = hub();
    let age = move || {
        let now = shell.live().server_time();
        hub.queue.with(|kept| match kept {
            // It says below why there is nothing.
            None if hub.queue_problem.with(Option::is_some) => String::new(),
            None => "Loading…".into(),
            Some(kept) => as_of(kept.synced_at, now, &offset),
        })
    };
    let groups = move || {
        let kept = hub.queue.get()?;
        let groups = queue(&kept.items);
        if groups.is_empty() {
            let none =
                "Nothing waits for you. Reviews, changes and issues that need you show up here.";
            return Some(empty(icons::CHECK, none));
        }
        let group = |(why, items): (_, Vec<&aulora_api::github::Item>)| {
            let rows = items.into_iter().map(|one| {
                let to = item(&one.repository, one.kind, one.number);
                row(shell, one, to, true)
            });
            view! {
                <section class="stack">
                    <h2>{reason(why)}</h2>
                    <ul role="list" class="note-list" aria-label=reason(why)>
                        {rows.collect_view()}
                    </ul>
                </section>
            }
        };
        Some(groups.into_iter().map(group).collect_view().into_any())
    };
    view! {
        <div class="library">
            <header>
                <h1>"GitHub"</h1>
                <button
                    class="button"
                    type="button"
                    on:click=move |_| {
                        // The stream says when there is something new.
                        run(shell, RefreshQueue {}, move |()| shell.say("Asking GitHub…"));
                    }
                >
                    {icon(icons::REFRESH)} "Ask GitHub now"
                </button>
            </header>
            <p class="hint" role="status">
                {age}
            </p>
            {failed(shell, move || hub.queue_problem.get(), move || hub.refresh())}
            {move || refused(shell)}
            {groups}
            <div class="narrow">{list(shell)}</div>
        </div>
    }
    .into_any()
}
