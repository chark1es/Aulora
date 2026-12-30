//! One note: reading it, what is set on it, and what happened to it.

use aulora_api::Id;
use aulora_client_notes::{Kind as Change, Which};
use aulora_notebook::{Against, Compared, Doing, Page, Row as Piece, Saving, words};

use super::{Act, Name, Pane, Seen, Sure, depth, listed};
use crate::{
    prose::{Kind, Line, Prose},
    rows::List,
    view::{Button, Row, Sign, View},
};

/// The lines of a text have numbers below zero, so that they are never those of another row.
fn number(at: usize) -> i64 {
    -1 - i64::try_from(at).unwrap_or(i64::MAX - 1)
}

/// A line of a comparison.
fn compared(at: usize, piece: &Piece) -> Row {
    let (kind, text) = match piece {
        Piece::Line { kind, text } => {
            let kind = match kind {
                Change::Same => Kind::Paragraph,
                Change::Added => Kind::Added,
                Change::Removed => Kind::Removed,
            };
            (kind, text.clone())
        }
        Piece::Skipped(many) => {
            return Row {
                id: number(at),
                title: words::skipped(*many),
                ..Row::default()
            };
        }
    };
    Row {
        id: number(at),
        detail: text,
        prose: Some(Prose::plain(kind)),
        ..Row::default()
    }
}

