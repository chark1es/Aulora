//! Choosing people, and starting a conversation with them.
use crate::workspace;
use aulora_api::{
    Id,
    access::{Cursor, MAX_GROUP, Members, OpenDirect},
};
use aulora_web_identity::act;
use aulora_web_shell::Route;
use aulora_web_ui::{Dialog, TextField, Toggle};
use leptos::{prelude::*, task::spawn_local};
use std::collections::BTreeSet;

/// The members of the workspace as checkboxes, a page at a time.
#[component]
pub fn PeoplePicker(chosen: RwSignal<BTreeSet<Id>>) -> impl IntoView {
    let shell = workspace().shell();
    let people = RwSignal::new(Vec::<Id>::new());
    let next = RwSignal::new(None::<Cursor>);
    let problem = RwSignal::new(None::<String>);
    let load = move |after: Option<Cursor>| {
        spawn_local(async move {
            match shell.http().ask(&Members { after }).await {
                Ok(page) => {
                    workspace().learn(&page.items);
                    let own = shell.user().get_untracked();
                    let found = page.items.into_iter().filter(|m| !m.bot).map(|m| m.user);
                    let found: Vec<Id> = found.filter(|id| Some(id) != own.as_ref()).collect();
                    people.try_update(|people| people.extend(found));
                    next.try_set(page.next);
                }
                Err(failure) => {
                    problem.try_set(Some(failure.message));
                }
            }
        });
    };
    load(None);
    let filter = RwSignal::new(String::new());
    let shown = move || {
        let filter = filter.get().to_lowercase();
        let mut shown: Vec<(String, Id)> = people.with(|people| {
            let named = people.iter().map(|id| (workspace().name(id), id.clone()));
            named
                .filter(|(name, _)| name.to_lowercase().contains(filter.trim()))
                .collect()
        });
        shown.sort();
        shown
    };
    view! {
        <TextField label="Filter by name" value=filter required=false />
        <p class="problem">{move || problem.get()}</p>
        <ul role="list" class="choices-list" aria-label="People">
            {move || {
                shown()
                    .into_iter()
                    .map(|(name, id)| {
                        let own = id.clone();
                        let checked = Signal::derive(move || chosen.with(|c| c.contains(&own)));
                        let change = Callback::new(move |on: bool| {
                            chosen
                                .update(|chosen| {
                                    if on {
                                        chosen.insert(id.clone());
                                    } else {
                                        chosen.remove(&id);
                                    }
                                });
                        });
                        view! {
                            <li>
                                <Toggle label=name checked on_change=change />
                            </li>
                        }
                    })
                    .collect_view()
            }}
        </ul>
        <Show when=move || next.with(Option::is_some)>
            <button class="button" type="button" on:click=move |_| load(next.get_untracked())>
                "Show more people"
            </button>
        </Show>
    }
}

/// Opens the conversation with these people. The same ones always get the
/// same conversation.
pub(crate) async fn talk_to(users: Vec<Id>) -> bool {
    let shell = workspace().shell();
    let group = users.len() > 1;
    let Some(channel) = act(shell, &OpenDirect { users, group }).await else {
        return false;
    };
    shell.go(&Route::Channel(channel));
    true
}

#[component]
pub fn NewConversation(open: RwSignal<bool>) -> impl IntoView {
    let chosen = RwSignal::new(BTreeSet::<Id>::new());
    Effect::new(move |_| {
        if open.get() {
            chosen.set(BTreeSet::new());
        }
    });
    let count = move || chosen.with(BTreeSet::len);
    let start = move |_| {
        let users = chosen.get_untracked().into_iter().collect();
        spawn_local(async move {
            if talk_to(users).await {
                open.try_set(false);
            }
        });
    };
    view! {
        <Dialog open title="New conversation">
            <PeoplePicker chosen />
            <Show when=move || count() + 1 > MAX_GROUP>
                <p class="problem">{format!("A group has at most {MAX_GROUP} people.")}</p>
            </Show>
            <button
                class="button primary"
                type="button"
                disabled=move || count() == 0 || count() + 1 > MAX_GROUP
                on:click=start
            >
                "Start"
            </button>
        </Dialog>
    }
}
