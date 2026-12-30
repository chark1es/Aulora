//! One note, to read and to write.
use crate::{
    actions::{NoteDialog, folder_name, note_title},
    shelf::Shelf,
    write::{Form, Writer},
};
use aulora_api::{
    Code, Failure, Id,
    notes::{GetNote, Note},
};
use aulora_client_chat::document::Tick;
use aulora_web_client::Link;
use aulora_web_identity::moment;
use aulora_web_shell::{Place, Route, Shell, failed};
use aulora_web_ui::Show;
use aulora_web_workspace::{document, workspace};
use leptos::{prelude::*, task::spawn_local};

/// The text of one note, kept as new as the library says that it is.
#[derive(Clone, Copy)]
pub struct Page {
    pub shelf: Shelf,
    pub id: StoredValue<Id>,
    pub note: RwSignal<Option<Note>>,
    /// Deleted, or not for this person any more. Set it with `set_gone`.
    pub gone: RwSignal<bool>,
    /// Why it couldn't be read the last time.
    pub problem: RwSignal<Option<String>>,
    /// Changes when the text has to be drawn again as it is.
    pub redraw: RwSignal<u32>,
    asking: StoredValue<bool>,
}

impl Page {
    pub fn new(shell: Shell, id: Id) -> Self {
        let page = Self {
            shelf: Shelf::new(shell),
            id: StoredValue::new(id),
            note: RwSignal::new(None),
            gone: RwSignal::new(false),
            problem: RwSignal::new(None),
            redraw: RwSignal::new(0),
            asking: StoredValue::new(false),
        };
        let link = shell.link();
        Effect::new(move |_| {
            if page.shelf.closed.get() {
                page.set_gone(true);
                page.note.set(None);
                return;
            }
            // A list that is still coming says nothing about what isn't in it.
            let whole = page.shelf.read(|shelves| shelves.next().is_none()) == Some(true);
            let listed = page.id.with_value(|id| page.shelf.note(id));
            if whole && listed.is_none() {
                page.set_gone(true);
                page.note.set(None);
                return;
            }
            if listed.is_some() {
                page.set_gone(false);
            }
            let newest = listed.map(|summary| summary.revision);
            let held = page
                .note
                .with(|note| note.as_ref().map(|n| n.summary.revision));
            if (held.is_none() || newest > held) && link.get() == Link::Online {
                page.load();
            }
        });
        page
    }

    /// Tells only of a change, because the page is drawn again after it: the text field
    /// loses the focus, and a button that is being pressed does nothing.
    fn set_gone(&self, gone: bool) {
        if self.gone.get_untracked() != gone {
            self.gone.set(gone);
        }
    }

    /// Asks for the note, unless that is happening already.
    pub fn load(self) {
        if self.asking.get_value() {
            return;
        }
        self.asking.set_value(true);
        spawn_local(async move {
            let found = self.ask().await;
            self.asking.try_set_value(false);
            if self.note.is_disposed() {
                return;
            }
            match found {
                Ok(note) => {
                    self.problem.set(None);
                    self.received(note);
                }
                Err(failure) if failure.code == Code::NotFound => self.set_gone(true),
                Err(failure) => self.problem.set(Some(failure.message)),
            }
        });
    }

    /// The note as it is now. It can be asked for after an earlier answer, and
    /// the view can be gone by then.
    pub async fn ask(&self) -> Result<Note, Failure> {
        let Some(note) = self.id.try_get_value() else {
            return Err(Failure {
                code: Code::NotFound,
                message: "This note isn't open any more.".into(),
                retry_after_ms: None,
            });
        };
        self.shelf.shell.http().ask(&GetNote { note }).await
    }

    /// Takes a note that is as new as the one here, or newer.
    pub fn received(&self, note: Note) {
        let newer = self.note.with_untracked(|held| {
            held.as_ref()
                .is_none_or(|held| held.summary.revision <= note.summary.revision)
        });
        if newer {
            self.note.set(Some(note));
        }
    }
}

