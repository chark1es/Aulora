//! The editor for a bot's files. Changes of several files are saved together, as
//! one revision, and nothing runs before somebody deploys that.
use crate::{
    bot::Page,
    overview::{LANGUAGES, language},
};
use aulora_api::bots::{File, Language, SaveFiles, Source};
use aulora_client_settings::bot::{BAD_PATH, TOO_LARGE, fits, is_path, requests};
use aulora_web_identity::act;
use aulora_web_ui::{Choice, Show, TextField};
use aulora_web_workspace::asked::options;
use leptos::{prelude::*, task::spawn_local};
use std::collections::BTreeMap;

/// A file that isn't as it is on the server. Nothing in place of the text is a
/// file that isn't there.
#[derive(Clone, PartialEq)]
struct Edit {
    /// What the server had when it was begun.
    base: Option<String>,
    now: Option<String>,
}

fn known(source: &Source, path: &str) -> Option<String> {
    let file = source.files.iter().find(|file| file.path == path)?;
    Some(file.content.clone())
}

#[derive(Clone, Copy)]
struct Code {
    page: Page,
    edits: RwSignal<BTreeMap<String, Edit>>,
    language: RwSignal<Option<Language>>,
    /// The file that was chosen.
    open: RwSignal<Option<String>>,
    path: RwSignal<String>,
    problem: RwSignal<Option<String>>,
    /// Until the server's answer and the newest source are both here.
    saving: RwSignal<bool>,
    saved: RwSignal<i64>,
}

impl Code {
    fn there(self, path: &str) -> Option<String> {
        self.page.source.now(|source| known(source, path)).flatten()
    }

    /// The text as it is here, if the file is there. Tracks it.
    fn text(self, path: &str) -> Option<String> {
        let own = self
            .edits
            .with(|edits| edits.get(path).map(|edit| edit.now.clone()));
        own.unwrap_or_else(|| {
            let source = self.page.source;
            source.with(|source| known(source, path)).flatten()
        })
    }

    /// Whether something is on its way to the server, or was just saved and the newest source isn't
    /// here yet. Tracks both.
    fn waits(self) -> bool {
        let newest = self.page.source.with(|source| source.revision.revision);
        self.saving.get() || newest.unwrap_or(0) < self.saved.get()
    }

    fn write(self, path: &str, now: Option<String>) {
        let there = self.there(path);
        // The text from before is a change again once the server has the one that is on its way.
        let waits = untrack(|| self.waits());
        self.edits.update(|edits| {
            let base = edits.get(path).map_or(there, |edit| edit.base.clone());
            if now == base && !waits {
                edits.remove(path);
            } else {
                edits.insert(path.to_owned(), Edit { base, now });
            }
        });
    }

    /// Whether somebody else has changed a file since it was begun here. Tracks
    /// both.
    fn is_behind(self, path: &str) -> bool {
        if self.waits() {
            return false;
        }
        let there = self
            .page
            .source
            .with(|source| known(source, path))
            .flatten();
        self.edits.with(|edits| {
            let edit = edits.get(path);
            edit.is_some_and(|edit| edit.base != there && edit.now != there)
        })
    }

    /// Every path, and what is different about it here.
    fn paths(self) -> Vec<(String, &'static str)> {
        let source = self.page.source;
        let there = source.with(|source| {
            let files = source.files.iter();
            files.map(|file| file.path.clone()).collect::<Vec<_>>()
        });
        let mut all: BTreeMap<String, &'static str> = BTreeMap::new();
        all.extend(there.unwrap_or_default().into_iter().map(|path| (path, "")));
        self.edits.with(|edits| {
            for (path, edit) in edits {
                let mark = match (&edit.base, &edit.now) {
                    (_, None) => ", will be deleted",
                    (None, _) => ", new",
                    _ => ", changed",
                };
                all.insert(path.clone(), mark);
            }
        });
        all.into_iter().collect()
    }

    fn is_changed(self) -> bool {
        self.edits.with(|edits| !edits.is_empty()) || self.language.with(Option::is_some)
    }

    /// The server has everything that was sent. What is like there, or as it was before, isn't a
    /// change any more. Tracks when that is, and not what is typed.
    fn tidy(self) {
        if self.waits() {
            return;
        }
        self.page.source.with(|source| {
            let done = |path: &String, edit: &Edit| {
                edit.now == edit.base || edit.now == known(source, path)
            };
            let any = self
                .edits
                .with_untracked(|edits| edits.iter().any(|(path, edit)| done(path, edit)));
            if any {
                self.edits
                    .update(|edits| edits.retain(|path, edit| !done(path, edit)));
            }
            if self.language.get_untracked() == Some(source.revision.language) {
                self.language.set(None);
            }
        });
    }

