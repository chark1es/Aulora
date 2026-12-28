//! The lists of files, and adding new ones.
use crate::{
    Inside,
    actions::FileDialog,
    format,
    google::{Shelf as Google, is_connected},
    lists::Lists,
    name,
    saving::{Changes, new_file, once},
    search::Search,
    size,
};
use aulora_api::{
    Id,
    access::{Channel, Permission},
    attachments::Place as Upload,
    files::{Create, File, FilePlace, Shelf},
};
use aulora_client_files::{
    save::Work,
    shelf::{Badge, Entry, badge, entries},
};
use aulora_web_attachments::{Arrived, Care, Pick, PickFolder, Tray, drop_files};
use aulora_web_identity::moment;
use aulora_web_shell::{Place, Route, Shell, piece};
use aulora_web_ui::{For, Show, TextField, fresh_id};
use aulora_web_workspace::workspace;
use leptos::prelude::*;
use std::hash::Hash;

const AT_ONCE: usize = 20;

fn label(shelf: &Shelf) -> String {
    match shelf {
        Shelf::Mine => "My files".into(),
        Shelf::Recent => "Recent".into(),
        Shelf::Deleted => "Deleted".into(),
        Shelf::Channel(id) => {
            let channel = workspace().channel(id);
            channel.map_or_else(|| "A channel".into(), |own| workspace().title(&own))
        }
    }
}

