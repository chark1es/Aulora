//! The library as lists: folders and tags, the notes in one of them, and the search.

use aulora_api::{Id, notes::NoteSummary};
use aulora_client_notes::{Branch, Order, Which};
use aulora_notebook::{Doing, words};

use super::{Act, Name, Pane, Seen, Sure, depth, listed, many};
use crate::{
    asking::{Choice, Pick},
    rows::List,
    view::{Action, Button, Kind, Sign, View},
};

/// What a list can go by, as someone reads it.
const ORDERS: [(Order, &str); 3] = [
    (Order::Updated, "Recently updated"),
    (Order::Created, "Recently created"),
    (Order::Title, "Title (A–Z)"),
];

/// One note in a list.
struct Entry<'a> {
    id: &'a Id,
    title: &'a str,
    /// The first line, or what the search found.
    text: &'a str,
    archived: bool,
    at: i64,
}

impl<'a> From<&'a NoteSummary> for Entry<'a> {
    fn from(note: &'a NoteSummary) -> Self {
        Self {
            id: &note.id,
            title: &note.title,
            text: &note.preview,
            // Every list but the search has only one kind.
            archived: false,
            at: note.updated_at,
        }
    }
}

impl Seen<'_> {
    /// How old the library is, what is missing in it, and what isn't saved.
    fn library_status(&self) -> Vec<String> {
        let book = self.book;
        let mut status = vec![];
        status.extend(book.trouble().map(str::to_owned));
        status.extend(self.age());
        if book.shelves().is_none() {
            let words = if book.is_online() || book.is_unpacking() {
                "Loading…"
            } else {
                "The notes aren’t on this phone yet. They come once you’re connected."
            };
            status.push(words.into());
        } else if !book.is_whole() {
            status.push("Older notes are still loading.".into());
        }
        match book.unsaved().count() {
            0 => {}
            1 => status.push("Something in one note isn’t saved yet.".into()),
            many => status.push(format!("Something in {many} notes isn’t saved yet.")),
        }
        status
    }

    fn place(&self, list: &mut List<'_>, key: &str, which: Which, count: usize) {
        let name = words::place(self.book, &which);
        list.tap(key, name, many(count), self.open(Pane::List(which)), "Open");
    }

    fn folder(&self, list: &mut List<'_>, branch: &Branch, indented: bool) {
        let which = Which::Folder(branch.folder.id.clone());
        let row = list.tap(
            &format!("folder {}", branch.folder.id),
            words::named(&branch.folder.name, "folder"),
            many(branch.notes),
            self.open(Pane::List(which.clone())),
            "Open",
        );
        if indented {
            row.depth = depth(branch.depth);
        }
        row.more = Some(self.open(Pane::Menu(which)));
    }

    pub(super) fn home(&self, mut list: List<'_>) -> View {
        let status = self.library_status();
        let book = self.book;
        // Some are gone from every list, so these are the only way to them.
        for (id, page) in book.unsaved() {
            if book.shelves().is_some() && book.summary(id).is_none() {
                list.tap(
                    &format!("left {id}"),
                    words::named(page.title(), "note"),
                    "Not saved. Someone has deleted this note.",
                    self.open(Pane::Note(id.clone())),
                    "Open",
                );
            }
        }
        if book.shelves().is_some() {
            let places = book.places();
            let (creates, edits) = (self.may(Doing::Create), self.may(Doing::Edit));
            self.place(&mut list, "all", Which::All, places.all);
            self.place(&mut list, "unfiled", Which::Unfiled, places.unfiled);
            self.place(&mut list, "archive", Which::Archived, places.archived);
            if creates || !places.folders.is_empty() {
                list.heading("Folders");
            }
            for branch in &places.folders {
                self.folder(&mut list, branch, true);
            }
            if creates {
                let new = self.open(Pane::Name(Name::Folder(None)));
                list.tap("new folder", "New folder", "", new, "Make");
            }
            if edits || !places.tags.is_empty() {
                list.heading("Tags");
            }
            for (tag, count) in &places.tags {
                let which = Which::Tag(tag.id.clone());
                let row = list.tap(
                    &format!("tag {}", tag.id),
                    words::named(&tag.name, "tag"),
                    many(*count),
                    self.open(Pane::List(which.clone())),
                    "Open",
                );
                row.color = Some(tag.color.clone());
                row.more = Some(self.open(Pane::Menu(which)));
            }
            if edits {
                let new = self.open(Pane::Name(Name::Tag));
                list.tap("new tag", "New tag", "", new, "Make");
            }
        }
        let mut view = listed("Notes", status, list.rows);
        let buttons = &mut view.shape.buttons;
        buttons.push(Button::other(self.open(Pane::Search), "Search"));
        if self.may(Doing::Create) {
            let new = self.open(Pane::Name(Name::Note(Which::All)));
            buttons.push(Button::other(new, "New note"));
        }
        view
    }

    fn entry(&self, list: &mut List<'_>, one: &Entry<'_>) {
        let summary = self.book.summary(one.id);
        let tags = summary.into_iter().flat_map(|note| &note.tags);
        let known = &self.book.places().tags;
        let names = tags.filter_map(|tag| {
            let (tag, _) = known.iter().find(|(own, _)| own.id == *tag)?;
            Some(words::named(&tag.name, "tag"))
        });
        let names = names.collect::<Vec<_>>().join(", ");
        let page = self.book.page(one.id);
        let unsaved = page.is_some_and(|page| page.is_unsaved());
        let parts = [
            if unsaved { "Not saved" } else { "" },
            if one.archived { "Archived" } else { "" },
            &names,
            one.text,
        ];
        let parts = parts.into_iter().filter(|part| !part.is_empty());
        let row = list.tap(
            &format!("note {}", one.id),
            words::named(one.title, "note"),
            parts.collect::<Vec<_>>().join(" · "),
            self.open(Pane::Note(one.id.clone())),
            "Open",
        );
        row.at = Some(one.at);
    }

    /// The way to choose what comes first, in this list and every other one.
    fn sorting(&self, list: &mut List<'_>) {
        let now = self.book.order();
        let chosen = ORDERS.iter().find(|(order, _)| *order == now);
        let chosen = chosen.map_or("", |(_, label)| *label);
        let options = ORDERS
            .map(|(order, label)| Choice::new(label, order == now, self.act(Act::Sort(order))));
        let pick = Pick {
            title: "Sort by".into(),
            text: None,
            options: options.into(),
        };
        let pick = Action::Pick(self.account.number, Box::new(pick));
        list.tap("sort", "Sort by", chosen, pick, "Change");
    }

    /// The notes of one place, in the order that someone chose.
    pub(super) fn list(&self, mut list: List<'_>, which: &Which) -> View {
        let book = self.book;
        let there = match which {
            Which::Folder(id) => book.shelves().is_none_or(|all| all.folder(id).is_some()),
            Which::Tag(id) => {
                let known = |tags: &[(aulora_api::notes::Tag, usize)]| {
                    tags.iter().any(|(tag, _)| tag.id == *id)
                };
                book.shelves().is_none() || known(&book.places().tags)
            }
            Which::All | Which::Unfiled | Which::Archived => true,
        };
        if !there {
            let words = match which {
                Which::Tag(_) => "Someone has deleted this tag.",
                _ => "Someone has deleted this folder.",
            };
            return listed("Notes", vec![words.into()], vec![]);
        }
        let mut status = self.library_status();
        if let Which::Folder(id) = which {
            let folders = book.places().folders.iter();
            for branch in folders.filter(|branch| branch.folder.parent.as_ref() == Some(id)) {
                self.folder(&mut list, branch, false);
            }
        }
        let notes = book.list(which);
        if notes.is_empty() && book.shelves().is_some() {
            status.push("There is no note here.".into());
        }
        // One note has no order.
        if notes.len() > 1 {
            self.sorting(&mut list);
        }
        for note in notes {
            let mut one = Entry::from(note);
            // The times in a list are those that it goes by.
            if book.order() == Order::Created {
                one.at = note.created_at;
            }
            self.entry(&mut list, &one);
        }
        let title = if book.shelves().is_some() {
            words::place(book, which)
        } else {
            "Notes".into()
        };
        let mut view = listed(title, status, list.rows);
        let buttons = &mut view.shape.buttons;
        if self.may(Doing::Create) && *which != Which::Archived {
            let new = self.open(Pane::Name(Name::Note(which.clone())));
            buttons.push(Button::other(new, "New note"));
        }
        if matches!(which, Which::Folder(_) | Which::Tag(_)) {
            let more = self.open(Pane::Menu(which.clone()));
            buttons.push(Button::other(more, "More"));
        }
        view
    }

    /// What can be done with a folder or a tag.
    pub(super) fn menu(&self, mut list: List<'_>, which: &Which) -> View {
        let title = words::place(self.book, which);
        let edits = self.may(Doing::Edit);
        let deletes = self.may(Doing::Delete);
        match which {
            Which::Folder(id) => {
                if self.may(Doing::Create) {
                    let new = self.open(Pane::Name(Name::Folder(Some(id.clone()))));
                    list.tap("inside", "New folder inside", "", new, "Make");
                }
                if edits {
                    let rename = self.open(Pane::Name(Name::Rename(id.clone())));
                    list.tap("rename", "Rename", "", rename, "Change");
                    let target = self.open(Pane::Into(id.clone()));
                    list.tap("move", "Move", "", target, "Choose");
                }
                let empty = self.book.shelves().is_some_and(|all| all.is_empty(id));
                let folder = self.book.shelves().and_then(|all| all.folder(id));
                if let Some(folder) = folder.filter(|_| deletes && empty) {
                    let ask = self.ask(Sure::DeleteFolder(id.clone(), folder.revision));
                    list.tap("delete", "Delete", "", ask, "Delete").is_danger = true;
                } else if deletes {
                    let words = "Only an empty folder can be deleted. Archived notes count too.";
                    list.row("delete", "Delete", words);
                }
            }
            Which::Tag(id) => {
                if edits {
                    let edit = self.open(Pane::Name(Name::EditTag(id.clone())));
                    list.tap("edit", "Change its name or color", "", edit, "Change");
                }
                let tags = self.book.shelves().map(|all| all.tags());
                let mut tags = tags.unwrap_or_default().into_iter();
                let tag = tags.find(|tag| tag.id == *id);
                if let Some(tag) = tag.filter(|_| deletes) {
                    let ask = self.ask(Sure::DeleteTag(id.clone(), tag.revision));
                    list.tap("delete", "Delete", "", ask, "Delete").is_danger = true;
                }
            }
            Which::All | Which::Unfiled | Which::Archived => {}
        }
        let why = self.refusal(Doing::Edit).filter(|_| list.rows.is_empty());
        listed(title, why.into_iter().collect(), list.rows)
    }

    /// Everywhere that a folder can go.
    pub(super) fn targets(&self, mut list: List<'_>, folder: &Id) -> View {
        let Some(shelves) = self.book.shelves() else {
            return self.nothing();
        };
        let Some(own) = shelves.folder(folder) else {
            return self.nothing();
        };
        let mut add = |key: &str, name: String, parent: Option<Id>, inside: usize| {
            let here = own.parent == parent;
            let act = self.act(Act::MoveFolder(folder.clone(), own.revision, parent));
            let row = list.tap(key, name, "", act, "Move here");
            row.check = Some(here);
            row.sign = Sign::One;
            row.depth = depth(inside);
        };
        add("top", "Not in another folder".into(), None, 0);
        for branch in &self.book.places().folders {
            let id = &branch.folder.id;
            if shelves.can_hold(id, folder) {
                let name = words::named(&branch.folder.name, "folder");
                add(&format!("into {id}"), name, Some(id.clone()), branch.depth);
            }
        }
        let title = format!("Move “{}”", words::named(&own.name, "folder"));
        let moved = self.desk.was_moved(folder).then(|| words::MOVED.to_owned());
        listed(title, moved.into_iter().collect(), list.rows)
    }

    pub(super) fn search(&self, mut list: List<'_>) -> View {
        let search = self.book.search();
        let mut status = vec![];
        if search.text().is_empty() {
            status.push("Type a word to search the notes.".into());
        } else {
            status.push(words::found(search));
        }
        for hit in search.hits() {
            let one = Entry {
                id: &hit.id,
                title: &hit.title,
                text: &hit.snippet,
                archived: hit.archived,
                at: hit.updated_at,
            };
            self.entry(&mut list, &one);
        }
        if !search.is_busy() && self.book.is_online() {
            let words = match (search.problem(), search.has_more()) {
                (Some(_), _) => Some("Try again"),
                (None, true) => Some("Search older notes"),
                (None, false) => None,
            };
            if let Some(words) = words {
                list.tap("more", words, "", self.act(Act::More), "Search");
            }
        }
        let mut view = listed("Search notes", status, list.rows);
        view.shape.fields = vec![Kind::SearchNotes];
        view
    }
}