impl Seen<'_> {
    fn page(&self, note: &Id) -> Option<&Page> {
        self.book.page(note)
    }

    /// Whether what someone wrote is saved, and whether that needs them.
    pub(super) fn saving(&self, note: &Id) -> Option<(String, bool)> {
        let saving = self.book.saving(note, self.now);
        let calm = matches!(
            saving,
            Saving::Saved | Saving::Waiting | Saving::Sending | Saving::Offline
        );
        Some((words::saving(&saving)?, !calm))
    }

    /// Why nothing of a note can be shown yet.
    pub(super) fn waiting(&self, note: &Id) -> String {
        // The phone may have it, and is still looking.
        let is_recalling = self.page(note).is_some_and(Page::is_recalling);
        if self.book.is_online() || is_recalling {
            "Loading…".into()
        } else {
            "This note isn’t on this phone. It opens once you’re connected.".into()
        }
    }

    fn note_status(&self, note: &Id, page: &Page) -> Vec<String> {
        let mut status = vec![];
        if page.is_unsaved() || page.is_undeleted() {
            status.extend(self.saving(note).map(|(words, _)| words));
        }
        if page.is_gone() {
            if !page.is_unsaved() {
                status.push("Someone has deleted this note.".into());
            }
            return status;
        }
        if self.book.is_behind(note) && page.note().is_some() {
            let words = "Somebody has changed this note since. The new version isn’t here yet.";
            status.push(words.into());
        } else {
            status.extend(self.age());
        }
        if page.note().is_some_and(|note| note.summary.damaged) {
            status.push(words::DAMAGED.into());
        }
        match page.problem() {
            Some(why) => status.push(why.to_owned()),
            None if page.note().is_none() && !page.is_unsaved() => status.push(self.waiting(note)),
            None => {}
        }
        status
    }

    /// The folder, and who changed it last. The row has the time.
    fn about(&self, list: &mut List<'_>, id: &Id, page: &Page) {
        let summary = self.book.summary(id);
        let Some(note) = summary.or(page.note().map(|note| &note.summary)) else {
            return;
        };
        let mut parts = vec![];
        if note.archived {
            parts.push("Archived".to_owned());
        }
        parts.push(self.folder_of(id, page));
        parts.push(format!("changed by {}", self.called(&note.last_editor)));
        let row = list.row("about", "", parts.join(" · "));
        row.at = Some(note.updated_at);
    }

    fn folder_of(&self, id: &Id, page: &Page) -> String {
        let summary = self.book.summary(id);
        let note = summary.or(page.note().map(|note| &note.summary));
        let which = match note.and_then(|note| note.folder.clone()) {
            Some(folder)
                if self
                    .book
                    .shelves()
                    .is_some_and(|all| all.folder(&folder).is_some()) =>
            {
                Which::Folder(folder)
            }
            _ => Which::Unfiled,
        };
        words::place(self.book, &which)
    }

    /// What a tap on a line of the text does: it ticks its box, or opens its link.
    fn tap(&self, row: &mut Row, id: &Id, line: &Line, edits: bool) {
        let links = line.prose.links();
        let link = match links[..] {
            [] => None,
            [link] => Some((self.act(Act::Browse(link.to_owned())), "Open the link")),
            _ => Some((self.open(Pane::Links(id.clone())), "Show the links")),
        };
        match line.tick.filter(|_| edits) {
            Some(tick) => {
                let words = if tick.done { "Untick" } else { "Tick" };
                row.tap = Some((self.act(Act::Tick(id.clone(), tick)), words));
                row.more = link.map(|(action, _)| action);
            }
            None => row.tap = link,
        }
    }

    pub(super) fn reading(&self, mut list: List<'_>, id: &Id) -> View {
        let Some(page) = self.page(id) else {
            return self.nothing();
        };
        let mut status = self.note_status(id, page);
        let there = page.note().is_some() || page.is_unsaved();
        let edits = self.may(Doing::Edit) && !page.is_gone();
        if page.is_gone() && page.is_unsaved() {
            // This is the last place where these words are.
            let new = self.act(Act::AsNew(id.clone()));
            list.tap("as new", "Make a new note of it", "", new, "Make");
            list.tap(
                "copy",
                "Copy it",
                "",
                self.act(Act::Copy(id.clone())),
                "Copy",
            );
            let ask = self.ask(Sure::Discard(id.clone(), page.seen()));
            list.tap("discard", "Discard it", "", ask, "Discard")
                .is_danger = true;
        } else if page.is_contested() {
            let words = "See what differs, and choose. Until then your version isn’t saved.";
            let conflict = self.open(Pane::Conflict(id.clone()));
            let title = if page.has_earlier() {
                "You wrote another text here before"
            } else {
                "Someone else has changed the same text"
            };
            list.tap("conflict", title, words, conflict, "Open");
        }
        let shows = there && (!page.is_gone() || page.is_unsaved());
        if shows {
            self.about(&mut list, id, page);
            let lines = self.desk.lines(id).iter().enumerate();
            // Their keys are only numbers, because all of them are made with every letter that
            // someone types above this screen.
            let lines = lines.map(|(at, line)| {
                let mut row = Row {
                    id: number(at),
                    ..line.clone().into()
                };
                self.tap(&mut row, id, line, edits);
                row
            });
            list.rows.extend(lines);
            if page.body().trim().is_empty() {
                status.push("This note is empty.".into());
            }
        }
        let title = if there {
            words::named(page.title(), "note")
        } else {
            "Note".into()
        };
        let damaged = page.note().is_none_or(|note| note.summary.damaged);
        let mut view = listed(title, status, list.rows);
        let buttons = &mut view.shape.buttons;
        if edits && !damaged {
            buttons.push(Button::other(self.act(Act::Write(id.clone())), "Edit"));
        }
        if page.note().is_some() && !page.is_gone() {
            let details = self.open(Pane::Details(id.clone()));
            buttons.push(Button::other(details, "Details"));
        }
        view
    }

    pub(super) fn preview(&self, mut list: List<'_>, id: &Id) -> View {
        let Some(page) = self.page(id) else {
            return self.nothing();
        };
        let mut status: Vec<String> = self
            .saving(id)
            .map(|(words, _)| words)
            .into_iter()
            .collect();
        for (at, line) in self.desk.lines(id).iter().enumerate() {
            let row = list.line(&format!("line {at}"), line.clone());
            self.tap(row, id, line, false);
        }
        if list.rows.is_empty() {
            status.push("This note is empty.".into());
        }
        let title = if page.title().trim().is_empty() {
            "Preview"
        } else {
            page.title()
        };
        listed(title, status, list.rows)
    }

    /// What is set on a note, and everything else that can be done with it.
    pub(super) fn details(&self, mut list: List<'_>, id: &Id) -> View {
        let Some(page) = self.page(id).filter(|page| !page.is_gone()) else {
            return self.nothing();
        };
        let summary = self.book.summary(id);
        let Some(note) = summary.or(page.note().map(|note| &note.summary)) else {
            return listed("Details", vec![self.waiting(id)], vec![]);
        };
        let (edits, deletes) = (self.may(Doing::Edit), self.may(Doing::Delete));
        let tags = &self.book.places().tags;
        let tags = tags.iter().filter(|(tag, _)| note.tags.contains(&tag.id));
        let tags: Vec<String> = tags
            .map(|(tag, _)| words::named(&tag.name, "tag"))
            .collect();
        let tags = if tags.is_empty() {
            "None".into()
        } else {
            tags.join(", ")
        };
        for (key, title, detail, pane) in [
            (
                "folder",
                "Folder",
                self.folder_of(id, page),
                Pane::Folder(id.clone()),
            ),
            ("tags", "Tags", tags, Pane::Tags(id.clone())),
        ] {
            if edits {
                list.tap(key, title, detail, self.open(pane), "Change");
            } else {
                list.row(key, title, detail);
            }
        }
        let links = self.all_links(id).len();
        if links > 0 {
            let count = if links == 1 {
                "1 link".into()
            } else {
                format!("{links} links")
            };
            let pane = self.open(Pane::Links(id.clone()));
            list.tap("links", "Links", count, pane, "Open");
        }
        let history = self.open(Pane::History(id.clone()));
        list.tap(
            "history",
            "History",
            "What was changed, and by whom",
            history,
            "Open",
        );
        let copy = self.act(Act::Copy(id.clone()));
        list.tap("copy", "Copy the text", "", copy, "Copy");
        if edits {
            let title = if note.archived {
                "Bring back from the archive"
            } else {
                "Archive"
            };
            let act = self.act(Act::Archive(id.clone(), !note.archived));
            list.tap("archive", title, "", act, "Change");
        }
        if deletes {
            // The text that stands here can be older than what the library knows.
            let own = page.note().map(|own| own.summary.revision);
            let ask = Sure::DeleteNote(id.clone(), own.unwrap_or(note.revision));
            let ask = self.ask(ask);
            list.tap("delete", "Delete", "", ask, "Delete").is_danger = true;
        }
        list.row("readers", "", words::READERS);
        let why = self.refusal(Doing::Edit);
        listed("Details", why.into_iter().collect(), list.rows)
    }

    pub(super) fn folders(&self, mut list: List<'_>, id: &Id) -> View {
        let Some(page) = self.page(id) else {
            return self.nothing();
        };
        let summary = self.book.summary(id);
        let note = summary.or(page.note().map(|note| &note.summary));
        let own = note.and_then(|note| note.folder.as_ref());
        let mut add = |key: &str, which: Which, folder: Option<Id>, inside: usize| {
            let here = own == folder.as_ref();
            let act = self.act(Act::File(id.clone(), folder));
            let name = words::place(self.book, &which);
            let row = list.tap(key, name, "", act, "Choose");
            row.check = Some(here);
            row.sign = Sign::One;
            row.depth = depth(inside);
        };
        add("none", Which::Unfiled, None, 0);
        for branch in &self.book.places().folders {
            let folder = &branch.folder.id;
            let which = Which::Folder(folder.clone());
            let key = format!("in {folder}");
            add(&key, which, Some(folder.clone()), branch.depth);
        }
        listed(
            "Folder",
            self.refusal(Doing::Edit).into_iter().collect(),
            list.rows,
        )
    }

    pub(super) fn tags(&self, mut list: List<'_>, id: &Id) -> View {
        let Some(page) = self.page(id) else {
            return self.nothing();
        };
        let summary = self.book.summary(id);
        let note = summary.or(page.note().map(|note| &note.summary));
        let own = note.map(|note| note.tags.as_slice()).unwrap_or_default();
        let mut status: Vec<String> = self.refusal(Doing::Edit).into_iter().collect();
        for (tag, _) in &self.book.places().tags {
            let on = own.contains(&tag.id);
            let act = self.act(Act::Tag(id.clone(), tag.id.clone(), !on));
            let words = if on { "Remove" } else { "Add" };
            let name = words::named(&tag.name, "tag");
            let row = list.tap(&format!("tag {}", tag.id), name, "", act, words);
            row.check = Some(on);
            row.color = Some(tag.color.clone());
        }
        if list.rows.is_empty() {
            status.push("There are no tags yet.".into());
        }
        if self.may(Doing::Edit) {
            let new = self.open(Pane::Name(Name::Tag));
            list.tap("new tag", "New tag", "", new, "Make");
        }
        listed("Tags", status, list.rows)
    }

    /// The addresses in a note, each once and in their order.
    fn all_links(&self, id: &Id) -> Vec<&str> {
        let mut links = vec![];
        for line in self.desk.lines(id) {
            for link in line.prose.links() {
                if !links.contains(&link) {
                    links.push(link);
                }
            }
        }
        links
    }

    pub(super) fn links(&self, mut list: List<'_>, id: &Id) -> View {
        for link in self.all_links(id) {
            let act = self.act(Act::Browse(link.to_owned()));
            list.tap(&format!("link {link}"), link, "", act, "Open");
        }
        let none = list.rows.is_empty();
        let none = none.then(|| "There is no link in this note.".to_owned());
        listed("Links", none.into_iter().collect(), list.rows)
    }

    /// What differs, line by line, below its title, folder and tags.
    fn differences(&self, list: &mut List<'_>, compared_with: &Compared) {
        if let Some((old, new)) = &compared_with.title {
            list.row("title", "Title", format!("“{old}” became “{new}”"));
        }
        let folder = |id: &Option<Id>| match id {
            Some(id) => words::place(self.book, &Which::Folder(id.clone())),
            None => words::place(self.book, &Which::Unfiled),
        };
        if let Some((old, new)) = &compared_with.folder {
            let detail = format!("“{}” became “{}”", folder(old), folder(new));
            list.row("folder", "Folder", detail);
        }
        let tags = |ids: &[Id]| {
            let known = &self.book.places().tags;
            let own = known.iter().filter(|(tag, _)| ids.contains(&tag.id));
            let names: Vec<String> = own.map(|(tag, _)| words::named(&tag.name, "tag")).collect();
            if names.is_empty() {
                "none".into()
            } else {
                names.join(", ")
            }
        };
        if let Some((old, new)) = &compared_with.tags {
            let detail = format!("{} became {}", tags(old), tags(new));
            list.row("tags", "Tags", detail);
        }
        let rows = compared_with.rows.iter().enumerate();
        list.rows
            .extend(rows.map(|(at, piece)| compared(at, piece)));
    }

    /// Somebody changed the same part, or an earlier start left another text. Nothing is lost before
    /// someone has chosen.
    pub(super) fn conflict(&self, mut list: List<'_>, id: &Id) -> View {
        let title = "Two versions";
        let Some(page) = self.page(id) else {
            return self.nothing();
        };
        let Some(conflict) = page.conflict() else {
            return listed(title, vec!["Both are one text again.".into()], vec![]);
        };
        let is_earlier = page.has_earlier();
        if is_earlier {
            let keep = self.ask(Sure::KeepThis(id.clone(), page.seen()));
            let detail = "The earlier text is lost.";
            list.tap("mine", "Keep this one", detail, keep, "Choose")
                .is_danger = true;
            let take = self.ask(Sure::TakeEarlier(id.clone(), page.seen()));
            let detail = "What is written here now is lost.";
            list.tap("theirs", "Take the earlier one", detail, take, "Choose")
                .is_danger = true;
        } else {
            let keep = self.act(Act::KeepMine(id.clone()));
            let detail = "Theirs stays in the history of the note.";
            list.tap("mine", "Keep mine", detail, keep, "Choose");
            let take = self.ask(Sure::TakeTheirs(id.clone(), page.seen()));
            let detail = "What you wrote since the last save is lost.";
            list.tap("theirs", "Take theirs", detail, take, "Choose")
                .is_danger = true;
        }
        if self.may(Doing::Create) {
            let new = self.act(Act::AsNew(id.clone()));
            let (title, detail) = if is_earlier {
                (
                    "Make a new note of this one",
                    "The earlier text stays here.",
                )
            } else {
                (
                    "Make a new note of mine",
                    "This one stays as they wrote it.",
                )
            };
            list.tap("both", title, detail, new, "Make");
        }
        list.heading(if is_earlier {
            "What would change with the earlier text"
        } else {
            "What would change with their version"
        });
        self.differences(&mut list, &conflict);
        let words = if is_earlier {
            "You wrote another text here before, and Aulora could only read it now."
        } else {
            "Someone else has changed the same text while you wrote."
        };
        listed(title, vec![words.into()], list.rows)
    }

    pub(super) fn history(&self, mut list: List<'_>, id: &Id) -> View {
        let history = self.page(id).and_then(Page::history);
        let Some(history) = history else {
            return self.nothing();
        };
        let mut status = vec![];
        match (history.problem(), history.entries()) {
            (Some(why), _) => {
                status.push(why.to_owned());
                let again = self.act(Act::Again(id.clone()));
                list.tap("again", "Try again", "", again, "Load");
            }
            (None, None) => status.push(self.waiting(id)),
            (None, Some(_)) => {}
        }
        for entry in history.entries().into_iter().flatten() {
            let what = words::action(entry.action);
            let title = format!("{what} by {}", self.called(&entry.actor));
            let pane = self.open(Pane::Version(id.clone(), entry.number));
            let key = format!("version {}", entry.number);
            let row = list.tap(&key, title, "", pane, "Show what changed");
            row.at = Some(entry.at);
        }
        if history.entries().is_some() {
            list.row("limit", "", "The last 100 changes are kept.");
        }
        listed("History", status, list.rows)
    }

    /// An earlier version, compared with the one before it or with the note now.
    pub(super) fn version(&self, mut list: List<'_>, id: &Id, version: i64) -> View {
        let history = self.page(id).and_then(Page::history);
        let Some(history) = history else {
            return self.nothing();
        };
        let (title, turn) = match self.desk.against {
            Against::Before => ("What this change did", "Compare with the note now"),
            Against::Now => ("From this version to now", "Compare with the one before"),
        };
        let mut status = vec![];
        match (history.problem(), history.compared()) {
            (Some(why), _) => status.push(why.to_owned()),
            (None, None) => status.push(self.waiting(id)),
            (None, Some(compared)) if compared.is_same() => {
                status.push("Nothing differs.".into());
            }
            (None, Some(_)) => {}
        }
        let entry = history.entries().into_iter().flatten();
        let mut entry = entry.filter(|entry| entry.number == version);
        if let Some(entry) = entry.next() {
            let what = words::action(entry.action);
            let words = format!("{what} by {}", self.called(&entry.actor));
            list.row("about", "", words).at = Some(entry.at);
        }
        let act = self.act(Act::Turn(id.clone(), version));
        list.tap("turn", turn, "", act, "Compare");
        let now = self.page(id).and_then(Page::note);
        let now = now.filter(|_| self.may(Doing::Edit) && history.version(version).is_some());
        if let Some(now) = now {
            let ask = self.ask(Sure::Restore(id.clone(), version, now.summary.revision));
            let detail = "The note gets this title and text again.";
            list.tap("restore", "Bring this version back", detail, ask, "Choose");
        }
        if let Some(compared) = history.compared() {
            self.differences(&mut list, compared);
        }
        listed(title, status, list.rows)
    }
}
