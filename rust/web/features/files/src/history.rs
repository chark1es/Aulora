//! The versions of a file, latest first.
use crate::{
    file::Page,
    name,
    saving::{Changes, once},
    size,
};
use aulora_api::{
    Id,
    files::{Content, File, Restore, Side, Version},
};
use aulora_client_files::{
    conflict::Compared,
    history::{Versions, read, restore},
    rights::Rights,
    save::Work,
};
use aulora_web_identity::moment;
use aulora_web_shell::Shell;
use aulora_web_ui::{For, Show};
use aulora_web_workspace::workspace;
use leptos::{prelude::*, task::spawn_local};

/// Has the browser save one version. Its address is a new one each time,
/// because it ends after a few minutes.
pub fn save(shell: Shell, file: Id, revision: i64, name: String) {
    spawn_local(async move {
        match shell.http().ask(&Content { file, revision }).await {
            Ok(address) => aulora_web_attachments::save(&address, &name),
            Err(failure) => shell.tell(failure.message),
        }
    });
}

/// The versions as this page has them. They are asked for once somebody wants
/// to see them.
#[derive(Clone, Copy)]
pub struct Past {
    page: Page,
    /// The current one.
    revision: Memo<Option<i64>>,
    versions: RwSignal<Versions>,
    pub open: RwSignal<bool>,
    problem: RwSignal<Option<String>>,
    asking: StoredValue<bool>,
}

/// What the part draws. It is in the context.
#[derive(Clone, Copy)]
pub enum Looks {
    /// Two versions wait for a decision.
    Undecided(Past),
    /// All of them.
    List {
        past: Past,
        saves: Memo<bool>,
        changes: Changes,
    },
}

/// Draws what is in the context.
pub fn versions(_: Shell) -> AnyView {
    match use_context::<Looks>() {
        Some(Looks::Undecided(past)) => {
            past.follow();
            undecided(past)
        }
        Some(Looks::List {
            past,
            saves,
            changes,
        }) => {
            past.follow();
            history(past, saves, changes)
        }
        None => ().into_any(),
    }
}

impl Past {
    /// `revision` is the current version.
    pub fn new(page: Page, revision: Memo<Option<i64>>) -> Self {
        Self {
            page,
            revision,
            versions: RwSignal::new(Versions::new(page.id.get_value())),
            open: RwSignal::new(false),
            problem: RwSignal::new(None),
            asking: StoredValue::new(false),
        }
    }

    /// Asks for them as long as they are drawn. Only the part does.
    fn follow(self) {
        Effect::new(move |_| {
            if self.revision.get().is_some() {
                self.versions.update(Versions::changed);
                self.load();
            }
        });
    }

    fn load(self) {
        if self.asking.get_value() {
            return;
        }
        self.asking.set_value(true);
        spawn_local(async move {
            loop {
                let next = self.versions.try_with_untracked(Versions::next);
                let Some(next) = next.flatten() else { break };
                let found = self.page.shell.http().ask(&next).await;
                if self.versions.is_disposed() {
                    return;
                }
                match found {
                    Ok(found) => {
                        self.problem.set(None);
                        self.versions.update(|versions| versions.take(found));
                    }
                    Err(failure) => {
                        self.problem.set(Some(failure.message));
                        break;
                    }
                }
            }
            self.asking.try_set_value(false);
        });
    }

    fn version(&self, revision: i64) -> Option<Version> {
        self.versions
            .with(|versions| versions.get(revision).cloned())
    }
}

fn history(past: Past, saves: Memo<bool>, changes: Changes) -> AnyView {
    let page = past.page;
    let shell = page.shell;
    let user = shell.user();
    let all = Memo::new(move |_| {
        past.versions.with(|versions| {
            let latest = versions.latest_first();
            latest.cloned().collect::<Vec<Version>>()
        })
    });
    let row = move |version: Version| {
        let revision = version.revision;
        let author = version.author.clone();
        let (at, bytes) = (version.at, version.size);
        let version = StoredValue::new(version);
        let allows = move |which: u8| {
            let (Some(file), Some(user)) = (page.file(), user.get()) else {
                return false;
            };
            let rights = Rights {
                file: &file,
                user: &user,
            };
            let ask = if which == 0 { read } else { restore };
            version.with_value(|version| ask(version, rights).is_ok())
        };
        let reads = Memo::new(move |_| allows(0));
        let restores = Memo::new(move |_| saves.get() && allows(1));
        let current = move || page.file().is_some_and(|file| file.revision == revision);
        let state = move || {
            if current() {
                Some("Current")
            } else if version.with_value(|version| version.lost) {
                Some("Lost in a restore of the server")
            } else if !reads.get() {
                Some("No longer kept")
            } else {
                None
            }
        };
        let save_it = move |_| {
            if let Some(file) = page.now() {
                save(shell, file.id.clone(), revision, name(&file));
            }
        };
        let again = move |_| {
            let Some(file) = page.now() else { return };
            let work = Work::Restore(Restore {
                file: file.id,
                once: once(),
                base: file.revision,
                revision,
            });
            changes.send(work, move |_| {
                shell.say(format!("Version {revision} is the current one again"));
            });
        };
        view! {
            <li class="row">
                <span>
                    <strong>{format!("Version {revision}")}</strong>
                    " "
                    {move || state().map(|text| view! { <span class="tag">{text}</span> })}
                    <span class="hint">
                        {move || {
                            format!(
                                " {}, {} · {}",
                                workspace().name(&author),
                                moment(at),
                                size(bytes),
                            )
                        }}
                    </span>
                </span>
                <span class="actions">
                    <Show when=move || reads.get()>
                        <button
                            class="link"
                            type="button"
                            aria-label=format!("Save version {revision}")
                            on:click=save_it
                        >
                            "Save to disk"
                        </button>
                    </Show>
                    <Show when=move || restores.get()>
                        <button
                            class="link"
                            type="button"
                            aria-label=format!("Make version {revision} the current one")
                            aria-disabled=move || changes.any().to_string()
                            on:click=again
                        >
                            "Make current"
                        </button>
                    </Show>
                </span>
            </li>
        }
    };
    view! {
        <p class="problem" role="alert">
            {move || past.problem.get()}
        </p>
        <ol role="list" class="rows" aria-label="Versions of this file">
            <For
                each=move || all.get()
                key=|version| (version.revision, version.kept, version.lost)
                children=row
            />
        </ol>
    }
    .into_any()
}

/// Which versions wait for a decision. The desktop app compares them.
fn undecided(past: Past) -> AnyView {
    let page = past.page;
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
    .into_any()
}
