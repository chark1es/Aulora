//! What didn't get in: new cards, and titles that somebody was typing, whose
//! column is gone. They stand above the columns until the person has decided about
//! each of them, as in the apps.
use crate::adding::{Adding, Stray};
use aulora_web_ui::{For, Show, fresh_id};
use aulora_web_workspace::copy;
use leptos::prelude::*;

const STRAYED: &str = "Something that you wrote has lost its column. It stands above the others.";

#[component]
pub fn Strays(adding: Adding) -> impl IntoView {
    let open = adding.open;
    let all = Memo::new(move |_| adding.strays());
    // A place that comes by itself is worth hearing.
    Effect::new(move |before: Option<usize>| {
        let now = all.with(Vec::len);
        if before.is_some_and(|before| now > before) {
            open.shell.say(STRAYED);
        }
        now
    });
    // By their names, for somebody who may add cards.
    let columns = Memo::new(move |_| {
        let may = open.may(|rights| rights.arrange().is_ok());
        let columns = adding.columns().filter(|_| may).unwrap_or_default();
        let columns = columns.into_iter().map(|column| (column.id, column.name));
        columns.collect::<Vec<(String, String)>>()
    });
    let row = move |stray: Stray| {
        let title = StoredValue::new(stray.title.clone());
        // Each button says which one it is about, because all of them have the same.
        let about = move |words: &str| title.with_value(|title| format!("{words}: {title}"));
        let is_going = stray.why.is_none();
        let why = stray.why.clone();
        let shown = stray.title.clone();
        let stray = StoredValue::new(stray);
        let put = move |(id, name): (String, String)| {
            let words = format!("Put into {name}");
            let label = about(&words);
            view! {
                <button
                    class="button"
                    type="button"
                    aria-label=label
                    on:click=move |_| adding.move_to(&stray.get_value(), id.clone())
                >
                    {words}
                </button>
            }
        };
        let actions = move || {
            view! {
                <div class="actions">
                    {move || columns.get().into_iter().map(put).collect_view()}
                    <button
                        class="button"
                        type="button"
                        aria-label=about("Copy")
                        on:click=move |_| copy(open.shell, title.get_value())
                    >
                        "Copy"
                    </button>
                    <button
                        class="button danger"
                        type="button"
                        aria-label=about("Throw it away")
                        on:click=move |_| adding.throw_away(&stray.get_value())
                    >
                        "Throw it away"
                    </button>
                </div>
            }
        };
        view! {
            <li class="tile coming">
                <span>{shown}</span>
                <span class="hint">{why.unwrap_or_else(|| "Adding…".into())}</span>
                {(!is_going).then(actions)}
            </li>
        }
    };
    let heading = fresh_id("strays");
    view! {
        <Show when=move || !all.with(Vec::is_empty)>
            <section class="strays" aria-labelledby=heading.clone()>
                <h2 id=heading.clone()>"What didn't get in"</h2>
                <ul role="list">
                    <For
                        each=move || all.get()
                        key=|stray| (stray.key.clone(), stray.why.clone())
                        children=row
                    />
                </ul>
            </section>
        </Show>
    }
}