pub fn note(shell: Shell, place: Place, id: Id) -> AnyView {
    let page = Page::new(shell, id);
    let shelf = page.shelf;
    let writer = Writer::new(page, place.visible);
    let title = Memo::new(move |_| {
        page.note
            .with(|note| note.as_ref().map(|note| note_title(&note.summary)))
    });
    Effect::new(move |_| {
        title.with(|_| ());
        page.gone.track();
        if place.visible.get() {
            shell.retitle();
        }
    });
    let edits = Memo::new(move |_| {
        shelf.may(|rights| rights.edit().is_ok())
            && page
                .note
                .with(|note| note.as_ref().is_some_and(|note| !note.summary.damaged))
    });
    let acts =
        Memo::new(move |_| shelf.may(|rights| rights.edit().is_ok() || rights.delete().is_ok()));
    let chosen = RwSignal::new(None::<Id>);
    Effect::new(move |_| {
        if shelf.closed.get() {
            chosen.set(None);
        }
    });
    let summary = move || page.id.with_value(|id| shelf.note(id));
    let place_line = move || {
        let note = summary()?;
        let folder = note.folder.as_ref().and_then(|folder| {
            shelf
                .read(|shelves| shelves.folder(folder).map(|own| folder_name(&own.name)))
                .flatten()
        });
        let editor = workspace().name(&note.last_editor);
        let changed = moment(note.updated_at);
        let folder = folder.unwrap_or_else(|| "Without a folder".into());
        Some(format!("{folder} · Last changed by {editor}, {changed}"))
    };
    let archived = move || summary().is_some_and(|note| note.archived);
    let revision = Signal::derive(move || {
        page.note
            .with(|note| note.as_ref().map(|note| note.summary.revision))
    });
    let body = Memo::new(move |_| {
        page.note
            .with(|note| note.as_ref().map(|note| note.body.clone()))
            .unwrap_or_default()
    });
    let tick = Callback::new(move |tick: Tick| writer.tick(tick));
    let left_over = move || {
        let text = writer.left_over()?;
        Some(view! {
            <p>"This is what you wrote, and it wasn't saved. Copy what you need."</p>
            <pre tabindex="0" role="group" aria-label="What you wrote">
                {text}
            </pre>
            <button class="button" type="button" on:click=move |_| writer.close()>
                "Discard it"
            </button>
        })
    };
    let shown = move || {
        if page.gone.get() {
            return view! {
                <div class="page">
                    <h1>"Not available"</h1>
                    <p>"This note doesn't exist, or you can't open it any more."</p>
                    {left_over}
                    <p>
                        <a href=Route::Notes.to_string()>"All notes"</a>
                    </p>
                </div>
            }
            .into_any();
        }
        view! {
            <article class="note">
                {move || writer.has_lost().then(left_over).flatten()}
                <header>
                    <a href=Route::Notes.to_string()>"All notes"</a>
                    <h1>{move || title.get().unwrap_or_else(|| "Note".into())}</h1>
                    <Show when=archived>
                        <span class="tag">"Archived"</span>
                    </Show>
                    <Show when=move || edits.get() && !writer.is_open()>
                        <button
                            class="button primary"
                            type="button"
                            on:click=move |_| writer.begin()
                        >
                            "Edit"
                        </button>
                    </Show>
                    <a
                        class="button"
                        href=page.id.with_value(|id| Route::NoteHistory(id.clone()).to_string())
                    >
                        "History"
                    </a>
                    <Show when=move || acts.get()>
                        <button
                            class="button"
                            type="button"
                            aria-haspopup="dialog"
                            on:click=move |_| chosen.set(Some(page.id.get_value()))
                        >
                            "Folder, tags and more"
                        </button>
                    </Show>
                </header>
                <p class="hint">{place_line}</p>
                {failed(shell, move || page.problem.get(), move || page.load())}
                <Show when=move || {
                    title.with(Option::is_none) && page.problem.with(Option::is_none)
                }>
                    <p class="hint" role="status">
                        "Loading…"
                    </p>
                </Show>
                <Show
                    when=move || writer.is_open()
                    fallback=move || {
                        view! {
                            <div class="paper document-text">
                                {move || {
                                    page.redraw.track();
                                    document(&body.get(), 1, edits.get().then_some(tick))
                                }}
                            </div>
                            <Show when=move || {
                                title.with(Option::is_some) && body.with(|b| b.trim().is_empty())
                            }>
                                <p class="hint">"This note is empty."</p>
                            </Show>
                        }
                    }
                >
                    <Form writer edits />
                </Show>
                <NoteDialog shelf chosen shown=revision />
            </article>
        }
        .into_any()
    };
    shown.into_any()
}
