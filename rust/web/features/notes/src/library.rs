//! All notes, by folder and by tag.
use crate::{
    actions::{
        FolderDialog, NewFolder, NewNote, NewTag, NoteDialog, TagDialog, folder_name, note_title,
    },
    search::Search,
    shelf::{ORDERS, Shelf},
};
use aulora_api::{
    Id,
    notes::{Folder, NoteSummary, Tag},
};
use aulora_client_notes::{Branch, Order, Which};
use aulora_web_identity::moment;
use aulora_web_shell::{Route, Shell};
use aulora_web_ui::{Choice, For, Show, empty, follows, fresh_id, icon, icons};
use aulora_web_workspace::workspace;
use leptos::{ev::DragEvent, prelude::*};

/// So many notes are drawn at once, and as many again whenever somebody comes near the end.
/// Thousands of rows would hold up everything else, also the way to another folder.
const STEP: usize = 100;

pub fn library(shell: Shell) -> AnyView {
    let shelf = Shelf::new(shell);
    let which = RwSignal::new(Which::All);
    let order = RwSignal::new(shelf.order());
    // A note on its way to a folder.
    let dragged = RwSignal::new(None::<Id>);
    let (new_note, new_folder, new_tag, searching) = (
        RwSignal::new(false),
        RwSignal::new(false),
        RwSignal::new(false),
        RwSignal::new(false),
    );
    let chosen = RwSignal::new(None::<Id>);
    let (folder, tag) = (RwSignal::new(None::<Folder>), RwSignal::new(None::<Tag>));
    // The dialogs name notes, folders and tags too.
    Effect::new(move |_| {
        if shelf.closed.get() {
            for open in [new_note, new_folder, new_tag, searching] {
                open.set(false);
            }
            chosen.set(None);
            folder.set(None);
            tag.set(None);
        }
    });
    let here = Signal::derive(move || match which.get() {
        Which::Folder(id) => Some(id),
        _ => None,
    });
    Effect::new(move |_| {
        // What was chosen can be deleted by someone else.
        let gone = which.with(|which| match which {
            Which::Folder(id) => shelf.read(|s| s.folder(id).is_none()),
            Which::Tag(id) => shelf.read(|s| s.tags().iter().all(|tag| tag.id != *id)),
            _ => Some(false),
        });
        if gone == Some(true) {
            which.set(Which::All);
        }
    });
    let creates = Memo::new(move |_| shelf.may(|rights| rights.create().is_ok()));
    let edits = Memo::new(move |_| shelf.may(|rights| rights.edit().is_ok()));
    // Something in the dialogs of a note, a folder or a tag is for this person.
    let acts =
        Memo::new(move |_| shelf.may(|rights| rights.edit().is_ok() || rights.delete().is_ok()));
    let here_name = move || {
        let named = which.with(|which| match which {
            Which::All => Some(Some("All notes".to_owned())),
            Which::Unfiled => Some(Some("Without a folder".into())),
            Which::Archived => Some(Some("Archived".into())),
            Which::Folder(id) => shelf.read(|s| s.folder(id).map(|own| folder_name(&own.name))),
            Which::Tag(id) => shelf.read(|s| {
                let tags = s.tags();
                let own = tags.into_iter().find(|tag| tag.id == *id)?;
                Some(own.name.clone())
            }),
        });
        named.flatten().unwrap_or_default()
    };
    let notes = Memo::new(move |_| {
        let order = order.get();
        let found = which.with(|which| {
            shelf.read(|s| {
                let notes = s.sorted(which, order).into_iter();
                notes.cloned().collect::<Vec<_>>()
            })
        });
        found.unwrap_or_default()
    });
    // Of which list, and how many.
    let list = Memo::new(move |_| (which.get(), order.get()));
    let drawn = RwSignal::new((list.get_untracked(), STEP));
    let most =
        move || list.with(|list| drawn.with(|(of, count)| if of == list { *count } else { STEP }));
    // Each step has an end of its own, because one is only noticed once.
    let end = move || {
        let count = most();
        (count < notes.with(Vec::len)).then(|| {
            follows("More notes follow.", move || {
                drawn.try_set((list.get_untracked(), count + STEP));
            })
        })
    };
    let some = move || {
        let most = most();
        notes.with(|notes| notes.iter().take(most).cloned().collect::<Vec<_>>())
    };
    // A row that read the library itself would be drawn again for every change of any note.
    let tags = Memo::new(move |_| {
        let all = shelf.read(|s| s.tags().into_iter().cloned().collect::<Vec<Tag>>());
        all.unwrap_or_default()
    });
    let orders = Signal::stored(
        ORDERS
            .map(|(_, name, words)| (name.to_owned(), words.to_owned()))
            .to_vec(),
    );
    let sorted = Signal::derive(move || {
        let now = order.get();
        let found = ORDERS.into_iter().find(|(own, ..)| *own == now);
        found.map_or("", |(_, name, _)| name).to_owned()
    });
    let sort = Callback::new(move |chosen: String| {
        let found = ORDERS.into_iter().find(|(_, name, _)| *name == chosen);
        if let Some((own, name, _)) = found {
            order.set(own);
            shelf.keep_order(name);
        }
    });
    let loading = move || shelf.read(|_| ()).is_none() && !shelf.closed.get();
    let coming = move || shelf.read(|shelves| shelves.next().is_some()) == Some(true);
    let heading = fresh_id("notes");
    let row = move |note: NoteSummary| {
        view! { <Row note order tags edits acts chosen dragged /> }
    };
    view! {
        <div class="library">
            <header>
                <h1>"Notes"</h1>
                <Show when=move || !shelf.closed.get()>
                    <button class="button" type="button" on:click=move |_| searching.set(true)>
                        "Search"
                    </button>
                </Show>
                <Show when=move || creates.get()>
                    <button
                        class="button primary"
                        type="button"
                        on:click=move |_| new_note.set(true)
                    >
                        "New note"
                    </button>
                    <button class="button" type="button" on:click=move |_| new_folder.set(true)>
                        "New folder"
                    </button>
                </Show>
                <Show when=move || edits.get()>
                    <button class="button" type="button" on:click=move |_| new_tag.set(true)>
                        "New tag"
                    </button>
                </Show>
            </header>
            <Show when=move || shelf.closed.get()>
                <p>"You can't see any notes."</p>
            </Show>
            <Show when=loading>
                <p class="hint" role="status">
                    "Loading…"
                </p>
            </Show>
            <Show when=move || shelf.read(|_| ()).is_some()>
                <div class="shelves">
                    <Places shelf which dragged folder tag acts />
                    <section aria-labelledby=heading.clone()>
                        <h2 id=heading.clone()>{here_name}</h2>
                        // One note has no order.
                        <Show when=move || notes.with(|notes| notes.len() > 1)>
                            <Choice label="Sort by" options=orders value=sorted on_change=sort />
                        </Show>
                        <Show when=move || notes.with(Vec::is_empty) && !coming()>
                            {empty(icons::NOTES, "There is no note here.")}
                        </Show>
                        <ul role="list" class="note-list" aria-labelledby=heading.clone()>
                            <For
                                each=some
                                key=|note| {
                                    (note.id.clone(), note.revision, note.updated_at)
                                }
                                children=row
                            />
                        </ul>
                        {end}
                        <Show when=coming>
                            <p class="hint" role="status">
                                "Loading older notes…"
                            </p>
                        </Show>
                    </section>
                </div>
            </Show>
            <NewNote open=new_note shelf folder=here />
            <NewFolder open=new_folder shelf parent=here />
            <NewTag open=new_tag shelf />
            <NoteDialog shelf chosen />
            <FolderDialog shelf chosen=folder />
            <TagDialog shelf chosen=tag />
            <Search open=searching shelf />
        </div>
    }
    .into_any()
}

