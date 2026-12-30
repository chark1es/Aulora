//! What the server was asked for a page, and what it said. Every question works in the same
//! way, so a page only names the ones that it needs.

use std::any::Any;

use aulora_account::{Accounts, Do};
use aulora_api::{
    CONFIG, Config, Id, Query,
    access::{Audit, AuditEntry, Ban, Bans, ChannelMembers, Cursor, Invite, Invites},
    identity::{Methods, path},
    people::{After, Directory, Person},
    webhooks::{Webhook, Webhooks},
};
use aulora_api_client::sign_in::{Method, Request};
use serde::de::DeserializeOwned;
use serde_json::Value;

/// What is known of an answer.
#[derive(Clone, Copy, Debug)]
pub struct Seen<'a, T: ?Sized> {
    /// Nothing until it is here.
    pub value: Option<&'a T>,
    /// When the server said so, in its own time. Show it with everything that is `old`.
    pub at: Option<i64>,
    /// It can be another by now, because nobody could ask again.
    pub old: bool,
    /// Why there is none, or no newer one.
    pub problem: Option<&'a str>,
    /// The list goes on. See [`Settings::more`](crate::Settings::more).
    pub more: bool,
}

/// A question whose answer comes in pages.
pub trait Paged: Query {
    type Item: Send + 'static;
    type Cursor: Clone + Send + 'static;
    /// The same question from here on.
    fn starting(&self, cursor: Option<Self::Cursor>) -> Self;
    fn split(page: Self::Output) -> (Vec<Self::Item>, Option<Self::Cursor>);
    /// Tells the rows apart.
    fn id(item: &Self::Item) -> &str;
    /// Whose names a view needs.
    fn people(_: &Self::Item) -> Vec<Id> {
        vec![]
    }
}

impl Paged for Directory {
    type Item = Person;
    type Cursor = After;
    fn starting(&self, after: Option<After>) -> Self {
        Self {
            after,
            ..self.clone()
        }
    }
    fn split(page: Self::Output) -> (Vec<Person>, Option<After>) {
        (page.items, page.next)
    }
    fn id(person: &Person) -> &str {
        person.user.as_str()
    }
}

impl Paged for Invites {
    type Item = Invite;
    type Cursor = Cursor;
    fn starting(&self, before: Option<Cursor>) -> Self {
        Self { before }
    }
    fn split(page: Self::Output) -> (Vec<Invite>, Option<Cursor>) {
        (page.items, page.next)
    }
    fn id(invite: &Invite) -> &str {
        invite.id.as_str()
    }
    fn people(invite: &Invite) -> Vec<Id> {
        let redeemed = invite.redemptions.iter().map(|one| one.user.clone());
        redeemed.chain([invite.created_by.clone()]).collect()
    }
}

impl Paged for Webhooks {
    type Item = Webhook;
    type Cursor = Cursor;
    fn starting(&self, before: Option<Cursor>) -> Self {
        Self { before }
    }
    fn split(page: Self::Output) -> (Vec<Webhook>, Option<Cursor>) {
        (page.items, page.next)
    }
    fn id(webhook: &Webhook) -> &str {
        webhook.id.as_str()
    }
    fn people(webhook: &Webhook) -> Vec<Id> {
        vec![webhook.created_by.clone()]
    }
}

impl Paged for Bans {
    type Item = Ban;
    type Cursor = Cursor;
    fn starting(&self, before: Option<Cursor>) -> Self {
        Self { before }
    }
    fn split(page: Self::Output) -> (Vec<Ban>, Option<Cursor>) {
        (page.items, page.next)
    }
    fn id(ban: &Ban) -> &str {
        ban.user.as_str()
    }
    fn people(ban: &Ban) -> Vec<Id> {
        ban.actor.iter().chain([&ban.user]).cloned().collect()
    }
}

impl Paged for Audit {
    type Item = AuditEntry;
    type Cursor = Cursor;
    fn starting(&self, before: Option<Cursor>) -> Self {
        Self {
            before,
            ..self.clone()
        }
    }
    fn split(page: Self::Output) -> (Vec<AuditEntry>, Option<Cursor>) {
        (page.items, page.next)
    }
    fn id(entry: &AuditEntry) -> &str {
        &entry.id
    }
    fn people(entry: &AuditEntry) -> Vec<Id> {
        // What it was about is a person only for some actions.
        let about = ["member.", "owner.", "account.", "factor."];
        let target = entry.target.as_ref();
        let target = target.filter(|_| about.iter().any(|group| entry.action.starts_with(group)));
        let target = target.and_then(|id| Id::new(id.as_str()));
        let others = ["user", "createdBy"].map(|key| entry.metadata.get(key));
        let others = others.into_iter().flatten().filter_map(Value::as_str);
        let others = others.filter_map(Id::new);
        let actor = entry.actor.iter().cloned();
        actor.chain(target).chain(others).collect()
    }
}

