//! The lists that are open: what is in them, how old that is, and what is asked to bring them
//! up to date. What is in one, `aulora_client_files::shelf` decides.

use std::collections::BTreeMap;

use aulora_api::{
    Failure, Id,
    files::{self as api, File, Page, Shelf},
};
use aulora_client_files::shelf::{Ask, Files, RECENT_MS, stream};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Fresh, Now, Say, Want,
    back::Gone,
    hub::{Asked, Hub, is_gone, later},
    keeper::Slot,
};

/// What changes in a list is written down after this time, with all that came meanwhile.
const WRITE_MS: u64 = 2_000;
/// How many files of a list the device keeps.
const KEPT: usize = 500;
const SLOT: &str = "drive/list";
const RECENT_SLOT: &str = "drive/recent";
const NO_LIST: &str = "You can’t see these files any more.";

/// A list as the device keeps it.
#[derive(Serialize, Deserialize)]
struct Kept {
    /// When it was true, by the server's clock.
    at: i64,
    files: Vec<File>,
}

/// An open list. All views of it share it.
pub struct List {
    shelf: Shelf,
    stream: Option<String>,
    views: u32,
    files: Files,
    fresh: Fresh,
    /// The device was asked for it, and hasn't answered.
    recalling: bool,
    /// The next page is on its way.
    paging: bool,
    /// The first page is.
    reading: bool,
    /// Nothing is asked before.
    not_before: u64,
    /// When it was read last, for one without a stream.
    read_at: u64,
    write_at: Option<u64>,
}

impl List {
    pub fn shelf(&self) -> &Shelf {
        &self.shelf
    }

    /// Those that were saved last come first.
    pub fn files(&self) -> &[File] {
        self.files.files()
    }

    pub fn fresh(&self) -> &Fresh {
        &self.fresh
    }

    /// The device is still looking whether it has the list, as in
    /// [`Sheet::is_reading`](crate::Sheet::is_reading).
    pub fn is_reading(&self) -> bool {
        self.recalling
    }

    /// There is another page. [`Drive::more`](crate::Drive::more) asks for it.
    pub fn has_more(&self) -> bool {
        self.files.more().is_some()
    }

    pub fn is_paging(&self) -> bool {
        self.paging
    }
}

#[derive(Default)]
pub(crate) struct Lists {
    open: BTreeMap<String, List>,
}

pub(crate) fn key(shelf: &Shelf) -> String {
    match shelf {
        Shelf::Mine => "mine".into(),
        Shelf::Channel(id) => format!("channel:{id}"),
        Shelf::Recent => "recent".into(),
        Shelf::Deleted => "deleted".into(),
    }
}

/// Where the device keeps a list. What was deleted isn't kept.
fn slot(shelf: &Shelf, me: &Id) -> Option<Slot> {
    match shelf {
        Shelf::Recent => Some(Slot::new(format!("user:{me}"), RECENT_SLOT)),
        shelf => Some(Slot::new(stream(shelf, me)?, SLOT)),
    }
}

impl Lists {
    pub fn get(&self, shelf: &Shelf) -> Option<&List> {
        self.open.get(&key(shelf))
    }

    fn at(&mut self, shelf: &Shelf) -> Option<&mut List> {
        self.open.get_mut(&key(shelf))
    }

    /// Every file that some open list has, each once.
    pub fn files(&self) -> impl Iterator<Item = &File> {
        self.open.values().flat_map(|list| list.files.files())
    }

    pub fn file(&self, id: &Id) -> Option<&File> {
        self.files().find(|file| file.id == *id)
    }

