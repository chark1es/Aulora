//! Finding cards on every board that someone may see.
use crate::tile::{date, priority_name};
use aulora_api::{
    Id,
    access::Cursor,
    board::{BoardSummary, CardHit, Priority, SearchCards},
};
use aulora_web_shell::{Route, Shell};
use aulora_web_ui::{Show, TextField, Toggle, fresh_id};
use leptos::{prelude::*, task::spawn_local};

#[derive(Clone, PartialEq)]
struct Wanted {
    text: String,
    mine: bool,
    archived: bool,
}

#[component]
pub fn Search(shell: Shell, boards: RwSignal<Option<Vec<BoardSummary>>>) -> impl IntoView {
    let text = RwSignal::new(String::new());
    let (mine, archived) = (RwSignal::new(false), RwSignal::new(false));
    // What the list below belongs to, and how often something was asked.
    let asked = RwSignal::new(None::<Wanted>);
    let round = StoredValue::new(0_u32);
    let hits = RwSignal::new(Vec::<CardHit>::new());
    let next = RwSignal::new(None::<Cursor>);
    let busy = RwSignal::new(false);
    let problem = RwSignal::new(None::<String>);
    let load = move |wanted: Wanted, before: Option<Cursor>| {
        round.update_value(|round| *round += 1);
        let own = round.get_value();
        let first = before.is_none();
        let me = shell.user().get_untracked();
        let question = SearchCards {
            text: wanted.text.clone(),
            board: None,
            assignees: me.into_iter().filter(|_| wanted.mine).collect(),
            unassigned: false,
            labels: vec![],
            priorities: vec![],
            archived: wanted.archived,
            before,
        };
        busy.set(true);
        problem.set(None);
        spawn_local(async move {
            let found = shell.http().ask(&question).await;
            // Something else was asked, or the view is gone.
            if round.try_get_value() != Some(own) {
                return;
            }
            busy.set(false);
            match found {
                Ok(page) => {
                    asked.set(Some(wanted));
                    next.set(page.next);
                    hits.update(|hits| {
                        if first {
                            hits.clear();
                        }
                        hits.extend(page.hits);
                    });
                }
                Err(failure) => problem.set(Some(failure.message)),
            }
        });
    };
    // One that this person has lost meanwhile shows nothing any more, whenever its cards came.
    let shown = Memo::new(move |_| {
        let mut shown = hits.get();
        boards.with(|boards| {
            let is_open = |id: &Id| boards.iter().flatten().any(|board| board.id == *id);
            shown.retain(|hit| is_open(&hit.board));
        });
        shown
    });
    let search = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let wanted = Wanted {
            text: text.get_untracked().trim().to_owned(),
            mine: mine.get_untracked(),
            archived: archived.get_untracked(),
        };
        load(wanted, None);
    };
    let more = move |_| {
        if let Some(wanted) = asked.get_untracked() {
            load(wanted, next.get_untracked());
        }
    };
    // A page can be empty while there are cards that nobody has looked at.
    let state = move || {
        if busy.get() {
            return "Searching…";
        }
        let none = shown.with(Vec::is_empty);
        match (
            asked.with(Option::is_some),
            none,
            next.with(Option::is_some),
        ) {
            (true, true, true) => "Nothing yet. Older cards haven't been searched.",
            (true, true, false) => "No card was found.",
            (true, false, true) => "Older cards haven't been searched yet.",
            _ => "",
        }
    };
    let name = move |board: &Id| {
        boards.with(|boards| {
            let mut all = boards.iter().flatten();
            let found = all.find(|own| own.id == *board);
            found.map(|board| board.name.clone()).unwrap_or_default()
        })
    };
    let row = move |hit: CardHit| {
        let route = Route::Card {
            board: hit.board.clone(),
            card: hit.card.id.clone(),
        };
        let board = hit.board;
        let title = if hit.card.damaged {
            "A card that can't be read".to_owned()
        } else {
            hit.card.title
        };
        let mut facts = vec![];
        if hit.card.priority != Priority::None {
            facts.push(priority_name(hit.card.priority).to_owned());
        }
        facts.extend(hit.card.due_at.map(|at| format!("Due {}", date(at))));
        view! {
            <li>
                <a href=route.to_string()>{title}</a>
                <p class="hint">{move || name(&board)} " " {facts.join(" · ")}</p>
            </li>
        }
    };
    let heading = fresh_id("search");
    view! {
        <section aria-labelledby=heading.clone()>
            <h2 id=heading.clone()>"Find cards"</h2>
            <form role="search" on:submit=search>
                <TextField label="In titles and descriptions" value=text required=false />
                <div class="actions">
                    <Toggle
                        label="Only mine"
                        checked=mine
                        on_change=Callback::new(move |on| mine.set(on))
                    />
                    <Toggle
                        label="Archived ones"
                        checked=archived
                        on_change=Callback::new(move |on| archived.set(on))
                    />
                </div>
                <button class="button" type="submit">
                    "Search all boards"
                </button>
            </form>
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
            <ul role="list" class="rows" aria-label="Cards that were found">
                {move || shown.get().into_iter().map(row).collect_view()}
            </ul>
            <p class="hint" role="status">
                {state}
            </p>
            <Show when=move || next.with(Option::is_some) && !busy.get()>
                <button class="button" type="button" on:click=more>
                    "Go on searching"
                </button>
            </Show>
        </section>
    }
}
