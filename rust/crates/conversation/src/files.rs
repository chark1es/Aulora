//! Files in messages, for one account: on their way to the server, what is known of them
//! there, and their bytes on the way back. `aulora_client_files::upload` decides which part
//! leaves next. This adds whose files they are, what survives a restart, and the messages
//! that wait for them.
//!
//! Nothing in here holds a file. An app reads the parts that [`Step::reads`] names, and
//! writes those of [`Step::parts`].

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use aulora_account::{Accounts, Bytes, Now as Clock};
use aulora_api::{
    Code, Failure, Id, Query,
    attachments::{
        Attachment, Discard, Get, GetLimits, GetProgress, MAX_IDS, PART, Place, Start, Started,
        Variant, part,
    },
    chat::{MAX_ATTACHMENTS, SendMessage},
};
use aulora_client_chat::{Unsent, text::check};
use aulora_client_files::{
    Trouble,
    trouble::again,
    upload::{Next, Piece, Record, State, Upload},
};
use serde::{Deserialize, Serialize};

use crate::{
    Rescued, Slot,
    drawer::{Job, Said, Work},
    talks::{Say, Step},
};

/// The server gives up a finished upload that nothing has used for a day. One that waited
/// nearly as long is sent again.
const FRESH: i64 = 20 * 60 * 60 * 1000;
/// An address of a file ends after five minutes.
const ADDRESS: u64 = 4 * 60 * 1000;
/// How often a download, or a whole upload, begins again by itself.
const TRIES: u32 = 4;

const UNPREPARED: &str = "Aulora ended before it had this file. Add it again.";
const UNREADABLE: &str = "This file can’t be read any more. Add it again.";
const NO_PLACE: &str = "You can’t add files here any more.";
const GIVEN_UP: &str = "The server doesn’t keep this file. Try again later.";
const MISSING: &str = "One of its files is gone.";
const GONE: &str = "This file isn’t there any more.";
const CUT: &str = "Only a part of this file arrived. Try again.";
const NO_PREVIEW: &str = "This file has no preview.";

/// A file that someone chose, once the app has it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picked {
    /// Where the app finds the file again, also after a restart. Only the app reads this.
    pub source: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    /// When the file last changed, if the device says.
    pub modified: Option<i64>,
    /// Of a picture, such as `1280x720`.
    pub dimensions: Option<String>,
    /// How many bytes the small picture has that the app made, if it made one.
    pub thumbnail_size: Option<u64>,
}

/// How a file is on its way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Going {
    /// The app doesn't have it yet.
    Preparing,
    /// It may say where it was taken, and the app couldn't take that out. Nothing of it leaves
    /// before [`Talks::send_anyway`](crate::Talks::send_anyway) or
    /// [`Talks::remove`](crate::Talks::remove).
    Asks,
    /// So many bytes of all are there. `waits` if it doesn't go on now: there is no
    /// connection, the app rests, or something failed and is tried again.
    Sending {
        done: u64,
        all: u64,
        waits: bool,
    },
    There,
    Failed(String),
}

/// What is known of a file in a message that is here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum About<'a> {
    /// The server has been asked, or [`Talks::describe`](crate::Talks::describe) hasn't.
    Unknown,
    Here(&'a Attachment),
    /// Nobody has it any more, or this person may not see it.
    Gone,
}

/// A file that belongs to a message which isn't sent yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Added {
    /// Names it until the app ends.
    pub file: u64,
    pub name: String,
    pub size: Option<u64>,
    pub going: Going,
}

/// A part of a file that the app has to read, for [`Talks::read`](crate::Talks::read).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Read {
    pub file: u64,
    pub source: String,
    /// The file itself, or the small picture of it.
    pub variant: Variant,
    pub bytes: Range<u64>,
    upload: Id,
    piece: Piece,
}

/// A part of a file that has arrived.
#[derive(Debug, PartialEq)]
pub struct Part {
    pub load: u64,
    /// Where it belongs in the file.
    pub from: u64,
    /// Or why the rest doesn't come. Then nothing follows.
    pub bytes: Result<Bytes, String>,
    /// Otherwise the next one comes after [`Talks::wrote`](crate::Talks::wrote).
    pub is_last: bool,
}

/// What the store keeps of all this.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Waiting {
    files: Vec<Waits>,
    messages: Vec<Held>,
    #[serde(default)]
    wishes: Vec<Wish>,
}

impl Waiting {
    pub(crate) fn is_empty(&self) -> bool {
        self.files.is_empty() && self.messages.is_empty() && self.wishes.is_empty()
    }
}

/// Someone wanted to send this while a file in it had an open question.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Wish {
    channel: Id,
    /// The name of the draft.
    slot: String,
    /// As it was then. Whoever changes it isn't done, and presses Send again.
    text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Waits {
    channel: Id,
    /// Where it is attached to what someone writes, by the name of the draft.
    slot: Option<String>,
    /// Or the message that waits for it.
    message: Option<Id>,
    name: String,
    /// Nothing if the app was still preparing it. Then it is lost.
    picked: Option<Picked>,
    /// Someone still has to answer for it.
    #[serde(default)]
    asks: bool,
    record: Option<Record>,
    /// Its ID there, and since when.
    there: Option<(Id, i64)>,
    failed: Option<String>,
}

/// A message that waits for its files.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Held {
    id: Id,
    message: SendMessage,
    /// Where it was written.
    slot: String,
    /// It has the same files as this one, such as a reply that goes to the channel too.
    with: Option<Id>,
    count: usize,
    failed: Option<String>,
    /// The store has been asked to put it into the outbox.
    #[serde(skip)]
    leaving: bool,
    /// The outbox has it, and shows it from now on. Its files stay here until the server has
    /// it, because the server gives up a file that no message has used for a day.
    #[serde(default)]
    out: bool,
    /// The server refused it, because something that it needs is gone.
    #[serde(default)]
    missing: bool,
}

