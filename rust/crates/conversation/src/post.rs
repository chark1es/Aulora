//! Messages on their way, for one account. The rules are `aulora_client_chat::outbox`'s:
//! what is stored, what leaves next, and what an answer means. This adds what a store in a
//! thread of its own needs: nothing is handed out twice while the other side is sending it.

use std::{collections::BTreeSet, time::Duration};

use aulora_api::{Id, chat::SendMessage};
use aulora_client_chat::{
    Unsent,
    outbox::{self, Answer, Next, Outbox, Posted, Posting},
};
use aulora_storage::{Error, Store};

use crate::{Shelf, Slot};

/// What has to leave now, in order.
#[derive(Debug, Default, PartialEq)]
pub struct Leave {
    /// Give each to the connection, with `transmit`, or `check` if it says so. Stop at the
    /// first that doesn't leave, and say which ones did with [`Post::left`], also if there
    /// were none.
    pub now: Vec<Next>,
    /// Call [`Post::due`] again after this time, if anything waits.
    pub again: Option<Duration>,
    /// Something failed, so [`Post::unsent`] or [`Post::posted`] is another list.
    pub changed: bool,
}

/// One for each account, beside its store.
#[derive(Default)]
pub struct Post {
    rules: Outbox,
    unsent: Vec<Unsent>,
    /// Everything else that goes the same way.
    posted: Vec<Posted>,
    /// Handed out, and nobody has said yet whether they left.
    leaving: BTreeSet<Id>,
}

impl Post {
    /// Everything that waits, in the order of sending. Give it to every open conversation
    /// after each call here that says that it changed.
    pub fn unsent(&self) -> &[Unsent] {
        &self.unsent
    }

    /// The same for all commands that aren't messages.
    pub fn posted(&self) -> &[Posted] {
        &self.posted
    }

    /// Reads both lists again. Says whether one is different now.
    pub fn refresh(&mut self, store: &Store) -> bool {
        let (Ok(unsent), Ok(posted)) = (self.rules.unsent(store), self.rules.posted(store)) else {
            return false;
        };
        let changed = self.unsent != unsent || self.posted != posted;
        (self.unsent, self.posted) = (unsent, posted);
        changed
    }

    /// Saves a message, and clears the draft that it came from in the same step. `copy` is the
    /// ID that a reply gets in the channel, if it goes there too once the server has it.
    ///
    /// # Errors
    ///
    /// Then nothing was saved. These are words for the person.
    pub fn send(
        &mut self,
        store: &mut Store,
        shelf: &Shelf,
        id: &Id,
        message: &SendMessage,
        copy: Option<&Id>,
        slot: Option<&Slot>,
    ) -> Result<(), &'static str> {
        // It can be in here from right before the app ended.
        if self.unsent.iter().any(|unsent| unsent.id == *id) {
            return Ok(());
        }
        let source = slot.map(|slot| shelf.source(&message.channel, slot));
        let draft = source.as_ref().map(|(name, at)| (name.as_str(), *at));
        let saved = outbox::save(store, id, message, copy, draft);
        self.refresh(store);
        saved.map_err(|error| words(&error))
    }

    /// Saves any other command, and clears the draft that it came from in the same step.
    ///
    /// # Errors
    ///
    /// Then nothing was saved. These are words for the person.
    pub fn post(&mut self, store: &mut Store, posting: &Posting) -> Result<(), &'static str> {
        let saved = outbox::post(store, posting);
        self.refresh(store);
        saved.map_err(|error| match error {
            Error::Full => "Too many changes are waiting. Try again once they are saved.",
            Error::LeaseExpired => words(&error),
            _ => "This change couldn’t be saved. Try again.",
        })
    }

    /// Tries a failed message or command again, as a new one at the end.
    ///
    /// # Errors
    ///
    /// Then it is still there, as failed.
    pub fn retry(&mut self, store: &mut Store, failed: &Id, id: &Id) -> Result<(), &'static str> {
        let saved = outbox::retry(store, failed, id);
        self.refresh(store);
        saved.map_err(|error| words(&error))
    }

    /// Gives up a message or command that failed.
    pub fn discard(&mut self, store: &mut Store, id: &Id) {
        let _ = store.discard(id.as_str());
        self.refresh(store);
    }

    /// What has to leave now. `epoch` is that of the connection as it is, from its
    /// `Welcome`, and `now` never goes back. Call it once online, after each answer, after
    /// [`Post::send`] and [`Post::retry`], and when [`Leave::again`] says so.
    pub fn due(&mut self, store: &mut Store, epoch: i64, now: u64) -> Leave {
        let mut leave = Leave::default();
        if self.leaving.is_empty() {
            leave.now = self.rules.due(store, epoch, now);
            leave.changed = self.refresh(store);
            let ids = leave.now.iter().map(|next| next.call.op.clone());
            self.leaving = ids.collect();
        }
        let waits = self.unsent.iter().any(|unsent| unsent.failed.is_none())
            || self.posted.iter().any(|posted| posted.failed.is_none());
        leave.again = waits.then(|| self.rules.again(now));
        leave
    }

    /// The connection took the first `count` of [`Leave::now`].
    pub fn left(&mut self, store: &mut Store, leave: &[Next], count: usize) {
        for next in &leave[..count.min(leave.len())] {
            store.sent(next.call.op.as_str());
        }
        self.leaving.clear();
    }

    /// The connection ended before anyone could say what left. It is asked for again.
    pub fn offline(&mut self) {
        self.leaving.clear();
    }

    /// Takes what the connection said about an operation. False if that changes nothing,
    /// because it belongs to something else or says nothing about the message itself.
    pub fn answered(&mut self, store: &mut Store, op: &Id, answer: Answer<'_>, now: u64) -> bool {
        // Other changes have answers too, and those are none of the store's business.
        if !self.unsent.iter().any(|unsent| unsent.id == *op)
            && !self.posted.iter().any(|posted| posted.id == *op)
        {
            return false;
        }
        self.rules.answered(store, op, answer, now) && self.refresh(store)
    }
}

fn words(error: &Error) -> &'static str {
    match error {
        Error::Full => "Too many messages are waiting. Try again once they are sent.",
        Error::LeaseExpired => "Connect to the server first. This device was offline too long.",
        _ => "This message couldn’t be saved. Try again.",
    }
}
