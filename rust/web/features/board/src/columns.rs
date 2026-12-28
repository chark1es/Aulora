//! One board: its columns side by side.
use crate::{
    drag::Drag,
    filter::FilterBar,
    model::Open,
    panel::Opened,
    settings::SettingsButton,
    tile::{Tile, focus_card, focus_move},
};
use aulora_api::{
    Id,
    board::{Column, CreateCard},
};
use aulora_client_board::{Filter, Slot, Step};
use aulora_web_identity::run;
use aulora_web_shell::{Part, Place, Route, Shell, piece};
use aulora_web_ui::{Dialog, For, Show, TextField};
use leptos::prelude::*;

pub fn board(shell: Shell, place: Place, id: Id, part: Part) -> AnyView {
    let open = Open::new(shell, &id);
    let drag = Drag::new(open);
    let filter = RwSignal::new(Filter::default());
    let moving = RwSignal::new(None::<Id>);
    let route = place.route;
    let card = Memo::new(move |_| match route.get() {
        Route::Card { card, .. } => Some(card),
        _ => None,
    });
    Effect::new(move |before: Option<Option<Id>>| {
        let now = card.get();
        // Back to where the reader came from.
        if let (Some(Some(before)), None) = (before, &now)
            && place.visible.get_untracked()
        {
            focus_card(&before);
        }
        now
    });
    let title = Memo::new(move |_| open.read(|live| live.board().name.clone()));
    Effect::new(move |_| {
        title.track();
        if place.visible.get() {
            shell.retitle();
        }
    });
    Effect::new(move |_| {
        // A hidden board holds no card.
        if !place.visible.get() {
            drag.cancel();
        }
    });
    let ids = Memo::new(move |_| {
        let columns = open.read(|live| live.board().columns.clone());
        columns.unwrap_or_default()
    });
    let id = StoredValue::new(id);
    let shown = move || {
        if open.gone.get() {
            return view! {
                <div class="page">
                    <h1>"Not available"</h1>
                    <p>"This board doesn't exist, or you can't open it any more."</p>
                    <p>
                        <a href=Route::Boards.to_string()>"All boards"</a>
                    </p>
                </div>
            }
            .into_any();
        }
        view! {
            <div class="board" class:split=move || card.get().is_some()>
                <header>
                    <a class="back" href=Route::Boards.to_string()>
                        "All boards"
                    </a>
                    <h1>
                        {move || {
                            title
                                .get()
                                .map_or_else(
                                    || "Board".to_owned(),
                                    |name| {
                                        if name.is_empty() {
                                            "A board that can't be read".into()
                                        } else {
                                            name
                                        }
                                    },
                                )
                        }}
                    </h1>
                    <Show when=move || {
                        open.read(|live| live.board().archived) == Some(true)
                    }>
                        <span class="tag">"Archived"</span>
                    </Show>
                    <FilterBar open filter />
                    <SettingsButton open />
                </header>
                <Show when=move || title.with(Option::is_none)>
                    <p class="hint" role="status">
                        "Loading…"
                    </p>
                </Show>
                <Show when=move || open.behind.get()>
                    <p class="hint" role="status">
                        "Newer changes may be missing. Aulora is asking for them."
                    </p>
                </Show>
                <div class="columns">
                    <For each=move || ids.get() key=|column| column.id.clone() let(column)>
                        <OneColumn open board=id.get_value() column=column.id drag filter moving />
                    </For>
                </div>
                {move || {
                    let board = id.get_value();
                    card.get()
                        .map(|card| {
                            provide_context(Opened { open, board, card, moving });
                            piece(shell, part, "sheet")
                        })
                }}
            </div>
            <MoveDialog open moving />
        }
        .into_any()
    };
    shown.into_any()
}

#[component]
fn OneColumn(
    open: Open,
    board: Id,
    column: String,
    drag: Drag,
    filter: RwSignal<Filter>,
    moving: RwSignal<Option<Id>>,
) -> impl IntoView {
    let id = StoredValue::new(column.clone());
    let about = Memo::new(move |_| {
        open.read(|live| {
            let columns = &live.board().columns;
            id.with_value(|id| columns.iter().find(|own| own.id == *id).cloned())
        })
        .flatten()
    });
    // How many are here, and those that the filter shows.
    let cards = Memo::new(move |_| {
        open.read(|live| {
            let held = id.with_value(|id| live.column(id));
            let shown = filter.with(|filter| {
                let shown = held.iter().filter(|card| filter.shows(card));
                shown.map(|card| card.id.clone()).collect::<Vec<Id>>()
            });
            (held.len(), shown)
        })
        .unwrap_or_default()
    });
    let heading = aulora_web_ui::fresh_id("column");
    let board = StoredValue::new(board);
    view! {
        <section
            class="column"
            data-column=column.clone()
            aria-labelledby=heading.clone()
            class:drop-end=move || id.with_value(|id| drag.is_at_end(id))
        >
            <h2 id=heading.clone()>
                {move || about.with(|about| about.as_ref().map(|about| about.name.clone()))}
                <span class="hint">
                    {move || {
                        let held = cards.with(|(held, _)| *held);
                        let limit = about.with(|about| about.as_ref()?.wip_limit);
                        limit
                            .map_or_else(
                                || format!(" {held}"),
                                |limit| format!(" {held} of at most {limit}"),
                            )
                    }}
                </span>
            </h2>
            <ol role="list" aria-labelledby=heading.clone()>
                <For each=move || cards.get().1 key=Clone::clone let(card)>
                    <Tile open board=board.get_value() card drag moving />
                </For>
            </ol>
            <NewCard open board=board.get_value() column=id.get_value() />
        </section>
    }
}