#[component]
fn Row(
    note: NoteSummary,
    order: RwSignal<Order>,
    /// All that there are.
    #[prop(into)]
    tags: Signal<Vec<Tag>>,
    edits: Memo<bool>,
    acts: Memo<bool>,
    chosen: RwSignal<Option<Id>>,
    dragged: RwSignal<Option<Id>>,
) -> impl IntoView {
    let id = StoredValue::new(note.id.clone());
    let title = note_title(&note);
    let named = title.clone();
    let editor = note.last_editor.clone();
    let own = note.tags.clone();
    let tags = move || {
        let found = tags.with(|all| {
            let all = all.iter().filter(|tag| own.contains(&tag.id));
            all.cloned().collect::<Vec<Tag>>()
        });
        let label = |tag: Tag| {
            view! {
                <li class="tag label" style=("--label", tag.color)>
                    {tag.name}
                </li>
            }
        };
        found.into_iter().map(label).collect_view()
    };
    let (created, updated) = (note.created_at, note.updated_at);
    // It is the time that the list goes by.
    let time = move || match order.get() {
        Order::Created => format!("Created {}", moment(created)),
        Order::Updated | Order::Title => moment(updated),
    };
    let begin = move |event: DragEvent| {
        if !edits.get_untracked() {
            return;
        }
        // Some browsers drag nothing without data.
        if let Some(data) = event.data_transfer() {
            let _ = data.set_data("text/plain", &id.with_value(ToString::to_string));
        }
        dragged.set(Some(id.get_value()));
    };
    view! {
        <li class="note-row" on:dragstart=begin on:dragend=move |_| dragged.set(None)>
            <a href=Route::Note(note.id).to_string()>{title}</a>
            <p class="hint preview">{note.preview}</p>
            <ul role="list" class="labels" aria-label="Tags">
                {tags}
            </ul>
            <p class="hint">
                {move || workspace().name(&editor)} " · " {time}
            </p>
            <Show when=move || acts.get()>
                <button
                    class="more"
                    type="button"
                    aria-haspopup="dialog"
                    aria-label=format!("Actions for {named}")
                    on:click=move |_| chosen.set(Some(id.get_value()))
                >
                    {icon(icons::MORE)}
                </button>
            </Show>
        </li>
    }
}