    pub fn open(&mut self, hub: &mut Hub, shelf: &Shelf, now: Now) {
        if let Some(list) = self.at(shelf) {
            list.views += 1;
            return;
        }
        let empty = Page {
            files: vec![],
            next: None,
        };
        let stream = stream(shelf, &hub.me);
        let slot = slot(shelf, &hub.me);
        let list = List {
            files: Files::new(shelf.clone(), hub.me.clone(), empty),
            shelf: shelf.clone(),
            stream: stream.clone(),
            views: 1,
            fresh: Fresh::Loading,
            recalling: slot.is_some(),
            paging: false,
            reading: false,
            not_before: 0,
            read_at: 0,
            write_at: None,
        };
        self.open.insert(key(shelf), list);
        if let Some(slot) = slot {
            hub.load(slot);
        }
        match stream {
            Some(stream) => hub.want(Want::Follow(stream)),
            None => self.read(hub, shelf, now),
        }
    }

    /// The last view of a list takes it along.
    pub fn close(&mut self, hub: &mut Hub, shelf: &Shelf, now: Now) {
        let Some(list) = self.at(shelf) else { return };
        list.views = list.views.saturating_sub(1);
        if list.views > 0 {
            return;
        }
        if let Some(mut list) = self.open.remove(&key(shelf)) {
            if list.write_at.is_some() {
                write(hub, &mut list, now);
            }
            if let Some(stream) = list.stream {
                hub.want(Want::Leave(stream));
            }
        }
    }

    /// Asks for the first page.
    fn read(&mut self, hub: &mut Hub, shelf: &Shelf, now: Now) {
        let online = hub.is_online();
        let Some(list) = self.at(shelf) else { return };
        if !online || list.reading || list.fresh.is_gone() {
            return;
        }
        list.reading = true;
        list.read_at = now.ticks;
        let question = api::List {
            place: shelf.clone(),
            after: None,
        };
        hub.ask(question, Asked::List(shelf.clone()));
    }

    pub fn more(&mut self, hub: &mut Hub, shelf: &Shelf) {
        let online = hub.is_online();
        let Some(list) = self.at(shelf) else { return };
        if !online || list.paging || list.reading {
            return;
        }
        if let Some(question) = list.files.more() {
            list.paging = true;
            hub.ask(question, Asked::More(shelf.clone()));
        }
    }

    /// What the device had. The server may have been faster.
    pub fn loaded(&mut self, hub: &mut Hub, slot_of: &Slot, text: &str) -> bool {
        let me = &hub.me;
        let found = self
            .open
            .values_mut()
            .find(|list| slot(&list.shelf, me).as_ref() == Some(slot_of));
        let Some(list) = found else {
            return slot_of.name == SLOT || slot_of.name == RECENT_SLOT;
        };
        list.recalling = false;
        if list.fresh == Fresh::Loading {
            if let Ok(kept) = serde_json::from_str::<Kept>(text) {
                list.fresh = Fresh::Old(kept.at);
                list.files.replace(Page {
                    files: kept.files,
                    next: None,
                });
            }
            // Also if there was none: until now nobody knew.
            let shelf = list.shelf.clone();
            hub.say(Say::List(shelf));
        }
        true
    }

    fn following(&mut self, stream: &str) -> Option<&mut List> {
        let is_it = |list: &&mut List| list.stream.as_deref() == Some(stream);
        self.open.values_mut().find(is_it)
    }

    pub fn snapshot(&mut self, hub: &mut Hub, stream: &str, data: &Value, now: Now) {
        let Some(list) = self.following(stream) else {
            return;
        };
        let Ok(page) = serde_json::from_value::<Page>(data.clone()) else {
            return;
        };
        list.files.replace(page);
        (list.fresh, list.paging) = (Fresh::Now, false);
        soon(hub, list, now);
        let shelf = list.shelf.clone();
        hub.say(Say::List(shelf));
    }

    /// The connection says that a file is new in a list, changed or gone.
    pub fn event(&mut self, hub: &mut Hub, stream: &str, file: &Id, now: Now) {
        if let Some(list) = self.following(stream) {
            list.files.changed(file.clone());
        }
        // It has no stream of its own.
        if let Some(recent) = self.at(&Shelf::Recent) {
            recent.files.changed(file.clone());
        }
        self.pump(hub, now);
    }