#[component]
fn NewCard(open: Open, board: Id, column: String) -> impl IntoView {
    let writing = RwSignal::new(false);
    let title = RwSignal::new(String::new());
    let place = StoredValue::new((board, column));
    let node = NodeRef::<leptos::html::Input>::new();
    let create = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let text = title.get_untracked();
        if text.trim().is_empty() {
            return;
        }
        let (board, column) = place.get_value();
        let command = CreateCard {
            board,
            column,
            title: text.clone(),
            github_link: None,
        };
        run(open.shell, command, move |_| {
            // Another title can be written by now.
            if title.try_with_untracked(|now| *now == text) == Some(true) {
                title.set(String::new());
            }
        });
    };
    view! {
        <Show when=move || open.may(|rights| rights.arrange().is_ok())>
            <Show
                when=move || writing.get()
                fallback=move || {
                    view! {
                        <button
                            class="button"
                            type="button"
                            on:click=move |_| {
                                writing.set(true);
                                request_animation_frame(move || {
                                    if let Some(node) = node.try_get_untracked().flatten() {
                                        let _ = node.focus();
                                    }
                                });
                            }
                        >
                            "Add a card"
                        </button>
                    }
                }
            >
                <form on:submit=create>
                    <TextField label="Title of the new card" value=title node />
                    <div class="actions">
                        <button class="button primary" type="submit">
                            "Add"
                        </button>
                        <button class="button" type="button" on:click=move |_| writing.set(false)>
                            "Close"
                        </button>
                    </div>
                </form>
            </Show>
        </Show>
    }
}

/// The same moves as by dragging, for everyone.
#[component]
fn MoveDialog(open: Open, moving: RwSignal<Option<Id>>) -> impl IntoView {
    let shown = RwSignal::new(false);
    let last = StoredValue::new(None::<Id>);
    Effect::new(move |_| {
        if let Some(card) = moving.get() {
            last.set_value(Some(card));
            shown.set(true);
        }
    });
    Effect::new(move |_| {
        if shown.get() {
            return;
        }
        moving.set(None);
        // The card can be in another column now, with a new button.
        if let Some(card) = last.try_update_value(Option::take).flatten() {
            focus_move(&card);
        }
    });
    let title = move || {
        let card = moving.get().and_then(|card| open.card(&card));
        card.map_or_else(|| "Move".to_owned(), |card| format!("Move {}", card.title))
    };
    let here = Memo::new(move |_| {
        let card = moving.get()?;
        open.read(|live| {
            let mut columns = live.board().columns.iter();
            let holds = |column: &&Column| live.column(&column.id).iter().any(|c| c.id == card);
            columns.find(holds).map(|column| column.id.clone())
        })
        .flatten()
    });
    let step = move |step: Step| {
        if let Some(card) = moving.get_untracked() {
            open.step(&card, step);
        }
    };
    let can = move |step: Step| {
        let card = moving.get();
        card.is_some_and(|card| open.read(|live| live.step(&card, step).is_some()) == Some(true))
    };
    let columns = Memo::new(move |_| {
        let columns = open.read(|live| live.board().columns.clone());
        columns.unwrap_or_default()
    });
    view! {
        <Dialog open=shown title=Signal::derive(title)>
            <div class="actions">
                {[
                    ("To the top", Step::Top),
                    ("Up", Step::Up),
                    ("Down", Step::Down),
                    ("To the end", Step::Bottom),
                ]
                    .map(|(text, own)| {
                        view! {
                            <button
                                class="button"
                                type="button"
                                aria-disabled=move || (!can(own)).to_string()
                                on:click=move |_| step(own)
                            >
                                {text}
                            </button>
                        }
                    })
                    .collect_view()}
            </div>
            <ul role="list" class="stack" aria-label="Columns">
                <For each=move || columns.get() key=|own| (own.id.clone(), own.name.clone()) let(own)>
                    {
                        let id = StoredValue::new(own.clone());
                        let is_here = Memo::new(move |_| {
                            here.with(|here| id.with_value(|own| here.as_ref() == Some(&own.id)))
                        });
                        let full = Memo::new(move |_| {
                            let card = moving.get();
                            open.read(|live| {
                                id.with_value(|own| live.is_full(own, card.as_ref()))
                            }) == Some(true)
                        });
                        view! {
                            <li>
                                <button
                                    class="button"
                                    type="button"
                                    aria-pressed=move || is_here.get().to_string()
                                    aria-disabled=move || full.get().to_string()
                                    on:click=move |_| {
                                        let card = moving.get_untracked();
                                        if let Some(card) = card.filter(|_| !is_here.get_untracked())
                                        {
                                            let column = id.with_value(|own| own.id.clone());
                                            open.go(&card, Slot { column, before: None });
                                        }
                                    }
                                >
                                    {own.name}
                                    {move || full.get().then_some(" (full)")}
                                </button>
                            </li>
                        }
                    }
                </For>
            </ul>
        </Dialog>
    }
}