/// The folders, the tags and the other views, with how much is in each.
#[component]
fn Places(
    shelf: Shelf,
    which: RwSignal<Which>,
    dragged: RwSignal<Option<Id>>,
    folder: RwSignal<Option<Folder>>,
    tag: RwSignal<Option<Tag>>,
    acts: Memo<bool>,
) -> impl IntoView {
    // A folder takes a note that is dropped on it, and so does "no folder".
    let over = RwSignal::new(None::<Which>);
    let entry = move |own: Which, name: String, depth: usize| {
        let own = StoredValue::new(own);
        let count = Memo::new(move |_| {
            let count = own.with_value(|own| shelf.read(|shelves| shelves.count(own)));
            count.unwrap_or(0)
        });
        let takes = move || {
            let holds = own.with_value(|own| matches!(own, Which::Folder(_) | Which::Unfiled));
            holds && dragged.with_untracked(Option::is_some)
        };
        let drop = move |event: DragEvent| {
            if !takes() {
                return;
            }
            event.prevent_default();
            over.set(None);
            let to = own.with_value(|own| match own {
                Which::Folder(id) => Some(id.clone()),
                _ => None,
            });
            let note = dragged.get_untracked().and_then(|id| shelf.note(&id));
            if let Some(note) = note.filter(|note| note.folder != to) {
                shelf.file(&note, move |_, change| change.folder = Some(to.clone()));
            }
        };
        view! {
            <button
                class="place"
                type="button"
                style=("--depth", depth.to_string())
                aria-current=move || {
                    which.with(|now| own.with_value(|own| now == own)).then_some("true")
                }
                class:over=move || over.with(|o| own.with_value(|own| o.as_ref() == Some(own)))
                on:click=move |_| which.set(own.get_value())
                on:dragover=move |event| {
                    if takes() {
                        event.prevent_default();
                        over.set(Some(own.get_value()));
                    }
                }
                on:dragleave=move |_| over.set(None)
                on:drop=drop
            >
                <span>{name}</span>
                <span class="hint">{move || count.get()}</span>
            </button>
        }
    };
    let tree = Memo::new(move |_| shelf.read(|shelves| shelves.tree()).unwrap_or_default());
    let folders = move |one: Branch| {
        let name = folder_name(&one.folder.name);
        let label = format!("Actions for the folder {name}");
        let own = StoredValue::new(one.folder.clone());
        view! {
            <li class="item">
                {entry(Which::Folder(one.folder.id), name, one.depth)}
                <Show when=move || acts.get()>
                    <button
                        class="more"
                        type="button"
                        aria-haspopup="dialog"
                        aria-label=label.clone()
                        on:click=move |_| folder.set(Some(own.get_value()))
                    >
                        {icon(icons::MORE)}
                    </button>
                </Show>
            </li>
        }
    };
    let tags = Memo::new(move |_| {
        let all = shelf.read(|shelves| shelves.tags().into_iter().cloned().collect::<Vec<Tag>>());
        all.unwrap_or_default()
    });
    let labels = move |one: Tag| {
        let label = format!("Actions for the tag {}", one.name);
        let own = StoredValue::new(one.clone());
        view! {
            <li class="item">
                {entry(Which::Tag(one.id), one.name, 0)}
                <Show when=move || acts.get()>
                    <button
                        class="more"
                        type="button"
                        aria-haspopup="dialog"
                        aria-label=label.clone()
                        on:click=move |_| tag.set(Some(own.get_value()))
                    >
                        {icon(icons::MORE)}
                    </button>
                </Show>
            </li>
        }
    };
    view! {
        <nav class="places" aria-label="Folders and tags">
            {entry(Which::All, "All notes".into(), 0)}
            {entry(Which::Unfiled, "Without a folder".into(), 0)}
            <Show when=move || !tree.with(Vec::is_empty)>
                <h2>"Folders"</h2>
            </Show>
            <ul role="list" aria-label="Folders">
                <For
                    each=move || tree.get()
                    key=|one| (one.folder.id.clone(), one.folder.name.clone(), one.depth)
                    children=folders
                />
            </ul>
            <Show when=move || !tags.with(Vec::is_empty)>
                <h2>"Tags"</h2>
            </Show>
            <ul role="list" aria-label="Tags">
                <For
                    each=move || tags.get()
                    key=|one| (one.id.clone(), one.name.clone(), one.color.clone())
                    children=labels
                />
            </ul>
            {entry(Which::Archived, "Archived".into(), 0)}
        </nav>
    }
}
