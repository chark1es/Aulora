//! Finding files by their names. The server looks at some thousand names for each page, so a
//! page can be empty and still have a next one.
use aulora_api::{
    Id,
    files::{File, Search as Ask},
};
use aulora_web_shell::{Shell, pause};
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
    /// An answer about another text doesn't count.
    round: StoredValue<u32>,
}

impl Search {
    pub fn new(shell: Shell) -> Self {
        let search = Self {
            shell,
            text: RwSignal::new(String::new()),
            files: RwSignal::new(vec![]),
            next: RwSignal::new(None),
            busy: RwSignal::new(false),
            problem: RwSignal::new(None),
            round: StoredValue::new(0),
        };
        let words = Memo::new(move |_| search.words());
        Effect::new(move |_| {
            words.track();
            search.start(TYPING);
        });
        search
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
        if !self.text.is_disposed() && untrack(|| self.is_on()) {
            self.start(Duration::ZERO);
        }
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

    /// Asks for pages until there is enough to show. The hits before stay until the first page
    /// of the new ones is here.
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
