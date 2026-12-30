//! One card beside its board, or in its place on a narrow page.
use crate::{
    card::Whole,
    checklist::Checklist,
    comments::{History, Talk},
    facts::{Clock, Facts, Files, Labels, Links, People},
    menu::{AskToDelete, archive, delete, share},
    model::Open,
    tools::{Tool, form},
    words::Description,
};
use aulora_api::Id;
use aulora_web_shell::Route;
use aulora_web_ui::{Show, fresh_id};
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::HtmlElement;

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
    let id = fresh_id("card");
    let heading = StoredValue::new(id.clone());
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
                // A `NodeRef` for it brings a file of 6 kB that a card needs for nothing else.
                let heading = heading.try_with_value(|id| document().get_element_by_id(id));
                let heading = heading.flatten().map(JsCast::unchecked_into::<HtmlElement>);
                if let Some(heading) = heading {
                    let _ = heading.focus();
                }
            });
        }
        now
    });
    let close = move |_| shell.go(&Route::Board(board.get_value()));
    let naming = RwSignal::new(false);
    let may = Memo::new(move |_| whole.may_edit());
    view! {
        <section class="sheet" aria-labelledby=id.clone()>
            <header>
                <h2 id=id.clone() tabindex="-1">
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
                    {form(
                        open,
                        Tool::Title {
                            whole,
                            now: title,
                            close: Callback::new(move |()| naming.set(false)),
                        },
                    )}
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
    let archive = move |_| {
        archive(shell, whole.id.get_value(), !archived.get_untracked());
    };
    let revision = Callback::new(move |()| {
        whole
            .card
            .with(|card| card.as_ref().map(|card| card.summary.revision))
    });
    let on_yes = Callback::new(move |revision: Option<i64>| {
        // Without one, the card has gone meanwhile.
        if let Some(revision) = revision {
            delete(shell, board.get_value(), whole.id.get_value(), revision);
        }
    });
    view! {
        <div class="actions">
            <button
                class="button"
                type="button"
                on:click=move |_| share(shell, board.get_value(), whole.id.get_value())
            >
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
        <AskToDelete open=asking revision on_yes />
    }
}
