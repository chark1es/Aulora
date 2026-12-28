//! Files on their way to this device: single ones, all of a list at once, and bytes for a view.
//! A version never changes, so a download goes on where it was, also after a restart.

use std::collections::{BTreeMap, BTreeSet};

use aulora_account::Bytes;
use aulora_api::{
    Failure, Id,
    attachments::PART,
    files::{self as api, Content, File, Page, Shelf},
};
use aulora_client_files::{Trouble, making, trouble::again, words::clean};
use serde::{Deserialize, Serialize};

use crate::{
    Now, Part, Say, Want,
    hub::{Asked, Hub},
    words::refusal,
};

/// So many files are on their way at once.
const AT_ONCE: usize = 3;
/// How often one is tried without anything arriving.
const TRIES: u32 = 6;
/// An address ends a little later.
const ADDRESS_MS: u64 = 4 * 60 * 1000;

const SHORT: &str = "The file came back shorter than it is. Try again.";
const NO_LIST: &str = "The files couldn’t be listed. Try again.";

/// Where the bytes go. Only the app knows what it means.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum To {
    /// This file on the device.
    File(String),
    /// A file of the name in [`Part::name`], in this folder.
    Folder(String),
    /// A view that shows it. It isn't there any more after a restart.
    View(u64),
}

/// How a download is on its way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Going {
    pub number: u64,
    /// All that somebody saved at once share one.
    pub batch: u64,
    pub file: Id,
    pub name: String,
    pub size: u64,
    pub got: u64,
    pub to: To,
    pub paused: bool,
    pub done: bool,
    pub failed: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Kept {
    number: u64,
    batch: u64,
    file: Id,
    revision: i64,
    name: String,
    size: u64,
    /// The app has written so much.
    got: u64,
    to: To,
    paused: bool,
    failed: Option<String>,
}

struct Item {
    kept: Kept,
    address: Option<(String, u64)>,
    /// A question, a part, or its writing is on its way.
    busy: bool,
    /// It is from before a restart, and the app hasn't said how much of it is there.
    unsure: bool,
    done: bool,
    tries: u32,
    not_before: u64,
}

impl Item {
    fn new(kept: Kept) -> Self {
        Self {
            kept,
            address: None,
            busy: false,
            unsure: false,
            done: false,
            tries: 0,
            not_before: 0,
        }
    }

    fn waits(&self) -> bool {
        !self.done && !self.unsure && !self.kept.paused && self.kept.failed.is_none()
    }
}

/// A list whose files are all to be saved.
struct Sweep {
    shelf: Shelf,
    folder: String,
    files: Vec<File>,
    pages: BTreeSet<String>,
}

#[derive(Default)]
pub(crate) struct Loads {
    all: BTreeMap<u64, Item>,
    sweeps: BTreeMap<u64, Sweep>,
    pub changed: bool,
}

impl Loads {
    pub fn kept(&self) -> Vec<Kept> {
        let lasts = |item: &&Item| !item.done && !matches!(item.kept.to, To::View(_));
        let open = self.all.values().filter(lasts);
        open.map(|item| item.kept.clone()).collect()
    }

    pub fn restore(&mut self, hub: &mut Hub, kept: Vec<Kept>) {
        for kept in kept {
            hub.after(kept.number.max(kept.batch));
            hub.want(Want::Look {
                load: kept.number,
                to: kept.to.clone(),
                name: kept.name.clone(),
            });
            let mut item = Item::new(kept);
            item.unsure = true;
            self.all.insert(item.kept.number, item);
        }
    }

    pub fn going(&self) -> Vec<Going> {
        let of = |item: &Item| Going {
            number: item.kept.number,
            batch: item.kept.batch,
            file: item.kept.file.clone(),
            name: item.kept.name.clone(),
            size: item.kept.size,
            got: item.kept.got,
            to: item.kept.to.clone(),
            paused: item.kept.paused,
            done: item.done,
            failed: item.kept.failed.clone(),
        };
        self.all.values().map(of).collect()
    }

    /// Lists that are still being read, to save all that is in them.
    pub fn is_listing(&self) -> bool {
        !self.sweeps.is_empty()
    }

    /// Saves these versions. In a folder each gets a name of its own.
    pub fn add(
        &mut self,
        hub: &mut Hub,
        files: &[(Id, i64, String, u64)],
        to: &To,
        batch: Option<u64>,
    ) -> u64 {
        let batch = batch.unwrap_or_else(|| hub.number());
        let given: Vec<(String, String)> = files
            .iter()
            .map(|(_, _, name, _)| (clean(name), String::new()))
            .collect();
        for ((file, revision, _, size), name) in files.iter().zip(making::apart(&given)) {
            let kept = Kept {
                number: hub.number(),
                batch,
                file: file.clone(),
                revision: *revision,
                name,
                size: *size,
                got: 0,
                to: to.clone(),
                paused: false,
                failed: None,
            };
            self.all.insert(kept.number, Item::new(kept));
        }
        self.touch(hub);
        batch
    }

