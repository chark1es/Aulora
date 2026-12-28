//! What every part needs: the connection, who asked what, and what has to be done.

use std::collections::BTreeMap;

use aulora_account::Chance;
use aulora_api::{Code, Failure, Id, files::Shelf};
use serde::{Serialize, de::DeserializeOwned};

use crate::{
    Act, Change, Now, Order, Out, Question, Say, Want,
    keeper::{Job, Slot, Work},
};

/// A question that failed is asked again after this time, unless the server says when.
pub(crate) const PAUSE_MS: u64 = 5_000;
const TOO_OLD: &str = "This version of Aulora can’t read the server’s answer. Update it.";
pub(crate) const OFFLINE: &str = "You’re offline. Try again when you’re connected.";
pub(crate) const NO_CHANCE: &str = "This device can’t make a safe ID right now. Try again.";

/// Whose answer it is.
#[derive(Clone, Debug)]
pub(crate) enum Asked {
    /// The first page of a list.
    List(Shelf),
    More(Shelf),
    /// One file, for a list that heard of it.
    Listed(Shelf, Id),
    Search {
        view: u64,
        round: u64,
    },
    Open(Id),
    Conflicts(Id),
    History(Id),
    View {
        file: Id,
        revision: i64,
    },
    Edit(Id),
    Link {
        file: Id,
        link: Id,
    },
    Decide {
        act: u64,
        file: Id,
        link: Id,
    },
    /// What came of a new version, see `saves`.
    Save(u64),
    Progress {
        upload: u64,
        round: u32,
    },
    Put {
        upload: u64,
        round: u32,
        index: u32,
    },
    Address(u64),
    Bytes {
        load: u64,
        length: u64,
    },
    /// All files of a list are to be downloaded, and this is the next page.
    Sweep(u64),
    /// Whether a kept file is still there.
    Check(Id),
    KeepView(Id),
    Connections,
    GoogleFiles,
    Picked,
    Terms,
    Affected,
    Notices,
    AddGoogle(u64),
    /// A file was linked to Google Drive.
    Linked(u64),
    OpenDoc(Id),
    ReadDoc {
        doc: Id,
        round: u32,
    },
    Cells {
        doc: Id,
        round: u32,
    },
    EditDoc(Id),
    /// Something else leads to this file, and shows what it is called.
    Referred(Id),
    /// What a picture says, before others can read it.
    Tells(u64),
}

/// What a command was for.
#[derive(Clone, Debug)]
pub(crate) enum Acted {
    Change {
        /// The number that somebody knows it by.
        own: u64,
        file: Id,
        change: Change,
    },
    Start {
        upload: u64,
        round: u32,
    },
    Finish {
        upload: u64,
        round: u32,
    },
    /// Nobody waits for it.
    Nothing,
    RemoveGoogle,
    Disconnect,
}

pub(crate) struct Hub {
    pub me: Id,
    chance: Chance,
    /// That of the connection while it is there.
    pub epoch: Option<i64>,
    pub out: Out,
    asks: BTreeMap<u64, Asked>,
    acts: BTreeMap<u64, Acted>,
    last: u64,
    /// The soonest of all that waits for a time, in ticks. Counted anew after each call.
    due: Option<u64>,
}

impl Hub {
    pub fn new(me: Id, chance: Chance) -> Self {
        Self {
            me,
            chance,
            epoch: None,
            out: Out::default(),
            asks: BTreeMap::new(),
            acts: BTreeMap::new(),
            last: 0,
            due: None,
        }
    }

    pub fn is_online(&self) -> bool {
        self.epoch.is_some()
    }

    /// Never the same twice, also after [`Hub::after`].
    pub fn number(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    /// This number is taken, by something from before a restart.
    pub fn after(&mut self, number: u64) {
        self.last = self.last.max(number);
    }

    /// For something new. Nothing if the system has no chance to give.
    pub fn new_id(&self) -> Option<Id> {
        let bytes = (self.chance.bytes)()?;
        let text: String = bytes[..16].iter().map(|b| format!("{b:02x}")).collect();
        Id::new(text)
    }

    pub fn want(&mut self, want: Want) {
        self.out.wants.push(want);
    }

    /// Views draw once, however often something changed in one call.
    pub fn say(&mut self, say: Say) {
        if !self.out.says.contains(&say) {
            self.out.says.push(say);
        }
    }

    pub fn tell(&mut self, why: impl Into<String>) {
        self.say(Say::Tell(why.into()));
    }

    pub fn ask(&mut self, question: impl Into<Question>, asked: Asked) -> u64 {
        let ask = self.number();
        self.asks.insert(ask, asked);
        let question = question.into();
        self.want(Want::Ask { ask, question });
        ask
    }

    pub fn send(&mut self, order: impl Into<Order>, asked: Asked) -> u64 {
        let ask = self.number();
        self.asks.insert(ask, asked);
        let order = Box::new(order.into());
        self.want(Want::Send { ask, order });
        ask
    }

    /// Something else whose answer comes like that of a question.
    pub fn expect(&mut self, asked: Asked) -> u64 {
        let ask = self.number();
        self.asks.insert(ask, asked);
        ask
    }

    pub fn change(&mut self, act_on: impl Into<Act>, acted: Acted) -> u64 {
        let act = self.number();
        self.acts.insert(act, acted);
        let act_on = act_on.into();
        self.want(Want::Change { act, act_on });
        act
    }

    pub fn answered(&mut self, ask: u64) -> Option<Asked> {
        self.asks.remove(&ask)
    }

    pub fn done(&mut self, act: u64) -> Option<Acted> {
        self.acts.remove(&act)
    }

    pub fn load(&mut self, slot: Slot) {
        self.want(Want::Store(Job(Work::Load(slot))));
    }

    /// Writes something down. If it has no JSON form, what was there before stays.
    pub fn keep(&mut self, slot: Slot, what: &impl Serialize) {
        if let Ok(text) = serde_json::to_string(what) {
            self.want(Want::Store(Job(Work::Save(slot, text))));
        }
    }

    pub fn forget(&mut self, slot: Slot) {
        self.want(Want::Store(Job(Work::Save(slot, String::new()))));
    }

    pub fn purge(&mut self, streams: Vec<String>) {
        self.want(Want::Store(Job(Work::Purge(streams))));
    }

    /// Something has to be looked at again at this time.
    pub fn wake(&mut self, at: u64) {
        self.due = Some(self.due.map_or(at, |due| due.min(at)));
    }

    /// The answer to a call.
    pub fn finish(&mut self, now: Now) -> Out {
        let due = self.due.take();
        let mut out = std::mem::take(&mut self.out);
        out.wake = due.map(|at| at.saturating_sub(now.ticks));
        out
    }
}

/// A good answer as what it is, or why there is none.
pub(crate) fn parsed<T: DeserializeOwned>(answer: Result<String, Failure>) -> Result<T, Failure> {
    let text = answer?;
    // Some answers have nothing to say.
    let text = if text.is_empty() { "null" } else { &text };
    serde_json::from_str(text).map_err(|_| Failure {
        code: Code::Invalid,
        message: TOO_OLD.into(),
        retry_after_ms: None,
    })
}

/// Whether it is gone for certain, or not for this person any more.
pub(crate) fn is_gone(failure: &Failure) -> bool {
    matches!(failure.code, Code::NotFound | Code::Denied)
}

/// When to ask again after this.
pub(crate) fn later(failure: &Failure, now: Now) -> u64 {
    now.ticks + failure.retry_after_ms.unwrap_or(0).max(PAUSE_MS)
}
