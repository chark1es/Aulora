//! One file: what is in it, its versions, and what waits for a decision.
use crate::{
    Inside,
    actions::{FileDialog, others},
    google::{Linked, STATUS},
    history::{History, Past, save},
    library::mark,
    may, name,
    paper::{Reads, Source},
    saving::{Changes, once},
    size,
};
use aulora_api::{
    Code, Id,
    attachments::Place as Upload,
    documents::TextKind,
    files::{Conflict, Conflicts, File, FilePlace, Open, Opened, PageSource, Save, Side},
};
use aulora_client_files::{
    conflict::Compared,
    save::Work,
    viewer::{Can, Pdf, Viewer, shown},
};
use aulora_web_attachments::{Arrived, Care, Pick, Tray, pages};
use aulora_web_client::{StreamUpdate, Subscription};
use aulora_web_identity::moment;
use aulora_web_shell::{Part, Place, Route, Shell, piece};
use aulora_web_ui::{For, Show};
use aulora_web_workspace::{document, workspace};
use leptos::{prelude::*, task::spawn_local};

/// What this client can do. The editors of 2.0 are in the desktop app.
const CAN: Can = Can {
    edit: false,
    pdf: Pdf::Server,
};
/// More text than this makes a page slow.
const MOST_TEXT: i64 = 1_000_000;
const APPROXIMATE: &str = "It can look different in the program that it was made with.";
const SHARED: &str = "This file was shared while the new version was on its way. The version wasn't \
                      saved. Upload it again.";
const TWO: &str = "Somebody saved this file before you. Both versions are kept, and one of them \
                   has to be chosen.";

/// One file, kept as new as its stream says that it is.
#[derive(Clone, Copy)]
pub struct Page {
    pub shell: Shell,
    pub id: StoredValue<Id>,
    opened: RwSignal<Option<Opened>>,
    conflicts: RwSignal<Vec<Conflict>>,
    /// Deleted, or not for this person any more.
    gone: RwSignal<bool>,
    problem: RwSignal<Option<String>>,
    /// Counts what happened to it.
    news: RwSignal<u32>,
    asking: StoredValue<bool>,
    /// Something happened while it was asked for.
    again: StoredValue<bool>,
    subscription: StoredValue<Option<Subscription>, LocalStorage>,
}

impl Page {
    fn new(shell: Shell, id: Id) -> Self {
        let stream = format!("file:{id}");
        let page = Self {
            shell,
            id: StoredValue::new(id),
            opened: RwSignal::new(None),
            conflicts: RwSignal::new(vec![]),
            gone: RwSignal::new(false),
            problem: RwSignal::new(None),
            news: RwSignal::new(0),
            asking: StoredValue::new(false),
            again: StoredValue::new(false),
            subscription: StoredValue::new_local(None),
        };
        let subscription = shell.live().subscribe(&stream, move |update| {
            // It can be called once more after its view is gone.
            if page.opened.is_disposed() {
                return;
            }
            match update {
                StreamUpdate::Snapshot { .. } | StreamUpdate::Event { .. } => {
                    page.news.update(|news| *news += 1);
                    page.load();
                }
                StreamUpdate::Closed(_) => page.close(),
                _ => {}
            }
        });
        page.subscription.set_value(Some(subscription));
        on_cleanup(move || {
            page.subscription.try_set_value(None);
        });
        page
    }

    /// Tells only of a change, because the page is drawn again after it: a button that is
    /// being pressed does nothing then, and the focus is lost.
    fn set_gone(self, gone: bool) {
        if self.gone.get_untracked() != gone {
            self.gone.set(gone);
        }
    }

    fn close(self) {
        self.set_gone(true);
        self.opened.set(None);
        self.conflicts.set(vec![]);
    }

    fn load(self) {
        self.again.set_value(true);
        if self.asking.get_value() {
            return;
        }
        self.asking.set_value(true);
        spawn_local(async move {
            while self.again.try_get_value() == Some(true) {
                self.again.set_value(false);
                self.ask().await;
            }
            self.asking.try_set_value(false);
        });
    }