pub fn library(shell: Shell, place: Place, inside: Inside) -> AnyView {
    let connected = is_connected(shell);
    // Whether Google Drive is open in place of a list.
    let abroad = RwSignal::new(false);
    let there = Memo::new(move |_| abroad.get() && connected.get());
    let lists = Lists::new(shell, place.visible);
    let search = Search::new(shell);
    let changed = move || {
        lists.refresh();
        search.again();
    };
    let changes = Changes::new(shell);
    // Those of whole folders, which say themselves how far they are.
    let quiet = Changes::new(shell);
    // The channel that a new file goes to, or nothing for one's own. `None` if
    // this list takes none.
    let target = Memo::new(move |_| match lists.shelf.get() {
        Shelf::Mine | Shelf::Recent => workspace().can(Permission::AttachFiles).then(String::new),
        Shelf::Channel(id) => {
            let takes =
                |own: &Channel| own.permissions.has(Permission::AttachFiles) && !own.archived;
            let channel = workspace().channel(&id).filter(takes);
            channel.map(|_| id.to_string())
        }
        Shelf::Deleted => None,
    });
    let add = Callback::new(move |file: Arrived| {
        let Some(new) = new_file() else { return };
        let place = Id::new(file.about).map_or(FilePlace::Private, FilePlace::Channel);
        let named = file.name.clone();
        let create = Create {
            file: new,
            once: once(),
            format: format(&file.name),
            name: file.name,
            place,
            people: vec![],
            upload: file.id,
        };
        let work = Work::Create(create);
        if let Some(made) = file.made {
            quiet.send_one(work, move |saved| {
                let _ = made.send(saved.map(drop));
                changed();
            });
            return;
        }
        changes.send(work, move |_| {
            shell.say(format!("{named} is among the files now"));
            changed();
        });
    });
    let tray = Tray::new(Upload::Own, AT_ONCE, Some(add));
    Effect::new(move |_| {
        let channel = target.get().unwrap_or_default();
        // Whoever sees the channel can open what is in it.
        tray.care.set_value(if channel.is_empty() {
            Care::Keep
        } else {
            Care::Ask
        });
        tray.about.set_value(channel);
    });
    let adds = Memo::new(move |_| target.with(Option::is_some) && !there.get());

    let chosen = RwSignal::new(None::<Id>);
    let open = RwSignal::new(false);
    let file = Signal::derive(move || {
        let id = chosen.get()?;
        lists.file(&id).or_else(|| search.file(&id))
    });
    let choose = Callback::new(move |id: Id| {
        chosen.set(Some(id));
        open.set(true);
    });
    let files = Memo::new(move |_| {
        let files = lists.read(|files| files.files().to_vec());
        files.unwrap_or_default()
    });
    let here = move || lists.read(|_| ()).is_some();
    let more = Memo::new(move |_| lists.read(|files| files.more().is_some()) == Some(true));
    let entry = move |own: Shelf| {
        let own = StoredValue::new(own);
        view! {
            <li>
                <button
                    class="place"
                    type="button"
                    aria-current=move || {
                        let is_it = lists.shelf.with(|now| own.with_value(|own| now == own));
                        (is_it && !there.get()).then_some("true")
                    }
                    on:click=move |_| {
                        abroad.set(false);
                        lists.shelf.set(own.get_value());
                    }
                >
                    <span>{move || own.with_value(label)}</span>
                </button>
            </li>
        }
    };
    let shelves = Memo::new(move |_| {
        let channels: Vec<Channel> = workspace()
            .arranged()
            .into_iter()
            .flat_map(|(_, channels)| channels)
            .collect();
        let shelf = |entry: Entry| match entry {
            Entry::Shelf(shelf) => Some(shelf),
            Entry::Google => None,
        };
        entries(&channels, false)
            .into_iter()
            .filter_map(shelf)
            .collect::<Vec<Shelf>>()
    });
    let heading = fresh_id("files");
    let row = move |file: File| view! { <Row file choose /> };
    view! {
        <div
            class="library"
            on:drop=move |event| {
                if adds.get_untracked() {
                    drop_files(tray, &event);
                }
            }
            on:paste=move |event| {
                if adds.get_untracked() {
                    tray.pasted(&event);
                }
            }
        >
            <header>
                <h1>"Files"</h1>
                <Show when=move || adds.get()>
                    <Pick tray label="Add files" />
                    <PickFolder tray />
                </Show>
            </header>
            {tray.draw()}
            <Show when=move || changes.any()>
                <p class="hint" role="status">
                    "Saving…"
                </p>
            </Show>
            <form
                class="find-files"
                role="search"
                on:submit=move |event| {
                    event.prevent_default();
                    search.again();
                }
            >
                <TextField
                    label="Find files by name"
                    value=search.text
                    kind="search"
                    required=false
                />
            </form>
            <Show when=move || search.is_on()>
                <Hits search choose />
            </Show>
            <div class="shelves" hidden=move || search.is_on()>
                <nav class="places" aria-label="Lists of files">
                    <ul role="list">
                        <For each=move || shelves.get() key=key children=entry />
                        <Show when=move || connected.get()>
                            <li>
                                <button
                                    class="place"
                                    type="button"
                                    aria-current=move || there.get().then_some("true")
                                    on:click=move |_| abroad.set(true)
                                >
                                    <span>"Google Drive"</span>
                                </button>
                            </li>
                        </Show>
                    </ul>
                </nav>
                {move || {
                    there
                        .get()
                        .then(|| {
                            provide_context(Google { paper: inside.paper });
                            piece(shell, inside.google, "stack")
                        })
                }}
                <section aria-labelledby=heading.clone() hidden=move || there.get()>
                    <h2 id=heading.clone()>{move || lists.shelf.with(label)}</h2>
                    <Show when=move || lists.shelf.with(|shelf| *shelf == Shelf::Deleted)>
                        <p class="hint">"A deleted file can be brought back for 30 days."</p>
                    </Show>
                    <p class="problem" role="alert">
                        {move || lists.problem.get()}
                    </p>
                    <Show when=move || lists.closed.get()>
                        <p>"You can't see the files here."</p>
                    </Show>
                    <Show when=move || {
                        !here() && !lists.closed.get() && lists.problem.with(Option::is_none)
                    }>
                        <p class="hint" role="status">
                            "Loading…"
                        </p>
                    </Show>
                    <Show when=move || here() && files.with(Vec::is_empty) && !more.get()>
                        <p class="hint">"There is no file here."</p>
                    </Show>
                    <ul role="list" class="note-list" aria-labelledby=heading.clone()>
                        <For
                            each=move || files.get()
                            key=drawn_by
                            children=row
                        />
                    </ul>
                    <Show when=move || more.get()>
                        <button
                            class="button"
                            type="button"
                            aria-disabled=move || lists.loading.get().to_string()
                            on:click=move |_| lists.more()
                        >
                            "Show older files"
                        </button>
                    </Show>
                </section>
            </div>
            <FileDialog shell file open done=Callback::new(move |()| changed()) />
        </div>
    }
    .into_any()
}

