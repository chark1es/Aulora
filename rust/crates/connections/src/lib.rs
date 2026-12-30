//! GitHub, the calendar and planned meetings of one account, for every native app. See the
//! README for how an app uses it.
//!
//! It has no thread, clock, network, file or view. [`Services`] is told what happened, and
//! answers with a [`Step`]: what to do, and what looks different now. The rules are those of
//! `aulora-client-connections`.

mod agenda;
mod authors;
mod cabinet;
mod cards;
mod drafts;
mod github;
mod guests;
mod letters;
mod links;
mod loaded;
mod making;
mod meetings;
mod services;
#[cfg(test)]
mod tests;
mod transcripts;

use aulora_account::{Accounts, Do, Now};
use aulora_api::{Command, Id, Query, github::Fetch};
use aulora_api_client::{Reader, sign_in::Request};
use aulora_client_chat::outbox::Posting;
use aulora_client_connections::calendar::Entry;

pub use self::{
    agenda::Agenda,
    cabinet::{Back, Cabinet, Job},
    cards::Linked,
    drafts::{OWN_SLOTS, UNREADABLE, has_unsaved},
    github::{GitHub, Shown, Subject, Thread},
    guests::{Guests, Hosted, NewLink},
    letters::{Letter, Standing, Wish},
    links::{Goal, Links, Stage},
    loaded::{List, Loaded},
    making::Making,
    meetings::Meetings,
    services::{Services, card_draft, comment_draft, correction_draft, reply_draft},
    transcripts::{Search, Sheet, Transcripts},
};

/// What an app has to do after a call, all of it before the next one. Afterwards take
/// [`Accounts::told`] too, as after every use of the accounts, and pass it on.
#[derive(Debug, Default)]
pub struct Step {
    /// For the network. [`Do::Browse`] opens a page in the system's browser.
    pub dos: Vec<Do>,
    /// For the store, in this order, with [`Cabinet::run`].
    pub jobs: Vec<Job>,
    /// For the account's outbox, in this order.
    pub orders: Vec<Order>,
    /// For the views, in this order.
    pub says: Vec<Say>,
    /// Call [`Services::tick`] after so many milliseconds. It replaces the last one, also with
    /// nothing.
    pub wake: Option<u64>,
}

/// What the outbox has to do. It belongs to the whole account, and this is one of its users.
#[derive(Clone, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "each goes on at once, so nobody ever holds many of them"
)]
pub enum Order {
    /// Tell [`Services::written`] whether the device has it.
    Post(Posting),
    /// Tries one again that was refused.
    Again(Id),
    /// Forgets one that was refused.
    GiveUp(Id),
}

/// What the views have to show.
#[derive(Clone, Debug, PartialEq)]
pub enum Say {
    /// Something of this part looks different.
    Changed(Part),
    /// Say it once, and read it out.
    Tell(String),
    /// Someone waited at the door of this meeting, and can go in now. Join it for them.
    Enter(Id),
    /// This event begins soon.
    Remind(Box<Entry>),
    /// All of a transcript as Markdown, for a file.
    Exported { transcript: Id, text: String },
    /// Someone wants to show others what a link in their message leads to. Ask this first, and
    /// give the answer to [`Services::answer_offer`].
    Offer { message: Id, question: String },
    /// A link in this message couldn't be shown to others or hidden from them, as this says.
    NotOffered { message: Id, why: String },
    /// Take the reminder of this event away again. It is gone, or no longer theirs to see.
    Forget(Box<Entry>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Links,
    GitHub,
    /// Under messages with a link.
    Cards,
    Calendar,
    Meetings,
    Guests,
    Transcripts,
    Drafts,
}

/// What every part needs to do its work, for the time of one call.
pub(crate) struct Ctx<'a> {
    pub accounts: &'a mut Accounts,
    pub number: u64,
    pub me: Id,
    pub now: Now,
    /// The server's time, or this device's until that is known.
    pub server: i64,
    pub step: Step,
}

impl Ctx<'_> {
    /// The person's own stream.
    pub fn own(&self) -> String {
        format!("user:{}", self.me)
    }

    pub fn changed(&mut self, part: Part) {
        let say = Say::Changed(part);
        if !self.step.says.contains(&say) {
            self.step.says.push(say);
        }
    }

    pub fn tell(&mut self, words: impl Into<String>) {
        self.step.says.push(Say::Tell(words.into()));
    }

    fn sent<K>(&mut self, sent: Option<(K, Vec<Do>)>) -> Option<K> {
        let (key, dos) = sent?;
        self.step.dos.extend(dos);
        Some(key)
    }

    pub fn unfollow(&mut self, reader: Reader) {
        let dos = self.accounts.unfollow(self.number, reader, self.now);
        self.step.dos.extend(dos);
    }

    pub fn ask<Q: Query>(&mut self, question: &Q) -> Option<u64> {
        let sent = self.accounts.ask(self.number, question);
        self.sent(sent)
    }

    /// Reads from GitHub.
    pub fn read<F: Fetch>(&mut self, fetch: &F) -> Option<u64> {
        self.call(Request::post(F::PATH, fetch))
    }

    pub fn call(&mut self, request: Request) -> Option<u64> {
        let sent = self.accounts.call(self.number, request);
        self.sent(sent)
    }

    pub fn change<C: Command>(&mut self, command: &C) -> Option<Id> {
        let sent = self.accounts.change(self.number, command, self.now);
        self.sent(sent)
    }
}
