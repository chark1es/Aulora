//! Files in messages, as words and shapes: those that are there, and those that somebody
//! adds. And what an app has to do for them, which are its [`Chore`]s.
//! `aulora-conversation` decides what is sent and loaded when.

use std::{
    collections::{BTreeMap, BTreeSet},
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
};

use aulora_account::{Accounts, Bytes, Do, Now};
use aulora_api::{
    Id,
    attachments::{PART, Variant},
    chat::Message,
};
pub use aulora_client_clean::{REMOVE, SEND, WARNING};
pub use aulora_client_files::words::{clean, fit, size};
use aulora_client_files::{pages::Column, words::shape};
use aulora_conversation::{About, Added, Going as Way, Slot, Step, Talks, too_large};
pub use aulora_conversation::{Part, Picked};
use aulora_drive::Take;

use crate::{
    Client,
    chat::{Hint, Room},
    drive,
    pictures::What,
    playing::Stage,
    view::{Action, Button, Shape, View},
};

const OF_PDF: &str = "This version can’t show a PDF from a message yet. Save it to open it.";
const OF_OTHERS: &str = "Save it to open it in another app.";

/// What an app can do with a file, beyond saving it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// It can be shown. If the phone can't read it after all, it can still be saved.
    Picture,
    Pdf,
    Video,
    Sound,
    Other,
}

impl Kind {
    /// By what the server found in the bytes, and never by the name.
    fn of(mime: Option<&str>) -> Self {
        match mime.unwrap_or_default() {
            "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/avif"
            | "image/heic" | "image/heif" => Self::Picture,
            "application/pdf" => Self::Pdf,
            mime if mime.starts_with("video/") => Self::Video,
            mime if mime.starts_with("audio/") => Self::Sound,
            _ => Self::Other,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Self::Picture => "Picture",
            Self::Pdf => "PDF",
            Self::Video => "Video",
            Self::Sound => "Sound",
            Self::Other => "File",
        }
    }
}

/// One file of a message, as a row shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub id: Id,
    /// Nothing while there is nothing to open or save.
    pub kind: Option<Kind>,
    pub name: String,
    /// What it is, and how large.
    pub detail: String,
    /// Width and height of a picture, so that its row is as high before it is there.
    pub shape: Option<(u32, u32)>,
    /// Stands in for a picture until it is there.
    pub blurhash: Option<String>,
    /// What to load for a picture among the messages. Nothing if that would be too much.
    pub preview: Option<Variant>,
    /// For a film or a sound, which plays in its row. Only [`Client::said`] knows it.
    pub plays: Option<Stage>,
}

impl File {
    pub fn new(id: &Id, about: About<'_>) -> Self {
        let empty = |name: &str| Self {
            id: id.clone(),
            kind: None,
            name: name.into(),
            detail: String::new(),
            shape: None,
            blurhash: None,
            preview: None,
            plays: None,
        };
        let file = match about {
            About::Unknown => return empty("Loading a file…"),
            About::Gone => return empty("This file isn’t here any more."),
            About::Here(file) => file,
        };
        let kind = Kind::of(file.mime.as_deref());
        let is_picture = kind == Kind::Picture;
        let preview = if file.thumbnail_url.is_some() {
            Some(Variant::Thumbnail)
        } else {
            (file.size <= PART).then_some(Variant::Original)
        };
        Self {
            kind: Some(kind),
            name: clean(file.name.as_deref().unwrap_or_default()),
            detail: format!("{}, {}", kind.word(), size(file.size)),
            shape: file.dimensions.as_deref().and_then(shape),
            blurhash: file.blurhash.clone().filter(|_| is_picture),
            preview: preview.filter(|_| is_picture),
            ..empty("")
        }
    }

    /// What a screen reader says for it.
    pub fn spoken(&self) -> String {
        if self.detail.is_empty() {
            self.name.clone()
        } else {
            format!("{}, {}", self.name, self.detail)
        }
    }
}

/// How far an app is with a file that it fetches from another app or from a cloud, or makes
/// smaller.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fetched {
    /// In bytes, once it is known.
    pub size: Option<u64>,
    /// In hundredths, if whoever has it says so.
    pub done: Option<u8>,
}