    /// Saves everything that is in a list, also what isn't on screen.
    pub fn sweep(&mut self, hub: &mut Hub, shelf: &Shelf, folder: String) -> u64 {
        let batch = hub.number();
        let sweep = Sweep {
            shelf: shelf.clone(),
            folder,
            files: vec![],
            pages: BTreeSet::new(),
        };
        self.sweeps.insert(batch, sweep);
        list(hub, batch, shelf, None);
        hub.say(Say::Moving);
        batch
    }

    pub fn swept(&mut self, hub: &mut Hub, batch: u64, answer: Result<Page, Failure>) {
        let Some(sweep) = self.sweeps.get_mut(&batch) else {
            return;
        };
        let page = match answer {
            Ok(page) => page,
            Err(_) => {
                self.sweeps.remove(&batch);
                hub.tell(NO_LIST);
                hub.say(Say::Moving);
                return;
            }
        };
        sweep.files.extend(page.files);
        // The same place again would go on for ever.
        if let Some(after) = page.next
            && sweep.pages.insert(after.clone())
        {
            let shelf = sweep.shelf.clone();
            list(hub, batch, &shelf, Some(after));
            return;
        }
        if let Some(sweep) = self.sweeps.remove(&batch) {
            let readable = sweep.files.iter().filter(|file| !file.lost);
            let files: Vec<_> = readable
                .filter_map(|file| {
                    let size = u64::try_from(file.size).ok()?;
                    Some((file.id.clone(), file.revision, file.name.clone()?, size))
                })
                .collect();
            self.add(hub, &files, &To::Folder(sweep.folder), Some(batch));
        }
    }

    fn touch(&mut self, hub: &mut Hub) {
        self.changed = true;
        hub.say(Say::Moving);
    }

    fn each(&mut self, number: u64) -> impl Iterator<Item = &mut Item> {
        let own = move |item: &&mut Item| item.kept.number == number || item.kept.batch == number;
        self.all.values_mut().filter(own)
    }

    pub fn pause(&mut self, hub: &mut Hub, number: u64, paused: bool) {
        for item in self.each(number) {
            item.kept.paused = paused;
        }
        self.touch(hub);
    }

    pub fn again(&mut self, hub: &mut Hub, number: u64) {
        for item in self.each(number) {
            item.kept.failed = None;
            (item.tries, item.not_before) = (0, 0);
        }
        self.touch(hub);
    }

    /// Gives one up, or all of a batch. What is there already stays, if it is whole.
    pub fn cancel(&mut self, hub: &mut Hub, number: u64) {
        self.sweeps.remove(&number);
        let own = |item: &Item| item.kept.number == number || item.kept.batch == number;
        let gone: Vec<u64> = self
            .all
            .values()
            .filter(|item| own(item))
            .map(|item| item.kept.number)
            .collect();
        for number in gone {
            self.remove(hub, number);
        }
        self.touch(hub);
    }

    fn remove(&mut self, hub: &mut Hub, number: u64) {
        if let Some(item) = self.all.remove(&number)
            && !item.done
        {
            let (to, name) = (item.kept.to, item.kept.name);
            hub.want(Want::Drop { to, name });
        }
    }

    pub fn clear(&mut self, hub: &mut Hub) {
        self.all
            .retain(|_, item| !item.done && item.kept.failed.is_none());
        self.touch(hub);
    }

    pub fn pump(&mut self, hub: &mut Hub, now: Now) {
        if !hub.is_online() {
            return;
        }
        let busy = self.all.values().filter(|item| item.busy).count();
        let mut free = AT_ONCE.saturating_sub(busy);
        for (number, item) in &mut self.all {
            if !item.waits() || item.busy {
                continue;
            }
            if item.not_before > now.ticks {
                hub.wake(item.not_before);
                continue;
            }
            // What somebody looks at doesn't wait for what they save.
            if free == 0 && !matches!(item.kept.to, To::View(_)) {
                continue;
            }
            free = free.saturating_sub(1);
            item.busy = true;
            item.next(hub, *number, now);
        }
    }

    fn at(&mut self, number: u64) -> Option<&mut Item> {
        let item = self.all.get_mut(&number)?;
        item.busy = false;
        Some(item)
    }

    pub fn address(
        &mut self,
        hub: &mut Hub,
        number: u64,
        answer: Result<String, Failure>,
        now: Now,
    ) {
        let Some(item) = self.at(number) else { return };
        match answer {
            Ok(address) => item.address = Some((address, now.ticks)),
            Err(why) => item.fail(hub, &why, now),
        }
        hub.say(Say::Moving);
    }

