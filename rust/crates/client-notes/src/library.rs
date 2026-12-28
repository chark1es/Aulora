//! The library: every note as one line, its folders and its tags. All views are
//! made from this one list, so they need no request of their own.
use aulora_api::{
    Id,
    access::Cursor,
    notes::{
        Folder, FolderChange, Library, NoteChange, NotePage, NoteSummary, Tag, TagChange, UpdateTag,
    },
};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

/// Which notes someone looks at.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Which {
    /// Everything that isn't archived.
    #[default]
    All,
    Unfiled,
    Folder(Id),
    Tag(Id),
    Archived,
}

/// What comes first in a list of notes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Order {
    /// Whatever was changed last.
    #[default]
    Updated,
    /// Whatever was made last.
    Created,
    /// By the title, from A to Z.
    Title,
}

/// A folder with its place in the tree.
#[derive(Clone, Debug, PartialEq)]
pub struct Branch {
    pub folder: Folder,
    /// Zero at the top.
    pub depth: usize,
    /// Notes right in it that aren't archived.
    pub notes: usize,
}

/// What became of a folder since someone looked at it. A new name over another new name needs
/// a question first, and so does a move over another move. The one over the other doesn't.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Since<'a> {
    /// For the command.
    pub revision: i64,
    /// Somebody else's new name.
    pub renamed: Option<&'a str>,
    /// Somebody else has put it into another folder.
    pub moved: bool,
}

/// What to do about a tag that someone changed.
#[derive(Clone, Debug, PartialEq)]
pub enum Retag {
    Send(UpdateTag),
    /// It is that way already.
    Nothing,
    /// Somebody else has changed the same thing to something else. That is the tag now, and
    /// what to send if theirs has to go. Ask first.
    Contested(Tag, UpdateTag),
}

#[derive(Clone, Debug, Default)]
pub struct Shelves {
    folders: Vec<Folder>,
    tags: Vec<Tag>,
    notes: BTreeMap<Id, NoteSummary>,
    /// Where the list goes on that didn't fit into the snapshot.
    next: Option<Cursor>,
    /// Deleted while the list was still coming, so that no page brings them back.
    gone: BTreeSet<Id>,
}

impl Shelves {
    pub fn new(library: Library) -> Self {
        let notes = library.notes.into_iter();
        Self {
            folders: library.folders,
            tags: library.tags,
            notes: notes.map(|note| (note.id.clone(), note)).collect(),
            next: library.next,
            gone: BTreeSet::new(),
        }
    }

    /// Ask for `ListNotes` from here, until it is `None`. Before that, counts
    /// and lists aren't complete.
    pub fn next(&self) -> Option<&Cursor> {
        self.next.as_ref()
    }

    /// The answer to that question.
    pub fn add(&mut self, page: NotePage) {
        for note in page.notes {
            // An event is as new or newer.
            if !self.gone.contains(&note.id) {
                self.notes.entry(note.id.clone()).or_insert(note);
            }
        }
        self.next = page.next;
        if self.next.is_none() {
            self.gone.clear();
        }
    }

    pub fn note_changed(&mut self, change: NoteChange) {
        match change.note {
            Some(note) => {
                self.notes.insert(change.id, note);
            }
            None => {
                self.notes.remove(&change.id);
                if self.next.is_some() {
                    self.gone.insert(change.id);
                }
            }
        }
    }

    pub fn folder_changed(&mut self, change: FolderChange) {
        self.folders.retain(|folder| folder.id != change.id);
        self.folders.extend(change.folder);
    }

    pub fn tag_changed(&mut self, change: TagChange) {
        let at = self.tags.iter().position(|tag| tag.id == change.id);
        match (at, change.tag) {
            (Some(at), Some(tag)) => self.tags[at] = tag,
            (None, Some(tag)) => self.tags.push(tag),
            (_, None) => {
                self.tags.retain(|tag| tag.id != change.id);
                // They get no event of their own.
                for note in self.notes.values_mut() {
                    note.tags.retain(|tag| *tag != change.id);
                }
            }
        }
    }

