//! What has to be done on a card, line by line.
use crate::{
    card::Whole,
    tools::{Tool, dialog},
    words::LineForm,
};
use aulora_api::board::ChecklistItem;
use aulora_client_board::{Change, ItemChange, Writing};
use aulora_web_client::new_id;
use aulora_web_ui::{Dialog, For, Show, TextField, Toggle, icon, icons};
use leptos::{prelude::*, task::spawn_local};

#[component]
pub fn Checklist(whole: Whole) -> impl IntoView {
    let items = Memo::new(move |_| {
        whole
            .card
            .with(|card| card.as_ref().map(|card| card.checklist.clone()))
            .unwrap_or_default()
    });
    let may = Memo::new(move |_| whole.may_edit());
    let changing = RwSignal::new(None::<String>);
    let open = RwSignal::new(false);
    let heading = aulora_web_ui::fresh_id("checklist");
    let count = move || {
        items.with(|items| match items.len() {
            0 => String::new(),
            all => {
                let done = items.iter().filter(|item| item.done).count();
                format!(" {done} of {all} done")
            }
        })
    };
    let row = move |item: ChecklistItem| {
        let id = StoredValue::new(item.id);
        let own = Memo::new(move |_| {
            items
                .with(|items| id.with_value(|id| items.iter().find(|item| item.id == *id).cloned()))
        });
        let text = move || own.with(|own| own.as_ref().map(|own| own.text.clone()));
        let done = Signal::derive(move || own.with(|own| own.as_ref().is_some_and(|own| own.done)));
        view! {
            <li class="item" class:done=done>
                <Toggle
                    label=Signal::derive(move || text().unwrap_or_default())
                    checked=done
                    disabled=Signal::derive(move || !may.get())
                    on_change=Callback::new(move |done| {
                        let id = id.get_value();
                        whole.apply(Change::Item(ItemChange::Tick { id, done }));
                    })
                />
                <Show when=move || may.get()>
                    <button
                        class="more"
                        type="button"
                        aria-haspopup="dialog"
                        aria-label=move || format!("Actions for {}", text().unwrap_or_default())
                        on:click=move |_| {
                            changing.set(Some(id.get_value()));
                            open.set(true);
                        }
                    >
                        {icon(icons::MORE)}
                    </button>
                </Show>
            </li>
        }
    };
    view! {
        <section aria-labelledby=heading.clone()>
            <h3 id=heading.clone()>"Checklist" <span class="hint">{count}</span></h3>
            <ul role="list" class="checklist" aria-labelledby=heading.clone()>
                <For each=move || items.get() key=|item| item.id.clone() children=row />
            </ul>
            <Show when=move || may.get()>
                <NewItem whole />
            </Show>
            {dialog(
                whole.open,
                open,
                Tool::Item {
                    whole,
                    items,
                    changing,
                    open,
                },
            )}
        </section>
    }
}

/// A line that wasn't added, with the reason, while somebody writes the next one.
#[derive(Clone, PartialEq)]
struct Left {
    id: String,
    text: String,
    why: String,
}