/// What the search has found, in place of the lists.
#[component]
fn Hits(search: Search, choose: Callback<Id>) -> impl IntoView {
    let count = Memo::new(move |_| search.files.with(Vec::len));
    let said = move || {
        let (count, more) = (count.get(), search.has_more());
        match (search.busy.get(), count) {
            (true, _) => "Searching…".into(),
            (false, 0) if more => "Nothing yet, and not all files have been looked at.".into(),
            (false, 0) => "No file has this in its name.".into(),
            (false, _) if more => format!("{count} found, and not all files have been looked at."),
            (false, 1) => "1 file".into(),
            (false, _) => format!("{count} files"),
        }
    };
    let failed = move || search.problem.with(Option::is_some);
    let row = move |file: File| view! { <Row file choose /> };
    view! {
        <section aria-label="Files that were found">
            <p class="problem" role="alert">
                {move || search.problem.get()}
            </p>
            <p class="hint" role="status">
                {move || (!failed()).then(said)}
            </p>
            <ul role="list" class="note-list" aria-label="Files that were found">
                <For each=move || search.files.get() key=drawn_by children=row />
            </ul>
            <Show when=move || search.has_more() && !search.busy.get()>
                <button class="button" type="button" on:click=move |_| search.more()>
                    "Search on"
                </button>
            </Show>
        </section>
    }
}

/// A row is drawn again when one of these changes.
fn drawn_by(file: &File) -> impl Hash + use<> {
    (
        (file.id.clone(), file.revision, file.name.clone()),
        (file.conflicts, file.lost, file.can_manage),
        (file.deleted_at, channel(file)),
    )
}

/// Something that tells the lists apart.
fn key(shelf: &Shelf) -> (u8, Option<Id>) {
    match shelf {
        Shelf::Mine => (0, None),
        Shelf::Recent => (1, None),
        Shelf::Deleted => (2, None),
        Shelf::Channel(id) => (3, Some(id.clone())),
    }
}

fn channel(file: &File) -> Option<Id> {
    match &file.place {
        FilePlace::Channel(id) => Some(id.clone()),
        FilePlace::Private => None,
    }
}

/// What has to be known before a file is opened.
pub fn mark(file: &File) -> Option<String> {
    Some(match badge(file)? {
        Badge::Conflicts(1) => "Two versions wait for a decision".into(),
        Badge::Conflicts(count) => format!("{count} versions wait for a decision"),
        Badge::Broken(why) => why.message().into(),
    })
}

#[component]
fn Row(file: File, choose: Callback<Id>) -> impl IntoView {
    let title = name(&file);
    let actions = format!("Actions for {title}");
    let place = channel(&file).map(Shelf::Channel);
    let (saver, saved, bytes) = (file.saved_by.clone(), file.saved_at, file.size);
    let line = move || {
        let place = place.as_ref().map(|place| format!(" · {}", label(place)));
        format!(
            "{} · {}, {}{}",
            size(bytes),
            workspace().name(&saver),
            moment(saved),
            place.unwrap_or_default()
        )
    };
    let marked = mark(&file).map(|text| view! { <span class="tag">{text}</span> });
    let manages = file.can_manage;
    let id = StoredValue::new(file.id.clone());
    let named = if file.deleted_at.is_some() {
        // It opens again once it is back.
        view! { <strong>{title}</strong> }.into_any()
    } else {
        view! { <a href=Route::File(file.id).to_string()>{title}</a> }.into_any()
    };
    let actions = manages.then(|| {
        view! {
            <button
                class="more"
                type="button"
                aria-haspopup="dialog"
                aria-label=actions
                on:click=move |_| choose.run(id.get_value())
            >
                "⋯"
            </button>
        }
    });
    view! { <li class="note-row">{named} {marked} <p class="hint">{line}</p> {actions}</li> }
}
