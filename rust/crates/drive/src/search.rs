//! Finding files by their names. The server looks at some thousand names for each page, so a
//! page can be empty and still have a next one. Without a connection the device looks through
//! the lists that it has.

use std::collections::BTreeMap;

use aulora_api::{
    Failure, Id,
    files::{self as api, File, Page},
};

use crate::{
    Now, Say,
    hub::{Asked, Hub, later},
};

/// So many hits are asked for without anybody scrolling.
const ENOUGH: usize = 20;
/// So many pages in a row without that. Then somebody has to ask for more.
const PAGES: u32 = 10;

/// The search of one view.
#[derive(Default)]
pub struct Search {
    text: String,
    files: Vec<File>,
    next: Option<String>,
    /// Another text has another number. An answer to an older one doesn't count.
    round: u64,
    busy: bool,
    pages: u32,
    /// Hits are wanted up to this many.
    until: usize,
    /// These come from the device, because there was no connection.
    offline: bool,
    again: Option<u64>,
    problem: Option<String>,
}

impl Search {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn files(&self) -> &[File] {
        &self.files
    }

    pub fn is_busy(&self) -> bool {
        self.busy || self.again.is_some()
    }

    /// The server has looked at only some of the names. [`Drive::find_more`](crate::Drive::find_more)
    /// goes on.
    pub fn has_more(&self) -> bool {
        self.next.is_some()
    }

    /// Only the lists on this device were looked through. Say so.
    pub fn is_offline(&self) -> bool {
        self.offline
    }

    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    fn ask(&mut self, hub: &mut Hub, view: u64) {
        let question = api::Search {
            text: self.text.clone(),
            after: self.next.clone(),
        };
        let round = self.round;
        (self.busy, self.again) = (true, None);
        hub.ask(question, Asked::Search { view, round });
    }
}

#[derive(Default)]
pub(crate) struct Searches {
    all: BTreeMap<u64, Search>,
    rounds: u64,
}

fn has(file: &File, words: &[String]) -> bool {
    let name = file.name.as_deref().unwrap_or_default().to_lowercase();
    file.deleted_at.is_none() && words.iter().all(|word| name.contains(word))
}

impl Searches {
    pub fn get(&self, view: u64) -> Option<&Search> {
        self.all.get(&view)
    }

    /// Looks for another text. `here` are the files that this device knows.
    pub fn start<'a>(
        &mut self,
        hub: &mut Hub,
        view: u64,
        text: &str,
        here: impl Iterator<Item = &'a File>,
    ) {
        let text = text.trim();
        hub.say(Say::Search(view));
        if text.is_empty() {
            self.all.remove(&view);
            return;
        }
        self.rounds += 1;
        let search = self.all.entry(view).or_default();
        *search = Search {
            text: text.to_owned(),
            round: self.rounds,
            until: ENOUGH,
            ..Search::default()
        };
        if hub.is_online() {
            search.ask(hub, view);
            return;
        }
        let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
        let mut found: Vec<File> = here.filter(|file| has(file, &words)).cloned().collect();
        found.sort_by(|a, b| (b.saved_at, &b.id).cmp(&(a.saved_at, &a.id)));
        found.dedup_by(|a, b| a.id == b.id);
        (search.files, search.offline) = (found, true);
    }

    pub fn end(&mut self, view: u64) {
        self.all.remove(&view);
    }

    pub fn more(&mut self, hub: &mut Hub, view: u64) {
        let Some(search) = self.all.get_mut(&view) else {
            return;
        };
        if search.busy || search.next.is_none() || !hub.is_online() {
            return;
        }
        (search.until, search.pages) = (search.files.len() + ENOUGH, 0);
        search.ask(hub, view);
        hub.say(Say::Search(view));
    }

    pub fn found(
        &mut self,
        hub: &mut Hub,
        view: u64,
        round: u64,
        page: Result<Page, Failure>,
        now: Now,
    ) {
        let Some(search) = self.all.get_mut(&view).filter(|it| it.round == round) else {
            return;
        };
        search.busy = false;
        match page {
            Ok(page) => {
                for file in page.files {
                    if search.files.iter().all(|known| known.id != file.id) {
                        search.files.push(file);
                    }
                }
                // The same place again would go on for ever.
                let moved = page.next != search.next;
                search.next = page.next.filter(|_| moved);
                (search.problem, search.pages) = (None, search.pages + 1);
                let wanted = search.files.len() < search.until && search.pages < PAGES;
                if wanted && search.next.is_some() {
                    search.ask(hub, view);
                }
            }
            Err(why) if !hub.is_online() || why.retry_after_ms.is_some() => {
                let at = later(&why, now);
                search.again = Some(at);
                hub.wake(at);
            }
            Err(why) => search.problem = Some(why.message),
        }
        hub.say(Say::Search(view));
    }

    /// A file is another one now, or gone.
    pub fn learn(&mut self, hub: &mut Hub, id: &Id, now: Option<&File>) {
        for (view, search) in &mut self.all {
            let Some(at) = search.files.iter().position(|file| file.id == *id) else {
                continue;
            };
            match now {
                Some(file) if search.files[at] == *file => continue,
                Some(file) if file.deleted_at.is_none() => search.files[at] = file.clone(),
                _ => {
                    search.files.remove(at);
                }
            }
            hub.say(Say::Search(*view));
        }
    }

    pub fn online(&mut self, hub: &mut Hub) {
        for (view, search) in &mut self.all {
            // What the device found is only a part.
            if search.offline || search.again.is_some() {
                if search.offline {
                    search.files.clear();
                    search.offline = false;
                }
                search.ask(hub, *view);
                hub.say(Say::Search(*view));
            }
        }
    }

    pub fn all_gone(&mut self, hub: &mut Hub) {
        for view in std::mem::take(&mut self.all).into_keys() {
            hub.say(Say::Search(view));
        }
    }

    pub fn tick(&mut self, hub: &mut Hub, now: Now) {
        let online = hub.is_online();
        for (view, search) in &mut self.all {
            match search.again {
                Some(at) if at <= now.ticks && online => search.ask(hub, *view),
                Some(at) if at > now.ticks => hub.wake(at),
                _ => {}
            }
        }
    }
}
