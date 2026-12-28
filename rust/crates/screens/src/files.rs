//! Files in messages, as words and shapes: those that are there, and those that somebody
//! adds. And what an app has to do for them, which are its [`Chore`]s.
//! `aulora-conversation` decides what is sent and loaded when.

use std::{
    collections::{BTreeMap, BTreeSet},
    hash::{DefaultHasher, Hash, Hasher},
};

use aulora_account::{Accounts, Bytes, Do, Now};
use aulora_api::{Id, attachments::Variant, chat::Message};
use aulora_client_files::pages::Column;
use aulora_conversation::{
    About, Added, Going as Way, Part, Picked, Read, Slot, Step, Talks, too_large,
};

pub use crate::words::{clean, size};
use crate::{
    Client,
    chat::{Hint, Room},
    view::{Action, Button, Shape, View},
};

const OF_PDF: &str = "This version can’t show a PDF from a message yet. Save it to open it.";
const OF_OTHERS: &str = "Save it to open it in another app.";

/// No side of a picture is longer than that. Whoever says so is wrong.
const LONGEST_SIDE: u32 = 100_000;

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
        };
        let file = match about {
            About::Unknown => return empty("Loading a file…"),
            About::Gone => return empty("This file isn’t here any more."),
            About::Here(file) => file,
        };
        let kind = Kind::of(file.mime.as_deref());
        let is_picture = kind == Kind::Picture;
        Self {
            kind: Some(kind),
            name: clean(file.name.as_deref().unwrap_or_default()),
            detail: format!("{}, {}", kind.word(), size(file.size)),
            shape: file.dimensions.as_deref().and_then(shape),
            blurhash: file.blurhash.clone().filter(|_| is_picture),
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

/// Reads `1280x720`. The uploader measured it, so it can be anything.
fn shape(text: &str) -> Option<(u32, u32)> {
    let (width, height) = text.split_once('x')?;
    let side = |text: &str| {
        let side = text.parse().ok()?;
        (1..=LONGEST_SIDE).contains(&side).then_some(side)
    };
    Some((side(width)?, side(height)?))
}

/// How large a picture is drawn in a row that is `width` wide, and at most `highest` high.
/// A small one isn't made larger, and a very long one keeps a side that a finger can hit.
pub fn fit((wide, high): (u32, u32), width: f32, highest: f32, least: f32) -> (f32, f32) {
    let (wide, high) = (wide as f32, high as f32);
    let scale = (width / wide).min(highest / high).min(1.);
    let side = |length: f32, most: f32| (length * scale).max(least).min(most);
    (side(wide, width), side(high, highest))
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

/// What is known of the files that apps are still fetching, by account and file.
pub(crate) type Fetching = BTreeMap<(u64, u64), Fetched>;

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
    fn why(self, largest: Option<u64>) -> String {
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
}

impl Going {
    fn new(added: &Added, fetched: Fetched) -> Self {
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
            Way::There => (added.size.map(size).unwrap_or_default(), None),
            Way::Failed(why) => (why.clone(), None),
        };
        let is_stuck = matches!(added.going, Way::Failed(_));
        Self {
            file: added.file,
            name: clean(&added.name),
            detail,
            done,
            is_stuck,
            can_retry: is_stuck && added.size.is_some(),
        }
    }

    /// What a screen reader says for it.
    pub fn spoken(&self) -> String {
        format!("{}, {}", self.name, self.detail)
    }
}

pub(crate) fn going(fetching: &Fetching, account: u64, added: &[Added]) -> Vec<Going> {
    let each = added.iter().map(|added| {
        let fetched = fetching.get(&(account, added.file)).copied();
        Going::new(added, fetched.unwrap_or_default())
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
    /// Someone signed out. Delete all copies of this account. It doesn't come if the server
    /// ended the session: the store stays then, with what still waits for its files.
    Clear { owner: String },
}

impl Client {
    /// What to do for files. Ask after every call that returns something to do.
    pub fn chores(&mut self) -> Vec<Chore> {
        std::mem::take(&mut self.rooms.chores)
    }

    /// Names the folder for the copies of this account, as its store is named.
    pub fn owner(&self, account: u64) -> Option<&str> {
        self.rooms.owner(account)
    }

    fn files(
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
        if matches!(slot, Slot::Edit(_)) {
            return (None, vec![]);
        }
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
        if self.has(account) {
            self.fetching.insert((account, file), fetched);
        }
    }

    /// The app has a copy, from which it can read whenever a [`Chore::Read`] comes.
    pub fn picked(&mut self, account: u64, file: u64, picked: Picked, now: Now) -> Vec<Do> {
        self.fetching.remove(&(account, file));
        self.files(account, now, |talks, accounts| {
            talks.picked(accounts, file, picked, now)
        })
    }

    pub fn lost(&mut self, account: u64, file: u64, lost: Lost, now: Now) -> Vec<Do> {
        self.fetching.remove(&(account, file));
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
        self.fetching.remove(&(account, file));
        self.files(account, now, |talks, accounts| {
            talks.remove(accounts, file, now)
        })
    }

    /// What a [`Chore::Read`] found. Nothing if it can't be read any more.
    pub fn read(&mut self, account: u64, read: &Read, bytes: Option<Bytes>, now: Now) -> Vec<Do> {
        self.files(account, now, |talks, accounts| {
            talks.read(accounts, read, bytes, now)
        })
    }

    /// Loads a file of a message, or the small picture of it. [`Chore::Part`] brings the
    /// bytes, under this number. There is none if the account is gone.
    pub fn load(
        &mut self,
        account: u64,
        file: &Id,
        variant: Variant,
        now: Now,
    ) -> (Option<u64>, Vec<Do>) {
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
        self.files(account, now, |talks, accounts| {
            talks.wrote(accounts, load, now)
        })
    }

    /// Nobody wants the rest any more.
    pub fn stop(&mut self, account: u64, load: u64) {
        self.rooms.stop(account, load);
    }

    /// Whether anything is still being sent or loaded.
    pub fn is_busy(&self) -> bool {
        self.rooms.is_busy()
    }

    /// The system is about to stop the app. [`Hint::Rested`] says that everything is written
    /// down.
    pub fn pause(&mut self, now: Now) -> Vec<Do> {
        let all = self.rooms.accounts();
        self.resting = all.iter().copied().collect();
        if all.is_empty() {
            self.hints.push(Hint::Rested);
        }
        let mut out = vec![];
        for account in all {
            out.extend(self.files(account, now, |talks, accounts| talks.pause(accounts, now)));
        }
        out
    }

    /// The system lets the app go on after all.
    pub fn go_on(&mut self, now: Now) -> Vec<Do> {
        self.resting.clear();
        let mut out = vec![];
        for account in self.rooms.accounts() {
            out.extend(self.files(account, now, |talks, accounts| talks.go_on(accounts, now)));
        }
        out
    }

    pub(crate) fn rested(&mut self, account: u64) {
        if self.resting.remove(&account) && self.resting.is_empty() {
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
            file: id.clone(),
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
        let more = match file.kind {
            None | Some(Kind::Picture) => None,
            Some(Kind::Pdf) => Some(OF_PDF),
            Some(_) => Some(OF_OTHERS),
        };
        let text = more.map(|more| format!("{}\n\n{more}", file.detail));
        let mut buttons = vec![];
        if file.kind.is_some() {
            let save = Action::SaveFile(account, id.clone());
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
                room: None,
                picture: (file.kind == Some(Kind::Picture)).then(|| (account, id.clone())),
            },
            status: notice,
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
    use aulora_api::{attachments::Attachment, files::Pages};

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
        assert_eq!(file.spoken(), "Lake.png, Picture, 2.4 MB");
        let photo = attachment("Lake.heic", "image/heic");
        let file = File::new(&id(), About::Here(&photo));
        assert_eq!(file.kind, Some(Kind::Picture));
        let program = attachment("Lake.png", "application/octet-stream");
        let file = File::new(&id(), About::Here(&program));
        assert_eq!((file.kind, file.blurhash), (Some(Kind::Other), None));
    }

    #[test]
    fn a_file_that_is_not_there_can_not_be_opened() {
        for known in [About::Unknown, About::Gone] {
            let file = File::new(&id(), known);
            assert_eq!(file.kind, None);
            assert_eq!(file.spoken(), file.name);
        }
    }

    #[test]
    fn only_a_shape_that_can_be_true_is_used() {
        assert_eq!(shape("3x2"), Some((3, 2)));
        for wrong in ["", "3", "0x5", "-1x5", "3x2x1", "999999999x1"] {
            assert_eq!(shape(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_picture_fits_and_a_finger_can_hit_it() {
        assert_eq!(fit((600, 300), 300., 400., 48.), (300., 150.));
        assert_eq!(fit((300, 800), 300., 400., 48.), (150., 400.));
        assert_eq!(fit((100, 100), 300., 400., 48.), (100., 100.));
        assert_eq!(fit((100_000, 1), 300., 400., 48.), (300., 48.));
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
        let going = |going| Going::new(&on_its_way(going, Some(2_000_000)), Fetched::default());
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
        assert_ne!(look(&[half]), look(&[there]));
    }

    #[test]
    fn a_file_can_be_prepared_before_its_size_is_known() {
        let preparing =
            |size, done| Going::new(&on_its_way(Way::Preparing, None), Fetched { size, done });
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
        assert!(!Going::new(&lost, Fetched::default()).can_retry);
    }

    #[test]
    fn a_page_that_can_not_be_read_says_so_in_its_place() {
        let pages = Pages {
            sizes: vec![(10., 10.), (0., 0.)],
            url: "/v2/files/content/t".into(),
        };
        let column = Column::new(id(), 1, pages, 0);
        let page = |at| Page::new(&column, at);
        assert_eq!(page(0).unwrap().label, "Page 1 of 2");
        assert_eq!(page(0).unwrap().problem, None);
        assert!(page(1).unwrap().problem.is_some());
        assert_eq!(page(2), None);
    }
}
