//! What happened to a note, and what its earlier versions said.

use std::collections::{BTreeMap, BTreeSet};

use aulora_api::{
    Failure, Id,
    notes::{GetRevision, NoteHistory, NoteText, Revision, RevisionEntry},
};
use aulora_client_notes::{Kind, Part, Text, folded, lines};

use crate::{
    Notebook, Now, Out, Page, Say,
    acts::What,
    notebook::{Asked, read},
    words,
};

/// So many lines that didn't change stand around those that did.
const AROUND: usize = 3;

/// What an earlier version is compared with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Against {
    /// The one before it: what this change did.
    #[default]
    Before,
    /// The note as it is now: what bringing the version back would undo.
    Now,
}

/// A line of a comparison, or a gap in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Line {
        kind: Kind,
        text: String,
    },
    /// So many lines that are the same in both.
    Skipped(usize),
}

/// What differs, from an older text to a newer one.
#[derive(Clone, Debug, PartialEq)]
pub struct Compared {
    /// The older one and the newer one, if they differ.
    pub title: Option<(String, String)>,
    pub folder: Option<(Option<Id>, Option<Id>)>,
    pub tags: Option<(Vec<Id>, Vec<Id>)>,
    /// Empty if the text is the same.
    pub rows: Vec<Row>,
}

impl Compared {
    pub(crate) fn texts(old: &Text, new: &Text) -> Self {
        let title =
            (old.title.trim() != new.title.trim()).then(|| (old.title.clone(), new.title.clone()));
        let all = lines(&old.body, &new.body);
        let rows = if old.body == new.body {
            vec![]
        } else {
            folded(&all, AROUND)
                .into_iter()
                .flat_map(|part| match part {
                    Part::Skipped(many) => vec![Row::Skipped(many)],
                    Part::Lines(lines) => lines
                        .iter()
                        .map(|line| Row::Line {
                            kind: line.kind,
                            text: line.text.to_owned(),
                        })
                        .collect(),
                })
                .collect()
        };
        Self {
            title,
            folder: None,
            tags: None,
            rows,
        }
    }

    fn versions(old: &NoteText, new: &NoteText) -> Self {
        let text = |note: &NoteText| Text {
            title: note.title.clone(),
            body: note.body.clone(),
        };
        let both = Self::texts(&text(old), &text(new));
        let set = |tags: &[Id]| tags.iter().cloned().collect::<BTreeSet<Id>>();
        Self {
            folder: (old.folder_id != new.folder_id)
                .then(|| (old.folder_id.clone(), new.folder_id.clone())),
            tags: (set(&old.tag_ids) != set(&new.tag_ids))
                .then(|| (old.tag_ids.clone(), new.tag_ids.clone())),
            ..both
        }
    }

    pub fn is_same(&self) -> bool {
        self.title.is_none() && self.folder.is_none() && self.tags.is_none() && self.rows.is_empty()
    }
}

/// The changes of one note, for as long as someone looks at them.
#[derive(Debug, Default)]
pub struct History {
    entries: Option<Vec<RevisionEntry>>,
    /// The revision that the note had when they were asked for.
    asked: Option<i64>,
    loading: bool,
    problem: Option<String>,
    found: BTreeMap<i64, Revision>,
    picked: Option<(i64, Against)>,
    compared: Option<Compared>,
}

impl History {
    /// Newest first. The server keeps the last hundred. Nothing until they are here.
    pub fn entries(&self) -> Option<&[RevisionEntry]> {
        self.entries.as_deref()
    }

    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// The version that someone looks at, and what it is compared with.
    pub fn picked(&self) -> Option<(i64, Against)> {
        self.picked
    }

    /// Nothing until it is here.
    pub fn compared(&self) -> Option<&Compared> {
        self.compared.as_ref()
    }

    /// What a version said, by the number of its entry. Nothing until it is here.
    pub fn version(&self, number: i64) -> Option<Text> {
        let version = self.found.get(&number)?.after.as_ref()?;
        Some(Text {
            title: version.title.clone(),
            body: version.body.clone(),
        })
    }