/// What is known of files that the conversation still waits for, by account and file.
#[derive(Default)]
pub(crate) struct Coming {
    /// Those that apps are still fetching.
    pub fetched: BTreeMap<(u64, u64), Fetched>,
    /// Those that may say where they were taken, until someone has decided.
    pub asking: BTreeMap<(u64, u64), Picked>,
}

impl Coming {
    pub fn forget(&mut self, account: u64, file: u64) {
        self.fetched.remove(&(account, file));
        self.asking.remove(&(account, file));
    }

    /// Returns the copies that wait for an answer which nobody can give any more.
    #[must_use]
    pub fn retain(&mut self, is_there: impl Fn(u64) -> bool) -> Vec<((u64, u64), Picked)> {
        self.fetched.retain(|(account, _), _| is_there(*account));
        let gone = self
            .asking
            .extract_if(.., |(account, _), _| !is_there(*account));
        gone.collect()
    }
}

/// Why an app couldn't get a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lost {
    /// The phone can't read it, or not any more.
    Unreadable,
    /// It is somewhere else, and there was no way to fetch it. Another try can work.
    Unreachable,
    /// There is no room for a copy.
    Full,
    /// It is larger than what the server takes, or a stream without an end.
    TooLarge,
}

impl Lost {
    /// `largest` is what the server takes, if that is known.
    pub(crate) fn why(self, largest: Option<u64>) -> String {
        let why = match self {
            Self::Unreadable => "This phone can’t read the file.",
            Self::Unreachable => "It couldn’t be loaded. Check your connection, then add it again.",
            Self::Full => "This phone has no room for it.",
            Self::TooLarge => match largest {
                Some(largest) => return too_large(largest),
                None => "This file is too large.",
            },
        };
        why.into()
    }
}

/// A file on its way into a message, above the field or in a message that waits for it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Going {
    /// For [`Client::take_out`] and [`Client::try_again`].
    pub file: u64,
    pub name: String,
    pub detail: String,
    /// In hundredths, while it is under way.
    pub done: Option<u8>,
    /// It doesn't get there without this person.
    pub is_stuck: bool,
    /// Another try can help. Otherwise it has to be chosen again, or taken out.
    pub can_retry: bool,
    /// Nothing of it leaves before someone has answered this, with [`SEND`] for
    /// [`Client::send_anyway`], or [`REMOVE`] for [`Client::take_out`].
    pub question: Option<&'static str>,
}

impl Going {
    fn new(added: &Added, fetched: Fetched, asks: Option<&Picked>) -> Self {
        // It is only complete when the app or the server says so.
        let share = |done: u64, all: u64| {
            let share = u128::from(done) * 100 / u128::from(all.max(1));
            share.min(99) as u8
        };
        let (detail, done) = match &added.going {
            Way::Preparing => {
                let done = fetched.done.map(|done| done.min(99));
                let words = match (done, fetched.size.map(size)) {
                    (Some(done), Some(all)) => format!("Preparing, {done}% of {all}"),
                    (Some(done), None) => format!("Preparing, {done}%"),
                    (None, Some(all)) => format!("Preparing, {all}"),
                    (None, None) => "Preparing".into(),
                };
                (words, done)
            }
            Way::Sending { done, all, waits } => {
                let share = share(*done, *all);
                let word = if *waits { "Waiting" } else { "Sending" };
                (format!("{word}, {share}% of {}", size(*all)), Some(share))
            }
            Way::There | Way::Asks => (added.size.map(size).unwrap_or_default(), None),
            Way::Failed(why) => (why.clone(), None),
        };
        let asks = asks.filter(|_| added.going == Way::Preparing);
        let (detail, done) = match asks {
            Some(picked) => (size(picked.size), None),
            None => (detail, done),
        };
        let is_stuck = matches!(added.going, Way::Failed(_));
        Self {
            file: added.file,
            name: clean(&added.name),
            detail,
            done,
            is_stuck,
            can_retry: is_stuck && added.size.is_some(),
            // The phone keeps the question itself. The shared state can have it too.
            question: (asks.is_some() || added.going == Way::Asks).then_some(WARNING),
        }
    }

