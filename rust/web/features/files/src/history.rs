//! The versions of a file, latest first.
use crate::{
    file::Page,
    name,
    saving::{Changes, once},
    size,
};
use aulora_api::{
    Id,
    files::{Content, Restore, Version},
};
use aulora_client_files::{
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
    versions: RwSignal<Versions>,
    open: RwSignal<bool>,
    problem: RwSignal<Option<String>>,
    asking: StoredValue<bool>,
}

impl Past {
    /// `revision` is the current version, and `waiting` says that two of them
    /// have to be told apart.
    pub fn new(page: Page, revision: Memo<Option<i64>>, waiting: Signal<bool>) -> Self {
        let past = Self {
            page,
            versions: RwSignal::new(Versions::new(page.id.get_value())),
            open: RwSignal::new(false),
            problem: RwSignal::new(None),
            asking: StoredValue::new(false),
        };
        Effect::new(move |_| {
            let there = revision.get().is_some();
            if there && (past.open.get() || waiting.get()) {
                past.versions.update(Versions::changed);
                past.load();
            }
        });
        past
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

    pub fn version(&self, revision: i64) -> Option<Version> {
        self.versions
            .with(|versions| versions.get(revision).cloned())
    }
}

#[component]
pub fn History(page: Page, past: Past, saves: Memo<bool>, changes: Changes) -> impl IntoView {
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
        <section class="history">
            <button
                class="button"
                type="button"
                aria-expanded=move || past.open.get().to_string()
                on:click=move |_| past.open.update(|open| *open = !*open)
            >
                "Versions"
            </button>
            <Show when=move || past.open.get()>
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
            </Show>
        </section>
    }
}
