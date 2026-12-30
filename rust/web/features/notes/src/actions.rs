//! What someone does with a whole note, a folder or a tag.
use crate::shelf::Shelf;
use aulora_api::{
    Id,
    notes::{
        ArchiveNote, CreateFolder, CreateNote, CreateTag, DeleteFolder, DeleteNote, DeleteTag,
        Folder, MoveFolder, NoteSummary, RenameFolder, Tag,
    },
};
use aulora_client_notes::{Retag, Shelves};
use aulora_web_identity::run;
use aulora_web_shell::Route;
use aulora_web_ui::{Choice, Dialog, For, Question, Show, TextField, Toggle};
use leptos::prelude::*;

const FIRST_COLOR: &str = "#c2410c";

/// A folder's name with its depth, for a list of choices.
fn indented(depth: usize, name: &str) -> String {
    format!("{}{}", "\u{2003}".repeat(depth), folder_name(name))
}

pub fn folder_name(name: &str) -> String {
    if name.is_empty() {
        "A folder that can't be read".into()
    } else {
        name.into()
    }
}

pub fn note_title(note: &NoteSummary) -> String {
    if note.damaged {
        "A note that can't be read".into()
    } else {
        note.title.clone()
    }
}

/// Every folder but those that `leave_out` names, with an empty ID for none.
fn places(shelf: Shelf, none: &str, leave_out: impl Fn(&Id) -> bool) -> Vec<(String, String)> {
    let mut all = vec![(String::new(), none.to_owned())];
    let tree = shelf.read(|shelves| shelves.tree()).unwrap_or_default();
    let kept = tree.into_iter().filter(|one| !leave_out(&one.folder.id));
    all.extend(kept.map(|one| {
        (
            one.folder.id.to_string(),
            indented(one.depth, &one.folder.name),
        )
    }));
    all
}

/// Title and folder. The text follows on its own page.
#[component]
pub fn NewNote(open: RwSignal<bool>, shelf: Shelf, folder: Signal<Option<Id>>) -> impl IntoView {
    let shell = shelf.shell;
    let title = RwSignal::new(String::new());
    let create = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let command = CreateNote {
            title: title.get_untracked(),
            body: String::new(),
            folder: folder.get_untracked(),
            tags: vec![],
        };
        let from = shell.route().get_untracked();
        run(shell, command, move |id| {
            title.try_set(String::new());
            open.try_set(false);
            shell.follow(from.as_ref(), &Route::Note(id));
        });
    };
    view! {
        <Dialog open title="New note">
            <form on:submit=create>
                <TextField label="Title" value=title />
                <button class="button primary" type="submit">
                    "Create"
                </button>
            </form>
        </Dialog>
    }
}

#[component]
pub fn NewFolder(open: RwSignal<bool>, shelf: Shelf, parent: Signal<Option<Id>>) -> impl IntoView {
    let name = RwSignal::new(String::new());
    let create = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let command = CreateFolder {
            name: name.get_untracked(),
            parent: parent.get_untracked(),
        };
        run(shelf.shell, command, move |_| {
            name.try_set(String::new());
            open.try_set(false);
        });
    };
    let inside = move || {
        let parent = parent.get()?;
        shelf
            .read(|shelves| shelves.folder(&parent).map(|own| own.name.clone()))
            .flatten()
    };
    view! {
        <Dialog open title="New folder">
            {move || inside().map(|name| view! { <p>"Inside " <strong>{name}</strong></p> })}
            <form on:submit=create>
                <TextField label="Name" value=name />
                <button class="button primary" type="submit">
                    "Create"
                </button>
            </form>
        </Dialog>
    }
}

#[component]
pub fn NewTag(open: RwSignal<bool>, shelf: Shelf) -> impl IntoView {
    let name = RwSignal::new(String::new());
    let color = RwSignal::new(FIRST_COLOR.to_owned());
    let create = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let command = CreateTag {
            name: name.get_untracked(),
            color: color.get_untracked(),
        };
        run(shelf.shell, command, move |_| {
            name.try_set(String::new());
            open.try_set(false);
        });
    };
    view! {
        <Dialog open title="New tag">
            <form on:submit=create>
                <TextField label="Name" value=name />
                <TextField label="Color" kind="color" value=color />
                <button class="button primary" type="submit">
                    "Create"
                </button>
            </form>
        </Dialog>
    }
}