    /// What a screen reader says for it.
    pub fn spoken(&self) -> String {
        match self.question {
            Some(question) => format!("{}, {}. {question}", self.name, self.detail),
            None => format!("{}, {}", self.name, self.detail),
        }
    }
}

pub(crate) fn going(coming: &Coming, account: u64, added: &[Added]) -> Vec<Going> {
    let each = added.iter().map(|added| {
        let number = (account, added.file);
        let fetched = coming.fetched.get(&number).copied();
        Going::new(
            added,
            fetched.unwrap_or_default(),
            coming.asking.get(&number),
        )
    });
    each.collect()
}

/// Another number whenever these look different.
pub(crate) fn look(going: &[Going]) -> u64 {
    let mut hasher = DefaultHasher::new();
    going.hash(&mut hasher);
    hasher.finish()
}

/// Another number whenever more is known about the files of a message.
pub(crate) fn seen(talks: &Talks, message: &Message) -> u64 {
    let each = message.attachments.iter().map(|id| match talks.file(id) {
        About::Unknown => 0_u64,
        About::Here(_) => 1,
        About::Gone => 1 << 8,
    });
    each.sum()
}

/// A part of a file that the app has to read from its copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Read {
    pub source: String,
    /// The file itself, or the small picture of it.
    pub variant: Variant,
    pub bytes: Range<u64>,
    whose: Whose,
}

/// Who asked for it, and gets it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Whose {
    Message(aulora_conversation::Read),
    Card(aulora_boards::Read),
}

impl From<aulora_conversation::Read> for Read {
    fn from(read: aulora_conversation::Read) -> Self {
        Self {
            source: read.source.clone(),
            variant: read.variant,
            bytes: read.bytes.clone(),
            whose: Whose::Message(read),
        }
    }
}

impl From<aulora_boards::Read> for Read {
    fn from(read: aulora_boards::Read) -> Self {
        Self {
            source: read.source.clone(),
            variant: read.variant,
            bytes: read.bytes.clone(),
            whose: Whose::Card(read),
        }
    }
}

/// What an app has to do for files, away from the main thread and in this order. `owner`
/// names the account's folder for the copies of picked files. They aren't in its store.
#[derive(Debug, PartialEq)]
pub enum Chore {
    /// Read these bytes of a copy, and hand them to [`Client::read`].
    Read {
        account: u64,
        owner: String,
        read: Read,
    },
    /// Bytes for [`Client::load`]. Show or write them, and then call [`Client::wrote`]. None
    /// follow if the account is gone.
    Part { account: u64, part: Part },
    /// Nobody needs this copy any more.
    Free { owner: String, source: String },
    /// Once after a start: delete every other copy of this account, but none that this run
    /// has made. If its store can't be opened, nobody knows what is needed, and this doesn't
    /// come.
    KeepOnly {
        owner: String,
        sources: BTreeSet<String>,
    },
    /// The same for the copies of files that go to Drive.
    Copy { owner: String, what: drive::Copying },
    /// What someone has said about a loaded file that waits for them.
    Hand { account: u64, load: u64, take: Take },
    /// Someone signed out. Delete all copies of this account. It doesn't come if the server
    /// ended the session: the store stays then, with what still waits for its files.
    Clear { owner: String },
    /// Keep the parts that come under this load for a player. `size` is that of the whole file.
    Fetch {
        account: u64,
        load: u64,
        owner: String,
        size: u64,
    },
    /// Nobody waits for the rest of it any more.
    Drop { account: u64, load: u64 },
}

impl Client {
    /// What to do for files. Ask after every call that returns something to do.
    pub fn chores(&mut self) -> Vec<Chore> {
        let rooms = &mut self.rooms;
        // A copy that someone was asked about, and that no message has any more. The
        // conversation doesn't know of it yet.
        self.coming.asking.retain(|(account, file), picked| {
            let is_wanted = rooms.talks(*account).is_some_and(|talks| talks.has(*file));
            if !is_wanted && let Some(owner) = rooms.past_owner(*account).map(str::to_owned) {
                let source = std::mem::take(&mut picked.source);
                rooms.chores.push(Chore::Free { owner, source });
            }
            is_wanted
        });
        std::mem::take(&mut self.rooms.chores)
    }

