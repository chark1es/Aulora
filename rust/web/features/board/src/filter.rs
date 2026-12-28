//! Which cards someone wants to see.
use crate::{
    model::Open,
    tile::priority_name,
    tools::{Tool, dialog},
};
use aulora_api::{Id, board::Priority};
use aulora_client_board::Filter;
use aulora_web_ui::{Dialog, For, Show, TextField, Toggle};
use aulora_web_workspace::workspace;
use leptos::prelude::*;
use std::collections::BTreeSet;

const PRIORITIES: [Priority; 5] = [
    Priority::Urgent,
    Priority::High,
    Priority::Medium,
    Priority::Low,
    Priority::None,
];

/// One more choice, or one less.
fn toggled<T: Ord>(set: &mut BTreeSet<T>, one: T, on: bool) {
    if on {
        set.insert(one);
    } else {
        set.remove(&one);
    }
}

#[component]
pub fn FilterBar(open: Open, filter: RwSignal<Filter>) -> impl IntoView {
    let choosing = RwSignal::new(false);
    let text = RwSignal::new(String::new());
    Effect::new(move |_| {
        let text = text.get();
        if filter.with_untracked(|filter| filter.text != text) {
            filter.update(|filter| filter.text = text);
        }
    });
    let chosen = move || {
        filter.with(|filter| {
            filter.assignees.len()
                + usize::from(filter.unassigned)
                + filter.labels.len()
                + filter.priorities.len()
        })
    };
    view! {
        <div class="filters" role="search">
            <TextField label="Find a card by its title" value=text required=false />
            <button class="button" type="button" on:click=move |_| choosing.set(true)>
                {move || match chosen() {
                    0 => "Filter".to_owned(),
                    count => format!("Filter ({count})"),
                }}
            </button>
            <Show when=move || !filter.with(Filter::is_empty)>
                <button
                    class="button"
                    type="button"
                    on:click=move |_| {
                        text.set(String::new());
                        filter.set(Filter::default());
                    }
                >
                    "Show all cards"
                </button>
            </Show>
        </div>
        {dialog(
            open,
            choosing,
            Tool::Filter {
                board: open,
                filter,
                open: choosing,
            },
        )}
    }
}

/// Loaded with the first use: see `tools.rs`.
#[component]
pub fn FilterDialog(board: Open, filter: RwSignal<Filter>, open: RwSignal<bool>) -> impl IntoView {
    view! {
        <Dialog open title="Show only cards with">
            <Choices open=board filter />
        </Dialog>
    }
}

#[component]
fn Choices(open: Open, filter: RwSignal<Filter>) -> impl IntoView {
    // Whoever has a card here, and not everyone in the workspace.
    let people = Memo::new(move |_| {
        open.read(|live| {
            let columns = live.board().columns.iter();
            columns
                .flat_map(|column| live.column(&column.id))
                .flat_map(|card| card.assignees.clone())
                .collect::<BTreeSet<Id>>()
        })
        .unwrap_or_default()
    });
    let labels = Memo::new(move |_| open.read(|live| live.board().labels.clone()));
    view! {
        <fieldset class="choices-list">
            <legend>"People"</legend>
            <Toggle
                label="Nobody"
                checked=Signal::derive(move || filter.with(|f| f.unassigned))
                on_change=Callback::new(move |on| filter.update(|f| f.unassigned = on))
            />
            <For each=move || people.get() key=Clone::clone let(user)>
                {
                    let (own, named) = (user.clone(), user.clone());
                    view! {
                        <Toggle
                            label=Signal::derive(move || workspace().name(&named))
                            checked=Signal::derive(move || {
                                filter.with(|f| f.assignees.contains(&own))
                            })
                            on_change=Callback::new(move |on| {
                                filter.update(|f| toggled(&mut f.assignees, user.clone(), on));
                            })
                        />
                    }
                }
            </For>
        </fieldset>
        <Show when=move || labels.with(|l| l.as_ref().is_some_and(|l| !l.is_empty()))>
            <fieldset class="choices-list">
                <legend>"Labels"</legend>
                <For
                    each=move || labels.get().unwrap_or_default()
                    key=|label| (label.id.clone(), label.name.clone())
                    let(label)
                >
                    {
                        let (own, id) = (label.id.clone(), label.id);
                        view! {
                            <Toggle
                                label=label.name
                                checked=Signal::derive(move || {
                                    filter.with(|f| f.labels.contains(&own))
                                })
                                on_change=Callback::new(move |on| {
                                    filter.update(|f| toggled(&mut f.labels, id.clone(), on));
                                })
                            />
                        }
                    }
                </For>
            </fieldset>
        </Show>
        <fieldset class="choices-list">
            <legend>"Priority"</legend>
            {PRIORITIES
                .map(|priority| {
                    view! {
                        <Toggle
                            label=priority_name(priority)
                            checked=Signal::derive(move || {
                                filter.with(|f| f.priorities.contains(&priority))
                            })
                            on_change=Callback::new(move |on| {
                                filter
                                    .update(|f| {
                                        f.priorities.retain(|own| *own != priority);
                                        if on {
                                            f.priorities.push(priority);
                                        }
                                    });
                            })
                        />
                    }
                })
                .collect_view()}
        </fieldset>
    }
}
