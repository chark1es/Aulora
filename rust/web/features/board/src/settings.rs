//! What a board is called, its columns and labels, and who can see it.
use crate::{boards::PRIVATE, model::Open};
use aulora_api::{
    Id,
    board::{ArchiveBoard, Board, Column, DeleteBoard, Label, MAX_COLUMNS, MAX_LABELS, ShareBoard},
};
use aulora_client_board::{reordered, rights::Refusal};
use aulora_web_client::new_id;
use aulora_web_identity::run;
use aulora_web_shell::{Part, Route, piece};
use aulora_web_ui::{
    Dialog, For, Question, Show, Text, TextArea, TextField, Toggle, empties, fresh_id, merged,
};
use aulora_web_workspace::choose_people;
use leptos::prelude::*;
use std::collections::BTreeSet;

/// One part of the board, which changes only when that part does.
fn part<T: PartialEq + Default + Send + Sync + 'static>(
    open: Open,
    read: fn(&Board) -> T,
) -> Memo<T> {
    Memo::new(move |_| open.read(|live| read(live.board())).unwrap_or_default())
}

/// What the settings get from their board, through the context.
#[derive(Clone)]
struct Configured(Open);

/// Draws what is in the dialog.
pub fn settings() -> AnyView {
    let Some(Configured(open)) = use_context::<Configured>() else {
        return ().into_any();
    };
    view! { <Settings open /> }.into_any()
}

/// `part` is the one that draws [`settings`].
#[component]
pub fn SettingsButton(open: Open, part: Part) -> impl IntoView {
    let shown = RwSignal::new(false);
    let manages = Memo::new(move |_| open.may(|rights| rights.manage().is_ok()));
    view! {
        <Show when=move || manages.get()>
            <button
                class="button"
                type="button"
                aria-haspopup="dialog"
                on:click=move |_| shown.set(true)
            >
                "Board settings"
            </button>
        </Show>
        <Dialog open=shown title="Board settings">
            {
                provide_context(Configured(open));
                piece(open.shell, part, "stack")
            }
        </Dialog>
    }
}

#[component]
fn Settings(open: Open) -> impl IntoView {
    let changes = Memo::new(move |_| open.may(|rights| rights.change_board().is_ok()));
    let shares = Memo::new(move |_| open.may(|rights| rights.share().is_ok()));
    let archived = part(open, |board| board.archived);
    let damaged =
        Memo::new(move |_| open.may(|rights| rights.change_board() == Err(Refusal::Damaged)));
    view! {
        <Show when=move || archived.get()>
            <p>"This board is archived. Restore it to change it."</p>
        </Show>
        <Show when=move || damaged.get()>
            <p class="problem">"This board can't be read, so nothing can be written over it."</p>
        </Show>
        <Show when=move || changes.get()>
            <Naming open />
            <Columns open />
            <Labels open />
        </Show>
        <Show when=move || shares.get()>
            <Sharing open />
        </Show>
        <Ending open archived />
    }
}

#[component]
fn Naming(open: Open) -> impl IntoView {
    let now = part(open, |board| {
        (board.name.clone(), board.description.clone())
    });
    let (name, description) = now.get_untracked();
    let (name, description) = (Text::new(name), Text::new(description));
    Effect::new(move |_| {
        let (called, described) = now.get();
        name.follow(called);
        description.follow(described);
    });
    open.shell.protect(Signal::derive(move || {
        name.is_changed() || description.is_changed()
    }));
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        // Both texts stand there while somebody has to choose.
        let (Some(called), Some(described)) = (name.ready(), description.ready()) else {
            return;
        };
        open.set(
            |_, change| {
                change.name = name.change();
                change.description = description.change();
            },
            move |done| {
                if done {
                    name.saved(called);
                    description.saved(described);
                    open.shell.say("Saved");
                }
            },
        );
    };
    view! {
        <form on:submit=save>
            <TextField label="Name of the board" value=name.value />
            {name.meanwhile()}
            <TextArea label="What it is for" value=description.value />
            {description.meanwhile()}
            <button class="button primary" type="submit">
                "Save"
            </button>
        </form>
    }
}