    /// The stream is caught up.
    pub fn ready(&mut self, hub: &mut Hub, stream: &str) {
        if let Some(list) = self.following(stream)
            && matches!(list.fresh, Fresh::Old(_))
        {
            list.fresh = Fresh::Now;
            let shelf = list.shelf.clone();
            hub.say(Say::List(shelf));
        }
    }

    /// Asks everything that was heard of.
    pub fn pump(&mut self, hub: &mut Hub, now: Now) {
        if !hub.is_online() {
            return;
        }
        for list in self.open.values_mut() {
            if list.fresh.is_gone() {
                continue;
            }
            if list.not_before > now.ticks {
                hub.wake(list.not_before);
                continue;
            }
            while let Some(ask) = list.files.ask() {
                let shelf = list.shelf.clone();
                match ask {
                    Ask::One(question) => {
                        let asked = Asked::Listed(shelf, question.file.clone());
                        hub.ask(question, asked);
                    }
                    Ask::All(question) => {
                        if !std::mem::replace(&mut list.reading, true) {
                            hub.ask(question, Asked::List(shelf));
                        }
                    }
                }
            }
        }
    }

    pub fn page(
        &mut self,
        hub: &mut Hub,
        shelf: &Shelf,
        first: bool,
        page: Result<Page, Failure>,
        now: Now,
    ) {
        let me = hub.me.clone();
        let Some(list) = self.at(shelf) else { return };
        let pending = if first {
            &mut list.reading
        } else {
            &mut list.paging
        };
        // A snapshot took its place.
        let expected = std::mem::take(pending);
        match page {
            Ok(page) if first => {
                list.files.replace(page);
                list.fresh = Fresh::Now;
            }
            Ok(page) if expected => list.files.join(page),
            Ok(_) => return,
            Err(why) if is_gone(&why) => {
                self.gone(hub, shelf);
                return;
            }
            Err(why) => {
                list.not_before = later(&why, now);
                hub.wake(list.not_before);
                if first {
                    list.files.failed(None);
                }
            }
        }
        if slot(shelf, &me).is_some() {
            soon(hub, list, now);
        }
        hub.say(Say::List(shelf.clone()));
    }

    /// One file as it is now, for a list that heard of it.
    pub fn listed(
        &mut self,
        hub: &mut Hub,
        shelf: &Shelf,
        id: &Id,
        file: Result<File, Failure>,
        now: Now,
    ) {
        let Some(list) = self.at(shelf) else { return };
        match file {
            Ok(file) => list.files.seen(id, Some(file)),
            Err(why) if is_gone(&why) => list.files.seen(id, None),
            Err(why) => {
                list.not_before = later(&why, now);
                list.files.failed(Some(id.clone()));
                hub.wake(list.not_before);
                return;
            }
        }
        soon(hub, list, now);
        hub.say(Say::List(shelf.clone()));
    }

    /// A file was seen elsewhere. Every list that has it, or should, shows it.
    pub fn learn(&mut self, hub: &mut Hub, file: &File, now: Now) {
        for list in self.open.values_mut() {
            let old = list.files.files().iter().find(|own| own.id == file.id);
            let same = old.is_some_and(|own| own == file);
            // An older answer that came late.
            let late = old.is_some_and(|own| own.revision > file.revision);
            // Before its first page a list doesn't know what else belongs there.
            if same || late || list.fresh == Fresh::Loading {
                continue;
            }
            let count = list.files.files().len();
            let known = old.is_some();
            list.files.seen(&file.id, Some(file.clone()));
            if known || list.files.files().len() != count {
                soon(hub, list, now);
                hub.say(Say::List(list.shelf.clone()));
            }
        }
    }

    /// Nobody here may see this file any more.
    pub fn lose(&mut self, hub: &mut Hub, file: &Id, now: Now) {
        for list in self.open.values_mut() {
            if list.files.files().iter().any(|own| own.id == *file) {
                list.files.seen(file, None);
                soon(hub, list, now);
                hub.say(Say::List(list.shelf.clone()));
            }
        }
    }