/// Opens while `chosen` has something, and clears it when it closes.
fn follow<T: Clone + Send + Sync + 'static>(chosen: RwSignal<Option<T>>) -> RwSignal<bool> {
    let open = RwSignal::new(false);
    Effect::new(move |_| {
        if chosen.with(Option::is_some) {
            open.set(true);
        }
    });
    Effect::new(move |_| {
        if !open.get() {
            chosen.set(None);
        }
    });
    open
}

/// Folder, tags, archive and deletion of one note.
#[component]
pub fn NoteDialog(
    shelf: Shelf,
    chosen: RwSignal<Option<Id>>,
    /// The revision of the text that stands beside this. It can come after what the list knows, and
    /// nobody deletes a text that they haven't seen.
    #[prop(optional)]
    shown: Option<Signal<Option<i64>>>,
) -> impl IntoView {
    let shell = shelf.shell;
    let open = follow(chosen);
    let note = Memo::new(move |_| chosen.get().and_then(|id| shelf.note(&id)));
    let title = move || note.with(|note| note.as_ref().map(note_title).unwrap_or_default());
    let edits = Memo::new(move |_| shelf.may(|rights| rights.edit().is_ok()));
    let deletes = Memo::new(move |_| shelf.may(|rights| rights.delete().is_ok()));
    let folders = Signal::derive(move || places(shelf, "No folder", |_| false));
    let folder = Signal::derive(move || {
        note.with(|note| {
            let folder = note.as_ref().and_then(|note| note.folder.as_ref());
            folder.map(ToString::to_string).unwrap_or_default()
        })
    });
    let file = Callback::new(move |id: String| {
        let folder = Id::new(id);
        if let Some(note) = note.get_untracked() {
            shelf.file(&note, move |_, change| change.folder = Some(folder.clone()));
        }
    });
    let tags = move || {
        let all = shelf.read(|shelves| shelves.tags().into_iter().cloned().collect::<Vec<Tag>>());
        all.unwrap_or_default()
    };
    let archived = Memo::new(move |_| note.with(|n| n.as_ref().is_some_and(|n| n.archived)));
    let archive = move |_| {
        if let Some(note) = chosen.get_untracked() {
            let archived = !archived.get_untracked();
            run(shell, ArchiveNote { note, archived }, |()| {});
        }
    };
    let asking = RwSignal::new(None::<Id>);
    let sure = follow(asking);
    let about = Callback::new(move |()| {
        let note = shelf.note(&asking.get()?)?;
        let shown = shown.and_then(|shown| shown.get());
        Some((note.id, shown.unwrap_or(note.revision)))
    });
    let delete = Callback::new(move |seen: Option<(Id, i64)>| {
        let Some((note, revision)) = seen else {
            return;
        };
        let revision = Some(revision);
        let from = shell.route().get_untracked();
        let here = from == Some(Route::Note(note.clone()));
        run(shell, DeleteNote { note, revision }, move |()| {
            if here {
                shell.follow(from.as_ref(), &Route::Notes);
            }
        });
    });
    view! {
        <Dialog open title=Signal::derive(title)>
            <Show when=move || edits.get()>
                <Choice label="Folder" options=folders value=folder on_change=file />
                <Show when=move || !tags().is_empty()>
                    <fieldset class="choices-list">
                        <legend>"Tags"</legend>
                        <For
                            each=tags
                            key=|tag| (tag.id.clone(), tag.name.clone())
                            let(tag)
                        >
                            <OneTag shelf note tag />
                        </For>
                    </fieldset>
                </Show>
            </Show>
            <div class="actions">
                <Show when=move || edits.get()>
                    <button class="button" type="button" on:click=archive>
                        {move || if archived.get() { "Restore" } else { "Archive" }}
                    </button>
                </Show>
                <Show when=move || deletes.get()>
                    <button
                        class="button danger"
                        type="button"
                        on:click=move |_| {
                            asking.set(chosen.get_untracked());
                            open.set(false);
                        }
                    >
                        "Delete"
                    </button>
                </Show>
            </div>
        </Dialog>
        <Question
            open=sure
            about
            title="Delete this note?"
            text="Its history goes with it. It can't be brought back. An archived note can."
            action="Delete the note"
            on_yes=delete
        />
    }
}

