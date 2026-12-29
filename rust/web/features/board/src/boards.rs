//! The boards that someone may open.
use crate::{card::board_stream, search::Search};
use aulora_api::{
    Id,
    access::{Addon, Permission},
    board::{BoardChange, BoardSummary, CreateBoard},
    read,
};
use aulora_client_board::received;
use aulora_web_client::StreamUpdate;
use aulora_web_identity::run;
use aulora_web_shell::{Route, Shell};
use aulora_web_ui::{Dialog, For, Show, TextField, Toggle, empty, follow, icons};
use aulora_web_workspace::{choose_people, workspace};
use leptos::prelude::*;
use std::collections::BTreeSet;

/// Whoever manages boards sees every one, also without being on its list.
pub const PRIVATE: &str = "Private: only people you add and whoever manages boards can see it";

pub fn boards(shell: Shell) -> AnyView {
    let list = RwSignal::new(None::<Vec<BoardSummary>>);
    let closed = RwSignal::new(false);
    let subscription = StoredValue::new_local(None);
    // Another role can show or hide boards, and then the list starts again.
    let rights = move || {
        let (me, about) = (workspace().me(), workspace().about());
        let own = me.with(|me| me.as_ref().map(|me| (me.permissions, me.roles.clone())));
        // They can also be switched off for everybody, and on again.
        let there = about.with(|about| {
            let about = about.as_ref()?;
            Some(about.addons.contains(&Addon::Kanban))
        });
        (own, there)
    };
    follow(rights, move || {
        closed.set(false);
        subscription.set_value(Some(shell.live().subscribe("boards", move |update| {
            if list.is_disposed() {
                return;
            }
            match update {
                StreamUpdate::Snapshot { data, .. } => {
                    if let Some(found) = read::<Vec<BoardSummary>>(data) {
                        // Finds what was lost while this browser was closed.
                        let all: Vec<String> =
                            found.iter().map(|board| board_stream(&board.id)).collect();
                        shell.retain("board:", &all.iter().map(String::as_str).collect());
                        list.set(Some(found));
                    }
                }
                StreamUpdate::Event {
                    data: Some(data), ..
                } => {
                    if let Some(change) = read::<BoardChange>(data) {
                        if change.board.is_none() {
                            shell.purge(&[board_stream(&change.id).as_str()]);
                        }
                        list.update(|list| {
                            if let Some(list) = list {
                                received(list, change);
                            }
                        });
                    }
                }
                // Nobody sees their names any more either.
                StreamUpdate::Closed(_) => {
                    shell.retain("board:", &BTreeSet::new());
                    list.set(None);
                    closed.set(true);
                }
                _ => {}
            }
        })));
    });
    on_cleanup(move || {
        subscription.try_set_value(None);
    });
    let old = RwSignal::new(false);
    let shown = move || {
        let mut shown: Vec<BoardSummary> = list.with(|list| {
            let all = list.iter().flatten();
            all.filter(|board| board.archived == old.get())
                .cloned()
                .collect()
        });
        shown.sort_by_key(|board| board.name.to_lowercase());
        shown
    };
    let making = RwSignal::new(false);
    view! {
        <div class="page">
            <h1>"Boards"</h1>
            <Show when=move || closed.get()>
                <p>"You can't see any boards."</p>
            </Show>
            <Show when=move || !closed.get() && list.with(Option::is_none)>
                <p class="hint" role="status">
                    "Loading…"
                </p>
            </Show>
            <Show when=move || list.with(|list| list.as_ref().is_some_and(Vec::is_empty))>
                {empty(icons::BOARD, "There is no board yet.")}
            </Show>
            <ul role="list" class="links" aria-label="Boards">
                <For each=shown key=|board| (board.id.clone(), board.name.clone(), board.private) let(board)>
                    <li class="row">
                        <a href=Route::Board(board.id)
                            .to_string()>
                            {if board.name.is_empty() {
                                "A board that can't be read".to_owned()
                            } else {
                                board.name
                            }}
                        </a>
                        {board.private.then(|| view! { <span class="tag">"Private"</span> })}
                    </li>
                </For>
            </ul>
            <div class="actions">
                <Show when=move || workspace().can(Permission::ManageKanban)>
                    <button
                        class="button primary"
                        type="button"
                        on:click=move |_| making.set(true)
                    >
                        "New board"
                    </button>
                </Show>
                <Show when=move || {
                    old.get() || list.with(|list| list.iter().flatten().any(|b| b.archived))
                }>
                    <Toggle
                        label="Archived boards"
                        checked=old
                        on_change=Callback::new(move |on| old.set(on))
                    />
                </Show>
            </div>
            <NewBoard open=making shell />
            <Search shell boards=list />
        </div>
    }
    .into_any()
}

#[component]
fn NewBoard(open: RwSignal<bool>, shell: Shell) -> impl IntoView {
    let (name, private) = (RwSignal::new(String::new()), RwSignal::new(false));
    let members = RwSignal::new(BTreeSet::<Id>::new());
    Effect::new(move |_| {
        if open.get() {
            name.set(String::new());
            private.set(false);
            members.set(BTreeSet::new());
        }
    });
    let create = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let private = private.get_untracked();
        let members = members.get_untracked().into_iter();
        let command = CreateBoard {
            name: name.get_untracked(),
            private,
            members: members.filter(|_| private).collect(),
        };
        let from = shell.route().get_untracked();
        run(shell, command, move |id| {
            open.try_set(false);
            shell.follow(from.as_ref(), &Route::Board(id));
        });
    };
    view! {
        <Dialog open title="New board">
            <form on:submit=create>
                <TextField label="Name" value=name />
                <Toggle
                    label=PRIVATE
                    checked=private
                    on_change=Callback::new(move |on| private.set(on))
                />
                <Show when=move || private.get()>
                    {choose_people(members, false)}
                </Show>
                <button class="button primary" type="submit">
                    "Create"
                </button>
            </form>
        </Dialog>
    }
}
