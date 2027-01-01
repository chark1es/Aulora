//! Files on their way to this device: single ones, all of a list at once, and bytes for a view.
//! A version never changes, so a download goes on where it was, also after a restart.
//!
//! **Each has a place of its own on the disk,** which is written down before the first part comes.
//! Two of the same name would otherwise write into one file.

use std::collections::{BTreeMap, BTreeSet};

use aulora_account::Bytes;
use aulora_api::{
    Failure, Id,
    attachments::PART,
    files::{self as api, Content, File, History, Page, Shelf, Version},
};
use aulora_client_files::{Trouble, making, trouble::again, words::clean};
use serde::{Deserialize, Serialize};

use crate::{
    Now, Part, Say, Unfinished, Want,
    hub::{Asked, Hub},
    saves::work,
    words::refusal,
};

/// So many files are on their way at once.
const AT_ONCE: usize = 3;
/// How often one is tried without anything arriving.
const TRIES: u32 = 6;
/// An address ends a little later.
const ADDRESS_MS: u64 = 4 * 60 * 1000;

const SHORT: &str = "The file came back shorter than it is. Try again.";
const NOT_KEPT: &str = "This version is no longer kept.";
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
    pub number: u64,
    pub batch: u64,
    file: Id,
    revision: i64,
    name: String,
    size: u64,
    /// An older version, and only the server knows how large that is.
    #[serde(default)]
    unmeasured: bool,
    /// The app has written so much.
    got: u64,
    to: To,
    /// Where the unfinished file is. No other download has the same.
    #[serde(default)]
    place: Option<String>,
    /// Of what is written there, in the words of the app.
    #[serde(default)]
    sum: String,
    paused: bool,
    failed: Option<String>,
    /// All of it is at [`place`](Self::place), and the disk can't give it its name. Somebody has been told
    /// to do that, so it is theirs like a finished one.
    #[serde(default)]
    is_unnamed: bool,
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
    /// The app says which part comes next, and when it has all of them.
    chosen: bool,
    /// The version of its record with the place in it. Nothing if that isn't written yet.
    needs: Option<u64>,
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
            chosen: false,
            needs: None,
        }
    }

    fn is_view(&self) -> bool {
        matches!(self.kept.to, To::View(_))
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
    /// Their records aren't what they are now.
    pub dirty: BTreeSet<u64>,
}

impl Loads {
    /// What has to be written down of one. Nothing once it is over, or for a view.
    pub fn kept(&self, number: u64) -> Option<&Kept> {
        let item = self.all.get(&number)?;
        (!item.done && !item.is_view()).then_some(&item.kept)
    }

    /// This version of its record has it as it is now.
    pub fn written(&mut self, number: u64, version: u64) {
        if let Some(item) = self.all.get_mut(&number) {
            item.needs.get_or_insert(version);
        }
    }

    /// Numbers that are in use here.
    pub fn numbers(&self) -> impl Iterator<Item = u64> {
        let of = |item: &Item| [item.kept.number, item.kept.batch];
        self.all.values().flat_map(of)
    }

