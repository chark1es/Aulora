//! Lists of files: which there are, what is in one, and what an event changes in it.
use crate::rights::Refusal;
use aulora_api::{
    Id,
    access::{Channel, Permission},
    files::{File, FilePlace, List, Open, Page, Shelf},
};
use std::collections::BTreeSet;

/// With more news than this at once the list is read again as a whole.
const FEW: usize = 8;

/// [`Shelf::Recent`] has no stream. Read it again when it is opened, after a connection comes
/// back, after news of any other list, and this often while somebody looks at it.
pub const RECENT_MS: u64 = 60_000;

/// Where a person finds files. The server has no folders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Shelf(Shelf),
    /// Google Docs, Sheets and Slides that they picked. `files.google` has them.
    Google,
}

/// All of them in the order of the sidebar. `drive` says whether Google Drive is connected.
/// A channel without a name of its own, such as a conversation, isn't in the list. Whoever has
/// `ViewChannel` in a channel reads its files, also without having joined it. A member of a private
/// channel sees it without that right too, and the server refuses its files then.
pub fn entries(channels: &[Channel], drive: bool) -> Vec<Entry> {
    let mut all = vec![Entry::Shelf(Shelf::Mine), Entry::Shelf(Shelf::Recent)];
    let reads = |it: &&Channel| it.permissions.has(Permission::ViewChannel);
    let named = channels
        .iter()
        .filter(|it| !it.kind.is_direct() && reads(it));
    all.extend(named.map(|it| Entry::Shelf(Shelf::Channel(it.id.clone()))));
    if drive {
        all.push(Entry::Google);
    }
    all.push(Entry::Shelf(Shelf::Deleted));
    all
}

/// The stream that says when a list changes. `None` for one that has none: for
/// [`Shelf::Recent`] every other one says it, and [`Shelf::Deleted`] is asked for when it is
/// opened.
pub fn stream(shelf: &Shelf, user: &Id) -> Option<String> {
    match shelf {
        Shelf::Mine => Some(format!("files:user:{user}")),
        Shelf::Channel(id) => Some(format!("files:channel:{id}")),
        Shelf::Recent | Shelf::Deleted => None,
    }
}

/// What to ask to bring a list up to date.
#[derive(Clone, Debug)]
pub enum Ask {
    /// This one file. Give the answer to [`Files::seen`].
    One(Open),
    /// Everything from the beginning. Give the answer to [`Files::replace`].
    All(List),
}

/// The files of one shelf, those saved last first.
#[derive(Clone, Debug)]
pub struct Files {
    shelf: Shelf,
    user: Id,
    files: Vec<File>,
    next: Option<String>,
    /// Something happened to these, and nobody has asked yet.
    news: BTreeSet<Id>,
    all: bool,
}

impl Files {
    pub fn new(shelf: Shelf, user: Id, first: Page) -> Self {
        let mut new = Self {
            shelf,
            user,
            files: Vec::new(),
            next: None,
            news: BTreeSet::new(),
            all: false,
        };
        new.replace(first);
        new
    }

    pub fn files(&self) -> &[File] {
        &self.files
    }

    pub fn shelf(&self) -> &Shelf {
        &self.shelf
    }

    /// A first page, read again. What was scrolled to further down is read again too.
    pub fn replace(&mut self, first: Page) {
        self.files.clear();
        self.all = false;
        self.join(first);
    }

    /// For the page that follows, if there is one.
    pub fn more(&self) -> Option<List> {
        let after = self.next.clone()?;
        Some(List {
            place: self.shelf.clone(),
            after: Some(after),
        })
    }

    /// The answer to [`more`](Self::more). A file that was saved in between can be in two
    /// pages, and is there once.
    pub fn join(&mut self, page: Page) {
        self.next = page.next;
        for file in page.files {
            let known = self.files.iter().find(|known| known.id == file.id);
            if known.is_none_or(|known| known.revision <= file.revision) {
                self.put(file);
            }
        }
    }

    fn put(&mut self, file: File) {
        self.files.retain(|known| known.id != file.id);
        let key = |file: &File| (file.saved_at, file.id.clone());
        let own = key(&file);
        let at = self.files.partition_point(|known| key(known) > own);
        self.files.insert(at, file);
    }

    /// The event `file` of a stream: it is new here, changed or gone.
    pub fn changed(&mut self, file: Id) {
        self.news.insert(file);
        if self.news.len() > FEW {
            self.news.clear();
            self.all = true;
        }
    }

    /// What to ask now. Every answer has to come back, also a failure.
    pub fn ask(&mut self) -> Option<Ask> {
        if self.all {
            self.all = false;
            self.news.clear();
            let place = self.shelf.clone();
            return Some(Ask::All(List { place, after: None }));
        }
        let file = self.news.pop_first()?;
        Some(Ask::One(Open { file }))
    }

    /// A file as it is now, or `None` if they can't see it any more.
    pub fn seen(&mut self, id: &Id, now: Option<File>) {
        let Some(file) = now.filter(|file| self.holds(file)) else {
            self.files.retain(|known| known.id != *id);
            return;
        };
        let known = self.files.iter().any(|known| known.id == file.id);
        // What is older than the last one that was loaded comes with its own page.
        let beyond = self.next.is_some()
            && self
                .files
                .last()
                .is_some_and(|last| last.saved_at > file.saved_at);
        if known || !beyond {
            self.put(file);
        }
    }