/// The field is free at once for the next line. One that the server refuses comes back.
#[component]
fn NewItem(whole: Whole) -> impl IntoView {
    let text = RwSignal::new(String::new());
    let problem = RwSignal::new(None::<String>);
    let left = RwSignal::new(Vec::<Left>::new());
    let shell = whole.open.shell;
    let add = move |id: String, line: String| {
        spawn_local(async move {
            let change = ItemChange::Add {
                id: id.clone(),
                text: line.clone(),
            };
            let Err(why) = whole.tried(Change::Item(change)).await else {
                return;
            };
            match text.try_with_untracked(String::is_empty) {
                Some(true) => {
                    text.set(line);
                    problem.set(Some(why));
                }
                Some(false) => left.update(|left| {
                    left.push(Left {
                        id,
                        text: line,
                        why,
                    });
                }),
                // The card is closed, and this with it.
                None => shell.tell(format!("“{line}” wasn't added to the checklist. {why}")),
            }
        });
    };
    shell.protect(Signal::derive(move || {
        !left.with(Vec::is_empty) || !text.with(String::is_empty)
    }));
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let wanted = text.get_untracked().trim().to_owned();
        if wanted.is_empty() {
            return;
        }
        problem.set(None);
        text.set(String::new());
        add(new_id().to_string(), wanted);
    };
    let row = move |one: Left| {
        let (id, again) = (one.id.clone(), one.clone());
        let drop = move |id: &str| left.update(|left| left.retain(|own| own.id != id));
        view! {
            <li class="tile coming">
                <span>{one.text}</span>
                <span class="problem" role="alert">
                    {one.why}
                </span>
                <div class="actions">
                    <button
                        class="link"
                        type="button"
                        on:click=move |_| {
                            drop(&again.id);
                            add(again.id.clone(), again.text.clone());
                        }
                    >
                        "Try again"
                    </button>
                    <button class="link" type="button" on:click=move |_| drop(&id)>
                        "Discard"
                    </button>
                </div>
            </li>
        }
    };
    view! {
        <form class="inline" on:submit=submit>
            <TextField label="Add to the checklist" value=text required=false />
            <button class="button" type="submit">
                "Add"
            </button>
        </form>
        <p class="problem" role="alert">
            {move || problem.get()}
        </p>
        <Show when=move || !left.with(Vec::is_empty)>
            <ul role="list" class="stack" aria-label="Lines that weren't added">
                <For each=move || left.get() key=|one| one.id.clone() children=row />
            </ul>
        </Show>
    }
}

/// Everything about one line but its tick. Loaded with the first use: see
/// `tools.rs`.
#[component]
pub fn ItemDialog(
    whole: Whole,
    items: Memo<Vec<ChecklistItem>>,
    changing: RwSignal<Option<String>>,
    open: RwSignal<bool>,
) -> impl IntoView {
    Effect::new(move |_| {
        if !open.get() {
            changing.set(None);
        }
    });
    let place = move || {
        let id = changing.get()?;
        items.with(|items| items.iter().position(|item| item.id == id))
    };
    let now = Signal::derive(move || {
        let id = changing.get()?;
        items.with(|items| {
            let item = items.iter().find(|item| item.id == id)?;
            Some(item.text.clone())
        })
    });
    let write = Callback::new(move |text: Writing| {
        let id = changing.get_untracked().unwrap_or_default();
        Change::Item(ItemChange::Write { id, text })
    });
    // In front of the line above, or of the one after the next.
    let step = move |up: bool| {
        let (Some(at), Some(id)) = (place(), changing.get()) else {
            return None;
        };
        items.with(|items| {
            if up {
                let before = Some(items.get(at.checked_sub(1)?)?.id.clone());
                return Some(ItemChange::Move { id, before });
            }
            items.get(at + 1)?;
            let before = items.get(at + 2).map(|item| item.id.clone());
            Some(ItemChange::Move { id, before })
        })
    };
    let mover = move |text: &'static str, up: bool| {
        view! {
            <button
                class="button"
                type="button"
                aria-disabled=move || step(up).is_none().to_string()
                on:click=move |_| {
                    if let Some(change) = untrack(move || step(up)) {
                        whole.apply(Change::Item(change));
                    }
                }
            >
                {text}
            </button>
        }
    };
    let remove = move |_| {
        if let Some(id) = changing.get_untracked() {
            whole.apply(Change::Item(ItemChange::Remove { id }));
        }
        open.set(false);
    };
    view! {
        <Dialog open title="Checklist item">
            <LineForm
                whole
                label="Text"
                now
                change=write
                close=Callback::new(move |()| open.set(false))
            />
            <div class="actions">
                {mover("Up", true)} {mover("Down", false)}
                <button class="button danger" type="button" on:click=remove>
                    "Remove"
                </button>
            </div>
        </Dialog>
    }
}