impl Paged for ChannelMembers {
    type Item = Id;
    type Cursor = Cursor;
    fn starting(&self, before: Option<Cursor>) -> Self {
        Self {
            before,
            ..self.clone()
        }
    }
    fn split(page: Self::Output) -> (Vec<Id>, Option<Cursor>) {
        (page.items, page.next)
    }
    fn id(person: &Id) -> &str {
        person.as_str()
    }
    fn people(person: &Id) -> Vec<Id> {
        vec![person.clone()]
    }
}

/// What came of an answer.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Taken {
    Done,
    /// Ask for the next page too.
    More,
    /// The server is so new that this app can't read it.
    Unreadable,
}

/// One question and its answer, whatever they are.
pub(crate) trait Source: Send {
    fn send(&self, accounts: &mut Accounts, number: u64) -> Option<(u64, Vec<Do>)>;
    /// The next answer replaces what is here.
    fn restart(&mut self) {}
    fn take(&mut self, answer: &str) -> Taken;
    /// Nobody may know it any more.
    fn clear(&mut self);
    fn value(&self) -> Option<&dyn Any>;
    fn people(&self) -> Vec<Id> {
        vec![]
    }
    /// The next answer adds to what is here. False if that is all.
    fn go_on(&mut self) -> bool {
        false
    }
    fn has_more(&self) -> bool {
        false
    }
}

struct One<Q: Query> {
    question: Q,
    answer: Option<Q::Output>,
    people: fn(&Q::Output) -> Vec<Id>,
}

impl<Q: Query> Source for One<Q>
where
    Q::Output: 'static,
{
    fn send(&self, accounts: &mut Accounts, number: u64) -> Option<(u64, Vec<Do>)> {
        accounts.ask(number, &self.question)
    }
    fn take(&mut self, answer: &str) -> Taken {
        let Some(found) = aulora_account::read::<Q>(answer) else {
            return Taken::Unreadable;
        };
        self.answer = Some(found);
        Taken::Done
    }
    fn clear(&mut self) {
        self.answer = None;
    }
    fn value(&self) -> Option<&dyn Any> {
        self.answer.as_ref().map(|answer| answer as &dyn Any)
    }
    fn people(&self) -> Vec<Id> {
        self.answer.as_ref().map(self.people).unwrap_or_default()
    }
}

struct Many<Q: Paged> {
    question: Q,
    items: Option<Vec<Q::Item>>,
    next: Option<Q::Cursor>,
    /// The first pages of a newer list. It takes the place of the other one once it is as
    /// long, so that nobody loses their place in it.
    fresh: Vec<Q::Item>,
    fresh_next: Option<Q::Cursor>,
    adds: bool,
}

fn add<Q: Paged>(items: &mut Vec<Q::Item>, more: Vec<Q::Item>) {
    for item in more {
        // Someone who got another name can be in two pages.
        if !items.iter().any(|known| Q::id(known) == Q::id(&item)) {
            items.push(item);
        }
    }
}

impl<Q: Paged> Source for Many<Q> {
    fn send(&self, accounts: &mut Accounts, number: u64) -> Option<(u64, Vec<Do>)> {
        let from = if self.adds {
            &self.next
        } else {
            &self.fresh_next
        };
        accounts.ask(number, &self.question.starting(from.clone()))
    }
    fn restart(&mut self) {
        self.fresh.clear();
        self.fresh_next = None;
        self.adds = false;
    }
    fn take(&mut self, answer: &str) -> Taken {
        let Some(page) = aulora_account::read::<Q>(answer) else {
            return Taken::Unreadable;
        };
        let (more, next) = Q::split(page);
        if let Some(items) = self.items.as_mut().filter(|_| self.adds) {
            add::<Q>(items, more);
            self.next = next;
            self.adds = false;
            return Taken::Done;
        }
        add::<Q>(&mut self.fresh, more);
        self.fresh_next = next;
        let before = self.items.as_ref().map_or(0, Vec::len);
        if self.fresh_next.is_some() && self.fresh.len() < before {
            return Taken::More;
        }
        self.items = Some(std::mem::take(&mut self.fresh));
        self.next = self.fresh_next.take();
        Taken::Done
    }
    fn clear(&mut self) {
        self.restart();
        self.items = None;
        self.next = None;
    }
    fn value(&self) -> Option<&dyn Any> {
        self.items.as_ref().map(|items| items as &dyn Any)
    }
    fn people(&self) -> Vec<Id> {
        self.items.iter().flatten().flat_map(Q::people).collect()
    }
    fn go_on(&mut self) -> bool {
        self.adds = self.items.is_some() && self.next.is_some();
        self.adds
    }
    fn has_more(&self) -> bool {
        self.next.is_some()
    }
}