    /// From before a restart. `is_there` says that its record is as it is now.
    pub fn restore(&mut self, hub: &mut Hub, kept: Kept, is_there: bool) {
        let mut item = Item::new(kept);
        item.needs = is_there.then_some(0);
        if !is_there {
            self.dirty.insert(item.kept.number);
        }
        if let Some(place) = item.kept.place.clone() {
            item.unsure = true;
            let load = item.kept.number;
            let (got, sum) = (item.kept.got, item.kept.sum.clone());
            let there = Unfinished { place, got, sum };
            hub.want(Want::Look { load, there });
        } else {
            item.kept.got = 0;
        }
        self.all.insert(item.kept.number, item);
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

    /// Saves these versions. In a folder each gets a name of its own. The size is missing for an
    /// older one that nobody knows here yet.
    pub fn add(
        &mut self,
        hub: &mut Hub,
        files: &[(Id, i64, String, Option<u64>)],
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
                size: size.unwrap_or_default(),
                unmeasured: size.is_none(),
                got: 0,
                to: to.clone(),
                place: None,
                sum: String::new(),
                paused: false,
                failed: None,
                is_unnamed: false,
            };
            self.dirty.insert(kept.number);
            self.all.insert(kept.number, Item::new(kept));
        }
        hub.say(Say::Moving);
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
                    Some((
                        file.id.clone(),
                        file.revision,
                        file.name.clone()?,
                        Some(size),
                    ))
                })
                .collect();
            self.add(hub, &files, &To::Folder(sweep.folder), Some(batch));
        }
    }

    fn touch(&mut self, hub: &mut Hub, number: u64) {
        self.dirty.insert(number);
        hub.say(Say::Moving);
    }

    fn each(&mut self, number: u64) -> impl Iterator<Item = &mut Item> {
        let own = move |item: &&mut Item| item.kept.number == number || item.kept.batch == number;
        self.all.values_mut().filter(own)
    }

    /// The same, when all of them change.
    fn touch_each(&mut self, hub: &mut Hub, number: u64) {
        let own: Vec<u64> = self.each(number).map(|item| item.kept.number).collect();
        self.dirty.extend(own);
        hub.say(Say::Moving);
    }

    pub fn pause(&mut self, hub: &mut Hub, number: u64, paused: bool) {
        for item in self.each(number) {
            item.kept.paused = paused;
        }
        self.touch_each(hub, number);
    }

    pub fn again(&mut self, hub: &mut Hub, number: u64) {
        for item in self.each(number) {
            item.kept.failed = None;
            (item.tries, item.not_before) = (0, 0);
        }
        self.touch_each(hub, number);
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
            // They have read that an unfinished name goes with it.
            if let Some(item) = self.all.get_mut(&number) {
                item.kept.is_unnamed = false;
            }
            self.remove(hub, number);
        }
        hub.say(Say::Moving);
    }

    /// A file that is there as a whole stays, also under its unfinished name.
    fn remove(&mut self, hub: &mut Hub, number: u64) {
        self.dirty.insert(number);
        if let Some(mut item) = self.all.remove(&number)
            && !item.done
            && !item.kept.is_unnamed
        {
            item.drop_it(hub);
        }
    }

    pub fn clear(&mut self, hub: &mut Hub) {
        let over = |item: &Item| item.done || item.kept.failed.is_some();
        let over = self.all.values().filter(|item| over(item));
        let over: Vec<u64> = over.map(|item| item.kept.number).collect();
        for number in over {
            self.remove(hub, number);
        }
        hub.say(Say::Moving);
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
            let down = item
                .needs
                .is_some_and(|needs| hub.is_down(&work(*number), needs));
            if !down && !item.is_view() {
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

    /// The first of these is the version itself, if the server still has it.
    pub fn measured(
        &mut self,
        hub: &mut Hub,
        number: u64,
        answer: Result<Vec<Version>, Failure>,
        now: Now,
    ) {
        let Some(item) = self.at(number) else { return };
        match answer {
            Ok(versions) => {
                let own = versions.iter().find(|it| it.revision == item.kept.revision);
                let size = own
                    .filter(|it| it.kept && !it.lost)
                    .and_then(|it| u64::try_from(it.size).ok());
                match size {
                    Some(size) => (item.kept.size, item.kept.unmeasured) = (size, false),
                    None => item.kept.failed = Some(NOT_KEPT.into()),
                }
            }
            Err(why) => item.fail(hub, &why, now),
        }
        self.touch(hub, number);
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

    /// The app has made an unfinished file for it, or couldn't. Nothing is loaded before that is
    /// written down.
    pub fn reserved(&mut self, hub: &mut Hub, number: u64, place: Result<String, String>) {
        let Some(item) = self.at(number) else {
            // It was given up meanwhile.
            if let Ok(place) = place {
                hub.want(Want::Drop(Unfinished {
                    place,
                    ..Unfinished::default()
                }));
            }
            return;
        };
        match place {
            Ok(place) => {
                item.begin(Some(place));
                item.needs = None;
            }
            Err(why) => item.kept.failed = Some(why),
        }
        self.touch(hub, number);
    }

    /// The app has written the last part, and this is the sum of all until there. Or why not.
    pub fn wrote(&mut self, hub: &mut Hub, number: u64, result: Result<String, String>) {
        let Some(item) = self.at(number) else { return };
        match result {
            Ok(sum) => {
                (item.kept.sum, item.kept.is_unnamed) = (sum, false);
                let length = (item.kept.size - item.kept.got).min(PART);
                (item.kept.got, item.tries) = (item.kept.got + length, 0);
                item.done = !item.chosen && item.kept.got >= item.kept.size;
            }
            Err(why) => {
                // Whatever was wrong with that file, the next try has another. One that was whole before
                // stays: somebody can have given it its name meanwhile.
                match item.kept.is_unnamed {
                    true => item.begin(None),
                    false => item.drop_it(hub),
                }
                item.kept.failed = Some(why);
            }
        }
        self.touch(hub, number);
    }

    /// The app has written all of it, and the disk can't give it its name. `why` says what somebody can do
    /// with it, so it isn't deleted now.
    pub fn not_named(&mut self, hub: &mut Hub, number: u64, why: String) {
        let Some(item) = self.at(number) else { return };
        (item.kept.failed, item.kept.is_unnamed) = (Some(why), true);
        self.touch(hub, number);
    }

    /// The app has the last part of something for a view, and wants the one that begins at `from`.
    pub fn wants(&mut self, hub: &mut Hub, number: u64, from: u64) {
        let Some(item) = self.at(number).filter(|item| item.is_view()) else {
            return;
        };
        // Behind the end there is none, so it is the last one then.
        let last = item.kept.size.saturating_sub(1);
        (item.kept.got, item.chosen) = (from.min(last) / PART * PART, true);
        item.tries = 0;
        self.touch(hub, number);
    }

    /// So much of an unfinished file is there after a restart. Nothing if it isn't surely this
    /// download's: then nobody touches it, and this one gets a new place.
    pub fn found(&mut self, hub: &mut Hub, number: u64, there: Option<u64>) {
        if let Some(item) = self.all.get_mut(&number) {
            item.unsure = false;
            match there {
                Some(there) if there >= item.kept.got => {}
                // Somebody has changed it since it was whole, so it is theirs.
                Some(_) if item.kept.is_unnamed => item.begin(None),
                Some(_) => {
                    let place = item.kept.place.take();
                    item.begin(place);
                }
                None => item.begin(None),
            }
        }
        self.touch(hub, number);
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
            hub.say(Say::Moving);
        }
    }

    pub fn all_gone(&mut self, hub: &mut Hub) {
        let all: Vec<u64> = self.all.keys().copied().collect();
        for number in all {
            self.remove(hub, number);
        }
        self.sweeps.clear();
        // Their records are erased together.
        self.dirty.clear();
        hub.say(Say::Moving);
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
    /// Nothing is written there yet.
    fn begin(&mut self, place: Option<String>) {
        self.kept.is_unnamed = false;
        self.kept.place = place;
        self.kept.got = 0;
        self.kept.sum.clear();
    }

    /// Nobody needs what is there of it.
    fn drop_it(&mut self, hub: &mut Hub) {
        if let Some(place) = self.kept.place.take() {
            let (got, sum) = (self.kept.got, self.kept.sum.clone());
            hub.want(Want::Drop(Unfinished { place, got, sum }));
        }
        self.begin(None);
    }

    fn next(&mut self, hub: &mut Hub, number: u64, now: Now) {
        let kept = &self.kept;
        if kept.place.is_none() && !self.is_view() {
            let (to, name) = (kept.to.clone(), kept.name.clone());
            return hub.want(Want::Reserve {
                load: number,
                to,
                name,
            });
        }
        if kept.unmeasured {
            let question = History {
                file: kept.file.clone(),
                after: kept.revision - 1,
            };
            hub.ask(question, Asked::Size(number));
            return;
        }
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
            place: self.kept.place.clone(),
            from: self.kept.got,
            sum: self.kept.sum.clone(),
            is_last: !self.chosen && end >= self.kept.size,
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
