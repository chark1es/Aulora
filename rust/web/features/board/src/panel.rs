//! One card beside its board, or in its place on a narrow page.
use crate::{
    card::Whole,
    checklist::Checklist,
    comments::{History, Talk},
    facts::{Clock, Facts, Files, Labels, Links, People},
    model::Open,
    words::{Description, LineForm},
};
use aulora_api::{
    Id,
    board::{ArchiveCard, DeleteCard},
};
use aulora_client_board::Change;
use aulora_web_identity::run;
use aulora_web_shell::Route;
use aulora_web_ui::{Confirm, Show, fresh_id};
use aulora_web_workspace::copy;
use leptos::{html, prelude::*};

/// What a card gets from its board, through the context.
#[derive(Clone)]
pub struct Opened {
    pub open: Open,
    pub board: Id,
    pub card: Id,
    pub moving: RwSignal<Option<Id>>,
}

/// Draws the open card. The board has said which one that is.
pub fn card() -> AnyView {
    let Some(opened) = use_context::<Opened>() else {
        return ().into_any();
    };
    let Opened {
        open,
        board,
        card,
        moving,
    } = opened;
    view! { <CardPanel open board card moving /> }.into_any()
}

#[component]
fn CardPanel(open: Open, board: Id, card: Id, moving: RwSignal<Option<Id>>) -> impl IntoView {
    let shell = open.shell;
    let whole = Whole::new(open, card);
    let board = StoredValue::new(board);
    let title = Memo::new(move |_| {
        whole.card.with(|card| {
            let summary = &card.as_ref()?.summary;
            Some(if summary.damaged {
                "A card that can't be read".to_owned()
            } else {
                summary.title.clone()
            })
        })
    });
    let here = Memo::new(move |_| title.with(Option::is_some));
    let heading = NodeRef::<html::H2>::new();
    // Its name isn't known before it is here, and then it is worth hearing.
    Effect::new(move |before: Option<bool>| {
        let now = here.get() || whole.gone.get();
        if now && before != Some(true) {
            request_animation_frame(move || {
                // Someone can have gone into one of its fields already.
                let focused = document().active_element();
                if focused.is_some_and(|one| one.matches(".sheet *") == Ok(true)) {
                    return;
                }
                if let Some(heading) = heading.try_get_untracked().flatten() {
                    let _ = heading.focus();
                }
            });
        }
        now
    });
    let id = fresh_id("card");
    let close = move |_| shell.go(&Route::Board(board.get_value()));
    let naming = RwSignal::new(false);
    let may = Memo::new(move |_| whole.may_edit());
    view! {
        <section class="sheet" aria-labelledby=id.clone()>
            <header>
                <h2 id=id.clone() tabindex="-1" node_ref=heading>
                    {move || {
                        if whole.gone.get() {
                            "Not available".to_owned()
                        } else {
                            title.get().unwrap_or_else(|| "Loading…".into())
                        }
                    }}
                </h2>
                <Show when=move || may.get() && !naming.get()>
                    <button class="button" type="button" on:click=move |_| naming.set(true)>
                        "Rename"
                    </button>
                </Show>
                <button class="button" type="button" on:click=close>
                    "Close card"
                </button>
            </header>
            <Show when=move || whole.gone.get()>
                <p>"This card was deleted, or you can't open it any more."</p>
            </Show>
            <Show when=move || here.get()>
                <Show when=move || naming.get() && may.get()>
                    <LineForm
                        whole
                        label="Title"
                        now=title
                        change=Callback::new(Change::Title)
                        close=Callback::new(move |()| naming.set(false))
                    />
                </Show>
                <Standing whole moving />
                <Description whole />
                <Facts whole />
                <People whole />
                <Labels whole />
                <Checklist whole />
                <Files whole />
                <Links whole />
                <Clock whole />
                <Talk whole />
                <History whole />
                <Ending whole board />
            </Show>
        </section>
    }
}

/// Where the card is, and whether it still is there for the board.
#[component]
fn Standing(whole: Whole, moving: RwSignal<Option<Id>>) -> impl IntoView {
    let column = Memo::new(move |_| {
        let own = whole.id.with_value(|id| whole.open.card(id))?.column;
        whole
            .open
            .read(|live| {
                let columns = &live.board().columns;
                columns
                    .iter()
                    .find(|column| column.id == own)
                    .map(|column| column.name.clone())
            })
            .flatten()
    });
    let archived = Memo::new(move |_| {
        whole
            .card
            .with(|card| card.as_ref().is_some_and(|card| card.summary.archived))
    });
    let moves = Memo::new(move |_| !archived.get() && whole.may_edit());
    view! {
        <div class="row">
            <p>
                {move || column.get().map(|column| format!("In {column}"))}
                <Show when=move || archived.get()>
                    " " <span class="tag">"Archived"</span>
                </Show>
            </p>
            <Show when=move || moves.get()>
                <button
                    class="button"
                    type="button"
                    aria-haspopup="dialog"
                    on:click=move |_| moving.set(Some(whole.id.get_value()))
                >
                    "Move"
                </button>
            </Show>
        </div>
    }
}

/// What concerns the card as one thing.
#[component]
fn Ending(whole: Whole, board: StoredValue<Id>) -> impl IntoView {
    let shell = whole.open.shell;
    let archived = Memo::new(move |_| {
        whole
            .card
            .with(|card| card.as_ref().is_some_and(|card| card.summary.archived))
    });
    let arranges = Memo::new(move |_| whole.open.may(|rights| rights.arrange().is_ok()));
    let deletes = Memo::new(move |_| whole.open.may(|rights| rights.manage().is_ok()));
    let asking = RwSignal::new(false);
    let share = move |_| {
        let route = Route::Card {
            board: board.get_value(),
            card: whole.id.get_value(),
        };
        if let Ok(origin) = window().location().origin() {
            copy(shell, format!("{origin}{route}"));
        }
    };
    let archive = move |_| {
        let command = ArchiveCard {
            card: whole.id.get_value(),
            archived: !archived.get_untracked(),
        };
        run(shell, command, |()| {});
    };
    let delete = Callback::new(move |()| {
        let card = whole.id.get_value();
        let from = shell.route().get_untracked();
        run(shell, DeleteCard { card }, move |()| {
            if let Some(board) = board.try_get_value() {
                shell.follow(from.as_ref(), &Route::Board(board));
            }
        });
    });
    view! {
        <div class="actions">
            <button class="button" type="button" on:click=share>
                "Copy link"
            </button>
            <Show when=move || arranges.get()>
                <button class="button" type="button" on:click=archive>
                    {move || if archived.get() { "Restore" } else { "Archive" }}
                </button>
            </Show>
            <Show when=move || deletes.get()>
                <button class="button danger" type="button" on:click=move |_| asking.set(true)>
                    "Delete"
                </button>
            </Show>
        </div>
        <Confirm
            open=asking
            title="Delete this card?"
            text="Its comments and files go with it. It can't be brought back."
            action="Delete the card"
            on_yes=delete
        />
    }
}
