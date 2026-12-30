//! What every part needs: the connection, who asked what, and what has to be done.

use std::{collections::BTreeMap, sync::Arc};

use aulora_account::Chance;
use aulora_api::{Code, Failure, Id, files::Shelf};
use aulora_client_files::trouble::again;
use serde::{Serialize, de::DeserializeOwned};

use crate::{
    Act, Change, Now, Order, Out, Question, Rescued, Say, Want,
    back::Gone,
    drive::SLOT,
    keeper::{Job, Slot, Work},
    ledger::Ledger,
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
    /// Whether something that is gone can be read again.
    Back(Gone),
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
    /// How large the older version is that this download is for.
    Size(u64),
    Address(u64),
    Bytes {
        load: u64,
        length: u64,
    },
    /// All files of a list are to be downloaded, and this is the next page.
    Sweep(u64),
    /// Which of these kept files this person can still read.
    Readable(Vec<Id>),
    /// Whether a kept file is still there.
    Check(Id),
    KeepView(Id),
    Connections,
    GoogleFiles,
    Picked,
    Terms,
    /// Of this picked file, by Drive's ID.
    DriveHistory(String),
    Affected,
    Notices,
    AddGoogle(u64),
    /// A file was linked to Google Drive.
    Linked(u64),
    OpenDoc(Id),
    ReadDoc {
        doc: Id,
        round: u64,
    },
    Cells {
        doc: Id,
        round: u64,
    },
    /// Cells that somebody has seen, read again before something is saved.
    Known {
        doc: Id,
        round: u64,
    },
    /// A Google document as a whole.
    Overview {
        doc: Id,
        round: u64,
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
    ledger: Ledger,
    was_failing: bool,
    /// What the store couldn't read, or `None` for all that was on its way before a restart. With
    /// how often that was, and when to ask again. Without a time it was asked.
    unread: BTreeMap<Option<Slot>, (u32, Option<u64>)>,
    /// What nobody received any more, until somebody has taken it.
    pub rescued: Vec<Rescued>,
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
            ledger: Ledger::default(),
            was_failing: false,
            unread: BTreeMap::new(),
            rescued: vec![],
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
        if let Some(job) = self.ledger.hurry(&slot) {
            self.want(Want::Store(job));
        }
        self.want(Want::Store(Job(Work::Load(slot))));
    }

    /// The store couldn't read it. It is asked again after a while, and at once when there is a
    /// connection: that lets a store go on that waited for the server's word.
    pub fn unread(&mut self, what: Option<Slot>, now: Now) {
        let entry = self.unread.entry(what).or_default();
        entry.0 = entry.0.saturating_add(1);
        entry.1 = Some(again(entry.0, None, now.ticks));
    }

    /// It is known now, or nobody needs it any more.
    pub fn was_read(&mut self, what: &Option<Slot>) {
        self.unread.remove(what);
    }

    /// Access to it has ended, so it is only asked for a few times more, and soon.
    pub fn read_soon(&mut self, slot: &Slot) {
        if let Some((tries, at)) = self.unread.get_mut(&Some(slot.clone())) {
            (*tries, *at) = (0, at.map(|_| 0));
        }
    }

    pub fn read_again(&mut self) {
        for (_, at) in self.unread.values_mut() {
            *at = at.map(|_| 0);
        }
    }

    /// Somebody goes on without what is there. Only from here on may anything take its place.
    pub fn give_up(&mut self, slot: Slot) {
        self.unread.remove(&Some(slot.clone()));
        self.want(Want::Store(Job(Work::GiveUp(slot))));
    }

    /// Asks once more for all whose time has come.
    fn ask_store(&mut self, now: Now) {
        let mut due = vec![];
        for (what, (_, at)) in &mut self.unread {
            match *at {
                Some(time) if time <= now.ticks => {
                    *at = None;
                    due.push(what.clone());
                }
                Some(time) => self.due = Some(self.due.map_or(time, |due| due.min(time))),
                None => {}
            }
        }
        for what in due {
            match what {
                Some(slot) => self.load(slot),
                None => self.want(Want::Store(Job(Work::Scan))),
            }
        }
    }

    /// Writes something down in place of what was there. [`is_down`](Self::is_down) takes the
    /// number that this gives.
    pub fn keep(&mut self, slot: Slot, what: &impl Serialize) -> u64 {
        // These are plain data, and all of them have a JSON form.
        let text = serde_json::to_string(what).unwrap_or_default();
        self.ledger.put(slot, text.into())
    }

    pub fn forget(&mut self, slot: Slot) -> u64 {
        self.ledger.put(slot, Arc::from(""))
    }

    /// Whether that is on the disk. Before it is, nothing that it speaks of may leave.
    pub fn is_down(&self, slot: &Slot, version: u64) -> bool {
        self.ledger.is_down(slot, version)
    }

    /// Of what is written down there, or on its way. A later one is higher, and none comes twice.
    pub fn version(&self, slot: &Slot) -> u64 {
        self.ledger.version(slot)
    }

    pub fn wrote(&mut self, write: u64, done: bool, now: Now) {
        self.ledger.wrote(write, done, now.ticks);
    }

    /// The device refuses to write something, or can't say what was on its way before a restart.
    /// Nothing new is written down before that is known, because it could take its place.
    pub fn is_failing(&self) -> bool {
        let of_all = |what: &Option<Slot>| what.as_ref().is_none_or(|slot| slot.name == SLOT);
        self.ledger.is_failing() || self.unread.keys().any(of_all)
    }

    /// The device hasn't written down everything yet.
    pub fn is_behind(&self) -> bool {
        self.ledger.is_behind()
    }

    /// See [`Ledger::behind`].
    pub fn behind(&self) -> impl Iterator<Item = (&Slot, u64)> {
        self.ledger.behind()
    }

    /// The app is about to end, so the store gets all that waits.
    pub fn rest(&mut self) {
        for job in self.ledger.rest() {
            self.want(Want::Store(job));
        }
    }

    pub fn purge(&mut self, streams: Vec<String>) {
        self.ledger.purge(&streams);
        let stays = |what: &Option<Slot>| {
            what.as_ref()
                .is_none_or(|slot| !streams.contains(&slot.stream))
        };
        self.unread.retain(|what, _| stays(what));
        self.want(Want::Store(Job(Work::Purge(streams))));
    }

    /// Words that can't be saved any more. They stay here until somebody has taken them, since
    /// nobody may have the file open.
    pub fn rescue(&mut self, words: Rescued) {
        self.rescued.retain(|own| own.file != words.file);
        self.rescued.push(words.clone());
        self.say(Say::Rescue(vec![words]));
    }

    /// Something has to be looked at again at this time.
    pub fn wake(&mut self, at: u64) {
        self.due = Some(self.due.map_or(at, |due| due.min(at)));
    }

    /// The answer to a call.
    pub fn finish(&mut self, now: Now) -> Out {
        self.ask_store(now);
        let (jobs, due) = self.ledger.pump(now.ticks);
        for job in jobs {
            self.want(Want::Store(job));
        }
        if let Some(at) = due {
            self.wake(at);
        }
        let failing = self.is_failing();
        if std::mem::replace(&mut self.was_failing, failing) != failing {
            self.say(Say::Unkept);
        }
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