#[component]
fn Columns(open: Open) -> impl IntoView {
    let columns = part(open, |board| board.columns.clone());
    let added = RwSignal::new(String::new());
    let add = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let name = added.get_untracked().trim().to_owned();
        if name.is_empty() {
            return;
        }
        let empty = empties(added);
        open.set(
            move |board, change| {
                let mut columns = board.columns.clone();
                columns.push(Column {
                    id: new_id().to_string(),
                    name,
                    wip_limit: None,
                });
                change.columns = Some(columns);
            },
            move |done| {
                if done {
                    empty();
                }
            },
        );
    };
    let heading = fresh_id("columns");
    view! {
        <section class="stack" aria-labelledby=heading.clone()>
            <h3 id=heading.clone()>"Columns"</h3>
            <ul role="list" class="rows" aria-labelledby=heading.clone()>
                <For
                    each=move || columns.get()
                    key=|column| column.id.clone()
                    let(column)
                >
                    <OneColumn open columns column />
                </For>
            </ul>
            <Show when=move || { columns.with(Vec::len) < MAX_COLUMNS }>
                <form class="inline" on:submit=add>
                    <TextField label="New column" value=added required=false />
                    <button class="button" type="submit">
                        "Add column"
                    </button>
                </form>
            </Show>
        </section>
    }
}

#[component]
fn OneColumn(open: Open, columns: Memo<Vec<Column>>, column: Column) -> impl IntoView {
    let written = |limit: Option<u32>| limit.map(|n| n.to_string()).unwrap_or_default();
    let id = StoredValue::new(column.id.clone());
    let own = RwSignal::new(column.name.clone());
    // The fields stay while others change the board, and while a save is on its way.
    let (name, limit) = (Text::new(column.name), Text::new(written(column.wip_limit)));
    Effect::new(move |_| {
        let now = columns.with(|all| id.with_value(|id| all.iter().find(|c| c.id == *id).cloned()));
        if let Some(now) = now {
            own.set(now.name.clone());
            name.follow(now.name);
            limit.follow(written(now.wip_limit));
        }
    });
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let (Some(new_name), Some(new_limit)) = (name.ready(), limit.ready()) else {
            return;
        };
        let (new_name, new_limit) = (new_name.trim().to_owned(), new_limit.trim().to_owned());
        let saved = (new_name.clone(), new_limit.clone());
        open.set(
            |board, change| {
                let mut columns = board.columns.clone();
                let own = columns.iter_mut().find(|c| id.with_value(|id| c.id == *id));
                if let Some(own) = own {
                    own.name = new_name;
                    own.wip_limit = new_limit.parse().ok();
                }
                change.columns = Some(columns);
            },
            move |done| {
                if done {
                    name.saved(saved.0);
                    limit.saved(saved.1);
                    open.shell.say("Saved");
                }
            },
        );
    };
    let at = move || columns.with(|all| id.with_value(|id| all.iter().position(|c| c.id == *id)));
    // The columns after a step to the left or to the right.
    let step = move |left: bool| {
        let at = at()?;
        columns.with(|all| {
            let before = if left {
                Some(all.get(at.checked_sub(1)?)?.id.clone())
            } else {
                all.get(at + 1)?;
                all.get(at + 2).map(|column| column.id.clone())
            };
            id.with_value(|id| reordered(all, id, before.as_deref()))
        })
    };
    let mover = move |text: &'static str, left: bool| {
        view! {
            <button
                class="button"
                type="button"
                aria-disabled=move || step(left).is_none().to_string()
                on:click=move |_| {
                    if let Some(next) = untrack(move || step(left)) {
                        open.set(|_, change| change.columns = Some(next), |_| {});
                    }
                }
            >
                {text}
            </button>
        }
    };
    let remove = move |_| {
        open.set(
            |board, change| {
                let mut columns = board.columns.clone();
                columns.retain(|column| id.with_value(|id| column.id != *id));
                change.columns = Some(columns);
            },
            |_| {},
        );
    };
    view! {
        <li>
            <details>
                <summary>{move || own.get()}</summary>
                <form on:submit=save>
                    <TextField label="Name of the column" value=name.value />
                    {name.meanwhile()}
                    <TextField
                        label="Cards at most (empty for any number)"
                        kind="number"
                        value=limit.value
                        required=false
                    />
                    {limit.meanwhile()}
                    <div class="actions">
                        <button class="button primary" type="submit">
                            "Save column"
                        </button>
                        {mover("To the left", true)} {mover("To the right", false)}
                        <button class="button danger" type="button" on:click=remove>
                            "Remove column"
                        </button>
                    </div>
                </form>
            </details>
        </li>
    }
}