    async fn ask(self) {
        let Some(file) = self.id.try_get_value() else {
            return;
        };
        let http = self.shell.http();
        let found = http.ask(&Open { file: file.clone() }).await;
        let waits = matches!(&found, Ok(opened) if opened.file.conflicts > 0);
        let conflicts = if waits {
            http.ask(&Conflicts { file }).await.ok()
        } else {
            Some(vec![])
        };
        if self.opened.is_disposed() {
            return;
        }
        match found {
            Ok(opened) => {
                self.set_gone(false);
                self.problem.set(None);
                self.opened.set(Some(opened));
                if let Some(conflicts) = conflicts {
                    self.conflicts.set(conflicts);
                }
            }
            Err(failure) if failure.code == Code::NotFound => self.close(),
            Err(failure) => self.problem.set(Some(failure.message)),
        }
    }

    /// The file as it is now. Tracks it.
    pub fn file(&self) -> Option<File> {
        self.opened
            .with(|opened| opened.as_ref().map(|opened| opened.file.clone()))
    }

    /// The same for a click.
    pub fn now(&self) -> Option<File> {
        untrack(|| self.file())
    }

    /// Whether they may upload a new version, or make an old one current.
    pub fn saves(&self) -> bool {
        self.opened.with(|opened| {
            let file = opened.as_ref().map(|opened| &opened.file);
            file.is_some_and(|file| may(self.shell, file, |rights| rights.save()))
        })
    }
}

pub fn file(shell: Shell, place: Place, id: Id, parts: Inside) -> AnyView {
    let Inside { paper, google } = parts;
    let page = Page::new(shell, id);
    let changes = Changes::new(shell);
    let file = Signal::derive(move || page.file());
    let title = Memo::new(move |_| file.with(|file| file.as_ref().map(name)));
    Effect::new(move |_| {
        title.track();
        page.gone.track();
        if place.visible.get() {
            shell.retitle();
        }
    });
    let revision = Memo::new(move |_| file.with(|file| file.as_ref().map(|file| file.revision)));
    let waiting = Signal::derive(move || page.conflicts.with(|all| !all.is_empty()));
    let past = Past::new(page, revision, waiting);
    let saves = Memo::new(move |_| page.saves());
    let manages = Memo::new(move |_| {
        file.with(|file| {
            let file = file.as_ref();
            file.is_some_and(|file| may(shell, file, |rights| rights.rename()))
        })
    });

    // A new version goes over the one that was on screen when the button was pressed. If
    // somebody has saved since, both are kept.
    let seen = RwSignal::new(None::<i64>);
    let add = Callback::new(move |new: Arrived| {
        let (Some(file), Ok(base)) = (page.id.try_get_value(), new.about.parse()) else {
            return;
        };
        // It went up as it is, because nobody else could open it then.
        if new.care == Care::Keep && page.now().is_none_or(|file| is_shared(&file)) {
            shell.tell(SHARED);
            return;
        }
        let work = Work::Save(Save {
            file,
            once: once(),
            base,
            upload: new.id,
        });
        changes.send(work, move |saved| {
            if saved.conflict.is_some() {
                shell.tell(TWO);
            } else {
                shell.say("The new version is saved");
            }
        });
    });
    let tray = Tray::new(Upload::Own, 1, Some(add));
    Effect::new(move |_| {
        let revision = seen.get().or(revision.get());
        let revision = revision.map(|revision| revision.to_string());
        tray.about.set_value(revision.unwrap_or_default());
    });
    Effect::new(move |_| {
        let shared = file.with(|file| file.as_ref().is_none_or(is_shared));
        tray.care
            .set_value(if shared { Care::Ask } else { Care::Keep });
    });

    // Few files have a link to Google Drive, so what is said about one comes with the first.
    let links = Memo::new(move |_| {
        page.opened.with(|opened| {
            opened
                .as_ref()
                .map(|it| it.links.clone())
                .unwrap_or_default()
        })
    });
    let has_links = Memo::new(move |_| links.with(|links| !links.is_empty()));
    let linked = move || {
        has_links.get().then(|| {
            provide_context(Linked {
                file: page.id,
                links,
                news: page.news,
            });
            piece(shell, google, STATUS)
        })
    };

    let open = RwSignal::new(false);
    let line = move || {
        let file = file.get()?;
        let saver = workspace().name(&file.saved_by);
        Some(format!(
            "{} · Saved by {saver}, {}",
            size(file.size),
            moment(file.saved_at)
        ))
    };
    let marked = move || file.with(|file| file.as_ref().and_then(mark));
    let save_it = move |_| {
        if let Some(file) = file.get_untracked() {
            save(shell, file.id.clone(), file.revision, name(&file));
        }
    };
    let view = move || {
        if page.gone.get() {
            return view! {
                <div class="page">
                    <h1>"Not available"</h1>
                    <p>"This file doesn't exist, or you can't open it any more."</p>
                    <p>
                        <a href=Route::Drive.to_string()>"All files"</a>
                    </p>
                </div>
            }
            .into_any();
        }
        view! {
            <article class="note">
                <header>
                    <a href=Route::Drive.to_string()>"All files"</a>
                    <h1>{move || title.get().unwrap_or_else(|| "File".into())}</h1>
                    <Show when=move || title.with(Option::is_some)>
                        <button class="button primary" type="button" on:click=save_it>
                            "Save to disk"
                        </button>
                    </Show>
                    <Show when=move || saves.get()>
                        <Pick tray label="Upload a new version" many=false />
                    </Show>
                    <Show when=move || manages.get()>
                        <button
                            class="button"
                            type="button"
                            aria-haspopup="dialog"
                            on:click=move |_| open.set(true)
                        >
                            "Name, place and people"
                        </button>
                    </Show>
                </header>
                <p class="hint">{line}</p>
                <p class="problem" role="alert">
                    {move || page.problem.get()}
                </p>
                {tray.draw()}
                <Show when=move || changes.any()>
                    <p class="hint" role="status">
                        "Saving…"
                    </p>
                </Show>
                <Show when=move || {
                    title.with(Option::is_none) && page.problem.with(Option::is_none)
                }>
                    <p class="hint" role="status">
                        "Loading…"
                    </p>
                </Show>
                {move || marked().map(|text| view! { <p class="tag">{text}</p> })}
                <Show when=move || waiting.get()>
                    <Undecided page past />
                </Show>
                <Content page revision seen paper />
                {linked}
                <History page past saves changes />
                <FileDialog shell file open done=Callback::new(move |()| page.load()) />
            </article>
        }
        .into_any()
    };
    view.into_any()
}