#[component]
fn OneTag(shelf: Shelf, note: Memo<Option<NoteSummary>>, tag: Tag) -> impl IntoView {
    let id = StoredValue::new(tag.id);
    let on = Signal::derive(move || {
        note.with(|note| {
            let note = note.as_ref();
            note.is_some_and(|note| id.with_value(|id| note.tags.contains(id)))
        })
    });
    let change = Callback::new(move |on: bool| {
        let Some(note) = note.get_untracked() else {
            return;
        };
        let id = id.get_value();
        shelf.file(&note, move |now, change| {
            let mut tags = now.tags.clone();
            tags.retain(|own| *own != id);
            if on {
                tags.push(id.clone());
            }
            change.tags = Some(tags);
        });
    });
    view! { <Toggle label=tag.name checked=on on_change=change /> }
}

/// Name, place and deletion of a folder.
#[component]
pub fn FolderDialog(shelf: Shelf, chosen: RwSignal<Option<Folder>>) -> impl IntoView {
    let shell = shelf.shell;
    let open = follow(chosen);
    let name = RwSignal::new(String::new());
    let id = Memo::new(move |_| chosen.with(|own| own.as_ref().map(|own| own.id.clone())));
    // The folder as someone saw it last.
    let seen = RwSignal::new(None::<Folder>);
    Effect::new(move |_| {
        if let Some(own) = chosen.get() {
            name.set(own.name.clone());
            seen.set(Some(own));
        }
    });
    // The name that somebody else gave it since.
    let renamed = Memo::new(move |_| {
        let seen = seen.get()?;
        let other = |shelves: &Shelves| {
            let other = shelves.folder_since(&seen).renamed?;
            name.with(|name| name.trim() != other)
                .then(|| other.to_owned())
        };
        shelf.read(other).flatten()
    });
    // For a move too: its field always shows where the folder is now.
    let revision = move || {
        let revision = untrack(|| {
            let seen = seen.get()?;
            shelf.read(|shelves| shelves.folder_since(&seen).revision)
        });
        revision.unwrap_or_default()
    };
    let edits = Memo::new(move |_| shelf.may(|rights| rights.edit().is_ok()));
    let deletes = Memo::new(move |_| shelf.may(|rights| rights.delete().is_ok()));
    let send = move || {
        let Some(folder) = id.get_untracked() else {
            return;
        };
        let command = RenameFolder {
            folder,
            revision: revision(),
            name: name.get_untracked(),
        };
        run(shell, command, move |_| {
            open.try_set(false);
        });
    };
    let rename = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if renamed.with_untracked(Option::is_none) {
            send();
        }
    };
    let replace = move |_| {
        let now = untrack(|| {
            let id = id.get()?;
            shelf.read(|shelves| shelves.folder(&id).cloned()).flatten()
        });
        seen.set(now);
        send();
    };
    // Not into itself.
    let places = Signal::derive(move || {
        let own = id.get();
        places(shelf, "At the top", |parent| {
            own.as_ref()
                .is_some_and(|own| shelf.read(|s| s.can_hold(parent, own)) == Some(false))
        })
    });
    let parent = Signal::derive(move || {
        let own = id.get();
        let parent = own.and_then(|own| {
            shelf.read(|shelves| shelves.folder(&own).and_then(|own| own.parent.clone()))
        });
        parent
            .flatten()
            .map(|id| id.to_string())
            .unwrap_or_default()
    });
    let relocate = Callback::new(move |to: String| {
        if let Some(folder) = id.get_untracked() {
            let parent = Id::new(to);
            let command = MoveFolder {
                folder,
                revision: revision(),
                parent,
            };
            run(shell, command, |_| {});
        }
    });
    let empty = Memo::new(move |_| {
        let own = id.get();
        own.is_some_and(|own| shelf.read(|shelves| shelves.is_empty(&own)) == Some(true))
    });
    let delete = move |_| {
        if let Some(folder) = id.get_untracked() {
            let revision = Some(revision());
            run(shell, DeleteFolder { folder, revision }, move |()| {
                open.try_set(false);
            });
        }
    };
    view! {
        <Dialog open title="Folder">
            <Show when=move || edits.get()>
                <form on:submit=rename>
                    <TextField label="Name" value=name />
                    <Show
                        when=move || renamed.with(Option::is_some)
                        fallback=|| {
                            view! {
                                <button class="button primary" type="submit">
                                    "Rename"
                                </button>
                            }
                        }
                    >
                        <div class="theirs" role="status">
                            <p>
                                "Someone else has renamed this folder meanwhile, to "
                                <strong>{move || renamed.get()}</strong>
                            </p>
                            <div class="actions">
                                <button class="button" type="button" on:click=replace>
                                    "Replace it with mine"
                                </button>
                                <button
                                    class="button"
                                    type="button"
                                    on:click=move |_| open.set(false)
                                >
                                    "Take theirs"
                                </button>
                            </div>
                        </div>
                    </Show>
                </form>
                <Choice label="Inside" options=places value=parent on_change=relocate />
            </Show>
            <Show when=move || deletes.get()>
                <Show
                    when=move || empty.get()
                    fallback=|| {
                        view! {
                            <p class="hint">
                                "Only an empty folder can be deleted. Archived notes count."
                            </p>
                        }
                    }
                >
                    <button class="button danger" type="button" on:click=delete>
                        "Delete the folder"
                    </button>
                </Show>
            </Show>
        </Dialog>
    }
}