/// `#rrggbb`, as the server wants it and a color field gives it.
const FIRST_COLOR: &str = "#c2410c";

#[component]
fn Labels(open: Open) -> impl IntoView {
    let labels = part(open, |board| board.labels.clone());
    let (name, color) = (
        RwSignal::new(String::new()),
        RwSignal::new(FIRST_COLOR.to_owned()),
    );
    let add = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let (wanted, color) = (
            name.get_untracked().trim().to_owned(),
            color.get_untracked(),
        );
        if wanted.is_empty() {
            return;
        }
        let empty = empties(name);
        open.set(
            move |board, change| {
                let mut labels = board.labels.clone();
                labels.push(Label {
                    id: new_id().to_string(),
                    name: wanted,
                    color,
                });
                change.labels = Some(labels);
            },
            move |done| {
                if done {
                    empty();
                }
            },
        );
    };
    let heading = fresh_id("labels");
    view! {
        <section class="stack" aria-labelledby=heading.clone()>
            <h3 id=heading.clone()>"Labels"</h3>
            <ul role="list" class="rows" aria-labelledby=heading.clone()>
                <For
                    each=move || labels.get()
                    key=|label| label.id.clone()
                    let(label)
                >
                    <OneLabel open labels label />
                </For>
            </ul>
            <Show when=move || { labels.with(Vec::len) < MAX_LABELS }>
                <form on:submit=add>
                    <TextField label="New label" value=name required=false />
                    <TextField label="Color of the new label" kind="color" value=color />
                    <button class="button" type="submit">
                        "Add label"
                    </button>
                </form>
            </Show>
        </section>
    }
}

#[component]
fn OneLabel(open: Open, labels: Memo<Vec<Label>>, label: Label) -> impl IntoView {
    let id = StoredValue::new(label.id.clone());
    let own = RwSignal::new(label.name.clone());
    let shown = RwSignal::new(label.color.clone());
    let (name, color) = (Text::new(label.name), Text::new(label.color));
    Effect::new(move |_| {
        let now = labels.with(|all| id.with_value(|id| all.iter().find(|l| l.id == *id).cloned()));
        if let Some(now) = now {
            own.set(now.name.clone());
            shown.set(now.color.clone());
            name.follow(now.name);
            color.follow(now.color);
        }
    });
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let (Some(new_name), Some(new_color)) = (name.ready(), color.ready()) else {
            return;
        };
        let new_name = new_name.trim().to_owned();
        let saved = (new_name.clone(), new_color.clone());
        open.set(
            |board, change| {
                let mut labels = board.labels.clone();
                let own = labels.iter_mut().find(|l| id.with_value(|id| l.id == *id));
                if let Some(own) = own {
                    own.name = new_name;
                    own.color = new_color;
                }
                change.labels = Some(labels);
            },
            move |done| {
                if done {
                    name.saved(saved.0);
                    color.saved(saved.1);
                    open.shell.say("Saved");
                }
            },
        );
    };
    let remove = move |_| {
        open.set(
            |board, change| {
                let mut labels = board.labels.clone();
                labels.retain(|label| id.with_value(|id| label.id != *id));
                change.labels = Some(labels);
            },
            |_| {},
        );
    };
    view! {
        <li>
            <details>
                <summary>
                    <span class="tag label" style=("--label", move || shown.get())>
                        {move || own.get()}
                    </span>
                </summary>
                <form on:submit=save>
                    <TextField label="Name of the label" value=name.value />
                    {name.meanwhile()}
                    <TextField label="Color" kind="color" value=color.value />
                    {color.meanwhile()}
                    <div class="actions">
                        <button class="button primary" type="submit">
                            "Save label"
                        </button>
                        <button class="button danger" type="button" on:click=remove>
                            "Remove label"
                        </button>
                    </div>
                </form>
            </details>
        </li>
    }
}