/// Something at an address of its own, and no query.
struct Address<T> {
    path: &'static str,
    found: Option<T>,
}

impl<T: DeserializeOwned + Send + 'static> Source for Address<T> {
    fn send(&self, accounts: &mut Accounts, number: u64) -> Option<(u64, Vec<Do>)> {
        let request = Request {
            method: Method::Get,
            path: self.path,
            body: None,
        };
        accounts.call(number, request)
    }
    fn take(&mut self, answer: &str) -> Taken {
        let Ok(found) = serde_json::from_str(answer) else {
            return Taken::Unreadable;
        };
        self.found = Some(found);
        Taken::Done
    }
    fn clear(&mut self) {
        self.found = None;
    }
    fn value(&self) -> Option<&dyn Any> {
        self.found.as_ref().map(|found| found as &dyn Any)
    }
}

/// A question that a page needs.
pub(crate) struct Need {
    pub key: String,
    pub source: Box<dyn Source>,
}

pub(crate) const WAYS: &str = "methods";
pub(crate) const ABOUT: &str = "config";

pub(crate) fn key<Q: Query>(question: &Q) -> String {
    let args = serde_json::to_string(question).unwrap_or_default();
    format!("{} {args}", Q::NAME)
}

pub(crate) fn one<Q: Query>(question: Q) -> Need
where
    Q::Output: 'static,
{
    one_about(question, |_| vec![])
}

/// `people` are those whose names a view needs for the answer.
pub(crate) fn one_about<Q: Query>(question: Q, people: fn(&Q::Output) -> Vec<Id>) -> Need
where
    Q::Output: 'static,
{
    Need {
        key: key(&question),
        source: Box::new(One {
            question,
            answer: None,
            people,
        }),
    }
}

pub(crate) fn many<Q: Paged>(question: Q) -> Need {
    Need {
        key: key(&question),
        source: Box::new(Many {
            question,
            items: None,
            next: None,
            fresh: vec![],
            fresh_next: None,
            adds: false,
        }),
    }
}

fn address<T: DeserializeOwned + Send + 'static>(key: &str, path: &'static str) -> Need {
    Need {
        key: key.to_owned(),
        source: Box::new(Address::<T> { path, found: None }),
    }
}

/// How one can sign in to this server.
pub(crate) fn ways() -> Need {
    address::<Methods>(WAYS, path::METHODS)
}

/// What this server can do.
pub(crate) fn config() -> Need {
    address::<Config>(ABOUT, CONFIG)
}

/// A question that some open page needs, on its way or answered.
pub(crate) struct Slot {
    pub source: Box<dyn Source>,
    /// The request that is on its way. Any other answer is late, and doesn't count.
    pub ticket: Option<u64>,
    /// It has to be asked, also if it is on its way right now.
    pub dirty: bool,
    pub at: Option<i64>,
    pub problem: Option<String>,
    /// Not before this time.
    pub again: Option<u64>,
}

impl From<Box<dyn Source>> for Slot {
    fn from(source: Box<dyn Source>) -> Self {
        Self {
            source,
            ticket: None,
            dirty: true,
            at: None,
            problem: None,
            again: None,
        }
    }
}

impl Slot {
    /// What it holds as `T`, which is the output of its question, or the rows of its list.
    pub fn seen<T: 'static>(&self, online: bool) -> Seen<'_, T> {
        Seen {
            value: self.source.value().and_then(|value| value.downcast_ref()),
            at: self.at,
            old: !online || self.problem.is_some(),
            problem: self.problem.as_deref(),
            more: self.source.has_more(),
        }
    }
}