#[component]
pub fn TagDialog(shelf: Shelf, chosen: RwSignal<Option<Tag>>) -> impl IntoView {
    let shell = shelf.shell;
    let open = follow(chosen);
    let (name, color) = (
        RwSignal::new(String::new()),
        RwSignal::new(FIRST_COLOR.to_owned()),
    );
    Effect::new(move |_| {
        if let Some(own) = chosen.get() {
            name.set(own.name);
            color.set(own.color);
        }
    });
    // It goes over the tag as it was when someone opened this.
    let what = move || {
        let seen = chosen.get()?;
        let (name, color) = (name.get(), color.get());
        shelf.read(|shelves| shelves.retag(&seen, &name, &color))
    };
    let theirs = Memo::new(move |_| match what() {
        Some(Retag::Contested(now, _)) => Some(now),
        _ => None,
    });
    let edits = Memo::new(move |_| shelf.may(|rights| rights.edit().is_ok()));
    let deletes = Memo::new(move |_| shelf.may(|rights| rights.delete().is_ok()));
    let send = move |over_theirs: bool| {
        let command = match untrack(what) {
            Some(Retag::Send(command)) => command,
            Some(Retag::Contested(_, command)) if over_theirs => command,
            Some(Retag::Nothing) => return open.set(false),
            // There is a question about it.
            Some(Retag::Contested(..)) | None => return,
        };
        run(shell, command, move |_| {
            open.try_set(false);
        });
    };
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        send(false);
    };
    let delete = move |_| {
        // The tag as it was when someone opened this, because that is what stands here.
        let Some(seen) = chosen.get_untracked() else {
            return;
        };
        let (tag, revision) = (seen.id, Some(seen.revision));
        run(shell, DeleteTag { tag, revision }, move |()| {
            open.try_set(false);
        });
    };
    view! {
        <Dialog open title="Tag">
            <Show when=move || edits.get()>
                <form on:submit=save>
                    <TextField label="Name" value=name />
                    <TextField label="Color" kind="color" value=color />
                    <Show
                        when=move || theirs.with(Option::is_some)
                        fallback=|| {
                            view! {
                                <button class="button primary" type="submit">
                                    "Save"
                                </button>
                            }
                        }
                    >
                        <div class="theirs" role="status">
                            <p>"Someone else has changed this tag meanwhile. This is theirs:"</p>
                            {move || {
                                theirs
                                    .get()
                                    .map(|tag| {
                                        let code = tag.color.clone();
                                        view! {
                                            <p>
                                                <span class="tag label" style=("--label", tag.color)>
                                                    {tag.name}
                                                </span>
                                                " "
                                                {code}
                                            </p>
                                        }
                                    })
                            }}
                            <div class="actions">
                                <button class="button" type="button" on:click=move |_| send(true)>
                                    "Replace it with mine"
                                </button>
                                <button
                                    class="button"
                                    type="button"
                                    on:click=move |_| open.set(false)
                                >
                                    "Take theirs"
                                </button>
                            </div>
                        </div>
                    </Show>
                </form>
            </Show>
            <Show when=move || deletes.get()>
                <p class="hint">"Deleting it also takes it off every note."</p>
                <button class="button danger" type="button" on:click=delete>
                    "Delete the tag"
                </button>
            </Show>
        </Dialog>
    }
}
