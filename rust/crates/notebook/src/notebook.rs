//! The library, and everything that comes from outside.

use std::{
    cell::OnceCell,
    collections::{BTreeMap, BTreeSet},
    hash::{DefaultHasher, Hash, Hasher},
};

use aulora_api::{
    Code, Failure, Id, Query,
    access::{Me, Permission},
    notes::{GetNote, Library, ListNotes, Note, NoteSummary, SearchNotes, Tag},
};
use aulora_api_client::{Again, Link, News};
use aulora_client_chat::merge::joined;
use aulora_client_notes::{Branch, Editing, Order, Shelves, Text, Which, edit::PAUSE_MS};

use crate::{
    Back, Doing, Now, Out, Page, Question, Rescued, STREAM, Say, Search, Want,
    acts::Acting,
    keeper::{About, Came, Changed, Kept, Work},
    words,
};

const WORKSPACE: &str = "workspace";

/// Before something that went wrong is tried again.
pub(crate) const AGAIN_MS: u64 = 5000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Neither the device nor the server has said anything yet.
    Loading,
    Here,
    /// This person may not see notes, or the workspace has none. Show nothing of them.
    Hidden,
}

/// How old what is shown can be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Age {
    /// It is what the server has.
    Now,
    /// It was, at this time of the server in Unix milliseconds. Say so.
    Since(i64),
    Unknown,
}

/// Everything beside the list, with numbers of notes. Archived ones count nowhere else.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Places {
    pub all: usize,
    pub unfiled: usize,
    pub archived: usize,
    /// Each before those inside it.
    pub folders: Vec<Branch>,
    /// By name.
    pub tags: Vec<(Tag, usize)>,
}

/// What a question was about.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Asked {
    List,
    Note(Id),
    /// Somebody was faster than this act. It goes on from what the note is now.
    Revise(u64),
    History(Id),
    Revision(Id, i64),
    Search(u64),
}

/// The notes of one account.
#[derive(Debug)]
pub struct Notebook {
    pub(crate) me: Id,
    pub(crate) rights: Option<Me>,
    state: State,
    /// The server closed the stream, whatever the rights say. It is tried again when they
    /// change, or with the next connection.
    barred: bool,
    /// When to ask for it once more all the same.
    again: Again,
    /// Their rights and the workspace say that they may see notes.
    sees: bool,
    /// Notes that views showed when access ended: how many of them, and whether one looked at the
    /// history. They show it again if access comes back.
    pub(crate) left: BTreeMap<Id, (usize, bool)>,
    /// The device has said what it has.
    opened: bool,
    /// When to read once more what it couldn't read of that, and how often that has failed.
    rereads: Again,
    unread: u32,
    /// Notes of which the device has found a draft, and that have it now.
    pub(crate) taken: BTreeSet<Id>,
    /// Somebody needs the library. Before that, only what isn't saved is worth a request.
    wanted: bool,
    /// The device was asked for the library that it has.
    fetching: bool,
    pub(crate) shelves: Option<Shelves>,
    /// Nothing until somebody chooses one, here or before.
    order: Option<Order>,
    places: OnceCell<Places>,
    version: u64,
    /// The event before the first one after the last snapshot.
    head: i64,
    /// The last event that was used. Whoever else follows the stream can make it come again.
    seen: i64,
    pub(crate) online: bool,
    /// The library is what the server has.
    fresh: bool,
    at: Option<i64>,
    trouble: Option<String>,
    /// When to ask for the rest of the list again.
    rest_at: Option<u64>,
    pub(crate) pages: BTreeMap<Id, Page>,
    pub(crate) asks: BTreeMap<u64, Asked>,
    pub(crate) acts: BTreeMap<u64, Acting>,
    last: u64,
    pub(crate) search: Search,
    resting: bool,
}

/// What is written in a note now, and what an earlier start left there, as one text if that can be.
/// It keeps what the older one began from: if the note is another one by now, a person decides. If
/// the two exclude each other, both stay, and the person chooses.
fn together(mut own: Editing, mut left: Editing) -> Editing {
    let (base, new) = (&own.base, &own.text);
    let title = joined(&base.title, &new.title, &left.text.title);
    let body = joined(&base.body, &new.body, &left.text.body);
    if let (Some(title), Some(body), None) = (title, body, own.earlier()) {
        left.text = Text { title, body };
        return left;
    }
    own.keeps_beside(left);
    own
}

