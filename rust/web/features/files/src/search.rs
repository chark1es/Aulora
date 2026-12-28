//! Finding files by their names. The server looks at some thousand names for each page, so a
//! page can be empty and still have a next one.
use crate::library::{Row, drawn_by};
use aulora_api::{
    Id,
    files::{File, Search as Ask},
};
use aulora_web_shell::{Shell, pause};
use aulora_web_ui::{For, Show};
use leptos::{prelude::*, task::spawn_local};
use std::time::Duration;

/// Somebody types on.
const TYPING: Duration = Duration::from_millis(250);
/// So many hits are asked for without anybody wanting more.
const ENOUGH: usize = 20;
/// So many pages in a row without that. Then somebody has to ask for more.
const PAGES: u32 = 10;

#[derive(Clone, Copy)]
pub struct Search {
    shell: Shell,
    pub text: RwSignal<String>,
    pub files: RwSignal<Vec<File>>,
    /// Older files haven't been looked at yet.
    next: RwSignal<Option<String>>,
    pub busy: RwSignal<bool>,
    pub problem: RwSignal<Option<String>>,
    /// Changes when somebody wants the same text looked for again.
    anew: RwSignal<u32>,
    /// An answer about another text doesn't count.
    round: StoredValue<u32>,
}

/// What the part finds in the context.
#[derive(Clone, Copy)]
pub struct Finding {
    pub search: Search,
    /// Hears about the file whose dialog somebody opens.
    pub choose: Callback<Id>,
}

impl Search {
    pub fn new(shell: Shell) -> Self {
        Self {
            shell,
            text: RwSignal::new(String::new()),
            files: RwSignal::new(vec![]),
            next: RwSignal::new(None),
            busy: RwSignal::new(false),
            problem: RwSignal::new(None),
            anew: RwSignal::new(0),
            round: StoredValue::new(0),
        }
    }

    /// Asks as long as the hits are drawn. Only the part does.
    fn follow(self) {
        let words = Memo::new(move |_| self.words());
        Effect::new(move |before: Option<u32>| {
            // Read, and not only tracked: a memo that nobody reads never follows its text.
            words.with(|_| ());
            let anew = self.anew.get();
            let typed = before.is_none_or(|before| before == anew);
            self.start(if typed { TYPING } else { Duration::ZERO });
            anew
        });
        on_cleanup(move || {
            self.round.try_update_value(|round| *round += 1);
            self.files.try_set(vec![]);
        });
    }

    fn words(&self) -> String {
        self.text.with(|text| text.trim().to_owned())
    }

    /// Whether the hits stand in place of the list.
    pub fn is_on(&self) -> bool {
        self.text.with(|text| !text.trim().is_empty())
    }

    pub fn has_more(&self) -> bool {
        self.next.with(Option::is_some)
    }

    pub fn file(&self, id: &Id) -> Option<File> {
        let find = |files: &Vec<File>| files.iter().find(|file| file.id == *id).cloned();
        self.files.with(find)
    }

    /// Looks anew, such as after somebody has changed one of the hits.
    pub fn again(&self) {
        self.anew.try_update(|anew| *anew += 1);
    }

    fn start(self, wait: Duration) {
        self.round.update_value(|round| *round += 1);
        let own = self.round.get_value();
        self.next.set(None);
        self.problem.set(None);
        let on = untrack(|| self.is_on());
        self.busy.set(on);
        if !on {
            self.files.set(vec![]);
            return;
        }
        // Those that stay until the answer is here have to fit what was typed, or somebody
        // opens another file than they are looking for. The server has the same rule.
        let words = untrack(|| self.words().to_lowercase());
        let fits = |file: &File| {
            let name = file.name.as_deref().unwrap_or_default().to_lowercase();
            words.split_whitespace().all(|word| name.contains(word))
        };
        self.files.update(|files| files.retain(fits));
        spawn_local(async move {
            pause(wait).await;
            self.run(own, true).await;
        });
    }

    pub fn more(self) {
        if self.busy.get_untracked() || self.next.with_untracked(Option::is_none) {
            return;
        }
        self.busy.set(true);
        spawn_local(self.run(self.round.get_value(), false));
    }

    /// Asks for pages until there is enough to show. The hits before that still fit stay until
    /// the first page of the new ones is here.
    async fn run(self, own: u32, mut fresh: bool) {
        let is_current = || self.round.try_get_value() == Some(own);
        if !is_current() {
            return;
        }
        let text = untrack(|| self.words());
        let before = if fresh {
            0
        } else {
            self.files.with_untracked(Vec::len)
        };
        for _ in 0..PAGES {
            let question = Ask {
                text: text.clone(),
                after: self.next.get_untracked(),
            };
            let page = self.shell.http().ask(&question).await;
            if !is_current() {
                return;
            }
            match page {
                Ok(page) => {
                    // The same place again would go on for ever.
                    let moved = page.next != question.after;
                    self.next.set(page.next.filter(|_| moved));
                    self.problem.set(None);
                    self.files.update(|files| {
                        if std::mem::take(&mut fresh) {
                            files.clear();
                        }
                        for file in page.files {
                            if files.iter().all(|known| known.id != file.id) {
                                files.push(file);
                            }
                        }
                    });
                }
                Err(failure) => {
                    if fresh {
                        self.files.set(vec![]);
                    }
                    self.problem.set(Some(failure.message));
                    break;
                }
            }
            let found = self.files.with_untracked(Vec::len);
            if found >= before + ENOUGH || self.next.with_untracked(Option::is_none) {
                break;
            }
        }
        self.busy.set(false);
    }
}

/// What the search has found, in place of the lists.
pub fn hits(_: Shell) -> AnyView {
    let Some(Finding { search, choose }) = use_context() else {
        return ().into_any();
    };
    search.follow();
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
    .into_any()
}