    /// Nobody needs this copy any more, which was made for the file with this number. Its account
    /// can be gone.
    pub(crate) fn free_copy(&mut self, account: u64, file: u64, source: String) {
        let Some(owner) = self.rooms.past_owner(account).map(str::to_owned) else {
            return;
        };
        self.rooms.chores.push(if drive::is_file(file) {
            let what = drive::Copying::Free(source);
            Chore::Copy { owner, what }
        } else {
            Chore::Free { owner, source }
        });
    }

    /// Names the folder for the copies of this account, as its store is named.
    pub fn owner(&self, account: u64) -> Option<&str> {
        self.rooms.owner(account)
    }

    pub(crate) fn files(
        &mut self,
        account: u64,
        now: Now,
        change: impl FnOnce(&mut Talks, &mut Accounts) -> Step,
    ) -> Vec<Do> {
        let accounts = &mut self.accounts;
        let change = |talks: &mut Talks| change(talks, accounts);
        let mut out = self.rooms.act(account, now, change);
        self.settled(&mut out, now);
        out
    }

    /// The largest file that this account's server takes, for
    /// [`Helper::take`](crate::chores::Helper::take). Look again for each file, because an
    /// owner can change it. Nothing until the server has said so.
    pub fn largest(&self, account: u64) -> Option<u64> {
        self.rooms.talks(account)?.largest()
    }

    /// Someone begins to choose a file. Asks for the largest size meanwhile.
    pub fn choosing(&mut self, account: u64, now: Now) -> Vec<Do> {
        self.files(account, now, |talks, accounts| {
            talks.ask_largest(accounts, now)
        })
    }

    /// Someone chose a file for the message that they write here. It shows at once. Then the
    /// app makes a copy, and calls [`Client::picked`] or [`Client::lost`] with this number.
    /// There is none if the message is full, which is said.
    pub fn attach(&mut self, room: &Room, name: String, now: Now) -> (Option<u64>, Vec<Do>) {
        let slot = self.slot(room);
        if matches!(slot, Slot::Edit(_)) || self.is_leaving(room.account) {
            return (None, vec![]);
        }
        self.sending.remove(room);
        let mut file = None;
        let out = self.files(room.account, now, |talks, accounts| {
            let (added, step) = talks.add(accounts, &room.channel, &slot, name, now);
            file = added;
            step
        });
        (file, out)
    }

    /// How far the app is with a file. There is nothing to do about it but to draw.
    pub fn fetching(&mut self, account: u64, file: u64, fetched: Fetched) {
        if drive::is_file(file) {
            return self.fetching_for_drive(account, file, fetched);
        }
        if Self::is_for_card(file) {
            return;
        }
        if self.has(account) {
            self.coming.fetched.insert((account, file), fetched);
        }
    }

    /// The app has a copy, from which it can read whenever a [`Chore::Read`] comes.
    pub fn picked(&mut self, account: u64, file: u64, picked: Picked, now: Now) -> Vec<Do> {
        if !self.has(account) {
            // Its session ended while the app was still making the copy.
            self.free_copy(account, file, picked.source);
            return vec![];
        }
        if drive::is_file(file) {
            return self.picked_for_drive(account, file, picked, now);
        }
        if Self::is_for_card(file) {
            let mut out = self.picked_for_card(account, file, picked, now);
            self.settled(&mut out, now);
            return out;
        }
        self.coming.forget(account, file);
        self.files(account, now, |talks, accounts| {
            talks.picked(accounts, file, picked, now)
        })
    }

    /// The app has a copy of a photo or a film that may say where it was taken, and that couldn't
    /// be taken out. [`Going::question`] asks what to do. Until then it stays on the phone, and
    /// goes if the app ends.
    pub fn ask_about(&mut self, account: u64, file: u64, picked: Picked) {
        if !self.has(account) {
            return self.free_copy(account, file, picked.source);
        }
        self.coming.fetched.remove(&(account, file));
        let name = clean(&picked.name);
        let is_wanted = if Self::is_for_card(file) {
            self.ask_about_for_card(account, file, picked)
        } else {
            // If nobody wants it any more, its copy goes with the next chores.
            self.coming.asking.insert((account, file), picked);
            let talks = self.rooms.talks(account);
            talks.is_some_and(|talks| talks.has(file))
        };
        if is_wanted {
            self.hints.push(Hint::Say(format!("{name}. {WARNING}")));
        }
    }

