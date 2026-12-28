//! Choosing an emoji for a message, from all that there are. `aulora-client-emoji` knows them
//! and how one moves among them, and `aulora-conversation` what someone used last.

use aulora_account::{Do, Now};
use aulora_api::Id;
use aulora_client_emoji::spoken;
pub use aulora_client_emoji::{Cell, Key, Move, Picker, Place, Row, Section, Support, Tone, find};

use crate::{
    Client, Pane,
    chat::{Does, Hint, Room},
    view::{Shape, View},
};

/// The label of the field above the emojis.
pub const SEARCH: &str = "Search emojis";
/// Until the app has said how many fit.
const COLUMNS: usize = 8;
/// How long someone has to stop typing before a screen reader says what was found.
const PAUSE: u64 = 700;

/// The picker that is open. It is a new one each time, so that the recently used ones don't
/// change places meanwhile.
pub(crate) struct Picking {
    room: Room,
    message: Id,
    picker: Picker,
    /// When to say what a search has found.
    says: Option<u64>,
}

pub(crate) struct Emojis {
    support: Support,
    columns: usize,
    picking: Option<Picking>,
}

impl Default for Emojis {
    fn default() -> Self {
        Self {
            support: Support::default(),
            columns: COLUMNS,
            picking: None,
        }
    }
}

impl Emojis {
    pub fn support(&self) -> &Support {
        &self.support
    }

    pub fn wake(&self) -> Option<u64> {
        self.picking.as_ref()?.says
    }
}

impl Client {
    /// Which emojis this phone can draw, from [`Support::probe`]. Once after each start,
    /// because an update of the system can bring new ones. Until then, all are offered.
    pub fn draws_emojis(&mut self, support: Support) {
        self.emojis.support = support;
    }

    /// What to draw while [`Shape::emojis`] is open.
    pub fn picker(&self) -> Option<&Picker> {
        self.emojis.picking.as_ref().map(|own| &own.picker)
    }

    /// The field above the emojis has these words now.
    pub fn find_emoji(&mut self, words: &str, now: Now) {
        if let Some(own) = &mut self.emojis.picking
            && own.picker.query() != words
        {
            own.picker.set_query(words);
            own.says = Some(now.ticks + PAUSE);
        }
    }

    /// So many emojis fit next to each other. It stays for the next time.
    pub fn emoji_columns(&mut self, columns: usize) {
        self.emojis.columns = columns.max(1);
        if let Some(own) = &mut self.emojis.picking {
            own.picker.set_columns(columns);
        }
    }

    /// The skin tone of this person, for all emojis that take one.
    pub fn emoji_tone(&mut self, tone: Option<Tone>, now: Now) -> Vec<Do> {
        let Some(own) = &mut self.emojis.picking else {
            return vec![];
        };
        own.picker.set_tone(tone);
        let account = own.room.account;
        let mut out = self
            .rooms
            .act(account, now, |talks| talks.set_tone(tone, now));
        self.settled(&mut out, now);
        out
    }

    /// Someone moves with a keyboard. Scroll to the place, or go to the field.
    pub fn press_emoji(&mut self, key: Key) -> Option<Move> {
        self.emojis.picking.as_mut()?.picker.press(key)
    }

    /// Someone chose this one, [`Cell::text`]. It closes the picker, and only ever adds a
    /// reaction: the menu of the message takes one back.
    pub fn pick_emoji(&mut self, emoji: &str, now: Now) -> Vec<Do> {
        let Some(own) = self.emojis.picking.take() else {
            return vec![];
        };
        let (room, message) = (own.room, own.message);
        self.close_picker(&room, &message);
        if self.has_reacted(&room, &message, emoji) {
            let mut out = vec![];
            self.settled(&mut out, now);
            return out;
        }
        let does = Does::React(emoji.to_owned(), true);
        self.does(&room, &message, &does, now)
    }

    fn close_picker(&mut self, room: &Room, message: &Id) {
        let own = Pane::Emoji(room.clone(), message.clone());
        self.panes.cut(|pane| *pane == own);
    }

    pub(crate) fn open_picker(&mut self, room: &Room, message: &Id) {
        let Some(talks) = self.rooms.talks(room.account) else {
            return;
        };
        let Emojis {
            support, columns, ..
        } = &self.emojis;
        self.emojis.picking = Some(Picking {
            room: room.clone(),
            message: message.clone(),
            picker: Picker::new(talks.recent(), support.clone(), *columns),
            says: None,
        });
        let pane = Pane::Emoji(room.clone(), message.clone());
        self.panes.push(room.account, pane);
    }

    /// Remembers what someone reacted with, for the next time.
    pub(crate) fn used_emoji(&mut self, account: u64, emoji: &str, now: Now) -> Vec<Do> {
        let name = spoken(emoji);
        let used = |talks: &mut aulora_conversation::Talks| talks.used(emoji, &name, now);
        self.rooms.act(account, now, used)
    }

    /// Closes a picker for a message that is gone, or where this person can't react any more.
    /// And forgets one that someone has left.
    pub(crate) fn check_picker(&mut self) {
        let Some(own) = &self.emojis.picking else {
            return;
        };
        let (room, message) = (own.room.clone(), own.message.clone());
        if !self.may_react(&room, &message, self.now) {
            self.close_picker(&room, &message);
        }
        let own = Pane::Emoji(room, message);
        if !self.panes.all().any(|pane| *pane == own) {
            self.emojis.picking = None;
        }
    }

    /// Says how many a search has found, once someone has stopped typing.
    pub(crate) fn say_found(&mut self, now: Now) {
        if let Some(own) = &mut self.emojis.picking
            && own.says.take_if(|at| *at <= now.ticks).is_some()
        {
            let found = own.picker.announcement();
            self.hints.extend(found.map(Hint::Say));
        }
    }
}

pub(crate) fn view(notice: Option<String>) -> View {
    View {
        shape: Shape {
            title: "React".into(),
            text: None,
            fields: vec![],
            buttons: vec![],
            goes_back: true,
            is_list: false,
            spot: None,
            room: None,
            picture: None,
            emojis: true,
        },
        status: notice,
        busy: false,
        rows: vec![],
    }
}

/// The same text with the names of these emojis, for a screen reader. Its own names can
/// differ between phones, and miss new ones.
pub(crate) fn in_words(text: &str, emojis: &[&str]) -> String {
    let mut emojis = emojis.to_vec();
    // One can begin like another, such as with a skin tone.
    emojis.sort_by_key(|emoji| std::cmp::Reverse(emoji.len()));
    let mut text = text.to_owned();
    for emoji in emojis.into_iter().filter(|emoji| !emoji.is_empty()) {
        text = text.replace(emoji, &spoken(emoji));
    }
    text
}