/// Whether anybody but its owner can open it.
fn is_shared(file: &File) -> bool {
    file.place != FilePlace::Private || !others(file).is_empty()
}

/// Which versions wait for a decision. The desktop app compares them.
#[component]
fn Undecided(page: Page, past: Past) -> impl IntoView {
    let pairs = move || {
        let file = page.file();
        let conflicts = page.conflicts.get();
        let compared = |file: &File| {
            conflicts
                .into_iter()
                .map(|conflict| Compared::new(file, conflict))
                .collect::<Vec<_>>()
        };
        file.as_ref().map(compared).unwrap_or_default()
    };
    let side = move |of: &Compared, side: Side| {
        let revision = of.revision(side);
        let what = match side {
            Side::Current => "The current version",
            Side::Other if of.conflict.from_drive => "The version from Google Drive",
            Side::Other => "The other version",
        };
        let said = move || {
            past.version(revision).map(|version| {
                let author = workspace().name(&version.author);
                format!(", by {author}, {}", moment(version.at))
            })
        };
        let save = move |_| {
            if let Some(file) = page.now() {
                save(page.shell, file.id.clone(), revision, name(&file));
            }
        };
        view! {
            <li class="row">
                <span>{what} {said}</span>
                <button
                    class="link"
                    type="button"
                    aria-label=format!("Save version {revision}")
                    on:click=save
                >
                    "Save to disk"
                </button>
            </li>
        }
    };
    let pair = move |of: Compared| {
        view! {
            <li>
                <ul role="list" class="rows" aria-label="Versions to decide between">
                    {side(&of, Side::Current)}
                    {side(&of, Side::Other)}
                </ul>
            </li>
        }
    };
    view! {
        <section class="question" aria-label="A decision is needed">
            <p>
                "Two people changed this file at the same time. Both versions are kept. In the \
                 desktop app you can compare them and decide."
            </p>
            <ul role="list">
                <For
                    each=pairs
                    key=|of| (of.conflict.id, of.conflict.tip, of.head)
                    children=pair
                />
            </ul>
        </section>
    }
}