    /// Someone sends the file all the same.
    pub fn send_anyway(&mut self, account: u64, file: u64, now: Now) -> Vec<Do> {
        let room = self.waits_with(account, file);
        let mut out = match self.coming.asking.remove(&(account, file)) {
            Some(picked) => self.picked(account, file, picked, now),
            None => self.files(account, now, |talks, accounts| {
                talks.send_anyway(accounts, file, now)
            }),
        };
        out.extend(self.send_answered(room, now));
        out
    }

    /// The first file in the field of a room that someone has to decide about.
    pub(crate) fn question(&self, room: &Room) -> Option<u64> {
        let added = self.rooms.talks(room.account)?;
        let added = added.added(&room.channel, &self.slot(room));
        let asks = |added: &Added| {
            let number = (room.account, added.file);
            added.going == Way::Asks || self.coming.asking.contains_key(&number)
        };
        added.into_iter().find(asks).map(|added| added.file)
    }

    /// The room where someone wanted to send before they had answered about this file.
    fn waits_with(&self, account: u64, file: u64) -> Option<Room> {
        let talks = self.rooms.talks(account)?;
        let has_it = |room: &&Room| {
            let added = talks.added(&room.channel, &room.slot());
            room.account == account && added.iter().any(|own| own.file == file)
        };
        self.sending.keys().find(has_it).cloned()
    }

    /// Goes on with what someone wanted to send there, once they have answered everything. What is
    /// another message by now waits until they send that.
    fn send_answered(&mut self, room: Option<Room>, now: Now) -> Vec<Do> {
        let Some(room) = room else {
            return vec![];
        };
        // They may have begun to change a message meanwhile, and that one asks nothing.
        let is_same = match (self.sending.get(&room), self.wanted_now(&room, now)) {
            (Some(then), Some(current)) => then.is_still(&current),
            _ => false,
        };
        if is_same && self.question(&room).is_some() {
            return vec![];
        }
        self.sending.remove(&room);
        // Nothing can be left of it, without the file.
        if is_same && self.can_send(&room) {
            self.send(&room, now)
        } else {
            vec![]
        }
    }

    pub fn lost(&mut self, account: u64, file: u64, lost: Lost, now: Now) -> Vec<Do> {
        if drive::is_file(file) {
            return self.lost_for_drive(account, file, lost, now);
        }
        if Self::is_for_card(file) {
            let talks = self.rooms.talks(account);
            let why = lost.why(talks.and_then(Talks::largest));
            self.lost_for_card(account, file, why);
            return vec![];
        }
        self.coming.forget(account, file);
        self.files(account, now, |talks, accounts| {
            let why = lost.why(talks.largest());
            talks.lost(accounts, file, why, now)
        })
    }

    /// If [`Going::can_retry`].
    pub fn try_again(&mut self, account: u64, file: u64, now: Now) -> Vec<Do> {
        self.files(account, now, |talks, accounts| {
            talks.send_again(accounts, file, now)
        })
    }

    /// Someone doesn't want this file in the message, whatever its state is.
    pub fn take_out(&mut self, account: u64, file: u64, now: Now) -> Vec<Do> {
        let room = self.waits_with(account, file);
        self.coming.fetched.remove(&(account, file));
        let mut out = self.files(account, now, |talks, accounts| {
            talks.remove(accounts, file, now)
        });
        out.extend(self.send_answered(room, now));
        out
    }

    /// What a [`Chore::Read`] found. Nothing if it can't be read any more.
    pub fn read(&mut self, account: u64, read: &Read, bytes: Option<Bytes>, now: Now) -> Vec<Do> {
        match &read.whose {
            Whose::Message(read) => self.files(account, now, |talks, accounts| {
                talks.read(accounts, read, bytes, now)
            }),
            Whose::Card(read) => {
                let mut out = self.read_for_card(account, read.clone(), bytes, now);
                self.settled(&mut out, now);
                out
            }
        }
    }

