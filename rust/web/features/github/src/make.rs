//! A card on a board, made from an issue or pull request. Whoever sees the board sees its
//! title from then on, so the person reads first what that is.
use crate::list::get;
use aulora_api::{
    Id,
    board::CreateCard,
    github::{GetPreview, Preview},
};
use aulora_client_connections::card::question;
use aulora_web_client::StreamUpdate;
use aulora_web_identity::act;
use aulora_web_shell::{Draft, Route, Shell, failed};
use aulora_web_ui::{Choice, Dialog, Latest, Show, TextField};
use leptos::{prelude::*, task::spawn_local};
use serde_json::Value;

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

/// The ID and the name of each. Everything else of a board and its cards is of no use here,
/// and the code to read it would be a good part of what GitHub weighs.
fn named(all: &Value) -> impl Iterator<Item = (&Value, (String, String))> {
    all.as_array().into_iter().flatten().filter_map(|one| {
        let text = |key: &str| one[key].as_str().map(str::to_owned);
        Some((one, (text("id")?, text("name")?)))
    })
}

fn form(shell: Shell, open: RwSignal<bool>, url: String) -> AnyView {
    let boards = RwSignal::new(None::<Options>);
    let columns = RwSignal::new(Options::new());
    let (board, column) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    // A title that somebody wrote, for as long as it is another one than GitHub has.
    let user = shell.user().get_untracked();
    let stream = format!("user:{}", user.as_ref().map(Id::as_str).unwrap_or_default());
    let draft = Draft::new(shell, stream, format!("card.{url}"));
    let title = RwSignal::new(String::new());
    let preview = RwSignal::new(None::<Preview>);
    // Why nobody can say what others will see.
    let lost = RwSignal::new(None::<String>);
    let problem = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let is_usual = move |own: &str| {
        preview.with(|preview| {
            let preview = preview.as_ref();
            preview.is_some_and(|one| one.shared.title == own)
        })
    };
    draft.keeps(
        move || {
            Some(title.get())
                .filter(|own| !is_usual(own))
                .unwrap_or_default()
        },
        move |left| {
            if left.is_empty() {
                return;
            }
            if title.with(|own| own.is_empty() || is_usual(own)) {
                return title.set(left.to_owned());
            }
            // Something newer is in the field.
            problem.set(Some(format!(
                "You wrote “{left}” here earlier, and no card was made of it."
            )));
        },
    );
    let url = StoredValue::new(url);
    let asks = Latest::default();
    let look = move || {
        let Some(url) = url.try_get_value() else {
            return;
        };
        let asked = asks.begin();
        spawn_local(async move {
            let found = get(shell, &GetPreview { url }).await;
            if !asks.is_last(asked) {
                return;
            }
            let found = match found {
                Ok(found) => found,
                Err(failure) => return lost.set(Some(failure.message)),
            };
            lost.set(None);
            if title.with_untracked(String::is_empty) {
                title.set(found.shared.title.clone());
            }
            preview.set(Some(found));
        });
    };
    look();
    let list = shell.live().subscribe("boards", move |update| {
        if boards.is_disposed() {
            return;
        }
        match update {
            StreamUpdate::Snapshot { data, .. } => {
                let found = named(data).filter(|(one, _)| one["archived"] != true);
                let mut found: Options = found.map(|(_, board)| board).collect();
                found.sort_by_key(|(_, name)| name.to_lowercase());
                if board.with_untracked(String::is_empty)
                    && let Some((first, _)) = found.first()
                {
                    board.set(first.clone());
                }
                for (_, name) in &mut found {
                    if name.is_empty() {
                        "Without a name".clone_into(name);
                    }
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
            if let StreamUpdate::Snapshot { data, .. } = update {
                let all = named(&data["board"]["columns"]);
                let all: Options = all.map(|(_, column)| column).collect();
                // It comes again with each new connection, and then they have chosen already.
                let is_there = column.with_untracked(|own| all.iter().any(|(id, _)| id == own));
                if !is_there {
                    let first = all.first().map(|(id, _)| id.clone());
                    column.set(first.unwrap_or_default());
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
        let forgets = draft.forgets();
        spawn_local(async move {
            let card = act(shell, &command).await;
            if card.is_some() {
                forgets();
            }
            if busy.try_set(false).is_none()
                && let Some(card) = card
            {
                open.set(false);
                shell.go(&Route::Card { board: id, card });
            }
        });
    };
    let names = Signal::derive(move || boards.get().unwrap_or_default());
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
                options=columns
                value=column
                on_change=Callback::new(move |id| column.set(id))
            />
            <TextField label="Title of the card" value=title />
            <Show
                when=move || lost.with(Option::is_some)
                fallback=move || {
                    view! {
                        <p role="status">
                            {move || {
                                sees().unwrap_or_else(|| "Looking what others will see…".into())
                            }}
                        </p>
                    }
                }
            >
                {failed(shell, move || lost.get(), look)}
            </Show>
            <button class="button primary" type="submit" disabled=move || !ready()>
                "Make the card"
            </button>
        </form>
    }
    .into_any()
}