impl Notebook {
    /// The notes of the account that belongs to `me`. It looks for what an earlier start
    /// couldn't save, and sends exactly that. The rest begins with
    /// [`Notebook::open_library`].
    pub fn new(me: Id) -> (Self, Out) {
        let this = Self {
            me,
            rights: None,
            state: State::Loading,
            barred: false,
            again: Again::default(),
            sees: false,
            left: BTreeMap::new(),
            opened: false,
            rereads: Again::default(),
            unread: 0,
            taken: BTreeSet::new(),
            wanted: false,
            fetching: false,
            shelves: None,
            order: None,
            places: OnceCell::new(),
            version: 0,
            head: 0,
            seen: 0,
            online: false,
            fresh: false,
            at: None,
            trouble: None,
            rest_at: None,
            pages: BTreeMap::new(),
            asks: BTreeMap::new(),
            acts: BTreeMap::new(),
            last: 0,
            search: Search::default(),
            resting: false,
        };
        let mut out = Out::default();
        out.keep(Work::Open);
        (this, out)
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// Whether the device has said what an earlier start couldn't save. Before that, there can be
    /// more than [`Notebook::unsaved`] says.
    pub fn knows_unsaved(&self) -> bool {
        self.opened && self.unread == 0
    }

    pub fn is_online(&self) -> bool {
        self.online
    }

    /// The device is still looking whether it has the library. Until it is done, nobody knows
    /// whether the library is here.
    pub fn is_unpacking(&self) -> bool {
        !self.opened || self.fetching
    }

    pub fn age(&self) -> Age {
        if self.online && self.fresh {
            return Age::Now;
        }
        self.at.map_or(Age::Unknown, Age::Since)
    }

    /// Why the library can't be loaded now, as the server says it.
    pub fn trouble(&self) -> Option<&str> {
        // The first time can be too early, before the server has accepted the account.
        let unread = (self.unread > 1).then_some(words::UNREAD);
        self.trouble.as_deref().or(unread)
    }

    /// Whether every note is in the lists. Until then say that older ones are still coming.
    pub fn is_whole(&self) -> bool {
        let shelves = self.shelves.as_ref();
        shelves.is_some_and(|shelves| shelves.next().is_none())
    }

    /// Goes up when the library changes, so that a view can keep what it made of it.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Nothing before the library is here.
    pub fn shelves(&self) -> Option<&Shelves> {
        self.shelves.as_ref()
    }

    pub fn summary(&self, note: &Id) -> Option<&NoteSummary> {
        self.shelves.as_ref()?.note(note)
    }

    /// In the order that somebody chose on this device, or last changed first.
    pub fn list(&self, which: &Which) -> Vec<&NoteSummary> {
        let shelves = self.shelves.as_ref();
        shelves.map_or_else(Vec::new, |shelves| shelves.sorted(which, self.order()))
    }

    /// What comes first in every [`Notebook::list`].
    pub fn order(&self) -> Order {
        self.order.unwrap_or_default()
    }

    /// Somebody wants another order. This device remembers it.
    pub fn sort_by(&mut self, order: Order, now: Now) -> Out {
        let mut out = Out::default();
        if self.order() != order {
            self.order = Some(order);
            self.version += 1;
            out.say(Say::Library);
            out.keep(Work::Order(order));
        }
        self.finish(out, now)
    }

    /// Made once for each [`Notebook::version`].
    pub fn places(&self) -> &Places {
        self.places.get_or_init(|| {
            let Some(shelves) = &self.shelves else {
                return Places::default();
            };
            let notes = shelves.notes(&Which::All);
            let mut counts: BTreeMap<&Id, usize> = BTreeMap::new();
            for tag in notes.iter().flat_map(|note| &note.tags) {
                *counts.entry(tag).or_default() += 1;
            }
            let count = |tag: &Tag| counts.get(&tag.id).copied().unwrap_or(0);
            let tags = shelves.tags().into_iter();
            Places {
                all: notes.len(),
                unfiled: shelves.count(&Which::Unfiled),
                archived: shelves.count(&Which::Archived),
                folders: shelves.tree(),
                tags: tags.map(|tag| (tag.clone(), count(tag))).collect(),
            }
        })
    }

    pub(crate) fn number(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    pub(crate) fn ask(&mut self, asked: Asked, question: impl Into<Question>, out: &mut Out) {
        let ask = self.number();
        self.asks.insert(ask, asked);
        let question = question.into();
        out.wants.push(Want::Ask { ask, question });
    }

    fn changed(&mut self, out: &mut Out) {
        self.version += 1;
        self.places = OnceCell::new();
        self.search.refresh(self.shelves.as_ref());
        out.say(Say::Library);
    }

    /// What this person may do, as the account knows it, and whether the workspace has notes.
    /// Call it after everything that the connection says. Nothing means that it isn't known,
    /// and then nothing changes.
    pub fn allow(&mut self, me: Option<&Me>, addon: Option<bool>, now: Now) -> Out {
        let mut out = Out::default();
        let Some(me) = me else {
            return self.finish(out, now);
        };
        let sees = me.permissions.has(Permission::ViewNotes) && addon != Some(false);
        if self.rights.as_ref() != Some(me) {
            self.rights = Some(me.clone());
            self.barred = false;
            out.say(Say::Library);
            self.about(&mut out);
            for note in self.pages.keys() {
                out.say(Say::Note(note.clone()));
            }
        }
        self.sees = sees;
        if !sees {
            self.lose(&mut out);
            // It comes back with the rights, or with the workspace's choice.
            (self.barred, self.again) = (false, Again::default());
        } else if self.state == State::Hidden && !self.barred {
            self.state = State::Loading;
            out.say(Say::Library);
            if self.opened && self.wanted {
                out.wants.push(Want::Follow(None));
            }
        }
        self.go_all(now, &mut out);
        self.finish(out, now)
    }

    /// Everything that the connection says, also about other streams.
    pub fn hear(&mut self, news: &News, now: Now) -> Out {
        let mut out = Out::default();
        match news {
            News::Link(Link::Online) | News::Welcome { .. } => {
                if !self.online {
                    self.online = true;
                    self.barred = false;
                    self.search.online(now.ticks);
                    self.met(&mut out);
                }
            }
            News::Link(_) => {
                if self.online && self.fresh {
                    self.at = Some(now.server);
                    self.about(&mut out);
                }
                (self.online, self.fresh) = (false, false);
                self.met(&mut out);
            }
            News::Snapshot { stream, .. }
                if stream == STREAM && self.state == State::Hidden && !self.again.is_asked() => {}
            News::Snapshot { stream, head, data } if stream == STREAM => {
                match serde_json::from_value(data.clone()) {
                    Ok(library) => self.snapshot(*head, library, now, &mut out),
                    Err(_) => self.unreadable(&mut out),
                }
            }
            News::Event {
                stream,
                seq,
                kind,
                data,
            } if stream == STREAM => {
                self.event(*seq, kind, data.as_ref(), &mut out);
            }
            News::Ready { stream } if stream == STREAM && self.shelves.is_some() => {
                self.fresh = true;
                self.trouble = None;
                self.at = Some(now.server);
                self.about(&mut out);
                out.say(Say::Library);
            }
            News::Delayed { stream, error } if stream == STREAM => {
                self.fresh = false;
                self.trouble = Some(error.message.clone());
                out.say(Say::Library);
            }
            News::Closed { stream, .. } if stream == STREAM => {
                self.barred = true;
                self.lose(&mut out);
                self.again.ended(now.ticks);
            }
            News::Closed { stream, .. } if stream == WORKSPACE && self.state != State::Hidden => {
                // The rights are gone with the workspace, and come with it again.
                self.barred = false;
                self.lose(&mut out);
            }
            _ => {}
        }
        self.go_all(now, &mut out);
        self.finish(out, now)
    }

    /// The connection came or went.
    fn met(&mut self, out: &mut Out) {
        out.say(Say::Library);
        out.say(Say::Found);
        for (note, page) in &mut self.pages {
            page.load_at = None;
            if let Some(history) = &mut page.history {
                history.again();
            }
            out.say(Say::Note(note.clone()));
        }
    }

    fn unreadable(&mut self, out: &mut Out) {
        self.trouble = Some(words::TOO_NEW.into());
        out.say(Say::Library);
    }

    fn snapshot(&mut self, head: i64, library: Library, now: Now, out: &mut Out) {
        (self.head, self.seen) = (head, head);
        self.state = State::Here;
        (self.barred, self.again) = (false, Again::default());
        for (note, (views, looks)) in std::mem::take(&mut self.left) {
            let page = self.pages.entry(note.clone()).or_default();
            page.views += views;
            if looks {
                page.history.get_or_insert_default();
            }
            out.say(Say::Note(note));
        }
        self.at = Some(now.server);
        // What an earlier snapshot still asked for has other places in the list.
        self.asks.retain(|_, asked| *asked != Asked::List);
        self.rest_at = None;
        out.keep(Work::Snapshot {
            head,
            library: Box::new(library.clone()),
            about: Box::new(self.standing(library.next.is_none())),
        });
        self.shelves = Some(Shelves::new(library));
        self.sort_out();
        self.changed(out);
        self.more_notes(out);
    }

    /// Finds the open notes that were deleted meanwhile.
    fn sort_out(&mut self) {
        let Some(shelves) = &self.shelves else { return };
        let whole = shelves.next().is_none();
        for (note, page) in &mut self.pages {
            if shelves.note(note).is_some() {
                page.gone = false;
            } else if whole {
                page.gone = true;
            }
        }
    }

    fn more_notes(&mut self, out: &mut Out) {
        let shelves = self.shelves.as_ref();
        if let Some(before) = shelves.and_then(Shelves::next).cloned() {
            let before = Some(before);
            self.ask(Asked::List, ListNotes { before }, out);
        }
    }

    fn event(&mut self, seq: i64, kind: &str, data: Option<&serde_json::Value>, out: &mut Out) {
        if seq <= self.seen {
            return;
        }
        self.seen = seq;
        let read = |data: serde_json::Value| {
            Some(match kind {
                "folder" => Changed::Folder(serde_json::from_value(data).ok()?),
                "tag" => Changed::Tag(serde_json::from_value(data).ok()?),
                "note" => Changed::Note(serde_json::from_value(data).ok()?),
                _ => return None,
            })
        };
        let change = data.cloned().and_then(read);
        if let (Some(change), Some(shelves)) = (&change, &mut self.shelves) {
            match change {
                Changed::Folder(change) => shelves.folder_changed(change.clone()),
                Changed::Tag(change) => shelves.tag_changed(change.clone()),
                Changed::Note(change) => {
                    shelves.note_changed(change.clone());
                    if let Some(page) = self.pages.get_mut(&change.id) {
                        page.gone = change.note.is_none();
                        out.say(Say::Note(change.id.clone()));
                    }
                }
            }
            self.changed(out);
        }
        let change = change.map(Box::new);
        out.keep(Work::Event { seq, change });
    }

    /// The answer to [`Want::Ask`] with this number.
    pub fn answered(&mut self, ask: u64, answer: Result<String, Failure>, now: Now) -> Out {
        let mut out = Out::default();
        // Access has ended since, or something newer was asked.
        let Some(asked) = self.asks.remove(&ask) else {
            return self.finish(out, now);
        };
        match asked {
            Asked::List => match read::<ListNotes>(answer) {
                Ok(page) => {
                    if let Some(shelves) = &mut self.shelves {
                        shelves.add(page.clone());
                    }
                    let head = self.head;
                    let page = Box::new(page);
                    out.keep(Work::Rest { head, page });
                    self.sort_out();
                    self.changed(&mut out);
                    if self.is_whole() {
                        self.about(&mut out);
                    }
                    self.more_notes(&mut out);
                }
                Err(error) => self.rest_at = Some(now.ticks + pause(&error)),
            },
            Asked::Note(note) => self.arrived(&note, read::<GetNote>(answer), now, &mut out),
            Asked::Revise(act) => self.revised(act, read::<GetNote>(answer), now, &mut out),
            Asked::History(note) => self.listed(&note, answer, &mut out),
            Asked::Revision(note, number) => self.looked_up(&note, number, answer, &mut out),
            Asked::Search(round) => {
                let more = self.search.answered(round, read::<SearchNotes>(answer));
                if more {
                    out.say(Say::Found);
                }
            }
        }
        self.go_all(now, &mut out);
        self.finish(out, now)
    }

    /// What came of the jobs, in their order.
    pub fn back(&mut self, backs: Vec<Back>, now: Now) -> Out {
        let mut out = Out::default();
        for back in backs {
            match back.0 {
                Came::Opened {
                    unsaved,
                    order,
                    whole,
                } => {
                    // What somebody has chosen since is newer.
                    self.order = self.order.or(order);
                    if !whole || self.unread > 0 {
                        out.say(Say::Library);
                    }
                    if whole {
                        (self.unread, self.rereads) = (0, Again::default());
                    } else {
                        self.unread += 1;
                        self.rereads.ended(now.ticks);
                    }
                    self.found(unsaved, now, &mut out);
                }
                Came::Library(kept) => self.unpacked(kept.map(|kept| *kept), &mut out),
                Came::Read(note, kept) => self.recalled(&note, kept.map(|kept| *kept), &mut out),
                Came::Drafted { note, mark, kept } => {
                    self.drafted(&note, mark, kept, now, &mut out)
                }
            }
        }
        self.go_all(now, &mut out);
        self.finish(out, now)
    }

    /// An earlier start left this.
    fn found(&mut self, unsaved: Vec<(Id, Editing)>, now: Now, out: &mut Out) {
        let is_first = !std::mem::replace(&mut self.opened, true);
        for (note, editing) in unsaved {
            self.taken.insert(note.clone());
            let page = self.pages.entry(note.clone()).or_default();
            let is_unsaved = page.is_unsaved();
            if let Some(own) = page.editing.take_if(|_| is_unsaved) {
                // Someone has written in it already, without knowing of this.
                page.editing = Some(together(own, editing));
                // That is more than a ticked box now.
                page.quick = false;
                page.version += 1;
                page.save_at = Some(now.ticks + PAUSE_MS);
                page.write_at = Some(now.ticks);
                page.weigh();
            } else {
                *page = Page {
                    views: page.views,
                    note: page.note.take(),
                    recalling: page.recalling,
                    loading: page.loading,
                    editing: Some(editing),
                    // It goes to the server with the next connection.
                    finishing: page.views == 0,
                    save_at: Some(now.ticks),
                    kept: Some(true),
                    // An answer about what was given before isn't about this.
                    mark: page.mark + 1,
                    history: page.history.take(),
                    version: page.version + 1,
                    ..Page::default()
                };
                page.weigh();
            }
            out.say(Say::Note(note));
        }
        if self.state == State::Hidden {
            // It was lost before anyone knew what is here.
            self.state = State::Loading;
            self.lose(out);
            return;
        }
        if is_first && self.wanted {
            self.unpack(out);
        }
    }

    /// Somebody opens Notes, or something needs the titles. It can be called as often as
    /// there is a reason: only the first time does anything.
    pub fn open_library(&mut self, now: Now) -> Out {
        let mut out = Out::default();
        self.want_library(&mut out);
        self.finish(out, now)
    }

    /// Whether anybody has needed the library since the start.
    pub fn is_library_open(&self) -> bool {
        self.wanted
    }

    pub(crate) fn want_library(&mut self, out: &mut Out) {
        if !std::mem::replace(&mut self.wanted, true) && self.opened {
            self.unpack(out);
        }
    }

    fn unpack(&mut self, out: &mut Out) {
        if self.state != State::Hidden {
            self.fetching = true;
            out.keep(Work::Library);
        }
    }

    /// What this device has of the library. The server adds what is new since.
    fn unpacked(&mut self, kept: Option<Kept>, out: &mut Out) {
        // Access has ended meanwhile, and this is from before.
        if !std::mem::take(&mut self.fetching) {
            return;
        }
        let mut from = None;
        if let Some(Kept {
            cursor,
            about,
            library,
        }) = kept
        {
            from = about.whole.then_some(cursor);
            self.seen = cursor;
            self.at = Some(about.at);
            if self.rights.is_none() {
                self.rights = about.me;
            }
            self.shelves = Some(Shelves::new(library));
            self.state = State::Here;
            self.changed(out);
        }
        // Also if there was none: until now nobody knew.
        out.say(Say::Library);
        out.wants.push(Want::Follow(from));
    }

    /// Access has ended. Nothing of it stays, but the person's own words are theirs.
    fn lose(&mut self, out: &mut Out) {
        if self.state == State::Hidden {
            return;
        }
        self.state = State::Hidden;
        self.shelves = None;
        (self.fresh, self.at, self.trouble) = (false, None, None);
        (self.rest_at, self.fetching) = (None, false);
        self.asks.clear();
        self.acts.clear();
        self.search = Search::default();
        self.changed(out);
        out.say(Say::Found);
        if !self.opened {
            // What isn't saved comes with [`Came::Opened`], and has to be offered first.
            return;
        }
        let pages = std::mem::take(&mut self.pages);
        let words = pages.into_iter().filter_map(|(note, page)| {
            out.say(Say::Note(note.clone()));
            if page.views > 0 {
                let looks = page.history.is_some();
                self.left.insert(note.clone(), (page.views, looks));
            }
            let text = page.own_words();
            (!text.is_empty()).then_some(Rescued { note, text })
        });
        let words: Vec<Rescued> = words.collect();
        if !words.is_empty() {
            out.say(Say::Rescue(words));
        }
        (self.unread, self.rereads) = (0, Again::default());
        out.wants.push(Want::Unfollow);
        out.keep(Work::Purge);
    }

    /// The account is gone from this device, and its store with it. These are the words that
    /// this person wrote and that the server doesn't have.
    pub fn leave(&mut self) -> Vec<Rescued> {
        let pages = std::mem::take(&mut self.pages).into_iter();
        let words = pages.map(|(note, page)| Rescued {
            note,
            text: page.own_words(),
        });
        words.filter(|own| !own.text.is_empty()).collect()
    }

    /// Stands for all the text that the server doesn't have, also of notes that no view shows.
    /// Another number after each change, and nothing if there is none.
    pub fn unsaved_mark(&self) -> Option<u64> {
        let mut mark = DefaultHasher::new();
        let mut is_there = false;
        for (note, page) in self.unsaved() {
            (note, page.version()).hash(&mut mark);
            is_there = true;
        }
        is_there.then(|| mark.finish())
    }

    /// The same for what this device hasn't confirmed, for whatever reason. Ask after
    /// [`Notebook::pause`], once the device has answered.
    pub fn unwritten_mark(&self) -> Option<u64> {
        let mut mark = DefaultHasher::new();
        let mut is_there = false;
        for (note, page) in self.unsaved().filter(|(_, page)| !page.is_kept()) {
            (note, page.version()).hash(&mut mark);
            is_there = true;
        }
        is_there.then(|| mark.finish())
    }

    /// The lines that these are about, for copying.
    pub fn unwritten_words(&self) -> Vec<String> {
        let own = self.unsaved().filter(|(_, page)| !page.is_kept());
        let words = own.map(|(_, page)| page.own_words());
        words.filter(|words| !words.trim().is_empty()).collect()
    }

    fn standing(&self, whole: bool) -> About {
        About {
            at: self.at.unwrap_or_default(),
            whole,
            me: self.rights.clone(),
        }
    }

    /// Lets the device know how things are, once there is something to say it about.
    fn about(&self, out: &mut Out) {
        if self.shelves.is_some() {
            out.keep(Work::About(Box::new(self.standing(self.is_whole()))));
        }
    }

    /// The app goes out of sight, or ends. Everything that isn't saved is written down, and
    /// leaves if it can. What somebody took back is deleted there. [`Say::Rested`] says when the
    /// device has done that, or can't.
    pub fn pause(&mut self, now: Now) -> Out {
        let mut out = Out::default();
        if self.online && self.fresh {
            self.at = Some(now.server);
            self.about(&mut out);
        }
        for page in self.pages.values_mut() {
            if page.write_at.is_some() || (page.is_unsaved() && page.kept != Some(true)) {
                page.write_at = Some(now.ticks);
            }
            // Nobody goes on with a word that the keyboard was composing.
            page.composing = false;
            if page.save_at.is_some() {
                page.save_at = Some(now.ticks);
            }
        }
        self.resting = true;
        self.go_all(now, &mut out);
        self.finish(out, now)
    }

    /// Call it when [`Out::wake`] says so.
    pub fn tick(&mut self, now: Now) -> Out {
        let mut out = Out::default();
        if self.online && self.rest_at.is_some_and(|at| at <= now.ticks) {
            self.rest_at = None;
            self.more_notes(&mut out);
        }
        self.go_all(now, &mut out);
        self.finish(out, now)
    }

    /// Everything that each call ends with.
    pub(crate) fn finish(&mut self, mut out: Out, now: Now) -> Out {
        if self.rereads.is_due(now.ticks) {
            out.keep(Work::Open);
        }
        if self.online && self.again.is_due(now.ticks) {
            let hidden = self.state == State::Hidden && self.opened && self.wanted;
            if hidden && self.sees {
                self.again.asks();
                out.wants.push(Want::Follow(None));
            }
        }
        if self.online
            && let Some((round, question)) = self.search.leaves(now.ticks)
        {
            self.ask(Asked::Search(round), question, &mut out);
            out.say(Say::Found);
        }
        // Nobody waits for a device that can't keep it.
        let is_known = |page: &Page| page.is_written_down() || page.kept == Some(false);
        if self.resting && self.pages.values().all(is_known) {
            self.resting = false;
            out.say(Say::Rested);
        }
        let online = self.online;
        // Without the rights it would be due for ever.
        let edits = self.may(Doing::Edit, now).is_ok();
        let due = self.pages.values().flat_map(|page| {
            let saves = page.save_at.filter(|_| edits && page.is_ready());
            let server = [page.load_at, saves];
            let server = server.into_iter().filter(move |_| online);
            server.chain([page.write_at]).flatten()
        });
        let own = [self.rest_at, self.search.due(), self.again.wake()];
        let own = own.into_iter().flatten();
        let own = own.filter(|_| online);
        let ends = self.timeout_ends(now);
        let next = due.chain(own).chain(ends).chain(self.rereads.wake());
        let next = next.min();
        out.wake = next.map(|at| at.saturating_sub(now.ticks));
        out
    }

    /// Unsaved text can leave once a timeout is over.
    fn timeout_ends(&self, now: Now) -> Option<u64> {
        let until = self.rights.as_ref()?.timeout_until?;
        let left = u64::try_from(until - now.server)
            .ok()
            .filter(|left| *left > 0)?;
        let waits = self.pages.values().any(Page::is_unsaved);
        waits.then_some(now.ticks + left)
    }

    fn recalled(&mut self, note: &Id, kept: Option<Note>, out: &mut Out) {
        let Some(page) = self.pages.get_mut(note) else {
            return;
        };
        page.recalling = false;
        if let Some(kept) = kept
            && page.note.is_none()
        {
            page.note = Some(kept);
            page.version += 1;
            page.weigh();
        }
        out.say(Say::Note(note.clone()));
    }
}

/// How long to wait after this.
pub(crate) fn pause(error: &Failure) -> u64 {
    error.retry_after_ms.unwrap_or(AGAIN_MS).max(1000)
}

pub(crate) fn read<Q: Query>(answer: Result<String, Failure>) -> Result<Q::Output, Failure> {
    serde_json::from_str(&answer?).map_err(|_| Failure {
        code: Code::Invalid,
        message: words::TOO_NEW.into(),
        retry_after_ms: None,
    })
}