/// What is in the current version, as far as this client can show it.
#[component]
fn Content(
    page: Page,
    revision: Memo<Option<i64>>,
    seen: RwSignal<Option<i64>>,
    paper: Part,
) -> impl IntoView {
    let shell = page.shell;
    let user = shell.user();
    let about = Memo::new(move |_| {
        let user = user.get()?;
        page.opened
            .with(|opened| Some(shown(opened.as_ref()?, &user, CAN)))
    });
    let viewer = Memo::new(move |_| about.with(|about| Some(about.as_ref()?.viewer)));
    let hints = move || {
        let shown = about.get()?;
        let why = shown.why.map(|why| why.message().to_owned());
        let approximate = shown.approximate.then(|| APPROXIMATE.to_owned());
        let hint = |text: String| view! { <p class="hint">{text}</p> };
        Some([why, approximate].map(|text| text.map(hint)).collect_view())
    };
    // Each version is another picture or text, and it is drawn anew.
    let version = Memo::new(move |_| {
        let named = page
            .opened
            .with(|opened| Some(name(&opened.as_ref()?.file)));
        Some((revision.get()?, named?))
    });
    let plain = move || {
        let (_, named) = version.get()?;
        // The address changes each time that somebody asks, so it isn't followed.
        let (address, size) = page.opened.with_untracked(|opened| {
            let opened = opened.as_ref()?;
            Some((opened.url.clone()?, opened.file.size))
        })?;
        Some(match viewer.get_untracked()? {
            Viewer::Picture => picture(address, named),
            Viewer::Text(kind) => text(shell, address, size, kind == TextKind::Markdown),
            _ => return None,
        })
    };
    let drawn = move || match viewer.get()? {
        Viewer::Picture | Viewer::Text(_) => Some(plain.into_any()),
        // These follow the versions by themselves, so whoever reads them keeps their place.
        Viewer::Word | Viewer::Workbook | Viewer::Deck | Viewer::Grid => {
            provide_context(Reads {
                of: Source::File(page.id),
                revision,
                seen,
            });
            Some(piece(shell, paper, "stack"))
        }
        Viewer::Pages(_) => Some(pages(Signal::derive(move || {
            let (file, revision) = (page.id.try_get_value()?, revision.get()?);
            Some(PageSource::File { file, revision })
        }))),
        Viewer::Nothing => None,
    };
    view! { <div class="content">{hints} {drawn}</div> }
}

fn picture(address: String, named: String) -> AnyView {
    let (whole, broken) = (RwSignal::new(false), RwSignal::new(false));
    view! {
        <Show when=move || broken.get()>
            <p class="problem" role="alert">
                "This picture can't be shown here. Save the file to open it."
            </p>
        </Show>
        <div
            class="large"
            class:whole=move || whole.get()
            tabindex="0"
            role="group"
            aria-label="Picture"
        >
            <img src=address alt=named on:error=move |_| broken.set(true) />
        </div>
        <button
            class="button"
            type="button"
            aria-pressed=move || whole.get().to_string()
            on:click=move |_| whole.update(|whole| *whole = !*whole)
        >
            "Full size"
        </button>
    }
    .into_any()
}

fn text(shell: Shell, address: String, size: i64, markdown: bool) -> AnyView {
    if size > MOST_TEXT {
        return view! { <p>"This text is too long to show here. Save the file to open it."</p> }
            .into_any();
    }
    // The outer one is there once there is an answer.
    let found = RwSignal::new(None::<Option<String>>);
    spawn_local(async move {
        let text = shell.http().text(&address).await;
        found.try_set(Some(text));
    });
    let drawn = move || match found.get() {
        None => view! {
            <p class="hint" role="status">
                "Loading…"
            </p>
        }
        .into_any(),
        Some(None) => view! {
            <p class="problem" role="alert">
                "This text can't be loaded now. Open the file again."
            </p>
        }
        .into_any(),
        Some(Some(text)) if text.is_empty() => {
            view! { <p class="hint">"This file is empty."</p> }.into_any()
        }
        Some(Some(text)) if markdown => {
            view! { <div class="paper document-text">{document(&text, 1, None)}</div> }.into_any()
        }
        Some(Some(text)) => view! {
            <pre class="source" tabindex="0" role="group" aria-label="Text of the file">
                {text}
            </pre>
        }
        .into_any(),
    };
    drawn.into_any()
}