    fn save(self) {
        if untrack(|| self.waits()) {
            return;
        }
        let edits = self.edits.get_untracked();
        if edits.keys().any(|path| untrack(|| self.is_behind(path))) {
            let words =
                "Somebody else has changed a file meanwhile. Choose first which text to keep.";
            return self.problem.set(Some(words.into()));
        }
        let mut files = vec![];
        let mut delete = vec![];
        for (path, edit) in edits {
            match edit.now {
                Some(content) if !fits(&content) => {
                    return self.problem.set(Some(format!("{path}: {TOO_LARGE}")));
                }
                Some(content) => files.push(File { path, content }),
                None => delete.push(path),
            }
        }
        self.problem.set(None);
        self.saving.set(true);
        let language = self.language.get_untracked();
        let mut all = requests(files);
        if all.is_empty() {
            all.push(vec![]);
        }
        // Every text here was begun from what is there now, or somebody chose to keep it.
        let base = self.page.source.now(|source| source.revision.revision);
        // What goes away and the language belong to the first one.
        let mut first = Some((delete, language));
        let bot = self.page.id();
        spawn_local(async move {
            for files in all {
                let (delete, language) = first.take().unwrap_or_default();
                let command = SaveFiles {
                    bot: bot.clone(),
                    files,
                    delete,
                    language,
                    base,
                };
                let Some(revision) = act(self.page.shell, &command).await else {
                    break;
                };
                self.settle(command, revision);
            }
            self.saving.try_set(false);
            self.page.source.load();
        });
    }

    /// The server has these files now. What was typed meanwhile stays.
    fn settle(self, command: SaveFiles, revision: i64) {
        self.edits.try_update(|edits| {
            let files = command.files.into_iter();
            let written = files.map(|file| (file.path, Some(file.content)));
            let deleted = command.delete.into_iter().map(|path| (path, None));
            for (path, content) in written.chain(deleted) {
                if let Some(edit) = edits.get_mut(&path) {
                    edit.base = content;
                }
            }
        });
        // Another one can have been chosen meanwhile.
        let same = |now: &Option<Language>| *now == command.language;
        if command.language.is_some() && self.language.try_with_untracked(same) == Some(true) {
            self.language.set(None);
        }
        self.saved.try_set(revision);
        self.page.shell.say(format!("Saved as revision {revision}"));
    }

    fn add(self, renames: Option<String>) {
        let path = self.path.get_untracked().trim().to_owned();
        let all = untrack(|| self.paths());
        let taken = all.iter().any(|(one, _)| *one == path);
        if !is_path(&path) || taken {
            let words = if taken {
                "That file is there already."
            } else {
                BAD_PATH
            };
            return self.problem.set(Some(words.into()));
        }
        self.problem.set(None);
        let content = renames.as_ref().and_then(|old| untrack(|| self.text(old)));
        self.write(&path, Some(content.unwrap_or_default()));
        if let Some(old) = renames {
            self.write(&old, None);
        }
        self.path.set(String::new());
        self.open.set(Some(path));
    }

    /// The file in the editor: the chosen one, or the one where the bot starts.
    fn shown(self) -> Option<String> {
        let paths = self.paths();
        let has = |path: &str| paths.iter().any(|(one, _)| one == path);
        if let Some(open) = self.open.get().filter(|open| has(open)) {
            return Some(open);
        }
        let source = self.page.source;
        let entry = source.with(|source| source.revision.language.entry())?;
        let first = paths.first().map(|(path, _)| path.clone());
        if has(entry) {
            Some(entry.into())
        } else {
            first
        }
    }

    fn files(self, shown: Memo<Option<String>>) -> AnyView {
        let paths = Memo::new(move |_| self.paths());
        let rows = move || {
            let file = |(path, mark): (String, &'static str)| {
                let (own, chosen) = (path.clone(), path.clone());
                view! {
                    <li>
                        <button
                            class="button"
                            type="button"
                            aria-pressed=move || {
                                shown.with(|shown| shown.as_ref() == Some(&own)).to_string()
                            }
                            on:click=move |_| self.open.set(Some(chosen.clone()))
                        >
                            {path}
                            {mark}
                        </button>
                    </li>
                }
            };
            paths.get().into_iter().map(file).collect_view()
        };
        view! {
            <ul role="list" class="actions" aria-label="Files">
                {rows}
            </ul>
        }
        .into_any()
    }