    pub fn note(&self, id: &Id) -> Option<&NoteSummary> {
        self.notes.get(id)
    }

    pub fn folder(&self, id: &Id) -> Option<&Folder> {
        self.folders.iter().find(|folder| folder.id == *id)
    }

    /// For someone who renames or moves a folder, and who had it before them as `seen`.
    pub fn folder_since(&self, seen: &Folder) -> Since<'_> {
        let now = self.folder(&seen.id);
        // The answer to one's own change can be here before its event.
        let now = now.filter(|now| now.revision > seen.revision);
        Since {
            revision: now.map_or(seen.revision, |now| now.revision),
            renamed: now
                .filter(|now| now.name != seen.name)
                .map(|now| now.name.as_str()),
            moved: now.is_some_and(|now| now.parent != seen.parent),
        }
    }

    /// For someone who gives a tag this name and color, and who had it before them as `seen`.
    /// Only what they changed is sent, so the rest stays as others made it.
    pub fn retag(&self, seen: &Tag, name: &str, color: &str) -> Retag {
        let now = self.tags.iter().find(|tag| tag.id == seen.id);
        let now = now.filter(|now| now.revision > seen.revision);
        let now = now.unwrap_or(seen);
        let part = |seen: &str, mine: &str, now: &str| {
            let changed = mine != seen && mine != now;
            (changed.then(|| mine.to_owned()), changed && now != seen)
        };
        let (name, named) = part(&seen.name, name.trim(), &now.name);
        let (color, colored) = part(&seen.color, color, &now.color);
        if name.is_none() && color.is_none() {
            return Retag::Nothing;
        }
        let command = UpdateTag {
            tag: seen.id.clone(),
            revision: now.revision,
            name,
            color,
        };
        if named || colored {
            Retag::Contested(now.clone(), command)
        } else {
            Retag::Send(command)
        }
    }

    /// By name.
    pub fn tags(&self) -> Vec<&Tag> {
        let mut tags: Vec<&Tag> = self.tags.iter().collect();
        tags.sort_by_cached_key(|tag| (tag.name.to_lowercase(), tag.id.clone()));
        tags
    }

    fn is_in(&self, which: &Which, note: &NoteSummary) -> bool {
        match which {
            Which::Archived => note.archived,
            _ if note.archived => false,
            Which::All => true,
            // Whatever is in a folder that isn't here would be nowhere else.
            Which::Unfiled => note
                .folder
                .as_ref()
                .is_none_or(|folder| self.folder(folder).is_none()),
            Which::Folder(folder) => note.folder.as_ref() == Some(folder),
            Which::Tag(tag) => note.tags.contains(tag),
        }
    }

    /// Last changed first.
    pub fn notes(&self, which: &Which) -> Vec<&NoteSummary> {
        let mut found: Vec<&NoteSummary> = self
            .notes
            .values()
            .filter(|note| self.is_in(which, note))
            .collect();
        found.sort_by_key(|note| (Reverse(note.updated_at), Reverse(&note.id)));
        found
    }

    /// The same notes in this order. Those that are equal in it stay last changed first.
    pub fn sorted(&self, which: &Which, order: Order) -> Vec<&NoteSummary> {
        let mut found = self.notes(which);
        match order {
            Order::Updated => {}
            Order::Created => found.sort_by_key(|note| Reverse(note.created_at)),
            Order::Title => found.sort_by_cached_key(|note| note.title.trim().to_lowercase()),
        }
        found
    }

    pub fn count(&self, which: &Which) -> usize {
        let notes = self.notes.values();
        notes.filter(|note| self.is_in(which, note)).count()
    }

    /// Every folder once, each before those inside it.
    pub fn tree(&self) -> Vec<Branch> {
        let mut inside: BTreeMap<Option<&Id>, Vec<&Folder>> = BTreeMap::new();
        for folder in &self.folders {
            // One whose parent isn't here stands at the top.
            let parent = folder.parent.as_ref();
            let parent = parent.filter(|parent| self.folder(parent).is_some());
            inside.entry(parent).or_default().push(folder);
        }
        for list in inside.values_mut() {
            list.sort_by_key(|folder| (folder.position, &folder.id));
        }
        let mut counts: BTreeMap<&Id, usize> = BTreeMap::new();
        for note in self.notes.values().filter(|note| !note.archived) {
            if let Some(folder) = &note.folder {
                *counts.entry(folder).or_default() += 1;
            }
        }
        let mut tree: Vec<Branch> = vec![];
        let mut seen: BTreeSet<&Id> = BTreeSet::new();
        // The import can have brought a circle, which no top leads to.
        let tops = inside.get(&None).cloned().unwrap_or_default();
        for top in tops.into_iter().chain(&self.folders) {
            let mut open = vec![(top, 0)];
            while let Some((folder, depth)) = open.pop() {
                if !seen.insert(&folder.id) {
                    continue;
                }
                tree.push(Branch {
                    folder: folder.clone(),
                    depth,
                    notes: counts.get(&folder.id).copied().unwrap_or(0),
                });
                let children = inside.get(&Some(&folder.id)).into_iter().flatten();
                open.extend(children.rev().map(|child| (*child, depth + 1)));
            }
        }
        tree
    }

    /// Whether a folder can go into another one: not into itself, and into
    /// nothing that is inside it.
    pub fn can_hold(&self, parent: &Id, folder: &Id) -> bool {
        let mut up = Some(parent);
        let mut seen = BTreeSet::new();
        while let Some(id) = up {
            if id == folder {
                return false;
            }
            if !seen.insert(id) {
                break;
            }
            up = self.folder(id).and_then(|own| own.parent.as_ref());
        }
        true
    }

    /// The server deletes only empty folders. Archived notes count.
    pub fn is_empty(&self, folder: &Id) -> bool {
        self.folders
            .iter()
            .all(|own| own.parent.as_ref() != Some(folder))
            && self
                .notes
                .values()
                .all(|note| note.folder.as_ref() != Some(folder))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }

    pub fn summary(name: &str, folder: Option<&str>, updated_at: i64) -> NoteSummary {
        NoteSummary {
            id: id(name),
            folder: folder.map(id),
            title: format!("Note {name}"),
            preview: String::new(),
            tags: vec![],
            creator: id("mira"),
            last_editor: id("mira"),
            created_at: 1,
            updated_at,
            revision: 1,
            archived: false,
            damaged: false,
        }
    }

    fn folder(name: &str, parent: Option<&str>, position: i32) -> Folder {
        Folder {
            id: id(name),
            parent: parent.map(id),
            name: name.to_uppercase(),
            position,
            revision: 0,
        }
    }

    fn shelves(folders: Vec<Folder>, notes: Vec<NoteSummary>) -> Shelves {
        Shelves::new(Library {
            folders,
            tags: vec![],
            notes,
            next: None,
        })
    }

    fn names(notes: Vec<&NoteSummary>) -> Vec<&str> {
        notes.into_iter().map(|note| note.id.as_str()).collect()
    }

    #[test]
    fn every_view_is_a_part_of_one_list() {
        let mut old = summary("old", Some("f"), 9);
        old.archived = true;
        let mut tagged = summary("tagged", None, 3);
        tagged.tags = vec![id("t")];
        let lost = summary("lost", Some("nowhere"), 4);
        let own = shelves(
            vec![folder("f", None, 0)],
            vec![summary("a", Some("f"), 5), tagged, lost, old],
        );
        for (which, expected) in [
            (Which::All, vec!["a", "lost", "tagged"]),
            (Which::Unfiled, vec!["lost", "tagged"]),
            (Which::Folder(id("f")), vec!["a"]),
            (Which::Tag(id("t")), vec!["tagged"]),
            (Which::Archived, vec!["old"]),
        ] {
            assert_eq!(own.count(&which), expected.len(), "{which:?}");
            assert_eq!(names(own.notes(&which)), expected, "{which:?}");
        }
    }

    #[test]
    fn a_folder_tells_what_others_did_with_it() {
        let seen = folder("f", None, 0);
        let mut own = shelves(vec![seen.clone(), folder("g", None, 1)], vec![]);
        let quiet = |revision| Since {
            revision,
            renamed: None,
            moved: false,
        };
        assert_eq!(own.folder_since(&seen), quiet(0));
        let hear = |own: &mut Shelves, folder: &Folder| {
            own.folder_changed(FolderChange {
                id: folder.id.clone(),
                folder: Some(folder.clone()),
            });
        };
        let mut now = seen.clone();
        (now.name, now.revision) = ("Walks".into(), 1);
        hear(&mut own, &now);
        let since = own.folder_since(&seen);
        assert_eq!((since.revision, since.renamed), (1, Some("Walks")));
        assert!(!since.moved);
        // Someone who has seen that goes on from there.
        assert_eq!(own.folder_since(&now), quiet(1));
        let before = now.clone();
        (now.parent, now.revision) = (Some(id("g")), 2);
        hear(&mut own, &now);
        let since = own.folder_since(&before);
        assert_eq!((since.revision, since.renamed), (2, None));
        assert!(since.moved);
        // The answer to one's own change was faster than its event.
        let mut mine = now.clone();
        (mine.parent, mine.revision) = (None, 3);
        assert_eq!(own.folder_since(&mine), quiet(3));
    }

    #[test]
    fn folders_stand_under_their_parents() {
        let own = shelves(
            vec![
                folder("b", None, 1),
                folder("a2", Some("a"), 1),
                folder("a", None, 0),
                folder("a1", Some("a"), 0),
                folder("deep", Some("a1"), 0),
                folder("orphan", Some("gone"), 2),
                folder("x", Some("y"), 0),
                folder("y", Some("x"), 0),
            ],
            vec![summary("n", Some("a1"), 1)],
        );
        let tree = own.tree();
        let drawn: Vec<(&str, usize, usize)> = tree
            .iter()
            .map(|one| (one.folder.id.as_str(), one.depth, one.notes))
            .collect();
        assert_eq!(
            drawn,
            [
                ("a", 0, 0),
                ("a1", 1, 1),
                ("deep", 2, 0),
                ("a2", 1, 0),
                ("b", 0, 0),
                ("orphan", 0, 0),
                ("x", 0, 0),
                ("y", 1, 0),
            ]
        );
        assert!(own.can_hold(&id("b"), &id("a")));
        assert!(own.can_hold(&id("a"), &id("deep")));
        assert!(!own.can_hold(&id("a"), &id("a")));
        assert!(!own.can_hold(&id("deep"), &id("a")));
        // It ends in a circle too.
        assert!(own.can_hold(&id("x"), &id("a")));
        assert!(own.is_empty(&id("deep")) && own.is_empty(&id("b")));
        assert!(!own.is_empty(&id("a1")) && !own.is_empty(&id("a")));
    }

    #[test]
    fn a_list_has_the_order_that_someone_chose() {
        let note = |name: &str, title: &str, created_at, updated_at| {
            let mut note = summary(name, None, updated_at);
            note.title = title.into();
            note.created_at = created_at;
            note
        };
        let own = shelves(
            vec![],
            vec![
                note("n1", "Rope", 3, 5),
                note("n2", "maps", 1, 9),
                note("n3", "Huts", 2, 7),
                note("n4", "rope", 2, 8),
            ],
        );
        for (order, expected) in [
            (Order::Updated, ["n2", "n4", "n3", "n1"]),
            (Order::Created, ["n1", "n4", "n3", "n2"]),
            // Capital letters count for nothing.
            (Order::Title, ["n3", "n2", "n4", "n1"]),
        ] {
            assert_eq!(names(own.sorted(&Which::All, order)), expected);
        }
    }

    #[test]
    fn a_page_brings_nothing_back_and_nothing_old() {
        let mut own = Shelves::new(Library {
            folders: vec![],
            tags: vec![],
            notes: vec![summary("n1", None, 9)],
            next: Some(Cursor {
                at: 9,
                id: "n1".into(),
            }),
        });
        let change = |name: &str, note| NoteChange { id: id(name), note };
        own.note_changed(change("n2", None));
        let mut newer = summary("n3", None, 10);
        newer.title = "Newer".into();
        own.note_changed(change("n3", Some(newer)));
        own.add(NotePage {
            notes: vec![
                summary("n2", None, 8),
                summary("n3", None, 7),
                summary("n4", None, 6),
            ],
            next: None,
        });
        assert_eq!(names(own.notes(&Which::All)), ["n3", "n1", "n4"]);
        assert_eq!(own.note(&id("n3")).unwrap().title, "Newer");
        assert!(own.next().is_none());
    }

    #[test]
    fn a_tag_takes_only_what_someone_changed() {
        let seen = Tag {
            id: id("t"),
            name: "Soon".into(),
            color: "#111111".into(),
            revision: 0,
        };
        let mut own = shelves(vec![], vec![]);
        let hear = |own: &mut Shelves, tag: &Tag| {
            own.tag_changed(TagChange {
                id: tag.id.clone(),
                tag: Some(tag.clone()),
            });
        };
        hear(&mut own, &seen);
        let command = |revision, name: Option<&str>, color: Option<&str>| UpdateTag {
            tag: id("t"),
            revision,
            name: name.map(Into::into),
            color: color.map(Into::into),
        };
        assert_eq!(own.retag(&seen, "Soon ", "#111111"), Retag::Nothing);
        let sent = Retag::Send(command(0, Some("Now"), None));
        assert_eq!(own.retag(&seen, "Now", "#111111"), sent);
        // Another color from somebody else stays.
        let mut now = seen.clone();
        (now.color, now.revision) = ("#222222".into(), 1);
        hear(&mut own, &now);
        let sent = Retag::Send(command(1, Some("Now"), None));
        assert_eq!(own.retag(&seen, "Now", "#111111"), sent);
        // The same thing needs a question, unless both mean the same.
        let asked = Retag::Contested(now.clone(), command(1, None, Some("#333333")));
        assert_eq!(own.retag(&seen, "Soon", "#333333"), asked);
        assert_eq!(own.retag(&seen, "Soon", "#222222"), Retag::Nothing);
        let sent = Retag::Send(command(1, None, Some("#333333")));
        assert_eq!(own.retag(&now, "Soon", "#333333"), sent);
    }

    #[test]
    fn a_deleted_tag_leaves_every_note() {
        let mut note = summary("n", None, 1);
        note.tags = vec![id("t"), id("u")];
        let mut own = shelves(vec![], vec![note]);
        let tag = |name: &str| Tag {
            id: id(name),
            name: name.into(),
            color: "#000000".into(),
            revision: 0,
        };
        for name in ["u", "t"] {
            own.tag_changed(TagChange {
                id: id(name),
                tag: Some(tag(name)),
            });
        }
        assert_eq!(own.tags()[0].name, "t");
        own.tag_changed(TagChange {
            id: id("t"),
            tag: None,
        });
        assert_eq!(own.tags().len(), 1);
        assert_eq!(own.note(&id("n")).unwrap().tags, [id("u")]);
        own.folder_changed(FolderChange {
            id: id("f"),
            folder: Some(folder("f", None, 0)),
        });
        own.folder_changed(FolderChange {
            id: id("f"),
            folder: Some(folder("f", None, 3)),
        });
        assert_eq!(own.tree().len(), 1);
    }
}
