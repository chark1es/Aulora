//! Files on their way to the server: single ones, whole folders, and new versions. Each goes on
//! by itself after a pause, a lost connection and a restart. `aulora_client_files::upload`
//! decides which part leaves next, and nothing in here holds a file.
//!
//! **A file can change while it is sent.** So each part is remembered by its digest, and before a
//! file is made of them all are read once more. If one isn't what was sent, nothing is made.

use std::collections::{BTreeMap, BTreeSet};

use aulora_account::Bytes;
use aulora_api::{
    Failure, Id,
    attachments::{Discard, Place, Progress, Start, Started, Variant},
    files::{Create, File, FilePlace, Format, Once, Person, Save as SaveOver},
};
use aulora_client_files::{
    Trouble, making,
    save::Work,
    upload::{Next, Piece, Record, State, Upload},
    words::{clean, size},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::{
    Now, Read, Say, Want,
    hub::{Acted, Asked, Hub, NO_CHANCE},
    saves::work,
};

/// So many files are on their way at once.
const AT_ONCE: usize = 2;
/// How often one begins again from its start.
const TRIES: u32 = 3;

const UNREADABLE: &str = "This file can’t be read any more, or it has changed. Choose it again.";
const GIVEN_UP: &str = "The server doesn’t keep this file. Try again later.";
const NO_KIND: &str = "Files of this kind can’t be added here.";
const NO_CHANGE: &str = "This isn’t the same kind of file. Upload it as a new one.";

/// A file that someone chose.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    /// Says where it is. Only the app reads it, and it has to be good after a restart too.
    pub source: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    /// When it last changed, if the device says.
    pub modified: Option<i64>,
}

/// What an upload becomes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Goal {
    New {
        place: FilePlace,
        people: Vec<Person>,
    },
    /// A new version of this file, over the one that somebody saw.
    Version { file: Id, base: i64, format: Format },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Others are first, or there is no connection.
    Waiting,
    Going,
    Paused,
    /// The server has all of it and makes the file.
    Saving,
    Done(Id),
    /// Why, for the person. [`Drive::upload_again`](crate::Drive::upload_again) begins again.
    Failed(String),
}

/// How one file is on its way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Going {
    pub number: u64,
    /// The files that were added together share one.
    pub batch: u64,
    pub name: String,
    pub size: u64,
    /// Bytes that the server has.
    pub sent: u64,
    pub stage: Stage,
}

/// Files that were added together, such as a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Batch {
    pub number: u64,
    /// The folder's name.
    pub folder: Option<String>,
    pub files: usize,
    pub done: usize,
    pub failed: usize,
    pub sent: u64,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Kept {
    pub number: u64,
    pub batch: u64,
    folder: Option<String>,
    source: Source,
    format: Format,
    goal: Goal,
    record: Option<Record>,
    /// What was sent of each part.
    #[serde(default)]
    sums: BTreeMap<u32, String>,
    paused: bool,
    failed: Option<String>,
    /// All of it has arrived, and this save makes the file. It is in the same record.
    #[serde(skip)]
    pub save: Option<u64>,
}

impl Kept {
    pub fn has_failed(&self) -> bool {
        self.failed.is_some()
    }
}

struct Item {
    kept: Kept,
    live: Option<Upload>,
    /// The server has been told of it, and hasn't answered.
    starting: bool,
    round: u32,
    tries: u32,
    done: Option<Id>,
    /// Nothing is tried before.
    not_before: u64,
    /// The version of its record without which nothing may leave. Nothing if there is none yet.
    needs: Option<u64>,
    /// So many parts were read once more and are what was sent.
    checked: u32,
    checking: bool,
}

/// What came of reading it once more.
enum Check {
    Going,
    Same,
    /// Nobody knows what was sent of a part.
    Unknown,
}