    /// Access to a list has ended. What was in it is gone at once.
    pub fn closed(&mut self, hub: &mut Hub, stream: &str) {
        if let Some(shelf) = self.following(stream).map(|list| list.shelf.clone()) {
            self.gone(hub, &shelf);
        }
        hub.purge(vec![stream.to_owned()]);
        // It may have shown some of them too.
        if let Some(recent) = self.at(&Shelf::Recent) {
            recent.files.failed(None);
        }
    }

    fn gone(&mut self, hub: &mut Hub, shelf: &Shelf) {
        let Some(list) = self.at(shelf) else { return };
        list.files.replace(Page {
            files: vec![],
            next: None,
        });
        list.fresh = Fresh::Gone(NO_LIST.into());
        (list.write_at, list.paging, list.reading) = (None, false, false);
        hub.say(Say::List(shelf.clone()));
    }

    /// Those that are gone. Each has a view.
    pub fn missed(&self) -> impl Iterator<Item = Gone> {
        let all = self.open.values().filter(|list| list.fresh.is_gone());
        all.map(|list| Gone::List(list.shelf.clone()))
    }

    /// Access is back, and this is its first page.
    pub fn back(&mut self, hub: &mut Hub, shelf: &Shelf, page: Page, now: Now) {
        let Some(list) = self.at(shelf).filter(|list| list.fresh.is_gone()) else {
            return;
        };
        list.files.replace(page);
        (list.fresh, list.read_at, list.not_before) = (Fresh::Now, now.ticks, 0);
        if let Some(stream) = list.stream.clone() {
            hub.want(Want::Leave(stream.clone()));
            hub.want(Want::Follow(stream));
        }
        if slot(shelf, &hub.me).is_some() {
            soon(hub, list, now);
        }
        hub.say(Say::List(shelf.clone()));
    }

    /// All of them, because this person isn't in the workspace any more.
    pub fn all_gone(&mut self, hub: &mut Hub) {
        let shelves: Vec<Shelf> = self.open.values().map(|it| it.shelf.clone()).collect();
        for shelf in shelves {
            self.gone(hub, &shelf);
        }
    }

    pub fn online(&mut self, hub: &mut Hub, now: Now) {
        for shelf in [Shelf::Recent, Shelf::Deleted] {
            self.read(hub, &shelf, now);
        }
        for list in self.open.values_mut() {
            list.not_before = 0;
        }
        self.pump(hub, now);
    }

    pub fn offline(&mut self, hub: &mut Hub, now: Now) {
        for list in self.open.values_mut() {
            list.fresh.ages(now.server);
            // Nobody brings these answers any more, or they come as failures.
            (list.reading, list.paging) = (false, false);
            hub.say(Say::List(list.shelf.clone()));
        }
    }

    pub fn tick(&mut self, hub: &mut Hub, now: Now) {
        for list in self.open.values_mut() {
            match list.write_at {
                Some(at) if at <= now.ticks => write(hub, list, now),
                Some(at) => hub.wake(at),
                None => {}
            }
        }
        let online = hub.is_online();
        if online && let Some(recent) = self.at(&Shelf::Recent) {
            let next = recent.read_at + RECENT_MS;
            if next <= now.ticks {
                self.read(hub, &Shelf::Recent, now);
                hub.wake(now.ticks + RECENT_MS);
            } else {
                hub.wake(next);
            }
        }
        self.pump(hub, now);
    }
}

fn soon(hub: &mut Hub, list: &mut List, now: Now) {
    let at = *list.write_at.get_or_insert(now.ticks + WRITE_MS);
    hub.wake(at);
}

fn write(hub: &mut Hub, list: &mut List, now: Now) {
    list.write_at = None;
    let at = match list.fresh {
        Fresh::Now => now.server,
        Fresh::Old(at) => at,
        Fresh::Loading | Fresh::Gone(_) => return,
    };
    let files = list.files.files().iter().take(KEPT).cloned().collect();
    if let Some(slot) = slot(&list.shelf, &hub.me) {
        hub.keep(slot, &Kept { at, files });
    }
}
