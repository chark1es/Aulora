//! Which pictures of messages are in memory, which are on their way, and which go when there
//! are too many. What a picture is, only the app knows.

use std::{collections::BTreeMap, rc::Rc};

use aulora_api::{Id, attachments::Variant};

/// What all of them may take, in bytes. A screen shows a few, and the way back is short.
const MOST: usize = 48 * 1024 * 1024;
/// How many are loaded at once.
const AT_ONCE: usize = 4;

/// Something that an app loads, with [`Client::load`](crate::Client::load).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum What {
    /// A file of a message, or the small picture of it.
    Message(Id, Variant),
    /// This version of a file in Drive.
    Drive(Id, i64),
    /// A page of such a PDF, from zero, which the server draws.
    Page(Id, i64, u32),
}

impl What {
    /// A file of a message as it is.
    pub fn message(file: &Id) -> Self {
        Self::Message(file.clone(), Variant::Original)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    pub account: u64,
    pub what: What,
    /// The longest side that it needs, in pixels.
    pub side: i32,
}

enum State<T> {
    Wanted,
    /// Under this number of the client.
    Loading(u64),
    There {
        picture: Rc<T>,
        bytes: usize,
        used: u64,
    },
    Failed,
}

pub struct Pictures<T> {
    all: BTreeMap<Key, State<T>>,
    /// Goes on with every use.
    clock: u64,
}

impl<T> Default for Pictures<T> {
    fn default() -> Self {
        Self {
            all: BTreeMap::new(),
            clock: 0,
        }
    }
}

impl<T> Pictures<T> {
    /// The picture, if it is there. Otherwise it is wanted from now on.
    pub fn get(&mut self, key: &Key) -> Option<Rc<T>> {
        self.clock += 1;
        match self.all.get_mut(key) {
            Some(State::There { picture, used, .. }) => {
                *used = self.clock;
                Some(picture.clone())
            }
            Some(_) => None,
            None => {
                self.all.insert(key.clone(), State::Wanted);
                None
            }
        }
    }

    pub fn has_failed(&self, key: &Key) -> bool {
        matches!(self.all.get(key), Some(State::Failed))
    }

    /// What to load now. Say what came of each with [`Pictures::begun`].
    pub fn wanted(&self) -> Vec<Key> {
        let states = self.all.values();
        let loading = states.filter(|state| matches!(state, State::Loading(_)));
        let room = AT_ONCE.saturating_sub(loading.count());
        let wanted = self.all.iter();
        let wanted = wanted.filter(|(_, state)| matches!(state, State::Wanted));
        wanted.take(room).map(|(key, _)| key.clone()).collect()
    }

    /// Without a number there is nobody to load it.
    pub fn begun(&mut self, key: &Key, load: Option<u64>) {
        if let Some(state) = self.all.get_mut(key) {
            *state = load.map_or(State::Failed, State::Loading);
        }
    }

    /// It is there, with its size in bytes, or it can't be shown.
    pub fn done(&mut self, account: u64, load: u64, found: Option<(T, usize)>) {
        self.clock += 1;
        let used = self.clock;
        let mut all = self.all.iter_mut();
        let own = all.find(|(key, state)| {
            key.account == account && matches!(state, State::Loading(own) if *own == load)
        });
        // Its account can be gone.
        let Some((_, state)) = own else { return };
        *state = match found {
            Some((picture, bytes)) => State::There {
                picture: Rc::new(picture),
                bytes,
                used,
            },
            None => State::Failed,
        };
        self.make_room(used);
    }

    /// Those that nobody has used for longest go first, and never the one from `now`.
    fn make_room(&mut self, now: u64) {
        let mut there: Vec<(u64, usize, Key)> = Vec::new();
        for (key, state) in &self.all {
            if let State::There { bytes, used, .. } = state {
                there.push((*used, *bytes, key.clone()));
            }
        }
        let mut total: usize = there.iter().map(|(_, bytes, _)| bytes).sum();
        there.sort_unstable();
        for (used, bytes, key) in there {
            if total <= MOST || used == now {
                return;
            }
            total -= bytes;
            self.all.remove(&key);
        }
    }

    /// There is a network again, so what failed can work now.
    pub fn try_again(&mut self) {
        self.all.retain(|_, state| !matches!(state, State::Failed));
    }

    /// Nothing of an account stays that isn't here any more.
    pub fn retain(&mut self, is_here: impl Fn(u64) -> bool) {
        self.all.retain(|key, _| is_here(key.account));
    }
}

/// What a picture is read for. How much of it a phone lets into its memory depends on that,
/// because anyone can send a small file that says that it has very many pixels. An app reads one
/// at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    /// One that came from someone, in a row or a list. Nobody asked for it.
    Preview,
    /// The same, and someone opened it.
    Whole,
    /// One that the person takes or chooses.
    Own,
}

