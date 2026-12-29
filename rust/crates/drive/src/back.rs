//! What is still on screen although access to it has ended. The server closes its stream for good, and
//! tells nobody that access is back. So the app asks: at once when something else says that it could
//! be, such as the list of channels, and by itself with longer and longer pauses. It stays gone on
//! screen until the server has said yes.

use std::collections::BTreeMap;

use aulora_api::{
    Id,
    files::{List, Open, OpenGoogle, Shelf},
};

use crate::{
    Now,
    hub::{Asked, Hub},
    lists::key,
};

/// Each time it is twice as long, up to a bit more than five minutes.
const PAUSE_MS: u64 = 5_000;
const LONGEST: u32 = 6;

/// Something that a view shows and that is gone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Gone {
    File(Id),
    List(Shelf),
    Doc(Id),
}

impl Gone {
    fn key(&self) -> String {
        match self {
            Self::File(id) => format!("file:{id}"),
            Self::List(shelf) => format!("list:{}", key(shelf)),
            Self::Doc(id) => format!("doc:{id}"),
        }
    }
}

struct Wait {
    what: Gone,
    /// The question is on its way.
    asked: bool,
    at: u64,
    tries: u32,
}

#[derive(Default)]
pub(crate) struct Backs {
    all: BTreeMap<String, Wait>,
}

impl Backs {
    /// Asks for each of these whose time has come. Whatever isn't among them any more is forgotten.
    pub fn pump(&mut self, hub: &mut Hub, gone: Vec<Gone>, now: Now) {
        let mut old = std::mem::take(&mut self.all);
        for what in gone {
            let key = what.key();
            let wait = old.remove(&key).unwrap_or(Wait {
                what,
                asked: false,
                at: now.ticks + PAUSE_MS,
                tries: 1,
            });
            self.all.insert(key, wait);
        }
        if !hub.is_online() {
            return;
        }
        for wait in self.all.values_mut().filter(|wait| !wait.asked) {
            if wait.at > now.ticks {
                hub.wake(wait.at);
                continue;
            }
            wait.asked = true;
            let asked = Asked::Back(wait.what.clone());
            match wait.what.clone() {
                Gone::File(file) => hub.ask(Open { file }, asked),
                Gone::List(place) => hub.ask(List { place, after: None }, asked),
                Gone::Doc(google) => hub.send(OpenGoogle { google }, asked),
            };
        }
    }

    /// The server still says no, or nothing at all.
    pub fn refused(&mut self, what: &Gone, now: Now) {
        if let Some(wait) = self.all.get_mut(&what.key()) {
            wait.asked = false;
            wait.at = now.ticks + (PAUSE_MS << wait.tries);
            wait.tries = (wait.tries + 1).min(LONGEST);
        }
    }

    /// It could be back.
    pub fn soon(&mut self, what: &Gone) {
        if let Some(wait) = self.all.get_mut(&what.key()) {
            (wait.at, wait.tries) = (0, 0);
        }
    }

    pub fn all_soon(&mut self) {
        for wait in self.all.values_mut() {
            (wait.at, wait.tries) = (0, 0);
        }
    }

    /// With a new connection, nobody answers what was asked on the one before.
    pub fn online(&mut self) {
        self.all_soon();
        for wait in self.all.values_mut() {
            wait.asked = false;
        }
    }
}