    pub fn fetched(
        &mut self,
        hub: &mut Hub,
        (number, length): (u64, u64),
        answer: Result<Bytes, Failure>,
        now: Now,
    ) {
        let Some(item) = self.at(number) else { return };
        match answer {
            Ok(bytes) if bytes.0.len() as u64 == length => {
                item.busy = true;
                item.write(hub, bytes);
            }
            Ok(_) => {
                item.tries += 1;
                item.address = None;
                if item.tries >= TRIES {
                    item.kept.failed = Some(SHORT.into());
                }
            }
            Err(why) => {
                // Mostly its address has ended.
                item.address = None;
                let gone = matches!(Trouble::of(Some(&why)), Trouble::Gone | Trouble::Refused(_));
                if gone && item.tries == 0 {
                    item.tries = 1;
                } else {
                    item.fail(hub, &why, now);
                }
            }
        }
        hub.say(Say::Moving);
    }

    /// The app has written the last part, or why not.
    pub fn wrote(&mut self, hub: &mut Hub, number: u64, result: Result<(), String>) {
        let Some(item) = self.at(number) else { return };
        match result {
            Ok(()) => {
                let length = (item.kept.size - item.kept.got).min(PART);
                (item.kept.got, item.tries) = (item.kept.got + length, 0);
                item.done = item.kept.got >= item.kept.size;
            }
            Err(why) => item.kept.failed = Some(why),
        }
        self.touch(hub);
    }

    /// So much of an unfinished file is there after a restart.
    pub fn found(&mut self, hub: &mut Hub, number: u64, there: u64) {
        if let Some(item) = self.all.get_mut(&number) {
            item.unsure = false;
            // Whole parts only, since the next one begins where the last one ended.
            item.kept.got = item.kept.got.min(there / PART * PART);
        }
        self.touch(hub);
    }

    /// Nobody may read this file any more.
    pub fn lose(&mut self, hub: &mut Hub, file: &Id) {
        let own = |item: &Item| item.kept.file == *file && !item.done;
        let gone: Vec<u64> = self
            .all
            .values()
            .filter(|item| own(item))
            .map(|item| item.kept.number)
            .collect();
        for number in &gone {
            self.remove(hub, *number);
        }
        if !gone.is_empty() {
            self.touch(hub);
        }
    }

    pub fn all_gone(&mut self, hub: &mut Hub) {
        let all: Vec<u64> = self.all.keys().copied().collect();
        for number in all {
            self.remove(hub, number);
        }
        self.sweeps.clear();
        self.touch(hub);
    }

    pub fn online(&mut self) {
        for item in self.all.values_mut() {
            (item.not_before, item.address) = (0, None);
        }
    }
}

fn list(hub: &mut Hub, batch: u64, shelf: &Shelf, after: Option<String>) {
    let place = shelf.clone();
    hub.ask(api::List { place, after }, Asked::Sweep(batch));
}

impl Item {
    fn next(&mut self, hub: &mut Hub, number: u64, now: Now) {
        let kept = &self.kept;
        if kept.size == 0 {
            return self.write(hub, Bytes::default());
        }
        let fresh = |since: u64| now.ticks < since + ADDRESS_MS;
        match self.address.as_ref().filter(|(_, since)| fresh(*since)) {
            Some((path, _)) => {
                let range = kept.got..(kept.got + PART).min(kept.size);
                let asked = Asked::Bytes {
                    load: number,
                    length: range.end - range.start,
                };
                let path = path.clone();
                let ask = hub.expect(asked);
                hub.want(Want::Fetch { ask, path, range });
            }
            None => {
                let question = Content {
                    file: kept.file.clone(),
                    revision: kept.revision,
                };
                hub.ask(question, Asked::Address(number));
            }
        }
    }

    fn write(&self, hub: &mut Hub, bytes: Bytes) {
        let end = self.kept.got + bytes.0.len() as u64;
        hub.want(Want::Write(Part {
            load: self.kept.number,
            to: self.kept.to.clone(),
            name: self.kept.name.clone(),
            from: self.kept.got,
            is_last: end >= self.kept.size,
            bytes,
        }));
    }

    fn fail(&mut self, hub: &mut Hub, why: &Failure, now: Now) {
        self.tries += 1;
        match Trouble::of(Some(why)) {
            // A lost connection isn't the file's fault.
            Trouble::Later(_) if !hub.is_online() => self.tries = 0,
            Trouble::Later(said) if self.tries < TRIES => {
                self.not_before = again(self.tries, said, now.ticks);
                hub.wake(self.not_before);
            }
            Trouble::SignIn => {}
            _ => self.kept.failed = Some(refusal(why)),
        }
    }
}