    /// Loads something. [`Chore::Part`] brings the bytes, under this number. There is none if
    /// the account is gone. `side` is the longest side of a picture on the screen, in pixels.
    /// Only a page of a PDF needs it.
    pub fn load(
        &mut self,
        account: u64,
        what: &What,
        side: u32,
        now: Now,
    ) -> (Option<u64>, Vec<Do>) {
        let What::Message(file, variant) = what else {
            return self.load_of_drive(account, what, side, now);
        };
        let variant = *variant;
        let mut load = None;
        let out = self.files(account, now, |talks, accounts| {
            let (number, step) = talks.load(accounts, file, variant, now);
            load = Some(number);
            step
        });
        (load, out)
    }

    /// The app is done with the last part, so the next one can come.
    pub fn wrote(&mut self, account: u64, load: u64, now: Now) -> Vec<Do> {
        if drive::is_load(load) {
            return self.wrote_of_drive(account, load, now);
        }
        self.files(account, now, |talks, accounts| {
            talks.wrote(accounts, load, now)
        })
    }

    /// Nobody wants the rest any more.
    pub fn stop(&mut self, account: u64, load: u64, now: Now) -> Vec<Do> {
        if drive::is_load(load) {
            return self.stop_of_drive(account, load, now);
        }
        self.rooms.stop(account, load);
        vec![]
    }

    /// The app has put this file where other apps find it, and `text` says where. If it is one
    /// that this app doesn't show, its screen offers to open it in another one from now on, until
    /// something else is saved. [`Hint::OpenSaved`] asks for that.
    pub fn saved(&mut self, account: u64, what: &What, text: &str) {
        self.saved = match what {
            What::Message(file, Variant::Original) => Some((account, file.clone())),
            _ => None,
        };
        self.tell(text);
    }

    /// Says on whatever is open what became of saving a file, which only the app knows.
    pub fn inform(&mut self, text: &str) {
        self.tell(text);
    }

    /// Whether anything is still being sent or loaded.
    pub fn is_busy(&self) -> bool {
        self.rooms.is_busy() || self.sections.is_busy()
    }

    /// The system is about to stop the app, so no part of a file begins to leave any more.
    /// [`Hint::Rested`] says that everything is written down. What someone wrote is already
    /// written down when they leave the app, see [`Client::shown`].
    pub fn pause(&mut self, now: Now) -> Vec<Do> {
        let all = self.rooms.accounts();
        self.resting = all.iter().copied().collect();
        let mut out = vec![];
        for account in all {
            out.extend(self.files(account, now, |talks, accounts| talks.pause(accounts, now)));
        }
        let outcome = self.sections.pause(&mut self.accounts, now);
        out.extend(self.take(outcome));
        // Only now everybody has begun to write something down.
        self.pauses = true;
        self.check_rest();
        out
    }

    /// The system lets the app go on after all.
    pub fn go_on(&mut self, now: Now) -> Vec<Do> {
        self.resting.clear();
        self.pauses = false;
        let mut out = vec![];
        for account in self.rooms.accounts() {
            out.extend(self.files(account, now, |talks, accounts| talks.go_on(accounts, now)));
        }
        let outcome = self.sections.go_on(&mut self.accounts, now);
        out.extend(self.take(outcome));
        out
    }

    pub(crate) fn rested(&mut self, account: u64) {
        self.resting.remove(&account);
        self.check_rest();
    }

    /// Says once that everything is written down, after [`Client::pause`].
    pub(crate) fn check_rest(&mut self) {
        let rests = self.resting.is_empty() && !self.sections.is_resting();
        if rests && std::mem::take(&mut self.pauses) {
            self.hints.push(Hint::Rested);
        }
    }

    /// The hint for a button that saves this file.
    pub(crate) fn saving(&self, account: u64, id: &Id) -> Option<Hint> {
        let About::Here(about) = self.rooms.talks(account)?.file(id) else {
            return None;
        };
        Some(Hint::Save {
            account,
            file: What::message(id),
            name: clean(about.name.as_deref().unwrap_or_default()),
            mime: about.mime.clone(),
            size: about.size,
        })
    }