fn sum(bytes: &Bytes) -> String {
    let digest = Sha256::digest(&bytes.0);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Item {
    fn new(kept: Kept) -> Self {
        Self {
            live: kept.record.clone().map(Upload::resume),
            kept,
            starting: false,
            round: 0,
            tries: 0,
            done: None,
            not_before: 0,
            needs: None,
            checked: 0,
            checking: false,
        }
    }

    fn is_over(&self) -> bool {
        self.done.is_some() || self.kept.failed.is_some()
    }

    /// It takes one of the places.
    fn is_going(&self) -> bool {
        let there = self.starting || self.live.is_some();
        there && !self.is_over() && !self.kept.paused && self.kept.save.is_none()
    }

    fn stage(&self, online: bool) -> Stage {
        if let Some(file) = &self.done {
            Stage::Done(file.clone())
        } else if let Some(why) = &self.kept.failed {
            Stage::Failed(why.clone())
        } else if self.kept.save.is_some() {
            Stage::Saving
        } else if self.kept.paused {
            Stage::Paused
        } else if self.is_going() && online {
            Stage::Going
        } else {
            Stage::Waiting
        }
    }

    fn sent(&self) -> u64 {
        if self.done.is_some() || self.kept.save.is_some() {
            return self.kept.source.size;
        }
        self.live.as_ref().map_or(0, |live| live.bytes().0)
    }

    /// From its first byte again.
    fn begin(&mut self) {
        (self.live, self.kept.record, self.starting) = (None, None, false);
        self.kept.sums.clear();
        (self.checked, self.checking) = (0, false);
        self.round += 1;
    }
}

#[derive(Default)]
pub(crate) struct Uploads {
    all: BTreeMap<u64, Item>,
    /// Their records aren't what they are now.
    pub dirty: BTreeSet<u64>,
    /// Copies of files that can go once the record of their upload is gone.
    free: Vec<(u64, u64, String)>,
}

impl Uploads {
    /// What has to be written down of one. Nothing once it is over: what is there is only shown
    /// until the app ends, except for what went wrong.
    pub fn kept(&self, number: u64) -> Option<&Kept> {
        let item = self.all.get(&number)?;
        item.done.is_none().then_some(&item.kept)
    }

    /// This version of its record has it as it is now, or it is gone with it.
    pub fn written(&mut self, number: u64, version: u64) {
        match self.all.get_mut(&number).filter(|item| item.done.is_none()) {
            // The first one counts: from then on a restart knows of it.
            Some(item) => {
                item.needs.get_or_insert(version);
            }
            None => {
                for free in self.free.iter_mut().filter(|free| free.0 == number) {
                    free.1 = version;
                }
            }
        }
    }

    /// Numbers that are in use here.
    pub fn numbers(&self) -> impl Iterator<Item = u64> {
        let of = |item: &Item| [item.kept.number, item.kept.batch];
        self.all.values().flat_map(of)
    }

    /// Those that the server doesn't have yet and may still get.
    pub fn unfinished(&self) -> impl Iterator<Item = u64> {
        let going = self.all.values().filter(|item| !item.is_over());
        going.map(|item| item.kept.number)
    }

    /// From before a restart. `is_there` says that its record is as it is now.
    pub fn restore(&mut self, kept: Kept, is_there: bool) {
        let mut item = Item::new(kept);
        item.needs = is_there.then_some(0);
        if !is_there {
            self.dirty.insert(item.kept.number);
        }
        self.all.insert(item.kept.number, item);
    }

    /// What the app still needs. Every other copy can go.
    pub fn sources(&self) -> impl Iterator<Item = &str> {
        let open = self.all.values().filter(|item| item.done.is_none());
        open.map(|item| item.kept.source.source.as_str())
    }

    pub fn going(&self, online: bool) -> Vec<Going> {
        let of = |item: &Item| Going {
            number: item.kept.number,
            batch: item.kept.batch,
            name: item.kept.source.name.clone(),
            size: item.kept.source.size,
            sent: item.sent(),
            stage: item.stage(online),
        };
        self.all.values().map(of).collect()
    }

    pub fn batches(&self) -> Vec<Batch> {
        let mut all: BTreeMap<u64, Batch> = BTreeMap::new();
        for item in self.all.values() {
            let batch = all.entry(item.kept.batch).or_insert_with(|| Batch {
                number: item.kept.batch,
                folder: item.kept.folder.clone(),
                files: 0,
                done: 0,
                failed: 0,
                sent: 0,
                size: 0,
            });
            batch.files += 1;
            batch.done += usize::from(item.done.is_some());
            batch.failed += usize::from(item.kept.failed.is_some());
            batch.sent += item.sent();
            batch.size += item.kept.source.size;
        }
        all.into_values().collect()
    }

    /// Adds files. `folder` is the name of a whole folder, and each file then comes with that
    /// of the folder that it lies in. Gives the number of the batch.
    pub fn add(
        &mut self,
        hub: &mut Hub,
        folder: Option<String>,
        files: Vec<(Source, String)>,
        place: &FilePlace,
        people: &[Person],
    ) -> u64 {
        let batch = hub.number();
        let given: Vec<(String, String)> = files
            .iter()
            .map(|(source, within)| (source.name.clone(), within.clone()))
            .collect();
        let names = if folder.is_some() {
            making::apart(&given)
        } else {
            given.iter().map(|(name, _)| clean(name)).collect()
        };
        for ((mut source, _), name) in files.into_iter().zip(names) {
            source.name = name;
            let format = making::format(&source.name, &source.mime);
            let kept = Kept {
                number: hub.number(),
                batch,
                folder: folder.clone(),
                format: format.unwrap_or(Format::Text),
                goal: Goal::New {
                    place: place.clone(),
                    people: people.to_vec(),
                },
                record: None,
                sums: BTreeMap::new(),
                paused: false,
                failed: format.is_none().then(|| NO_KIND.to_owned()),
                save: None,
                source,
            };
            self.dirty.insert(kept.number);
            self.all.insert(kept.number, Item::new(kept));
        }
        hub.say(Say::Moving);
        batch
    }

    /// A new version of a file, over the one that somebody saw when they wanted that. If there
    /// is a newer one by now, both wait for a decision.
    pub fn replace(
        &mut self,
        hub: &mut Hub,
        file: &File,
        seen: i64,
        source: Source,
    ) -> Result<u64, String> {
        let format = making::format(&source.name, &source.mime);
        if format != Some(file.format) {
            return Err(NO_CHANGE.into());
        }
        let number = hub.number();
        let kept = Kept {
            number,
            batch: number,
            folder: None,
            source,
            format: file.format,
            goal: Goal::Version {
                file: file.id.clone(),
                base: seen,
                format: file.format,
            },
            record: None,
            sums: BTreeMap::new(),
            paused: false,
            failed: None,
            save: None,
        };
        self.all.insert(number, Item::new(kept));
        self.touch(hub, number);
        Ok(number)
    }

    fn touch(&mut self, hub: &mut Hub, number: u64) {
        self.dirty.insert(number);
        hub.say(Say::Moving);
    }

    /// One upload, or all of a batch.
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
        for item in self.each(number).filter(|item| !item.is_over()) {
            item.kept.paused = paused;
            if let Some(live) = &mut item.live {
                if paused { live.pause() } else { live.go_on() }
            }
        }
        self.touch_each(hub, number);
    }

    /// Begins those again that went wrong. `source` is another place for a single one, if the
    /// old one can't be read any more.
    pub fn again(&mut self, hub: &mut Hub, number: u64, source: Option<Source>) {
        for item in self.each(number).filter(|item| item.kept.failed.is_some()) {
            if let Some(source) = &source {
                let kept = &item.kept.source;
                let same =
                    item.kept.record.as_ref().is_some_and(|record| {
                        record.matches(&kept.name, source.size, source.modified)
                    });
                if !same {
                    item.begin();
                }
                item.kept.source = Source {
                    name: item.kept.source.name.clone(),
                    ..source.clone()
                };
            }
            let kind = making::format(&item.kept.source.name, &item.kept.source.mime);
            if kind.is_some() {
                item.kept.failed = None;
                item.live = item.kept.record.clone().map(Upload::resume);
                (item.tries, item.not_before) = (0, 0);
            }
        }
        self.touch_each(hub, number);
    }

    /// Gives one up, or a whole batch, and forgets those that are over.
    pub fn cancel(&mut self, hub: &mut Hub, number: u64) {
        let of = |item: &Item| item.kept.number == number || item.kept.batch == number;
        let gone: Vec<u64> = self
            .all
            .values()
            .filter(|item| of(item))
            // The file is being made, and that can't be taken back.
            .filter(|item| item.is_over() || item.kept.save.is_none())
            .map(|item| item.kept.number)
            .collect();
        for number in gone {
            if let Some(mut item) = self.all.remove(&number) {
                if let Some(discard) = item.live.as_mut().and_then(Upload::cancel) {
                    hub.change(discard, Acted::Nothing);
                }
                if item.done.is_none() {
                    self.let_go(number, item.kept.source.source);
                }
            }
        }
        hub.say(Say::Moving);
    }

    /// Everything that is there or went wrong leaves the list.
    pub fn clear(&mut self, hub: &mut Hub) {
        let over: Vec<u64> = self
            .all
            .values()
            .filter(|item| item.is_over())
            .map(|item| item.kept.number)
            .collect();
        for number in over {
            self.cancel(hub, number);
        }
    }

    /// Its copy can go as soon as no restart would look for it.
    fn let_go(&mut self, number: u64, source: String) {
        self.dirty.insert(number);
        self.free.push((number, u64::MAX, source));
    }

    /// Sends what is next. Gives the saves that make files of what has arrived.
    pub fn pump(&mut self, hub: &mut Hub, now: Now) -> Vec<(u64, Work)> {
        let mut made = vec![];
        let gone = |free: &mut (u64, u64, String)| {
            free.1 != u64::MAX && hub.is_down(&work(free.0), free.1)
        };
        let gone: Vec<_> = self.free.extract_if(.., gone).collect();
        for (_, _, source) in gone {
            hub.want(Want::Free(source));
        }
        if !hub.is_online() {
            return made;
        }
        let mut free = AT_ONCE.saturating_sub(self.all.values().filter(|it| it.is_going()).count());
        for item in self.all.values_mut() {
            if item.is_over() || item.kept.paused || item.kept.save.is_some() {
                continue;
            }
            if free == 0 && !item.is_going() {
                continue;
            }
            // Without a record, a restart would know nothing of what is on the server.
            let slot = work(item.kept.number);
            if !item.needs.is_some_and(|needs| hub.is_down(&slot, needs)) {
                continue;
            }
            if item.not_before > now.ticks {
                hub.wake(item.not_before);
                continue;
            }
            if !item.is_going() {
                free -= 1;
            }
            if item.live.is_none() {
                item.start(hub);
            }
            if item.go(hub, now) {
                self.dirty.insert(item.kept.number);
            }
            let there = item
                .live
                .as_ref()
                .is_some_and(|live| *live.state() == State::Done);
            if there {
                match item.check(hub) {
                    Check::Going => continue,
                    Check::Same => match item.work(hub) {
                        Some(work) => made.push((item.kept.number, work)),
                        None => item.kept.failed = Some(NO_CHANCE.into()),
                    },
                    Check::Unknown => {
                        item.tries += 1;
                        item.begin();
                        if item.tries >= TRIES {
                            item.kept.failed = Some(GIVEN_UP.into());
                        } else {
                            item.start(hub);
                        }
                    }
                }
                self.dirty.insert(item.kept.number);
            }
        }
        made
    }

    /// The save that makes a file of an upload.
    pub fn saving(&mut self, number: u64, save: u64) {
        if let Some(item) = self.all.get_mut(&number) {
            item.kept.save = Some(save);
        }
    }

    /// What came of that save. False if no upload waited for it.
    pub fn saved(&mut self, hub: &mut Hub, save: u64, result: Result<Id, String>) -> bool {
        let Some(item) = self.all.values_mut().find(|it| it.kept.save == Some(save)) else {
            return false;
        };
        item.kept.save = None;
        let (number, source) = (item.kept.number, item.kept.source.source.clone());
        match result {
            Ok(file) => {
                item.done = Some(file);
                self.let_go(number, source);
            }
            Err(why) => {
                item.begin();
                item.kept.failed = Some(why);
            }
        }
        self.touch(hub, number);
        true
    }

    fn at(&mut self, upload: u64, round: u32) -> Option<&mut Item> {
        let item = self.all.get_mut(&upload)?;
        (item.round == round && !item.is_over()).then_some(item)
    }

    pub fn started(
        &mut self,
        hub: &mut Hub,
        (upload, round): (u64, u32),
        answer: Result<Started, Failure>,
        now: Now,
    ) {
        let known = self.at(upload, round).is_some();
        let Some(item) = self.at(upload, round) else {
            // It was given up meanwhile.
            if let (false, Ok(started)) = (known, answer) {
                hub.change(Discard { id: started.id }, Acted::Nothing);
            }
            return;
        };
        item.starting = false;
        match answer {
            Ok(started) => {
                let start = item.kept.request();
                let record = Record::new(&start, &started, item.kept.source.modified);
                item.kept.record = Some(record.clone());
                item.live = Some(Upload::new(record));
            }
            Err(why) => match Trouble::of(Some(&why)) {
                Trouble::Later(said) => {
                    item.tries += 1;
                    let at = aulora_client_files::trouble::again(item.tries, said, now.ticks);
                    item.not_before = at;
                    hub.wake(at);
                }
                Trouble::SignIn | Trouble::Epoch => {}
                _ => item.kept.failed = Some(why.message),
            },
        }
        self.touch(hub, upload);
    }

    pub fn progress(
        &mut self,
        hub: &mut Hub,
        (upload, round): (u64, u32),
        answer: Result<Progress, Failure>,
        now: Now,
    ) {
        if let Some(live) = self.at(upload, round).and_then(|item| item.live.as_mut()) {
            match answer {
                Ok(found) => live.progress(&found),
                Err(why) => live.failed(None, Trouble::of(Some(&why)), now.ticks),
            }
            self.touch(hub, upload);
        }
    }

    /// Bytes of a chosen file, or nothing if they can't be read any more.
    pub fn read(&mut self, hub: &mut Hub, read: &Read, bytes: Option<Bytes>) {
        let Some(item) = self.all.get_mut(&read.upload).filter(|it| !it.is_over()) else {
            return;
        };
        let length = read.bytes.end - read.bytes.start;
        let bytes = bytes.filter(|bytes| bytes.0.len() as u64 == length);
        let same = item.kept.source.source == read.source;
        let (Some(live), true) = (&mut item.live, same) else {
            return;
        };
        // Everything has arrived, so this is only to compare it.
        let compares = *live.state() == State::Done;
        let own = bytes.as_ref().map(sum);
        if compares && own.is_some() && own.as_ref() == item.kept.sums.get(&read.index) {
            (item.checked, item.checking) = (read.index + 1, false);
            return hub.say(Say::Moving);
        }
        match bytes.zip(own).filter(|_| !compares) {
            Some((bytes, sum)) => {
                item.kept.sums.insert(read.index, sum);
                self.dirty.insert(read.upload);
                let (round, index) = (item.round, read.index);
                let id = &live.record().id;
                let path = aulora_api::attachments::part(id, Variant::Original, index);
                let upload = read.upload;
                let ask = hub.expect(Asked::Put {
                    upload,
                    round,
                    index,
                });
                hub.want(Want::Put { ask, path, bytes });
            }
            None => {
                if let Some(discard) = live.cancel() {
                    hub.change(discard, Acted::Nothing);
                }
                item.begin();
                item.kept.failed = Some(UNREADABLE.into());
                self.touch(hub, read.upload);
            }
        }
    }

    pub fn put(
        &mut self,
        hub: &mut Hub,
        (upload, round, index): (u64, u32, u32),
        answer: Result<String, Failure>,
        now: Now,
    ) {
        let piece = Piece {
            variant: Variant::Original,
            index,
        };
        if let Some(live) = self.at(upload, round).and_then(|item| item.live.as_mut()) {
            match answer {
                Ok(_) => live.arrived(piece),
                Err(why) => live.failed(Some(piece), Trouble::of(Some(&why)), now.ticks),
            }
            self.touch(hub, upload);
        }
    }

    pub fn finished(
        &mut self,
        hub: &mut Hub,
        (upload, round): (u64, u32),
        answer: Result<(), Failure>,
        now: Now,
    ) {
        if let Some(live) = self.at(upload, round).and_then(|item| item.live.as_mut()) {
            match answer {
                Ok(()) => live.finished(),
                Err(why) => live.failed(None, Trouble::of(Some(&why)), now.ticks),
            }
            self.touch(hub, upload);
        }
    }

    pub fn online(&mut self) {
        for item in self.all.values_mut() {
            // What was asked of the disk comes back in any case.
            item.not_before = 0;
            if let Some(live) = item.live.as_mut().filter(|_| !item.kept.paused) {
                live.go_on();
            }
        }
    }

    /// This person isn't here any more. Nothing of it may be sent.
    pub fn all_gone(&mut self, hub: &mut Hub) {
        for item in std::mem::take(&mut self.all).into_values() {
            hub.want(Want::Free(item.kept.source.source));
        }
        for (_, _, source) in std::mem::take(&mut self.free) {
            hub.want(Want::Free(source));
        }
        // Their records are erased together.
        self.dirty.clear();
        hub.say(Say::Moving);
    }
}

