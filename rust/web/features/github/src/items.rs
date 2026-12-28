//! The pull requests and issues of one repository.
use crate::{
    item,
    list::{List, foot},
};
use aulora_api::github::{Filter, Item, Items, Kind};
use aulora_client_connections::{
    day::read_moment,
    github::{FILTERS, filter, kind, spoken, state},
    words::ago,
};
use aulora_web_client::Name;
use aulora_web_connections::offset;
use aulora_web_shell::{Route, Shell};
use aulora_web_ui::{For, Show, empty, icon, icons};
use leptos::prelude::*;

/// One of them in a list. `whole` names its repository too.
pub fn row(shell: Shell, one: &Item, to: Option<Route>, whole: bool) -> AnyView {
    let now = shell.live().server_time();
    let place = if whole {
        format!("{}#{}", one.repository, one.number)
    } else {
        format!("#{}", one.number)
    };
    let mut about = vec![place, state(one.state, one.draft).to_owned()];
    about.extend(one.author.as_ref().map(|author| format!("by {author}")));
    let when = read_moment(&one.updated_at).map(|at| ago(at, now, &offset));
    about.extend(when.map(|when| format!("changed {when}")));
    if !one.labels.is_empty() {
        about.push(one.labels.join(", "));
    }
    let title = one.title.clone();
    let link = to.map(|to| {
        view! {
            <a href=to.to_string() aria-label=spoken(one)>
                {title}
            </a>
        }
    });
    view! {
        <li class="note-row">{link} <span class="hint">{about.join(" · ")}</span></li>
    }
    .into_any()
}

pub fn items(shell: Shell, owner: &Name, name: &Name) -> AnyView {
    let repository = format!("{owner}/{name}");
    let own = StoredValue::new(repository.clone());
    let which = RwSignal::new((Kind::Pull, Filter::Open));
    let list = List::<Item>::new();
    // Another choice while a list is on its way is asked for after it.
    let shown = RwSignal::new(None::<(Kind, Filter)>);
    let load = move |page: u32| {
        let (kind, filter) = which.get_untracked();
        shown.set(Some((kind, filter)));
        let repository = own.get_value();
        list.load(
            shell,
            page,
            Items {
                repository,
                kind,
                filter,
                page,
            },
        );
    };
    Effect::new(move |_| {
        let wanted = which.get();
        if !list.busy.get() && shown.get_untracked() != Some(wanted) {
            list.pages
                .set(aulora_client_connections::github::Pages::default());
            load(1);
        }
    });
    let kinds = [Kind::Pull, Kind::Issue].map(|one| {
        let words = if one == Kind::Pull {
            "Pull requests"
        } else {
            "Issues"
        };
        view! {
            <button
                class="button"
                type="button"
                aria-pressed=move || (which.get().0 == one).to_string()
                on:click=move |_| which.update(|which| which.0 = one)
            >
                {words}
            </button>
        }
    });
    let filters = FILTERS.map(|one| {
        view! {
            <button
                class="button"
                type="button"
                aria-pressed=move || (which.get().1 == one).to_string()
                on:click=move |_| which.update(|which| which.1 = one)
            >
                {filter(one)}
            </button>
        }
    });
    let nothing = move || list.is_empty() && !list.busy.get() && list.problem.with(Option::is_none);
    let more = Signal::derive(move || {
        list.has_more() && (list.problem.with(Option::is_some) || list.pages.with(|p| p.is_begun()))
    });
    let next = move || list.pages.with_untracked(|pages| pages.next().unwrap_or(1));
    let label = move || format!("{} ({})", kind(which.get().0), filter(which.get().1));
    let link = move |one: Item| {
        let to = item(&one.repository, one.kind, one.number);
        row(shell, &one, to, false)
    };
    view! {
        <div class="library">
            <header>
                <h1>{repository.clone()}</h1>
                <a
                    class="button"
                    href=format!("https://github.com/{repository}")
                    target="_blank"
                    rel="noreferrer"
                >
                    "Open on GitHub"
                </a>
                <button
                    class="button"
                    type="button"
                    disabled=move || list.busy.get()
                    on:click=move |_| load(1)
                >
                    {icon(icons::REFRESH)} "Refresh"
                </button>
            </header>
            <div class="actions">{kinds.collect_view()} {filters.collect_view()}</div>
            <p class="hint" role="status">
                {move || list.busy.get().then_some("Loading…")}
            </p>
            <Show when=nothing>
                {empty(icons::GITHUB, "There is nothing like that here.")}
            </Show>
            <ul role="list" class="note-list" aria-label=label>
                <For
                    each=move || list.items()
                    key=|one: &Item| (one.number, one.updated_at.clone())
                    let(one)
                >
                    {link(one)}
                </For>
            </ul>
            {foot(list.busy, list.problem, more, move || load(next()))}
        </div>
    }
    .into_any()
}
