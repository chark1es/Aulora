//! Finding notes by their words. The server searches the texts, some notes at a time.
//! Without it, and until it has answered, titles and first lines have to do.

use std::cmp::Reverse;

use aulora_api::{
    Failure,
    access::Cursor,
    notes::{NoteHit, SearchNotes, SearchPage},
};
use aulora_client_notes::{Shelves, Which};

use crate::{Notebook, Now, Out, Say, words};

/// Before the server is asked for what someone types.
const PAUSE_MS: u64 = 250;

#[derive(Debug, Default)]
pub struct Search {
    text: String,
    /// When to ask, and from where.
    due: Option<(u64, Option<Cursor>)>,
    /// Counts the questions. Only the answer to the last one is of use.
    round: u64,
    waits: bool,
    hits: Vec<NoteHit>,
    /// The hits are from the server.
    answered: bool,
    next: Option<Cursor>,
    scanned: usize,
    problem: Option<String>,
}

impl Search {
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Best first.
    pub fn hits(&self) -> &[NoteHit] {
        &self.hits
    }

    /// The server hasn't said anything about this text yet. The hits are from titles and
    /// first lines so far.
    pub fn is_busy(&self) -> bool {
        self.waits || self.due.is_some()
    }

    /// Older notes haven't been searched. See [`Notebook::look_further`].
    pub fn has_more(&self) -> bool {
        self.next.is_some()
    }

    /// How many notes the server has looked at.
    pub fn scanned(&self) -> usize {
        self.scanned
    }

    /// Why only titles and first lines were searched, or why it doesn't go on.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    fn set(&mut self, text: &str, shelves: Option<&Shelves>, online: bool, now: Now) {
        let text = text.trim();
        if self.text == text {
            return;
        }
        *self = Self {
            text: text.to_owned(),
            round: self.round,
            ..Self::default()
        };
        if text.is_empty() {
            return;
        }
        if online {
            self.due = Some((now.ticks + PAUSE_MS, None));
        } else {
            self.problem = Some(words::OFFLINE.into());
        }
        self.refresh(shelves);
    }

    /// The library is another one. What the server found stays as it was.
    pub(crate) fn refresh(&mut self, shelves: Option<&Shelves>) {
        if self.answered || self.text.is_empty() {
            return;
        }
        let words: Vec<String> = self
            .text
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        let found = shelves.into_iter().flat_map(|shelves| {
            let mut all = shelves.notes(&Which::All);
            all.extend(shelves.notes(&Which::Archived));
            all
        });
        self.hits = found
            .filter_map(|note| {
                let text = format!("{}\n{}", note.title, note.preview).to_lowercase();
                let score = words.iter().filter(|word| text.contains(*word)).count();
                (score > 0).then(|| NoteHit {
                    id: note.id.clone(),
                    title: note.title.clone(),
                    snippet: note.preview.clone(),
                    score: u32::try_from(score).unwrap_or(u32::MAX),
                    archived: note.archived,
                    updated_at: note.updated_at,
                })
            })
            .collect();
        self.sort();
    }

    fn sort(&mut self) {
        self.hits
            .sort_by_key(|hit| Reverse((hit.score, hit.updated_at)));
    }

    /// There is a connection again.
    pub(crate) fn online(&mut self, ticks: u64) {
        if self.problem.take().is_some() && !self.text.is_empty() {
            self.due = Some((ticks, self.next.clone()));
        }
    }

    pub(crate) fn due(&self) -> Option<u64> {
        self.due.as_ref().map(|(at, _)| *at)
    }

    /// The question that is due.
    pub(crate) fn leaves(&mut self, ticks: u64) -> Option<(u64, SearchNotes)> {
        let (_, before) = self.due.take_if(|(at, _)| *at <= ticks)?;
        self.round += 1;
        self.waits = true;
        let text = self.text.clone();
        Some((self.round, SearchNotes { text, before }))
    }

    /// Whether this was the last question.
    pub(crate) fn answered(&mut self, round: u64, page: Result<SearchPage, Failure>) -> bool {
        // Something else was typed, or the search is over.
        if round != self.round || !self.waits {
            return false;
        }
        self.waits = false;
        match page {
            Ok(page) => {
                if !std::mem::replace(&mut self.answered, true) {
                    self.hits.clear();
                }
                self.scanned += page.scanned;
                self.next = page.next;
                // A note that changed meanwhile can be on two pages.
                self.hits
                    .retain(|hit| page.hits.iter().all(|new| new.id != hit.id));
                self.hits.extend(page.hits);
                self.sort();
            }
            Err(error) => self.problem = Some(error.message),
        }
        true
    }
}

impl Notebook {
    pub fn search(&self) -> &Search {
        &self.search
    }

    /// Someone types this into the search. Empty ends it.
    pub fn look_for(&mut self, text: &str, now: Now) -> Out {
        let mut out = Out::default();
        // For the titles, until the server has answered.
        self.want_library(&mut out);
        self.search
            .set(text, self.shelves.as_ref(), self.online, now);
        out.say(Say::Found);
        self.finish(out, now)
    }

    /// Goes on with older notes, or tries again.
    pub fn look_further(&mut self, now: Now) -> Out {
        let mut out = Out::default();
        let search = &mut self.search;
        if self.online && !search.is_busy() && (search.has_more() || search.problem.is_some()) {
            search.problem = None;
            search.due = Some((now.ticks, search.next.clone()));
            out.say(Say::Found);
        }
        self.finish(out, now)
    }
}