    /// One file of a message on a screen of its own.
    pub(crate) fn file(&self, account: u64, id: &Id, notice: Option<String>) -> View {
        let talks = self.rooms.talks(account);
        let about = talks.map_or(About::Gone, |talks| talks.file(id));
        let file = File::new(id, about);
        let plays = matches!(file.kind, Some(Kind::Video | Kind::Sound));
        // Never by its name: a program can have any. Whoever wants such a file finds it where
        // it was saved.
        let is_known = matches!(file.kind, Some(Kind::Pdf | Kind::Video | Kind::Sound));
        let saved = self.saved.as_ref();
        let opens = is_known && saved.is_some_and(|(own, one)| (*own, one) == (account, id));
        let more = match file.kind {
            None | Some(Kind::Picture | Kind::Video | Kind::Sound) => None,
            Some(_) if opens => None,
            Some(Kind::Pdf) => Some(OF_PDF),
            Some(_) => Some(OF_OTHERS),
        };
        let text = more.map(|more| format!("{}\n\n{more}", file.detail));
        let mut buttons = vec![];
        let mut status = None;
        let stage = self.how_it_plays(account, id, file.kind);
        let is_there = stage == Some(Stage::There);
        if let Some(stage) = &stage {
            status = stage.words().map(str::to_owned);
            let press = stage.press(account, &What::message(id));
            buttons.extend(press.map(|(does, label)| match stage {
                Stage::Idle => Button::main(does, label),
                _ => Button::other(does, label),
            }));
        }
        let save = Action::SaveFile(account, id.clone());
        let open = Action::OpenSaved(account, id.clone());
        match (opens, plays) {
            (true, true) => buttons.push(Button::other(open, "Open")),
            (true, false) => buttons.push(Button::main(open, "Open")),
            _ => {}
        }
        if opens {
            buttons.push(Button::other(save, "Save again"));
        } else if plays {
            buttons.push(Button::other(save, "Save"));
        } else if file.kind.is_some() {
            buttons.push(Button::main(save, "Save"));
        }
        View {
            shape: Shape {
                title: file.name,
                text: text.or(Some(file.detail).filter(|detail| !detail.is_empty())),
                fields: vec![],
                buttons,
                goes_back: true,
                is_list: false,
                spot: None,
                picture: (file.kind == Some(Kind::Picture)).then(|| (account, What::message(id))),
                plays: is_there.then(|| (account, What::message(id))),
                ..Shape::default()
            },
            status: notice.or(status),
            busy: false,
            rows: vec![],
        }
    }
}

/// One page of a PDF that the server draws, as a row of a list. It is the same for a file
/// of the Files area and for one in a message: [`Column`] knows whose pages they are, how
/// high each is, and where its picture comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    /// For a screen reader, and beside the list while it moves.
    pub label: String,
    /// It stands where the picture would be.
    pub problem: Option<&'static str>,
}

