//! What a board shows of a card.
use crate::{drag::Drag, model::Open};
use aulora_api::{
    Id,
    board::{CardSummary, Priority},
};
use aulora_client_board::{Step, day::days_left};
use aulora_web_shell::Route;
use aulora_web_ui::{Show, once_drawn};
use aulora_web_workspace::workspace;
use js_sys::{Date, Object, Reflect};
use leptos::{ev::KeyboardEvent, prelude::*};
use wasm_bindgen::JsCast;
use web_sys::HtmlElement;

pub fn priority_name(priority: Priority) -> &'static str {
    match priority {
        Priority::None => "No priority",
        Priority::Low => "Low",
        Priority::Medium => "Medium",
        Priority::High => "High",
        Priority::Urgent => "Urgent",
    }
}

/// A day of a card in the reader's language. It is the same day everywhere.
pub fn date(at: i64) -> String {
    let options = Object::new();
    for (name, value) in [("day", "numeric"), ("month", "short"), ("timeZone", "UTC")] {
        let _ = Reflect::set(&options, &name.into(), &value.into());
    }
    let date = Date::new(&(at as f64).into());
    String::from(date.to_locale_date_string("default", &options))
}

fn focus(open: Open, id: &Id, part: &'static str) {
    let id = id.clone();
    // It can be further down than its column is drawn.
    open.near.set(Some(id.clone()));
    once_drawn(move || {
        // An ID has only letters, digits, dashes and underscores.
        let place = format!("[data-view]:not([inert]) [data-card=\"{id}\"] {part}");
        let found = document().query_selector(&place).ok().flatten();
        if let Some(found) = found {
            let _ = found.unchecked_into::<HtmlElement>().focus();
        }
    });
}

/// Puts the focus on the card's button for moving, wherever it is now.
pub fn focus_move(open: Open, id: &Id) {
    focus(open, id, ".move");
}

/// The same for the card's title, which opens it.
pub fn focus_card(open: Open, id: &Id) {
    focus(open, id, "a");
}

#[component]
pub fn Tile(
    open: Open,
    board: Id,
    card: Id,
    /// How many there are in its list, if they aren't all drawn. A screen reader says it.
    all: Memo<Option<usize>>,
    may_move: Memo<bool>,
    drag: Drag,
    moving: RwSignal<Option<Id>>,
) -> AnyView {
    let id = StoredValue::new(card.clone());
    let summary = Memo::new(move |_| id.with_value(|id| open.card(id)));
    let part = move |read: fn(&CardSummary) -> String| {
        Memo::new(move |_| summary.with(|card| card.as_ref().map(read).unwrap_or_default()))
    };
    let title = part(|card| {
        if card.damaged {
            "A card that can't be read".into()
        } else {
            card.title.clone()
        }
    });
    let checklist = part(|card| match card.checklist_total {
        0 => String::new(),
        all => format!("{} of {all} done", card.checklist_done),
    });
    let due = part(|card| {
        card.due_at
            .map(|at| format!("Due {}", date(at)))
            .unwrap_or_default()
    });
    let late = Memo::new(move |_| {
        let now = open.shell.live().server_time();
        let due = summary.with(|card| card.as_ref()?.due_at);
        due.is_some_and(|due| days_left(due, now) < 0)
    });
    let priority = part(|card| match card.priority {
        Priority::None => String::new(),
        other => priority_name(other).into(),
    });
    let people = move || {
        let assignees = summary.with(|card| card.as_ref().map(|card| card.assignees.clone()));
        let names: Vec<String> = assignees
            .iter()
            .flatten()
            .map(|user| workspace().name(user))
            .collect();
        names.join(", ")
    };
    let labels = move || {
        let held = summary.with(|card| card.as_ref().map(|card| card.labels.clone()));
        let held = held.unwrap_or_default();
        let all = open.read(|live| live.board().labels.clone());
        all.into_iter()
            .flatten()
            .filter(|label| held.contains(&label.id))
            .map(|label| {
                view! {
                    <li class="tag label" style=("--label", label.color)>
                        {label.name}
                    </li>
                }
            })
            .collect_view()
    };
    let keys = move |event: KeyboardEvent| {
        let step = match event.key().as_str() {
            "ArrowUp" => Step::Up,
            "ArrowDown" => Step::Down,
            "ArrowLeft" => Step::Left,
            "ArrowRight" => Step::Right,
            _ => return,
        };
        if event.ctrl_key() || event.alt_key() || event.meta_key() || event.shift_key() {
            return;
        }
        event.prevent_default();
        id.with_value(|id| {
            open.step(id, step);
            focus_move(open, id);
        });
    };
    let mark = move |text: Memo<String>| {
        view! {
            <Show when=move || !text.with(String::is_empty)>
                <span class="tag">{move || text.get()}</span>
            </Show>
        }
    };
    let href = Route::Card {
        board,
        card: card.clone(),
    };
    view! {
        <li
            class="tile"
            data-card=card.to_string()
            aria-setsize=move || all.get().map(|all| all.to_string())
            class:dragged=move || id.with_value(|id| drag.holds(id))
            class:drop-before=move || id.with_value(|id| drag.is_before(id))
            style=("left", move || id.with_value(|id| drag.left(id)))
            style=("top", move || id.with_value(|id| drag.top(id)))
            style=("width", move || id.with_value(|id| drag.width(id)))
            on:pointerdown=move |event| {
                if may_move.get_untracked() {
                    id.with_value(|id| drag.press(id, &event));
                }
            }
        >
            <a href=href.to_string() draggable="false">
                {move || title.get()}
            </a>
            <ul role="list" class="labels" aria-label="Labels">
                {labels}
            </ul>
            <p class="hint">{people}</p>
            <div class="marks">{mark(priority)} {mark(due)}
                <Show when=move || late.get()>
                    <span class="tag overdue">"Too late"</span>
                </Show> {mark(checklist)}</div>
            <Show when=move || may_move.get()>
                <button
                    class="move"
                    type="button"
                    aria-haspopup="dialog"
                    aria-label=move || format!("Move {}", title.get())
                    title="Move. The arrow keys move it too"
                    on:keydown=keys
                    on:click=move |_| {
                        if !drag.just_dropped() {
                            moving.set(Some(id.get_value()));
                        }
                    }
                >
                    "⠿"
                </button>
            </Show>
        </li>
    }
    .into_any()
}
