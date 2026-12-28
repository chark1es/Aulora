//! A card on a board, made from an issue or pull request. Whoever sees the board sees its
//! title from then on, so the person reads first what that is.
use crate::list::get;
use aulora_api::{
    Id,
    board::{BoardSnapshot, BoardSummary, Column, CreateCard},
    github::{GetPreview, Preview},
};
use aulora_client_connections::card::question;
use aulora_web_client::StreamUpdate;
use aulora_web_identity::act;
use aulora_web_shell::{Route, Shell};
use aulora_web_ui::{Choice, Dialog, Show, TextField};
use leptos::{prelude::*, task::spawn_local};
use serde::Deserialize;

#[component]
pub fn MakeCard(
    shell: Shell,
    open: RwSignal<bool>,
    #[prop(into)] url: Signal<String>,
) -> impl IntoView {
    view! {
        <Dialog open title="Make a card">
            {form(shell, open, url.get_untracked())}
        </Dialog>
    }
}

type Options = Vec<(String, String)>;

fn form(shell: Shell, open: RwSignal<bool>, url: String) -> AnyView {
    let boards = RwSignal::new(None::<Vec<BoardSummary>>);
    let columns = RwSignal::new(Vec::<Column>::new());
    let (board, column) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let title = RwSignal::new(String::new());
    let preview = RwSignal::new(None::<Preview>);
    let problem = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let fetch = GetPreview { url: url.clone() };
    spawn_local(async move {
        match get(shell, &fetch).await {
            Ok(found) => {
                if title
                    .try_get_untracked()
                    .is_some_and(|title| title.is_empty())
                {
                    title.set(found.shared.title.clone());
                }
                preview.try_set(Some(found));
            }
            Err(failure) => {
                problem.try_set(Some(failure.message));
            }
        }
    });
    let list = shell.live().subscribe("boards", move |update| {
        if boards.is_disposed() {
            return;
        }
        match update {
            StreamUpdate::Snapshot { data, .. } => {
                let mut found = Vec::<BoardSummary>::deserialize(data).unwrap_or_default();
                found.retain(|board| !board.archived);
                found.sort_by_key(|board| board.name.to_lowercase());
                if board.with_untracked(String::is_empty)
                    && let Some(first) = found.first()
                {
                    board.set(first.id.to_string());
                }
                boards.set(Some(found));
            }
            StreamUpdate::Closed(failure) => {
                boards.set(Some(vec![]));
                problem.set(Some(failure.message.clone()));
            }
            _ => {}
        }
    });
    let list = StoredValue::new_local(Some(list));
    let one = StoredValue::new_local(None);
    let chosen = Memo::new(move |_| Id::new(board.get()));
    Effect::new(move |_| {
        columns.set(vec![]);
        column.set(String::new());
        let Some(id) = chosen.get() else { return };
        let stream = format!("board:{id}");
        let hears = shell.live().subscribe(&stream, move |update| {
            if columns.is_disposed() {
                return;
            }
            if let StreamUpdate::Snapshot { data, .. } = update
                && let Ok(found) = BoardSnapshot::deserialize(data)
            {
                let all = found.board.columns;
                if let Some(first) = all.first() {
                    column.set(first.id.clone());
                }
                columns.set(all);
            }
        });
        one.set_value(Some(hears));
    });
    on_cleanup(move || {
        list.try_set_value(None);
        one.try_set_value(None);
    });
    let url = StoredValue::new(url);
    let make = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let Some(id) = chosen.get_untracked() else {
            return;
        };
        let command = CreateCard {
            board: id.clone(),
            column: column.get_untracked(),
            title: title.get_untracked().trim().to_owned(),
            github_link: Some(url.get_value()),
        };
        busy.set(true);
        spawn_local(async move {
            let card = act(shell, &command).await;
            if busy.try_set(false).is_none()
                && let Some(card) = card
            {
                open.set(false);
                shell.go(&Route::Card { board: id, card });
            }
        });
    };
    let names = Signal::derive(move || -> Options {
        let boards = boards.get().unwrap_or_default();
        let name = |board: BoardSummary| {
            let name = if board.name.is_empty() {
                "Without a name".into()
            } else {
                board.name
            };
            (board.id.to_string(), name)
        };
        boards.into_iter().map(name).collect()
    });
    let places = Signal::derive(move || -> Options {
        let columns = columns.get().into_iter();
        columns.map(|column| (column.id, column.name)).collect()
    });
    let sees = move || {
        let preview = preview.get()?;
        Some(question(&preview, "Everyone who can see the board"))
    };
    let ready = move || {
        !busy.get()
            && preview.with(Option::is_some)
            && !column.with(String::is_empty)
            && !title.with(|title| title.trim().is_empty())
    };
    let none = move || boards.with(|boards| boards.as_ref().is_some_and(Vec::is_empty));
    view! {
        <form on:submit=make>
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
            <Show when=none>
                <p>"There is no board that you can add a card to."</p>
            </Show>
            <Choice
                label="Board"
                options=names
                value=board
                on_change=Callback::new(move |id| board.set(id))
            />
            <Choice
                label="Column"
                options=places
                value=column
                on_change=Callback::new(move |id| column.set(id))
            />
            <TextField label="Title of the card" value=title />
            <p role="status">{move || sees().unwrap_or_else(|| "Looking what others will see…".into())}</p>
            <button class="button primary" type="submit" disabled=move || !ready()>
                "Make the card"
            </button>
        </form>
    }
    .into_any()
}