    fn editor(self, path: String) -> AnyView {
        let [own, typed, is_there, is_edited, behind, kept] = [(); 6].map(|()| path.clone());
        let (deleted, back, theirs) = (path.clone(), path.clone(), path.clone());
        let label = format!("Code of {path}");
        let is_there = move || self.text(&is_there).is_some();
        let is_edited = move || self.edits.with(|edits| edits.contains_key(&is_edited));
        let keep = move |_| {
            let there = self.there(&kept);
            self.edits.update(|edits| {
                if let Some(edit) = edits.get_mut(&kept) {
                    edit.base = there;
                }
            });
        };
        let forget = move |path: &str| {
            self.edits.update(|edits| {
                edits.remove(path);
            });
        };
        view! {
            <textarea
                class="code"
                rows="20"
                spellcheck="false"
                autocomplete="off"
                autocapitalize="off"
                aria-label=label
                readonly=move || !self.page.can()
                prop:value=move || self.text(&own).unwrap_or_default()
                on:input=move |event| self.write(&typed, Some(event_target_value(&event)))
            ></textarea>
            {move || {
                (self.is_behind(&behind))
                    .then(|| {
                        view! {
                            <p class="problem" role="alert">
                                "Somebody else has changed this file meanwhile."
                            </p>
                        }
                    })
            }}
            <div class="actions">
                <Show when=is_edited>
                    <button class="button" type="button" on:click={
                        let back = back.clone();
                        move |_| forget(&back)
                    }>
                        "Take the text from the server"
                    </button>
                </Show>
                {move || {
                    let keep = keep.clone();
                    (self.is_behind(&theirs))
                        .then(|| {
                            view! {
                                <button class="button" type="button" on:click=keep>
                                    "Keep mine"
                                </button>
                            }
                        })
                }}
                <Show when=move || self.page.can() && is_there()>
                    <button class="button" type="button" on:click={
                        let deleted = deleted.clone();
                        move |_| self.write(&deleted, None)
                    }>
                        "Delete this file"
                    </button>
                </Show>
            </div>
        }
        .into_any()
    }

    fn tools(self, shown: Memo<Option<String>>) -> AnyView {
        let now = Signal::derive(move || {
            let there = self.page.source.with(|source| source.revision.language);
            let now = self.language.get().or(there);
            match now {
                Some(Language::Python) => "python".to_owned(),
                _ => "typescript".to_owned(),
            }
        });
        let choose = Callback::new(move |id: String| {
            let there = self.page.source.now(|source| source.revision.language);
            let chosen = Some(language(&id));
            let waits = untrack(|| self.waits());
            self.language
                .set(chosen.filter(|_| chosen != there || waits));
        });
        let entry = move || {
            let entry = language(&now.get()).entry();
            let there = self.text(entry).is_some();
            (!there)
                .then(|| format!("A bot in this language starts from {entry}, which isn't there."))
        };
        let add = move |event: leptos::ev::SubmitEvent| {
            event.prevent_default();
            self.add(None);
        };
        view! {
            <form on:submit=add>
                <TextField label="Path of a file, such as lib/words.ts" value=self.path />
                <div class="actions">
                    <button class="button" type="submit">
                        "Add it"
                    </button>
                    <button
                        class="button"
                        type="button"
                        on:click=move |_| {
                            if let Some(shown) = shown.get_untracked() {
                                self.add(Some(shown));
                            }
                        }
                    >
                        "Rename the open file to it"
                    </button>
                </div>
            </form>
            <Choice label="Language" options=options(LANGUAGES) value=now on_change=choose />
            <p class="problem" role="status">
                {entry}
            </p>
            <p class="problem" role="alert">
                {move || self.problem.get()}
            </p>
            <button
                class="button primary"
                type="button"
                disabled=move || self.waits() || !self.is_changed()
                on:click=move |_| self.save()
            >
                "Save the code"
            </button>
        }
        .into_any()
    }
}

pub fn part(page: Page) -> AnyView {
    let code = Code {
        page,
        edits: RwSignal::new(BTreeMap::new()),
        language: RwSignal::new(None),
        open: RwSignal::new(None),
        path: RwSignal::new(String::new()),
        problem: RwSignal::new(None),
        saving: RwSignal::new(false),
        saved: RwSignal::new(0),
    };
    page.shell
        .protect(Signal::derive(move || code.is_changed()));
    Effect::new(move |_| code.tidy());
    let shown = Memo::new(move |_| code.shown());
    let content = view! {
        <p class="hint">"Saving makes a new revision. It runs only once somebody deploys it."</p>
        {page.source.state()}
        <Show when=move || page.source.with(|_| ()).is_some()>
            {code.files(shown)}
            {move || shown.get().map(|path| code.editor(path))}
            <Show when=move || page.can()>{code.tools(shown)}</Show>
        </Show>
    };
    Page::part("Code", content.into_any())
}