    /// Asks again for what couldn't be loaded.
    pub(crate) fn again(&mut self) {
        if self.problem.take().is_some() || self.entries.is_none() {
            self.asked = None;
        }
    }

    /// Whether to ask for the changes now, with the note at this revision.
    pub(crate) fn leaves(&mut self, revision: Option<i64>) -> bool {
        let Some(revision) = revision else {
            return false;
        };
        let new = self.asked.is_none_or(|asked| revision > asked);
        if self.loading || !new {
            return false;
        }
        (self.asked, self.loading) = (Some(revision), true);
        true
    }

    fn compare(&mut self, now: Option<NoteText>) {
        self.compared = None;
        let Some((number, against)) = self.picked else {
            return;
        };
        let Some(revision) = self.found.get(&number) else {
            return;
        };
        let Some(after) = &revision.after else {
            self.problem = Some(words::UNREADABLE.into());
            return;
        };
        self.compared = match against {
            Against::Before => {
                let nothing = NoteText {
                    title: String::new(),
                    body: String::new(),
                    folder_id: None,
                    tag_ids: vec![],
                };
                let before = revision.before.as_ref().unwrap_or(&nothing);
                Some(Compared::versions(before, after))
            }
            Against::Now => now.map(|now| Compared::versions(after, &now)),
        };
    }
}

impl Page {
    /// From what is written here to what somebody else saved, or to what an earlier start left if
    /// that is the question ([`Page::has_earlier`]): what would change here with the other version.
    /// Nothing if there is no conflict. Made anew by each call.
    pub fn conflict(&self) -> Option<Compared> {
        let other = self.other()?;
        Some(Compared::texts(&self.editing.as_ref()?.text, &other))
    }

    /// Either side of a comparison can be another one now.
    pub(crate) fn compare_again(&mut self) {
        let Some(history) = &mut self.history else {
            return;
        };
        let now = self.note.as_ref().map(|note| NoteText {
            title: note.summary.title.clone(),
            body: note.body.clone(),
            folder_id: note.summary.folder.clone(),
            tag_ids: note.summary.tags.clone(),
        });
        history.compare(now);
    }
}

impl Notebook {
    /// For each view that shows what happened to an open note. [`Page::history`] has it then, and
    /// stays up to date until each of them has called [`Notebook::look_away`].
    pub fn look_back(&mut self, note: &Id, now: Now) -> Out {
        if let Some((_, looks)) = self.left.get_mut(note) {
            *looks += 1;
        }
        if let Some(page) = self.pages.get_mut(note) {
            page.looks += 1;
            page.history.get_or_insert_default();
        }
        self.look_again(note, now)
    }

    /// Someone wants to load what couldn't be loaded of the history.
    pub fn look_again(&mut self, note: &Id, now: Now) -> Out {
        let mut out = Out::default();
        let page = self.pages.get_mut(note);
        if let Some(history) = page.and_then(|page| page.history.as_mut()) {
            history.again();
            out.say(Say::Note(note.clone()));
            self.go(note, now, &mut out);
        }
        self.finish(out, now)
    }

    /// The note itself shows again, and the list of its changes stays.
    pub fn stop_comparing(&mut self, note: &Id, now: Now) -> Out {
        let mut out = Out::default();
        let page = self.pages.get_mut(note);
        if let Some(history) = page.and_then(|page| page.history.as_mut()) {
            (history.picked, history.compared) = (None, None);
            history.problem = None;
            out.say(Say::Note(note.clone()));
        }
        self.finish(out, now)
    }

    /// A view is done with the history. It goes with the last one.
    pub fn look_away(&mut self, note: &Id, now: Now) -> Out {
        let mut out = Out::default();
        if let Some((_, looks)) = self.left.get_mut(note) {
            *looks = looks.saturating_sub(1);
        }
        if let Some(page) = self.pages.get_mut(note) {
            page.looks = page.looks.saturating_sub(1);
            if page.looks == 0 {
                self.drop_history(note);
            }
            out.say(Say::Note(note.clone()));
        }
        self.finish(out, now)
    }