    /// The question failed for another reason. It is asked again.
    pub fn failed(&mut self, id: Option<Id>) {
        match id {
            Some(id) => self.changed(id),
            None => self.all = true,
        }
    }

    fn holds(&self, file: &File) -> bool {
        let user = &self.user;
        let there = file.deleted_at.is_none();
        match &self.shelf {
            Shelf::Mine => {
                let shared = file.people.iter().any(|person| person.user == *user);
                there && (file.owner == *user || shared)
            }
            Shelf::Channel(id) => there && file.place == FilePlace::Channel(id.clone()),
            Shelf::Recent => there,
            Shelf::Deleted => !there && file.can_manage,
        }
    }
}

/// A mark beside a file's name in a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    /// So many versions wait for a decision.
    Conflicts(u32),
    Broken(Refusal),
}

pub fn badge(file: &File) -> Option<Badge> {
    if file.name.is_none() {
        return Some(Badge::Broken(Refusal::Damaged));
    }
    if file.lost {
        return Some(Badge::Broken(Refusal::Lost));
    }
    (file.conflicts > 0).then_some(Badge::Conflicts(file.conflicts))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rights::file;
    use aulora_api::files::Person;

    fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }

    fn at(name: &str, saved_at: i64) -> File {
        File {
            saved_at,
            ..file(name)
        }
    }

    fn list(files: Vec<File>, next: Option<&str>) -> Files {
        let next = next.map(str::to_owned);
        Files::new(Shelf::Mine, id("mira"), Page { files, next })
    }

    fn names(list: &Files) -> Vec<&str> {
        list.files().iter().map(|file| file.id.as_str()).collect()
    }

    #[test]
    fn a_file_that_is_saved_goes_to_the_top_and_is_there_once() {
        let mut list = list(vec![at("b", 20), at("a", 10)], Some("x"));
        assert_eq!(list.more().unwrap().after.as_deref(), Some("x"));
        list.changed(id("a"));
        assert!(matches!(list.ask(), Some(Ask::One(open)) if open.file == id("a")));
        assert!(list.ask().is_none());
        let mut saved = at("a", 30);
        saved.revision = 2;
        list.seen(&id("a"), Some(saved));
        assert_eq!(names(&list), ["a", "b"]);
        // The page after it still has the old one.
        let files = vec![at("a", 10), at("c", 5)];
        list.join(Page { files, next: None });
        assert_eq!(names(&list), ["a", "b", "c"]);
        assert_eq!((list.files()[0].revision, list.more().is_none()), (2, true));
    }

    #[test]
    fn a_file_leaves_with_the_right_to_see_it_or_to_another_place() {
        let mut list = list(vec![at("b", 20), at("a", 10)], None);
        list.seen(&id("b"), None);
        assert_eq!(names(&list), ["a"]);
        let mut other = at("a", 10);
        other.owner = id("theo");
        other.people = vec![Person {
            user: id("mira"),
            edit: false,
        }];
        list.seen(&id("a"), Some(other.clone()));
        assert_eq!(names(&list), ["a"], "it is shared with Mira");
        other.people.clear();
        list.seen(&id("a"), Some(other));
        assert!(names(&list).is_empty());
        let mut gone = at("c", 10);
        gone.deleted_at = Some(1);
        list.seen(&id("c"), Some(gone));
        assert!(names(&list).is_empty());
    }

    #[test]
    fn what_is_further_down_waits_for_its_page() {
        let mut list = list(vec![at("b", 20)], Some("x"));
        list.seen(&id("a"), Some(at("a", 10)));
        assert_eq!(names(&list), ["b"]);
        list.seen(&id("c"), Some(at("c", 25)));
        assert_eq!(names(&list), ["c", "b"]);
    }

    #[test]
    fn a_flood_of_news_is_one_question() {
        let mut list = list(vec![], None);
        for n in 0..20 {
            list.changed(id(&format!("f{n}")));
        }
        let first = list.ask();
        assert!(matches!(first, Some(Ask::All(ref all)) if all.after.is_none()));
        while let Some(Ask::One(_)) = list.ask() {}
        list.failed(None);
        assert!(matches!(list.ask(), Some(Ask::All(_))));
        list.failed(Some(id("a")));
        assert!(matches!(list.ask(), Some(Ask::One(_))));
    }

    #[test]
    fn what_is_broken_shows_before_what_waits() {
        let mut file = at("a", 1);
        assert_eq!(badge(&file), None);
        file.conflicts = 2;
        assert_eq!(badge(&file), Some(Badge::Conflicts(2)));
        file.lost = true;
        assert_eq!(badge(&file), Some(Badge::Broken(Refusal::Lost)));
    }

    #[test]
    fn lists_with_a_stream_say_which() {
        let of = |shelf| stream(&shelf, &id("mira"));
        assert_eq!(of(Shelf::Mine).as_deref(), Some("files:user:mira"));
        let channel = of(Shelf::Channel(id("c1")));
        assert_eq!(channel.as_deref(), Some("files:channel:c1"));
        assert_eq!((of(Shelf::Recent), of(Shelf::Deleted)), (None, None));
    }
}