impl Page {
    /// `at` counts from zero.
    pub fn new(column: &Column, at: usize) -> Option<Self> {
        let count = column.len();
        (at < count).then(|| Self {
            label: format!("Page {} of {count}", at + 1),
            problem: (!column.readable(at)).then_some("This page can’t be shown."),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::{
        attachments::Attachment,
        files::{PageSource, Pages},
    };

    fn id() -> Id {
        Id::new("a1").unwrap()
    }

    fn attachment(name: &str, mime: &str) -> Attachment {
        Attachment {
            id: id(),
            uploader: Id::new("u1").unwrap(),
            size: 2_400_000,
            name: Some(name.into()),
            mime: Some(mime.into()),
            dimensions: Some("1280x720".into()),
            blurhash: Some("hash".into()),
            created_at: 0,
            url: String::new(),
            thumbnail_url: None,
        }
    }

    #[test]
    fn a_file_says_what_it_is_by_its_bytes_and_not_by_its_name() {
        let picture = attachment("Lake.png", "image/png");
        let file = File::new(&id(), About::Here(&picture));
        assert_eq!(file.kind, Some(Kind::Picture));
        assert_eq!(file.shape, Some((1280, 720)));
        assert_eq!(file.preview, Some(Variant::Original));
        let mut large = picture.clone();
        large.size = PART + 1;
        assert_eq!(File::new(&id(), About::Here(&large)).preview, None);
        large.thumbnail_url = Some("/v2/attachments/content/t".into());
        let file_of_large = File::new(&id(), About::Here(&large));
        assert_eq!(file_of_large.preview, Some(Variant::Thumbnail));
        assert_eq!(file.spoken(), "Lake.png, Picture, 2.4 MB");
        let photo = attachment("Lake.heic", "image/heic");
        let file = File::new(&id(), About::Here(&photo));
        assert_eq!(file.kind, Some(Kind::Picture));
        let program = attachment("Lake.png", "application/octet-stream");
        let file = File::new(&id(), About::Here(&program));
        assert_eq!((file.kind, file.blurhash), (Some(Kind::Other), None));
        assert_eq!(file.preview, None);
    }

    #[test]
    fn a_file_that_is_not_there_can_not_be_opened() {
        for known in [About::Unknown, About::Gone] {
            let file = File::new(&id(), known);
            assert_eq!(file.kind, None);
            assert_eq!(file.spoken(), file.name);
        }
    }

    fn on_its_way(going: Way, size: Option<u64>) -> Added {
        Added {
            file: 1,
            name: "a.pdf".into(),
            size,
            going,
        }
    }

    #[test]
    fn a_file_on_its_way_is_complete_only_when_the_server_says_so() {
        let going = |going| {
            let added = on_its_way(going, Some(2_000_000));
            Going::new(&added, Fetched::default(), None)
        };
        let sending = |done, waits| {
            let all = 2_000_000;
            going(Way::Sending { done, all, waits })
        };
        let half = sending(1_000_000, false);
        assert_eq!(half.spoken(), "a.pdf, Sending, 50% of 2 MB");
        assert_eq!(sending(0, true).detail, "Waiting, 0% of 2 MB");
        assert_eq!(sending(2_000_000, false).done, Some(99));
        let there = going(Way::There);
        assert_eq!((there.done, there.detail.as_str()), (None, "2 MB"));
        let failed = going(Way::Failed("The server is full.".into()));
        assert_eq!(failed.detail, "The server is full.");
        assert!(failed.is_stuck && failed.can_retry);
        // Nothing of it leaves before an answer, and it isn't stuck.
        let asks = going(Way::Asks);
        assert_eq!((asks.question, asks.done), (Some(WARNING), None));
        assert_eq!(asks.spoken(), format!("a.pdf, 2 MB. {WARNING}"));
        assert!(!asks.is_stuck && there.question.is_none());
        assert_ne!(look(&[half]), look(&[there]));
    }

    #[test]
    fn a_file_can_be_prepared_before_its_size_is_known() {
        let preparing = |size, done| {
            let added = on_its_way(Way::Preparing, None);
            Going::new(&added, Fetched { size, done }, None)
        };
        let early = preparing(None, None);
        assert_eq!(early.spoken(), "a.pdf, Preparing");
        assert!(!early.is_stuck);
        assert_eq!(preparing(Some(2000), None).detail, "Preparing, 2 kB");
        assert_eq!(preparing(None, Some(40)).detail, "Preparing, 40%");
        // It still has to be sent after that, so it is never complete here.
        let fetched = preparing(Some(2000), Some(100));
        assert_eq!(fetched.detail, "Preparing, 99% of 2 kB");
        assert_eq!(fetched.done, Some(99));
        // Nobody has it, so it can only be chosen again.
        let lost = on_its_way(Way::Failed(Lost::Unreadable.why(None)), None);
        assert!(!Going::new(&lost, Fetched::default(), None).can_retry);
    }

    #[test]
    fn a_page_that_can_not_be_read_says_so_in_its_place() {
        let pages = Pages {
            sizes: vec![(10., 10.), (0., 0.)],
            url: "/v2/files/content/t".into(),
        };
        let of = PageSource::File {
            file: id(),
            revision: 1,
        };
        let column = Column::new(of, pages, 0);
        let page = |at| Page::new(&column, at);
        assert_eq!(page(0).unwrap().label, "Page 1 of 2");
        assert_eq!(page(0).unwrap().problem, None);
        assert!(page(1).unwrap().problem.is_some());
        assert_eq!(page(2), None);
    }
}