    /// Nobody looks at the history any more. An answer that is still to come is about this one, and
    /// not about the next.
    pub(crate) fn drop_history(&mut self, note: &Id) {
        if let Some(page) = self.pages.get_mut(note) {
            (page.history, page.looks) = (None, 0);
        }
        let list = Asked::History(note.clone());
        self.asks.retain(|_, asked| *asked != list);
    }

    /// Compares a version, by the number of its entry.
    pub fn compare(&mut self, note: &Id, number: i64, against: Against, now: Now) -> Out {
        let mut out = Out::default();
        let online = self.online;
        let asked = Asked::Revision(note.clone(), number);
        let waits = self.asks.values().any(|other| *other == asked);
        let page = self.pages.get_mut(note);
        if let Some(page) = page.filter(|page| page.history.is_some()) {
            let mut asks = false;
            if let Some(history) = &mut page.history {
                history.picked = Some((number, against));
                history.problem = None;
                let there = history.found.contains_key(&number);
                asks = !there && !waits && online;
                if !there && !online {
                    history.problem = Some(words::OFFLINE.into());
                }
            }
            page.compare_again();
            out.say(Say::Note(note.clone()));
            if asks {
                let note = note.clone();
                self.ask(asked, GetRevision { note, number }, &mut out);
            }
        }
        self.finish(out, now)
    }

    pub(crate) fn listed(&mut self, note: &Id, answer: Result<String, Failure>, out: &mut Out) {
        let page = self.pages.get_mut(note);
        let Some(history) = page.and_then(|page| page.history.as_mut()) else {
            return;
        };
        history.loading = false;
        match read::<NoteHistory>(answer) {
            Ok(entries) => history.entries = Some(entries),
            Err(error) => history.problem = Some(error.message),
        }
        out.say(Say::Note(note.clone()));
    }

    pub(crate) fn looked_up(
        &mut self,
        note: &Id,
        number: i64,
        answer: Result<String, Failure>,
        out: &mut Out,
    ) {
        let Some(page) = self.pages.get_mut(note) else {
            return;
        };
        let Some(history) = &mut page.history else {
            return;
        };
        match read::<GetRevision>(answer) {
            Ok(revision) => {
                history.found.insert(number, revision);
            }
            Err(error) if history.picked.is_some_and(|(picked, _)| picked == number) => {
                history.problem = Some(error.message);
            }
            Err(_) => return,
        }
        page.compare_again();
        out.say(Say::Note(note.clone()));
    }

    /// Makes an earlier version the note's title and text again. What the note has now stays in
    /// its history. [`Say::Restored`] says that it worked, and [`Say::Acted`] with the number too,
    /// or why not. Ask first. `version` is the one that the question was about, from
    /// [`History::version`]: another view can look at another one before the answer. `seen` is the
    /// revision that the note had then: if it has another one since, they have to look again.
    pub fn restore(&mut self, note: &Id, version: Option<Text>, seen: i64, now: Now) -> (u64, Out) {
        let page = self.pages.get(note);
        let own = page.and_then(Page::note).map(|note| note.summary.revision);
        let listed = self.summary(note).map(|note| note.revision);
        let is_newer = own.max(listed) != Some(seen);
        let shown = page.and_then(Page::note).map(Text::of);
        let why = match (version, &shown) {
            (Some(_), Some(_)) if page.is_some_and(Page::is_unsaved) => words::SAVE_FIRST,
            (Some(_), Some(_)) if is_newer => words::CHANGED,
            (Some(version), Some(shown)) if version == *shown => words::SAME,
            (Some(version), Some(_)) => {
                let what = What::Text(version.title, version.body);
                return self.change(note, what, now);
            }
            _ => words::UNREADABLE,
        };
        let mut out = Out::default();
        let act = self.number();
        let result = Err(why.to_owned());
        out.say(Say::Acted { act, result });
        (act, self.finish(out, now))
    }
}