impl Kept {
    fn request(&self) -> Start {
        Start {
            // Only the uploader sees it, until the file is made of it.
            place: Place::Own,
            name: self.source.name.clone(),
            mime: self.source.mime.clone(),
            size: self.source.size,
            dimensions: None,
            blurhash: None,
            thumbnail_size: None,
        }
    }
}

impl Item {
    fn start(&mut self, hub: &mut Hub) {
        if !std::mem::replace(&mut self.starting, true) {
            let (upload, round) = (self.kept.number, self.round);
            hub.change(self.kept.request(), Acted::Start { upload, round });
        }
    }

    /// Asks for all that leaves now. True if something has to be written down.
    fn go(&mut self, hub: &mut Hub, now: Now) -> bool {
        let (upload, round) = (self.kept.number, self.round);
        let Some(live) = &mut self.live else {
            return false;
        };
        while let Some(next) = live.next(now.ticks) {
            match next {
                Next::Ask(question) => {
                    hub.ask(question, Asked::Progress { upload, round });
                }
                Next::Send(part) => hub.want(Want::Read(Read {
                    upload,
                    source: self.kept.source.source.clone(),
                    index: part.piece.index,
                    bytes: part.bytes,
                })),
                Next::Finish(finish) => {
                    hub.change(finish, Acted::Finish { upload, round });
                }
            }
        }
        let record = live.record();
        let changed = self.kept.record.as_ref() != Some(record);
        if changed {
            self.kept.record = Some(record.clone());
        }
        match live.state().clone() {
            State::Waiting(at) => hub.wake(at),
            State::Gone => {
                self.tries += 1;
                self.begin();
                if self.tries >= TRIES {
                    self.kept.failed = Some(GIVEN_UP.into());
                } else {
                    self.start(hub);
                }
                return true;
            }
            State::Refused(why) => {
                self.kept.failed = Some(why);
                return true;
            }
            State::Running | State::Paused | State::SignIn | State::Done => {}
        }
        changed
    }