impl Reading {
    /// `is_jpeg` tells one that is made smaller while it is read. Of the others, a phone has every
    /// pixel in memory at once, with four bytes for each.
    pub fn allows(self, (width, height): (u32, u32), is_jpeg: bool) -> bool {
        let most = match self {
            // The camera of a phone makes twelve million, and some make fifty.
            Self::Preview if is_jpeg => 50_000_000,
            Self::Preview => 16_000_000,
            Self::Whole if is_jpeg => 110_000_000,
            Self::Whole => 64_000_000,
            // The largest cameras make two hundred million.
            Self::Own => 256_000_000,
        };
        (1..=most).contains(&(u64::from(width) * u64::from(height)))
    }
}

/// The size to draw a picture in whose sides aren't to be longer than `side`. Nothing if it
/// is small enough.
pub fn shrink((width, height): (i32, i32), side: i32) -> Option<(i32, i32)> {
    let longest = width.max(height);
    if side < 1 || longest <= side {
        return None;
    }
    let scaled = |length: i32| {
        let scaled = i64::from(length) * i64::from(side) / i64::from(longest);
        i32::try_from(scaled).unwrap_or(side).max(1)
    };
    Some((scaled(width), scaled(height)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_file_with_very_many_pixels_is_not_read() {
        let of_a_phone = (4_032, 3_024);
        for reading in [Reading::Preview, Reading::Whole, Reading::Own] {
            for is_jpeg in [false, true] {
                assert!(reading.allows(of_a_phone, is_jpeg), "{reading:?}");
                assert!(reading.allows((1, 1), is_jpeg));
                assert!(!reading.allows((0, 640), is_jpeg));
                assert!(!reading.allows((u32::MAX, u32::MAX), is_jpeg));
            }
        }
        // As a PNG of one color that is some kilobytes.
        let huge = (10_000, 10_000);
        assert!(!Reading::Preview.allows(huge, false) && !Reading::Preview.allows(huge, true));
        assert!(!Reading::Whole.allows(huge, false));
        assert!(!Reading::Preview.allows((8_000, 6_000), false));
        assert!(Reading::Preview.allows((8_000, 6_000), true));
    }

    fn key(file: &str) -> Key {
        Key {
            account: 1,
            what: What::Message(Id::new(file).unwrap(), Variant::Thumbnail),
            side: 480,
        }
    }

    /// Loads one that takes so many bytes.
    fn load(pictures: &mut Pictures<u8>, file: &str, number: u64, bytes: usize) {
        assert!(pictures.get(&key(file)).is_none());
        pictures.begun(&key(file), Some(number));
        pictures.done(1, number, Some((0, bytes)));
    }

    #[test]
    fn a_picture_is_loaded_once_and_a_few_at_a_time() {
        let mut pictures = Pictures::<u8>::default();
        for file in ["a", "b", "c", "d", "e", "a"] {
            assert!(pictures.get(&key(file)).is_none());
        }
        let wanted = pictures.wanted();
        assert_eq!(wanted.len(), AT_ONCE);
        for (number, key) in wanted.iter().enumerate() {
            pictures.begun(key, Some(number as u64));
        }
        assert!(pictures.wanted().is_empty());
        pictures.done(1, 0, Some((7, 10)));
        assert_eq!(pictures.get(&key("a")).as_deref(), Some(&7));
        assert_eq!(pictures.wanted(), [key("e")]);
    }

    #[test]
    fn those_that_nobody_looks_at_go_first() {
        let mut pictures = Pictures::default();
        load(&mut pictures, "a", 1, MOST / 2);
        load(&mut pictures, "b", 2, MOST / 2);
        assert!(pictures.get(&key("a")).is_some());
        load(&mut pictures, "c", 3, MOST / 2);
        assert!(pictures.get(&key("a")).is_some() && pictures.get(&key("c")).is_some());
        assert!(pictures.get(&key("b")).is_none());
        // One that is too large by itself is still shown.
        load(&mut pictures, "d", 4, MOST * 2);
        assert!(pictures.get(&key("d")).is_some());
    }

    #[test]
    fn one_that_failed_waits_for_a_network() {
        let mut pictures = Pictures::<u8>::default();
        pictures.get(&key("a"));
        pictures.begun(&key("a"), Some(1));
        pictures.done(1, 1, None);
        assert!(pictures.has_failed(&key("a")));
        assert!(pictures.get(&key("a")).is_none() && pictures.wanted().is_empty());
        pictures.try_again();
        assert!(pictures.get(&key("a")).is_none());
        assert_eq!(pictures.wanted(), [key("a")]);
    }

    #[test]
    fn nothing_stays_of_an_account_that_is_gone() {
        let mut pictures = Pictures::default();
        load(&mut pictures, "a", 1, 10);
        pictures.retain(|account| account == 2);
        assert!(pictures.all.is_empty());
        // What was still on its way is for nobody.
        pictures.done(1, 2, Some((0, 10)));
        assert!(pictures.all.is_empty());
    }

    #[test]
    fn a_large_picture_is_made_smaller_in_its_shape() {
        assert_eq!(shrink((4000, 3000), 480), Some((480, 360)));
        assert_eq!(shrink((3000, 4000), 480), Some((360, 480)));
        assert_eq!(shrink((480, 100), 480), None);
        assert_eq!(shrink((100_000, 1), 480), Some((480, 1)));
    }
}