/// Whether it is private, and who is on the list.
type Readers = (bool, BTreeSet<Id>);

/// Who can see it now, with what this person has changed since `seen`. The server takes the
/// whole list, so an old one would let somebody in again whom others have just taken off.
fn with_changes(now: &Readers, seen: &Readers, mine: &Readers) -> Readers {
    let private = if mine.0 == seen.0 { now.0 } else { mine.0 };
    (private, merged(&now.1, &seen.1, &mine.1))
}

#[component]
fn Sharing(open: Open) -> impl IntoView {
    let now = part(open, |board| -> Readers {
        (board.private, board.members.iter().cloned().collect())
    });
    let first = now.get_untracked();
    let seen = StoredValue::new(first.clone());
    let sent = StoredValue::new(None::<Readers>);
    let (private, members) = (RwSignal::new(first.0), RwSignal::new(first.1));
    let mine = move || (private.get_untracked(), members.get_untracked());
    let meanwhile = RwSignal::new(false);
    Effect::new(move |_| {
        let now = now.get();
        let (before, own) = (seen.get_value(), mine());
        if now == before {
            return;
        }
        let next = with_changes(&now, &before, &own);
        let is_ours = now == own || sent.with_value(|sent| sent.as_ref() == Some(&now));
        if own != before && !is_ours {
            meanwhile.set(true);
        }
        seen.set_value(now);
        if next.0 != own.0 {
            private.set(next.0);
        }
        if next.1 != own.1 {
            members.set(next.1);
        }
    });
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let about = open.read(|live| (live.board().id.clone(), live.board().revision));
        let Some((board, revision)) = about else {
            return;
        };
        let wanted = with_changes(&now.get_untracked(), &seen.get_value(), &mine());
        sent.set_value(Some(wanted.clone()));
        let command = ShareBoard {
            board,
            revision,
            private: wanted.0,
            members: wanted.1.into_iter().collect(),
        };
        run(open.shell, command, move |_| {
            meanwhile.try_set(false);
            open.shell.say("Saved");
        });
    };
    let heading = fresh_id("sharing");
    view! {
        <section class="stack" aria-labelledby=heading.clone()>
            <h3 id=heading.clone()>"Who can see it"</h3>
            <form on:submit=save>
                <p class="problem" role="alert">
                    {move || {
                        meanwhile
                            .get()
                            .then_some(
                                "Somebody else has changed this meanwhile. You see it as it is now, with your changes. Look at it again before you save.",
                            )
                    }}
                </p>
                <Toggle
                    label=PRIVATE
                    checked=private
                    on_change=Callback::new(move |on| private.set(on))
                />
                <Show when=move || private.get()>
                    <p class="hint">
                        "Whoever you take off here is also taken off the board's cards."
                    </p>
                    {choose_people(members, false)}
                </Show>
                <button class="button primary" type="submit">
                    "Save who can see it"
                </button>
            </form>
        </section>
    }
}

#[component]
fn Ending(open: Open, archived: Memo<bool>) -> impl IntoView {
    let shell = open.shell;
    let asking = RwSignal::new(false);
    let board = StoredValue::new(open.read(|live| live.board().id.clone()));
    let archive = move |_| {
        if let Some(board) = board.get_value() {
            let archived = !archived.get_untracked();
            run(shell, ArchiveBoard { board, archived }, |()| {});
        }
    };
    let revision = Callback::new(move |()| open.read(|live| live.board().revision));
    let delete = Callback::new(move |revision: Option<i64>| {
        if let (Some(board), Some(_)) = (board.get_value(), revision) {
            let from = shell.route().get_untracked();
            run(shell, DeleteBoard { board, revision }, move |()| {
                shell.follow(from.as_ref(), &Route::Boards);
            });
        }
    });
    view! {
        <div class="actions">
            <button class="button" type="button" on:click=archive>
                {move || if archived.get() { "Restore the board" } else { "Archive the board" }}
            </button>
            <button class="button danger" type="button" on:click=move |_| asking.set(true)>
                "Delete the board"
            </button>
        </div>
        <Question
            open=asking
            about=revision
            title="Delete this board?"
            text="All its cards, comments and files go with it. It can't be brought back."
            action="Delete everything"
            on_yes=delete
        />
    }
}