    /// Reads what was sent once more, a part at a time. Between two parts the file can have
    /// become another one, and nobody would see that in its size or its time.
    fn check(&mut self, hub: &mut Hub) -> Check {
        let Some(record) = self.live.as_ref().map(Upload::record) else {
            return Check::Unknown;
        };
        let parts = u32::try_from(record.size.div_ceil(record.part_size)).unwrap_or(u32::MAX);
        if self.checked >= parts {
            return Check::Same;
        }
        // The server can have a part that this device didn't write down in time.
        if !(0..parts).all(|part| self.kept.sums.contains_key(&part)) {
            return Check::Unknown;
        }
        if !std::mem::replace(&mut self.checking, true) {
            let piece = Piece {
                variant: Variant::Original,
                index: self.checked,
            };
            hub.want(Want::Read(Read {
                upload: self.kept.number,
                source: self.kept.source.source.clone(),
                index: self.checked,
                bytes: record.range(piece),
            }));
        }
        Check::Going
    }

    /// What makes a file, or a new version, of what has arrived.
    fn work(&self, hub: &Hub) -> Option<Work> {
        let upload = self.live.as_ref()?.record().id.clone();
        // The epoch is taken over from the connection as it leaves.
        let once = Once {
            save: hub.new_id()?,
            epoch: 0,
        };
        Some(match &self.kept.goal {
            Goal::New { place, people } => Work::Create(Create {
                file: hub.new_id()?,
                once,
                name: self.kept.source.name.clone(),
                format: self.kept.format,
                place: place.clone(),
                people: people.clone(),
                upload,
            }),
            Goal::Version { file, base, .. } => Work::Save(SaveOver {
                file: file.clone(),
                once,
                base: *base,
                upload,
            }),
        })
    }
}

/// How far a batch is, for a reader: `3 of 12 files, 4.1 MB of 20 MB`.
impl Batch {
    pub fn words(&self) -> String {
        let (sent, all) = (size(self.sent), size(self.size));
        format!("{} of {} files, {sent} of {all}", self.done, self.files)
    }
}
