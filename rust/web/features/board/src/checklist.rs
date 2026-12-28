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
use leptos::prelude::*;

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

#[component]
fn NewItem(whole: Whole) -> impl IntoView {
    let text = RwSignal::new(String::new());
    let add = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let wanted = text.get_untracked().trim().to_owned();
        if wanted.is_empty() {
            return;
        }
        let id = new_id().to_string();
        whole.apply(Change::Item(ItemChange::Add { id, text: wanted }));
        text.set(String::new());
    };
    view! {
        <form class="inline" on:submit=add>
            <TextField label="Add to the checklist" value=text required=false />
            <button class="button" type="submit">
                "Add"
            </button>
        </form>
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