impl Held {
    fn key(&self) -> &Id {
        self.with.as_ref().unwrap_or(&self.id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Of {
    Slot(Slot),
    Message(Id),
}

#[derive(Debug)]
enum Stage {
    Preparing,
    Asks,
    /// The server has to hear of it, not before this time.
    Due(u64),
    Starting,
    Up(Box<Upload>),
    There {
        id: Id,
        since: i64,
    },
    Failed(String),
}

#[derive(Debug)]
struct File {
    number: u64,
    channel: Id,
    of: Of,
    name: String,
    /// Nothing while the app prepares it.
    picked: Option<Picked>,
    stage: Stage,
    tries: u32,
}

impl File {
    fn start(&self) -> Option<Start> {
        let picked = self.picked.as_ref()?;
        Some(Start {
            place: Place::Channel(self.channel.clone()),
            name: picked.name.clone(),
            mime: picked.mime.clone(),
            size: picked.size,
            dimensions: picked.dimensions.clone(),
            blurhash: None,
            thumbnail_size: picked.thumbnail_size,
        })
    }

    /// From its beginning, after a pause that grows.
    fn restart(&mut self, now: u64) {
        self.tries += 1;
        self.stage = if self.tries > TRIES {
            Stage::Failed(GIVEN_UP.into())
        } else {
            Stage::Due(again(self.tries, None, now))
        };
    }

    /// `rests` if nothing moves now, whatever its stage is.
    fn added(&self, rests: bool) -> Added {
        let size = self.picked.as_ref().map(|picked| picked.size);
        let sending = |(done, all), stops: bool| Going::Sending {
            done,
            all,
            waits: rests || stops,
        };
        Added {
            file: self.number,
            name: self.name.clone(),
            size,
            going: match &self.stage {
                Stage::Preparing => Going::Preparing,
                Stage::Asks => Going::Asks,
                Stage::Due(_) | Stage::Starting => sending((0, size.unwrap_or(0)), self.tries > 0),
                Stage::Up(upload) => sending(upload.bytes(), *upload.state() != State::Running),
                Stage::There { .. } => Going::There,
                Stage::Failed(why) => Going::Failed(why.clone()),
            },
        }
    }

    /// What the server has of it, to give up.
    fn on_server(&mut self) -> Option<Discard> {
        match &mut self.stage {
            Stage::Up(upload) => upload.cancel(),
            Stage::There { id, .. } => Some(Discard { id: id.clone() }),
            _ => None,
        }
    }
}

/// What the server said of a file, and when.
struct Known {
    about: Attachment,
    /// Nothing if its address is used up already.
    at: Option<u64>,
    /// Where it was seen. It goes with the access to that.
    channel: Option<Id>,
}

struct Load {
    file: Id,
    variant: Variant,
    from: u64,
    tries: u32,
    /// A new address was asked for after the last bytes.
    renewed: bool,
    /// Not before this time.
    wait: Option<u64>,
}

/// An upload can begin again, and what belongs to the old one must not count for the new one.
enum Op {
    Start,
    Finish(Id),
}

enum Asked {
    Progress(u64, Id),
    Part(u64, Id, Piece),
    About(Vec<Id>),
    Address(u64),
    Bytes(u64),
    Limits,
}

/// Why a file can't be sent, for the person.
pub fn too_large(largest: u64) -> String {
    let largest = largest / (1024 * 1024);
    format!("This file is too large. The server takes up to {largest} MB.")
}

fn unavailable() -> Failure {
    Failure {
        code: Code::Unavailable,
        message: CUT.into(),
        retry_after_ms: None,
    }
}

/// A message that is new in the store: its channel, its ID, and where it was written.
pub(crate) type Fresh = (Id, Id, Slot);

/// One for each account, in its [`Talks`](crate::Talks).
pub(crate) struct Files {
    account: u64,
    /// The stream of the store that is only this person's.
    own: String,
    last: u64,
    files: Vec<File>,
    held: Vec<Held>,
    wishes: Vec<Wish>,
    ops: BTreeMap<Id, (u64, Op)>,
    asks: BTreeMap<u64, Asked>,
    known: BTreeMap<Id, Known>,
    gone: BTreeSet<Id>,
    /// Asked about, and no answer yet, with the channel.
    asking: BTreeMap<Id, Id>,
    /// The largest file that the server takes, once it has said so.
    largest: Option<u64>,
    loads: BTreeMap<u64, Load>,
    online: bool,
    paused: bool,
    /// What the store had is in here.
    loaded: bool,
    /// The store couldn't be read. Nothing may take the place of what is in there.
    unread: bool,
    /// Messages that couldn't be stored for that reason, and whether somebody waits for that.
    refused: Option<(Vec<Fresh>, bool)>,
    /// Something is different from what the store has.
    changed: bool,
    /// Somebody waits for the store after [`Files::pause`].
    rests: bool,
    /// Messages that the store hasn't confirmed yet.
    fresh: Vec<Fresh>,
}

impl Files {
    pub(crate) fn new(account: u64, me: &Id) -> Self {
        Self {
            account,
            own: format!("user:{me}"),
            last: 0,
            files: vec![],
            held: vec![],
            wishes: vec![],
            ops: BTreeMap::new(),
            asks: BTreeMap::new(),
            known: BTreeMap::new(),
            gone: BTreeSet::new(),
            asking: BTreeMap::new(),
            largest: None,
            loads: BTreeMap::new(),
            online: false,
            paused: false,
            loaded: false,
            unread: false,
            refused: None,
            changed: false,
            rests: false,
            fresh: vec![],
        }
    }

    pub(crate) fn first(&self) -> Job {
        Job(Work::Files(self.own.clone()))
    }

    fn number(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    fn of<'a>(&'a self, channel: &'a Id, of: &'a Of) -> impl Iterator<Item = &'a File> {
        let all = self.files.iter();
        all.filter(move |file| file.channel == *channel && file.of == *of)
    }

    // What someone adds.

    pub(crate) fn added(&self, channel: &Id, slot: &Slot) -> Vec<Added> {
        let of = Of::Slot(slot.clone());
        let rests = self.rests();
        self.of(channel, &of)
            .map(|file| file.added(rests))
            .collect()
    }

    /// The files of a message that waits for them.
    pub(crate) fn with(&self, message: &Id) -> Vec<Added> {
        let mut held = self.held.iter().filter(|held| !held.out);
        let held = held.find(|held| held.id == *message);
        let key = held.map(Held::key);
        let files = self.files.iter();
        let own = files.filter(|file| matches!(&file.of, Of::Message(id) if Some(id) == key));
        let rests = self.rests();
        own.map(|file| file.added(rests)).collect()
    }

    fn rests(&self) -> bool {
        !self.online || self.paused
    }

    pub(crate) fn add(
        &mut self,
        accounts: &mut Accounts,
        channel: &Id,
        slot: &Slot,
        name: String,
        step: &mut Step,
    ) -> Option<u64> {
        let of = Of::Slot(slot.clone());
        if matches!(slot, Slot::Edit(_)) || self.of(channel, &of).count() >= MAX_ATTACHMENTS {
            let words = format!("A message can have at most {MAX_ATTACHMENTS} files.");
            step.says.push(Say::Tell(words));
            return None;
        }
        let number = self.number();
        self.files.push(File {
            number,
            channel: channel.clone(),
            of,
            name,
            picked: None,
            stage: Stage::Preparing,
            tries: 0,
        });
        self.changed = true;
        step.says.push(Say::Added);
        if self.largest.is_none() {
            self.ask_largest(accounts, step);
        }
        Some(number)
    }

    pub(crate) fn largest(&self) -> Option<u64> {
        self.largest
    }

    /// Asks anew, because an owner can change it. Until the answer, the old one counts.
    pub(crate) fn ask_largest(&mut self, accounts: &mut Accounts, step: &mut Step) {
        let is_asked = |asked: &Asked| matches!(asked, Asked::Limits);
        if self.asks.values().any(is_asked) {
            return;
        }
        if let Some((ticket, dos)) = accounts.ask(self.account, &GetLimits {}) {
            self.asks.insert(ticket, Asked::Limits);
            step.dos.extend(dos);
        }
    }

    fn find(&mut self, number: u64) -> Option<&mut File> {
        self.files.iter_mut().find(|file| file.number == number)
    }

    pub(crate) fn has(&self, number: u64) -> bool {
        self.files.iter().any(|file| file.number == number)
    }

    /// `asks` if somebody has to answer before anything of it leaves.
    pub(crate) fn picked(&mut self, number: u64, picked: Picked, asks: bool, step: &mut Step) {
        let largest = self.largest;
        // An answer to an earlier start is about another file.
        self.ops.retain(|_, (of, _)| *of != number);
        let Some(file) = self.find(number) else {
            // Somebody removed it while the app prepared it.
            step.frees.push(picked.source);
            return;
        };
        file.name.clone_from(&picked.name);
        file.tries = 0;
        file.stage = match largest.filter(|largest| picked.size > *largest) {
            Some(largest) => Stage::Failed(too_large(largest)),
            None if asks => Stage::Asks,
            None => Stage::Due(0),
        };
        // Such as when somebody chooses a lost file again.
        let source = picked.source.clone();
        let old = file.picked.replace(picked).map(|old| old.source);
        step.frees.extend(old.filter(|old| *old != source));
        self.changed = true;
        step.says.push(Say::Added);
    }

    pub(crate) fn lost(&mut self, number: u64, why: String) {
        if let Some(file) = self.find(number) {
            file.stage = Stage::Failed(why);
            self.changed = true;
        }
    }

    /// Someone sends a file although it may say where it was taken.
    pub(crate) fn send_anyway(&mut self, number: u64) {
        if let Some(file) = self.find(number)
            && matches!(file.stage, Stage::Asks)
        {
            file.stage = Stage::Due(0);
            self.changed = true;
        }
    }

    /// The first file in this place that somebody has to answer for.
    pub(crate) fn question(&self, channel: &Id, slot: &Slot) -> Option<u64> {
        let of = Of::Slot(slot.clone());
        let mut own = self.of(channel, &of);
        let asks = own.find(|file| matches!(file.stage, Stage::Asks));
        asks.map(|file| file.number)
    }

    /// Someone wants to send this text from there, and has to answer first.
    pub(crate) fn wish(&mut self, channel: &Id, slot: &Slot, text: String) {
        self.take_back(channel, slot);
        self.wishes.push(Wish {
            channel: channel.clone(),
            slot: slot.name(),
            text,
        });
        self.changed = true;
    }

    pub(crate) fn take_back(&mut self, channel: &Id, slot: &Slot) {
        let name = slot.name();
        let before = self.wishes.len();
        self.wishes
            .retain(|wish| wish.channel != *channel || wish.slot != name);
        self.changed |= self.wishes.len() != before;
    }

    /// The text that someone wants to send from there.
    pub(crate) fn wished(&self, channel: &Id, slot: &Slot) -> Option<&str> {
        let name = slot.name();
        let mut all = self.wishes.iter();
        let own = all.find(|wish| wish.channel == *channel && wish.slot == name)?;
        Some(&own.text)
    }

    /// Those where everything is answered now, each with its text. They are over with this. One
    /// that nobody could send yet stays: `can_tell` says whether what is written there is known.
    pub(crate) fn granted(
        &mut self,
        can_tell: impl Fn(&Id, &Slot, &str) -> bool,
    ) -> Vec<(Id, Slot, String)> {
        let mut granted = vec![];
        for wish in std::mem::take(&mut self.wishes) {
            match Slot::named(&wish.slot) {
                Some(slot)
                    if self.question(&wish.channel, &slot).is_none()
                        && can_tell(&wish.channel, &slot, &wish.text) =>
                {
                    granted.push((wish.channel, slot, wish.text));
                    self.changed = true;
                }
                Some(_) => self.wishes.push(wish),
                None => {}
            }
        }
        granted
    }

    /// Tries a file again that failed.
    pub(crate) fn again(&mut self, number: u64) {
        if let Some(file) = self.find(number)
            && matches!(file.stage, Stage::Failed(_))
            && file.picked.is_some()
        {
            (file.stage, file.tries) = (Stage::Due(0), 0);
            self.changed = true;
        }
    }

    pub(crate) fn remove(
        &mut self,
        accounts: &mut Accounts,
        number: u64,
        now: Clock,
        step: &mut Step,
    ) {
        let of = self.find(number).map(|file| file.of.clone());
        self.drop_files(accounts, |file| file.number == number, now, step);
        if let Some(Of::Message(key)) = of {
            // The message goes without it, unless nothing is left of it.
            for held in &mut self.held {
                if *held.key() == key {
                    held.count = held.count.saturating_sub(1);
                }
            }
            let blank = |held: &Held| held.count == 0 && check(&held.message.body).is_err();
            self.held.retain(|held| *held.key() != key || !blank(held));
        }
        step.says.push(Say::Added);
    }

    /// Without a trace, here and on the server.
    fn drop_files(
        &mut self,
        accounts: &mut Accounts,
        which: impl Fn(&File) -> bool,
        now: Clock,
        step: &mut Step,
    ) {
        let files = std::mem::take(&mut self.files).into_iter();
        let (dropped, kept): (Vec<File>, Vec<File>) = files.partition(which);
        self.files = kept;
        for mut file in dropped {
            if let Some(discard) = file.on_server() {
                self.discard(accounts, &discard, now, step);
            }
            step.frees.extend(file.picked.map(|picked| picked.source));
            self.changed = true;
        }
    }

    /// Nobody waits for the answer. Without one the server gives the file up after a day.
    fn discard(&self, accounts: &mut Accounts, discard: &Discard, now: Clock, step: &mut Step) {
        if let Some((_, dos)) = accounts.change(self.account, discard, now) {
            step.dos.extend(dos);
        }
    }

    // Messages that wait.

    pub(crate) fn is_attached(&self, channel: &Id, slot: &Slot) -> bool {
        let of = Of::Slot(slot.clone());
        self.of(channel, &of).next().is_some()
    }

    /// Everywhere in this channel where files are attached to what someone writes.
    pub(crate) fn slots(&self, channel: &Id) -> BTreeSet<Slot> {
        let own = self.files.iter().filter(|file| file.channel == *channel);
        let slots = own.filter_map(|file| match &file.of {
            Of::Slot(slot) => Some(slot.clone()),
            Of::Message(_) => None,
        });
        slots.collect()
    }

    /// This message takes the files of its slot, and waits for them.
    pub(crate) fn hold(&mut self, id: Id, message: SendMessage, slot: &Slot) {
        let channel = message.channel.clone();
        let mut count = 0;
        for file in &mut self.files {
            if file.channel == channel && file.of == Of::Slot(slot.clone()) {
                file.of = Of::Message(id.clone());
                count += 1;
            }
        }
        self.fresh.push((channel, id.clone(), slot.clone()));
        self.held.push(Held {
            id,
            message,
            slot: slot.name(),
            with: None,
            count,
            failed: None,
            leaving: false,
            out: false,
            missing: false,
        });
        self.changed = true;
    }

    /// Another message with the files of the one that was held last.
    pub(crate) fn hold_copy(&mut self, id: Id, message: SendMessage) {
        let Some(first) = self.held.last() else {
            return;
        };
        let copy = Held {
            id,
            with: Some(first.key().clone()),
            message,
            ..first.clone()
        };
        self.held.push(copy);
    }

    pub(crate) fn holds(&self, message: &Id) -> bool {
        self.held
            .iter()
            .any(|held| held.id == *message && !held.out)
    }

    /// What someone wrote in this channel to go with files that aren't there yet.
    pub(crate) fn words(&self, channel: &Id) -> Vec<Rescued> {
        let own = self.held.iter().map(|held| &held.message);
        let own = own.filter(|message| message.channel == *channel);
        own.map(Rescued::from).collect()
    }

    /// The channels of all that waits in here.
    pub(crate) fn channels(&self) -> impl Iterator<Item = &Id> {
        let files = self.files.iter().map(|file| &file.channel);
        let messages = self.held.iter().map(|held| &held.message.channel);
        files.chain(messages)
    }

    /// As the views show them, beside those in the outbox.
    pub(crate) fn unsent(&self) -> impl Iterator<Item = Unsent> + '_ {
        let held = self.held.iter().filter(|held| !held.out);
        held.map(move |held| {
            let failed = || {
                let mut files = self.with(&held.id).into_iter();
                files.find_map(|file| match file.going {
                    Going::Failed(why) => Some(format!("{}: {why}", file.name)),
                    _ => None,
                })
            };
            Unsent {
                id: held.id.clone(),
                message: held.message.clone(),
                stream: format!("chat:{}", held.message.channel),
                failed: held.failed.clone().or_else(failed),
            }
        })
    }

    pub(crate) fn retry(&mut self, message: &Id) {
        let Some(held) = self.held.iter_mut().find(|held| held.id == *message) else {
            return;
        };
        held.failed = None;
        let key = held.key().clone();
        let failed = self.files.iter().filter(|file| {
            file.of == Of::Message(key.clone()) && matches!(file.stage, Stage::Failed(_))
        });
        let failed: Vec<u64> = failed.map(|file| file.number).collect();
        // What nobody has any more, the message goes without.
        for number in failed {
            self.again(number);
        }
        self.changed = true;
    }

    pub(crate) fn give_up(
        &mut self,
        accounts: &mut Accounts,
        message: &Id,
        now: Clock,
        step: &mut Step,
    ) {
        let Some(at) = self.held.iter().position(|held| held.id == *message) else {
            return;
        };
        let key = self.held.remove(at).key().clone();
        self.changed = true;
        self.let_go(accounts, &key, now, step);
    }

    /// The files of a message go once no message waits for them.
    fn let_go(&mut self, accounts: &mut Accounts, key: &Id, now: Clock, step: &mut Step) {
        if !self.held.iter().any(|held| held.key() == key) {
            let own = |file: &File| file.of == Of::Message(key.clone());
            self.drop_files(accounts, own, now, step);
        }
    }

    /// The outbox has a message, or says why it doesn't take it.
    pub(crate) fn saved(&mut self, message: &Id, result: Result<(), &str>) {
        let Some(at) = self.held.iter().position(|held| held.id == *message) else {
            return;
        };
        if !self.held[at].leaving {
            return;
        }
        self.changed = true;
        if let Err(why) = result {
            self.held[at].leaving = false;
            self.held[at].failed = Some(why.to_owned());
            return;
        }
        let held = &mut self.held[at];
        (held.leaving, held.out, held.missing) = (false, true, false);
    }

    /// The outbox has these messages now. The server has every other one that was in there, or
    /// somebody gave it up, so its files can go from here. The server keeps its own.
    pub(crate) fn settle(&mut self, outbox: &[Unsent], step: &mut Step) {
        let waits = |held: &Held| !held.out || outbox.iter().any(|unsent| unsent.id == held.id);
        let held = std::mem::take(&mut self.held).into_iter();
        let (held, done): (Vec<Held>, Vec<Held>) = held.partition(waits);
        self.held = held;
        for done in done {
            self.changed = true;
            let key = done.key();
            if self.held.iter().any(|held| held.key() == key) {
                continue;
            }
            let own = |file: &File| file.of == Of::Message(key.clone());
            let sources = self.files.iter().filter(|file| own(file));
            let sources = sources.filter_map(|file| Some(file.picked.as_ref()?.source.clone()));
            step.frees.extend(sources);
            self.files.retain(|file| !own(file));
        }
    }

    /// The server doesn't have something that this message needs. Only an answer to the
    /// message itself says so, and then it certainly didn't arrive.
    pub(crate) fn refused(&mut self, message: &Id) {
        let mut held = self.held.iter_mut();
        if let Some(held) = held.find(|held| held.out && held.id == *message) {
            held.missing = true;
            self.changed = true;
        }
    }

    /// Those of them that can go again by themselves: the server gave their files up while
    /// they waited.
    pub(crate) fn stale<'a>(&self, outbox: &'a [Unsent], now: Clock) -> Vec<&'a Id> {
        let is_old = |held: &Held| {
            let of = Of::Message(held.key().clone());
            let mut own = self.files.iter().filter(|file| file.of == of);
            own.any(
                |file| matches!(file.stage, Stage::There { since, .. } if now.unix - since > FRESH),
            )
        };
        let failed = outbox.iter().filter(|unsent| unsent.failed.is_some());
        let stale = failed.filter(|unsent| {
            let mut held = self.held.iter();
            let held = held.find(|held| held.out && held.id == unsent.id);
            held.is_some_and(|held| held.missing && is_old(held))
        });
        stale.map(|unsent| &unsent.id).collect()
    }

    /// A message that the server refused waits here again, as a new one. If the server doesn't
    /// have its files any more, they go up once more. False if it isn't one of these.
    pub(crate) fn renew(&mut self, old: &Id, new: &Id) -> bool {
        let mut held = self.held.iter_mut();
        let Some(held) = held.find(|held| held.out && held.id == *old) else {
            return false;
        };
        let missing = held.missing;
        held.id = new.clone();
        (held.out, held.missing, held.failed) = (false, false, None);
        for held in &mut self.held {
            if held.with.as_ref() == Some(old) {
                held.with = Some(new.clone());
            }
        }
        let key = self.held.iter().find(|held| held.id == *new);
        let key = key.map_or_else(|| new.clone(), |held| held.key().clone());
        for file in &mut self.files {
            if file.of == Of::Message(old.clone()) {
                file.of = Of::Message(new.clone());
            }
            if missing && file.of == Of::Message(key.clone()) {
                (file.stage, file.tries) = (Stage::Due(0), 0);
            }
        }
        self.changed = true;
        true
    }

    /// The store couldn't write a message down, so it is no message yet.
    pub(crate) fn unhold(&mut self, message: &Id) {
        let Some(at) = self.held.iter().position(|held| held.id == *message) else {
            return;
        };
        let held = self.held.remove(at);
        let slot = Slot::named(&held.slot);
        if let (None, Some(slot)) = (&held.with, slot) {
            for file in &mut self.files {
                if file.of == Of::Message(held.id.clone()) {
                    file.of = Of::Slot(slot.clone());
                }
            }
        }
        self.changed = true;
    }

    /// Hands every message to the outbox whose files are all there. Only with a connection:
    /// in the outbox it is bound to one, and its files to a day.
    fn release(&mut self, now: Clock, step: &mut Step) {
        if !self.online || self.paused {
            return;
        }
        let mut stale = vec![];
        for held in &mut self.held {
            if held.leaving || held.out || held.failed.is_some() {
                continue;
            }
            let of = Of::Message(held.key().clone());
            let own: Vec<&File> = self.files.iter().filter(|file| file.of == of).collect();
            if own.len() < held.count {
                held.failed = Some(MISSING.into());
                held.count = own.len();
                self.changed = true;
                continue;
            }
            let there = own.iter().filter_map(|file| match &file.stage {
                Stage::There { id, since } => Some((file.number, id.clone(), *since)),
                _ => None,
            });
            let there: Vec<_> = there.collect();
            if there.len() < own.len() {
                continue;
            }
            let old = there.iter().filter(|(.., since)| now.unix - since > FRESH);
            let old: Vec<u64> = old.map(|(number, ..)| *number).collect();
            if !old.is_empty() {
                stale.extend(old);
                continue;
            }
            held.leaving = true;
            let message = SendMessage {
                attachments: there.into_iter().map(|(_, id, _)| id).collect(),
                ..held.message.clone()
            };
            step.jobs.push(Job(Work::Send {
                id: held.id.clone(),
                message: Box::new(message),
                slot: None,
            }));
        }
        for number in stale {
            if let Some(file) = self.find(number) {
                (file.stage, file.tries) = (Stage::Due(0), 0);
                self.changed = true;
            }
        }
    }

    // Uploads.

    /// Everything that can go on now. Call it last, after every change.
    pub(crate) fn drive(&mut self, accounts: &mut Accounts, now: Clock, step: &mut Step) {
        // What is too old begins again in the second round.
        for _ in 0..2 {
            let numbers: Vec<u64> = self.files.iter().map(|file| file.number).collect();
            for number in numbers {
                self.push(accounts, number, now, step);
            }
            self.release(now, step);
        }
        self.keep(step);
    }

    fn push(&mut self, accounts: &mut Accounts, number: u64, now: Clock, step: &mut Step) {
        if !self.online || self.paused {
            return;
        }
        while let Some(file) = self.files.iter_mut().find(|file| file.number == number) {
            if let Stage::Due(at) = file.stage {
                if at > now.ticks {
                    return;
                }
                let start = file.start();
                let begun = start.and_then(|start| accounts.change(self.account, &start, now));
                if let Some((op, dos)) = begun {
                    file.stage = Stage::Starting;
                    self.ops.insert(op, (number, Op::Start));
                    step.dos.extend(dos);
                } else {
                    // The system has no chance to give for an ID.
                    file.stage = Stage::Due(again(TRIES, None, now.ticks));
                }
                return;
            }
            let Stage::Up(upload) = &mut file.stage else {
                return;
            };
            match upload.state() {
                State::Done => {
                    let id = upload.record().id.clone();
                    let since = now.unix;
                    file.stage = Stage::There { id, since };
                    self.changed = true;
                    step.says.push(Say::Added);
                    return;
                }
                State::Gone => {
                    file.restart(now.ticks);
                    self.changed = true;
                    step.says.push(Say::Added);
                    return;
                }
                State::Refused(why) => {
                    file.stage = Stage::Failed(why.clone());
                    self.changed = true;
                    step.says.push(Say::Added);
                    return;
                }
                _ => {}
            }
            match upload.next(now.ticks) {
                None => return,
                Some(Next::Ask(question)) => {
                    let Some((ticket, dos)) = accounts.ask(self.account, &question) else {
                        return;
                    };
                    let id = upload.record().id.clone();
                    self.asks.insert(ticket, Asked::Progress(number, id));
                    step.dos.extend(dos);
                }
                Some(Next::Send(part)) => {
                    let source = file.picked.as_ref().map(|picked| picked.source.clone());
                    step.reads.push(Read {
                        file: number,
                        source: source.unwrap_or_default(),
                        variant: part.piece.variant,
                        bytes: part.bytes,
                        upload: upload.record().id.clone(),
                        piece: part.piece,
                    });
                }
                Some(Next::Finish(finish)) => {
                    let Some((op, dos)) = accounts.change(self.account, &finish, now) else {
                        return;
                    };
                    let id = upload.record().id.clone();
                    self.ops.insert(op, (number, Op::Finish(id)));
                    step.dos.extend(dos);
                }
            }
        }
    }

    /// The upload of a file, as long as it is still the same one.
    fn upload(&mut self, number: u64, id: &Id) -> Option<&mut Upload> {
        match &mut self.find(number)?.stage {
            Stage::Up(upload) if upload.record().id == *id => Some(upload),
            _ => None,
        }
    }

    /// The app has read a part, or can't.
    pub(crate) fn read(
        &mut self,
        accounts: &mut Accounts,
        read: &Read,
        bytes: Option<Bytes>,
        now: Clock,
        step: &mut Step,
    ) {
        let account = self.account;
        let Some(upload) = self.upload(read.file, &read.upload) else {
            return;
        };
        let whole = |bytes: &Bytes| bytes.0.len() as u64 == read.bytes.end - read.bytes.start;
        if let Some(bytes) = bytes.filter(whole) {
            let path = part(&read.upload, read.piece.variant, read.piece.index);
            if let Some((ticket, dos)) = accounts.put(account, path, bytes) {
                let asked = Asked::Part(read.file, read.upload.clone(), read.piece);
                self.asks.insert(ticket, asked);
                step.dos.extend(dos);
            }
            return;
        }
        // It is another file now, or none.
        let discard = upload.cancel();
        if let Some(discard) = discard {
            self.discard(accounts, &discard, now, step);
        }
        self.lost(read.file, UNREADABLE.into());
        step.says.push(Say::Added);
    }

    /// The server has answered a change. False if it isn't one of these.
    pub(crate) fn settled(
        &mut self,
        accounts: &mut Accounts,
        op: &Id,
        said: &Said,
        now: Clock,
        step: &mut Step,
    ) -> bool {
        let Some((number, what)) = self.ops.remove(op) else {
            return false;
        };
        let answer = match said {
            Said::Done(output) => Ok(output),
            Said::Failed(failure) => Err(failure.clone()),
            Said::Absent => Err(unavailable()),
        };
        self.changed = true;
        step.says.push(Say::Added);
        match (what, answer) {
            (Op::Start, Ok(output)) => {
                let Ok(started) = Started::deserialize(output) else {
                    self.lost(number, GIVEN_UP.into());
                    return true;
                };
                let file = self.find(number);
                let file = file.filter(|file| matches!(file.stage, Stage::Starting));
                if let Some(file) = file
                    && let Some(start) = file.start()
                {
                    let modified = file.picked.as_ref().and_then(|picked| picked.modified);
                    let record = Record::new(&start, &started, modified);
                    file.stage = Stage::Up(Box::new(Upload::new(record)));
                } else {
                    // Somebody has removed it meanwhile.
                    self.discard(accounts, &Discard { id: started.id }, now, step);
                }
            }
            (Op::Start, Err(failure)) => {
                if let Some(file) = self.find(number) {
                    file.stage = match Trouble::of(Some(&failure)) {
                        Trouble::Later(said) => {
                            file.tries = (file.tries + 1).min(TRIES);
                            Stage::Due(again(file.tries, said, now.ticks))
                        }
                        Trouble::Epoch | Trouble::SignIn => Stage::Due(now.ticks),
                        Trouble::Gone => Stage::Failed(NO_PLACE.into()),
                        Trouble::Moved(why) | Trouble::Refused(why) => Stage::Failed(why),
                    };
                }
            }
            (Op::Finish(id), Ok(_)) => {
                if let Some(upload) = self.upload(number, &id) {
                    upload.finished();
                }
            }
            (Op::Finish(id), Err(failure)) => {
                if let Some(upload) = self.upload(number, &id) {
                    upload.failed(None, Trouble::of(Some(&failure)), now.ticks);
                }
            }
        }
        true
    }

    /// The server has answered a question, or taken a part. False if it isn't one of these.
    pub(crate) fn answered(
        &mut self,
        accounts: &mut Accounts,
        ticket: u64,
        answer: &Result<String, Failure>,
        now: Clock,
        step: &mut Step,
    ) -> bool {
        let Some(asked) = self.asks.remove(&ticket) else {
            return false;
        };
        let trouble = answer.as_ref().err().map(|why| Trouble::of(Some(why)));
        match asked {
            Asked::Progress(number, id) => {
                let found = answer
                    .as_ref()
                    .ok()
                    .and_then(|text| read::<GetProgress>(text));
                let Some(upload) = self.upload(number, &id) else {
                    return true;
                };
                match found {
                    Some(found) => upload.progress(&found),
                    None => {
                        let trouble = trouble.unwrap_or(Trouble::Later(None));
                        upload.failed(None, trouble, now.ticks);
                    }
                }
                step.says.push(Say::Added);
            }
            Asked::Part(number, id, piece) => {
                let Some(upload) = self.upload(number, &id) else {
                    return true;
                };
                match trouble {
                    None => upload.arrived(piece),
                    Some(trouble) => upload.failed(Some(piece), trouble, now.ticks),
                }
                self.changed = true;
                step.says.push(Say::Added);
            }
            Asked::About(ids) => {
                if let Some(found) = answer.as_ref().ok().and_then(|text| read::<Get>(text)) {
                    self.learn(found, now);
                    for id in &ids {
                        self.asking.remove(id);
                        if !self.known.contains_key(id) {
                            self.gone.insert(id.clone());
                        }
                    }
                    step.says.push(Say::Files(ids));
                }
                // Otherwise it is asked again with the next connection.
            }
            Asked::Address(load) => match answer {
                Ok(text) => {
                    let found = read::<Get>(text).unwrap_or_default();
                    let file = self.loads.get(&load).map(|load| load.file.clone());
                    let gone = file.filter(|file| found.iter().all(|about| about.id != *file));
                    self.learn(found, now);
                    if let Some(gone) = gone {
                        self.known.remove(&gone);
                        self.gone.insert(gone.clone());
                        step.says.push(Say::Files(vec![gone]));
                        self.end(load, GONE.into(), step);
                    } else {
                        self.fetch(accounts, load, now, step);
                    }
                }
                Err(failure) => self.stumbled(accounts, load, failure, now, step),
            },
            Asked::Limits => {
                let limits = answer
                    .as_ref()
                    .ok()
                    .and_then(|text| read::<GetLimits>(text));
                // Without an answer, such as offline, what is known still counts.
                self.largest = limits.map(|limits| limits.max_bytes).or(self.largest);
            }
            Asked::Bytes(_) => {}
        }
        true
    }

    // The store.

    fn keep(&mut self, step: &mut Step) {
        if self.unread && (self.rests || !self.fresh.is_empty()) {
            let fresh = std::mem::take(&mut self.fresh);
            self.refused = Some((fresh, std::mem::take(&mut self.rests)));
        }
        // Before that it would take the place of what is there.
        if !self.loaded || !(self.changed || self.rests) {
            return;
        }
        self.changed = false;
        let files = self.files.iter().map(|file| {
            let (slot, message) = match &file.of {
                Of::Slot(slot) => (Some(slot.name()), None),
                Of::Message(id) => (None, Some(id.clone())),
            };
            Waits {
                channel: file.channel.clone(),
                slot,
                message,
                name: file.name.clone(),
                picked: file.picked.clone(),
                asks: matches!(file.stage, Stage::Asks),
                record: match &file.stage {
                    Stage::Up(upload) => Some(upload.record().clone()),
                    _ => None,
                },
                there: match &file.stage {
                    Stage::There { id, since } => Some((id.clone(), *since)),
                    _ => None,
                },
                failed: match &file.stage {
                    Stage::Failed(why) => Some(why.clone()),
                    _ => None,
                },
            }
        });
        let waiting = Waiting {
            files: files.collect(),
            messages: self.held.clone(),
            wishes: self.wishes.clone(),
        };
        step.jobs.push(Job(Work::KeepFiles {
            own: self.own.clone(),
            waiting: Box::new(waiting),
            messages: std::mem::take(&mut self.fresh),
            rests: std::mem::take(&mut self.rests),
        }));
    }

    /// The store can't be read now, so nobody knows what waits.
    pub(crate) fn unreadable(&mut self) {
        self.unread = !self.loaded;
    }

    /// Takes what [`Files::keep`] couldn't hand to the store.
    pub(crate) fn take_refused(&mut self) -> Option<(Vec<Fresh>, bool)> {
        self.refused.take()
    }

    /// What the store had from before a restart.
    pub(crate) fn found(&mut self, waiting: Waiting, step: &mut Step) {
        if self.loaded {
            return;
        }
        (self.loaded, self.unread) = (true, false);
        for waits in waiting.files {
            let of = match (waits.message, waits.slot.as_deref().and_then(Slot::named)) {
                (Some(message), _) => Of::Message(message),
                (None, Some(slot)) => Of::Slot(slot),
                (None, None) => continue,
            };
            let stage = match (waits.failed, waits.there, waits.record) {
                (Some(why), ..) => Stage::Failed(why),
                _ if waits.picked.is_none() => Stage::Failed(UNPREPARED.into()),
                _ if waits.asks => Stage::Asks,
                (_, Some((id, since)), _) => Stage::There { id, since },
                (.., Some(record)) => Stage::Up(Box::new(Upload::resume(record))),
                _ => Stage::Due(0),
            };
            let number = self.number();
            self.files.push(File {
                number,
                channel: waits.channel,
                of,
                name: waits.name,
                picked: waits.picked,
                stage,
                tries: 0,
            });
        }
        // One that was granted when the app ended is over: its text is still in the field, and
        // nobody has seen it leave.
        for wish in waiting.wishes {
            let slot = Slot::named(&wish.slot);
            if let Some(slot) = slot
                && self.question(&wish.channel, &slot).is_some()
                && self.wished(&wish.channel, &slot).is_none()
            {
                self.wishes.push(wish);
            }
        }
        // What was written before that comes after it.
        let since = std::mem::replace(&mut self.held, waiting.messages);
        self.held.extend(since);
        step.says.extend([Say::Sources, Say::Added]);
    }

    pub(crate) fn sources(&self) -> impl Iterator<Item = &str> {
        let picked = self.files.iter().filter_map(|file| file.picked.as_ref());
        picked.map(|picked| picked.source.as_str())
    }

    // The connection, and the app itself.

    pub(crate) fn online(&mut self, accounts: &mut Accounts, now: Clock, step: &mut Step) {
        self.online = true;
        self.wake_up();
        // Whatever nobody answered is asked again.
        let mut asked: BTreeMap<Id, Vec<Id>> = BTreeMap::new();
        for (id, channel) in std::mem::take(&mut self.asking) {
            asked.entry(channel).or_default().push(id);
        }
        for (channel, ids) in asked {
            self.describe(accounts, &channel, ids, step);
        }
        let waits: Vec<u64> = self
            .loads
            .iter()
            .filter(|(_, load)| load.wait.is_some())
            .map(|(number, _)| *number)
            .collect();
        for load in waits {
            self.fetch(accounts, load, now, step);
        }
    }

    pub(crate) fn offline(&mut self) {
        self.online = false;
    }

    fn wake_up(&mut self) {
        if self.paused {
            return;
        }
        for file in &mut self.files {
            if let Stage::Up(upload) = &mut file.stage {
                upload.go_on();
            }
        }
    }

    pub(crate) fn pause(&mut self) {
        (self.paused, self.rests) = (true, true);
        for file in &mut self.files {
            if let Stage::Up(upload) = &mut file.stage {
                upload.pause();
            }
        }
    }

    pub(crate) fn go_on(&mut self) {
        self.paused = false;
        self.wake_up();
    }

    /// Access to a channel has ended, or to all of them.
    pub(crate) fn leave(
        &mut self,
        accounts: &mut Accounts,
        channel: Option<&Id>,
        now: Clock,
        step: &mut Step,
    ) {
        let left = |own: &Id| channel.is_none_or(|channel| channel == own);
        self.held.retain(|held| !left(&held.message.channel));
        self.wishes.retain(|wish| !left(&wish.channel));
        self.drop_files(accounts, |file| left(&file.channel), now, step);
        self.asking.retain(|_, own| !left(own));
        let gone = self.known.iter();
        let gone = gone.filter(|(_, known)| known.channel.as_ref().is_none_or(left));
        let gone: BTreeSet<Id> = gone.map(|(id, _)| id.clone()).collect();
        self.known.retain(|id, _| !gone.contains(id));
        let loads = self.loads.iter();
        let ended = loads.filter(|(_, load)| channel.is_none() || gone.contains(&load.file));
        let ended: Vec<u64> = ended.map(|(number, _)| *number).collect();
        for load in ended {
            self.end(load, GONE.into(), step);
        }
        self.changed = true;
        step.says.push(Say::Added);
    }

    /// Whether anything is still on its way, in either direction. What waits for an answer of
    /// the person isn't.
    pub(crate) fn is_busy(&self) -> bool {
        let rests = |file: &File| {
            matches!(
                file.stage,
                Stage::There { .. } | Stage::Failed(_) | Stage::Asks
            )
        };
        let goes = |file: &File| !rests(file);
        let asks = |message: &Id| self.with(message).iter().any(|it| it.going == Going::Asks);
        let mut unsent = self.unsent();
        let waits = unsent.any(|unsent| unsent.failed.is_none() && !asks(&unsent.id));
        self.files.iter().any(goes) || waits || !self.loads.is_empty()
    }

    /// When to call [`Files::tick`], in ticks.
    pub(crate) fn wake(&self) -> Option<u64> {
        let uploads = self.files.iter().filter_map(|file| match &file.stage {
            Stage::Due(at) => Some(*at),
            Stage::Up(upload) => match upload.state() {
                State::Waiting(until) => Some(*until),
                _ => None,
            },
            _ => None,
        });
        let uploads = uploads.filter(|_| self.online && !self.paused);
        let loads = self.loads.values().filter_map(|load| load.wait);
        uploads.chain(loads).min()
    }

    pub(crate) fn tick(&mut self, accounts: &mut Accounts, now: Clock, step: &mut Step) {
        let due = self.loads.iter();
        let due = due.filter(|(_, load)| load.wait.is_some_and(|at| at <= now.ticks));
        let due: Vec<u64> = due.map(|(number, _)| *number).collect();
        for load in due {
            self.fetch(accounts, load, now, step);
        }
    }

    // Files of messages that are here.

    pub(crate) fn about(&self, file: &Id) -> About<'_> {
        match self.known.get(file) {
            Some(known) => About::Here(&known.about),
            None if self.gone.contains(file) => About::Gone,
            None => About::Unknown,
        }
    }

    pub(crate) fn describe(
        &mut self,
        accounts: &mut Accounts,
        channel: &Id,
        mut files: Vec<Id>,
        step: &mut Step,
    ) {
        files.retain(|id| {
            let known = self.known.get_mut(id);
            let is_known = known.is_some();
            if let Some(known) = known {
                known.channel.get_or_insert_with(|| channel.clone());
            }
            !is_known && !self.gone.contains(id) && !self.asking.contains_key(id)
        });
        for ids in files.chunks(MAX_IDS) {
            let ids = ids.to_vec();
            let own = ids.iter().map(|id| (id.clone(), channel.clone()));
            self.asking.extend(own);
            let question = Get { ids: ids.clone() };
            if let Some((ticket, dos)) = accounts.ask(self.account, &question) {
                self.asks.insert(ticket, Asked::About(ids));
                step.dos.extend(dos);
            }
        }
    }

    fn learn(&mut self, found: Vec<Attachment>, now: Clock) {
        for about in found {
            let before = self.known.get(&about.id);
            let channel = before.and_then(|known| known.channel.clone());
            let channel = channel.or_else(|| self.asking.get(&about.id).cloned());
            let known = Known {
                at: Some(now.ticks),
                channel,
                about,
            };
            self.known.insert(known.about.id.clone(), known);
        }
    }

    // Downloads.

    pub(crate) fn load(
        &mut self,
        accounts: &mut Accounts,
        file: &Id,
        variant: Variant,
        now: Clock,
        step: &mut Step,
    ) -> u64 {
        let number = self.number();
        let load = Load {
            file: file.clone(),
            variant,
            from: 0,
            tries: 0,
            renewed: false,
            wait: None,
        };
        self.loads.insert(number, load);
        self.fetch(accounts, number, now, step);
        number
    }

    pub(crate) fn stop(&mut self, load: u64) {
        self.loads.remove(&load);
    }

    fn end(&mut self, load: u64, why: String, step: &mut Step) {
        if let Some(ended) = self.loads.remove(&load) {
            step.parts.push(Part {
                load,
                from: ended.from,
                bytes: Err(why),
                is_last: true,
            });
        }
    }

    /// Asks for the next bytes, and before that for an address if there is none.
    pub(crate) fn fetch(
        &mut self,
        accounts: &mut Accounts,
        number: u64,
        now: Clock,
        step: &mut Step,
    ) {
        let Some(load) = self.loads.get_mut(&number) else {
            return;
        };
        load.wait = None;
        let known = self.known.get(&load.file);
        let known = known.filter(|known| known.at.is_some_and(|at| at + ADDRESS > now.ticks));
        let Some(Known { about, .. }) = known else {
            let question = Get {
                ids: vec![load.file.clone()],
            };
            if let Some((ticket, dos)) = accounts.ask(self.account, &question) {
                self.asks.insert(ticket, Asked::Address(number));
                step.dos.extend(dos);
            }
            return;
        };
        let (address, range) = match load.variant {
            Variant::Thumbnail => (about.thumbnail_url.clone(), None),
            Variant::Original => {
                let end = (load.from + PART).min(about.size);
                (Some(about.url.clone()), Some(load.from..end))
            }
        };
        if range.as_ref().is_some_and(Range::is_empty) {
            self.loads.remove(&number);
            step.parts.push(Part {
                load: number,
                from: 0,
                bytes: Ok(Bytes::default()),
                is_last: true,
            });
            return;
        }
        let Some(address) = address else {
            return self.end(number, NO_PREVIEW.into(), step);
        };
        match accounts.fetch(self.account, &address, range) {
            Some((ticket, dos)) => {
                self.asks.insert(ticket, Asked::Bytes(number));
                step.dos.extend(dos);
            }
            None => self.end(number, GONE.into(), step),
        }
    }

    /// Bytes have arrived, or not.
    pub(crate) fn fetched(
        &mut self,
        accounts: &mut Accounts,
        ticket: u64,
        found: &Result<Bytes, Failure>,
        now: Clock,
        step: &mut Step,
    ) {
        let Some(Asked::Bytes(number)) = self.asks.remove(&ticket) else {
            return;
        };
        let Some(load) = self.loads.get_mut(&number) else {
            return;
        };
        let bytes = match found {
            Ok(bytes) => bytes.clone(),
            Err(failure) => return self.stumbled(accounts, number, failure, now, step),
        };
        let length = bytes.0.len() as u64;
        let size = self.known.get(&load.file).map(|known| known.about.size);
        let (wanted, is_last) = match (load.variant, size) {
            (Variant::Original, Some(size)) => {
                let wanted = PART.min(size.saturating_sub(load.from));
                (wanted, load.from + wanted >= size)
            }
            _ => (length, true),
        };
        if length != wanted {
            return self.stumbled(accounts, number, &unavailable(), now, step);
        }
        let from = load.from;
        load.from += length;
        (load.tries, load.renewed) = (0, false);
        if is_last {
            self.loads.remove(&number);
        }
        step.parts.push(Part {
            load: number,
            from,
            bytes: Ok(bytes),
            is_last,
        });
    }

    fn stumbled(
        &mut self,
        accounts: &mut Accounts,
        number: u64,
        failure: &Failure,
        now: Clock,
        step: &mut Step,
    ) {
        let Some(load) = self.loads.get_mut(&number) else {
            return;
        };
        match Trouble::of(Some(failure)) {
            // The address has ended, or the session that it was made for.
            Trouble::Gone | Trouble::SignIn | Trouble::Epoch if !load.renewed => {
                load.renewed = true;
                if let Some(known) = self.known.get_mut(&load.file) {
                    known.at = None;
                }
                self.fetch(accounts, number, now, step);
            }
            Trouble::Later(said) if load.tries < TRIES => {
                load.tries += 1;
                load.wait = Some(again(load.tries, said, now.ticks));
            }
            Trouble::Gone => self.end(number, GONE.into(), step),
            _ => self.end(number, failure.message.clone(), step),
        }
    }
}

fn read<Q: Query>(text: &str) -> Option<Q::Output> {
    serde_json::from_str(text).ok()
}
