//! [`Boards`] over the accounts of an app. This does what each [`Want`] says, so that an app
//! only passes things on. It works like `Talks` of `aulora-conversation`.

use std::collections::{BTreeMap, VecDeque};

use aulora_account::{Accounts, Do, Now as Clock, Told};
use aulora_api::{Code, Command, Failure, Id, Query};
use aulora_api_client::{Link, News, Reader};
use aulora_client_chat::outbox::Posted;

use crate::{Asker, Back, Boards, Changer, Job, Now, Out, Post, Read, Say, Want};

/// What an app has to do after a call, all of it before the next one. Afterwards take
/// [`Accounts::told`] too, as after every use of the accounts, and pass it on.
#[derive(Debug, Default)]
pub struct Step {
    /// For the network.
    pub dos: Vec<Do>,
    /// For the store, in this order, with [`Cabinet::run`](crate::Cabinet::run).
    pub jobs: Vec<Job>,
    /// For the views, in this order.
    pub says: Vec<Say>,
    /// Call [`Carrier::tick`] after so many milliseconds. It replaces the last one, also with
    /// nothing.
    pub wake: Option<u64>,
    /// Read these parts of files away from the main thread, for [`Boards::read`].
    pub reads: Vec<Read>,
    /// For the outbox of this account, with [`Talks`](aulora_conversation::Talks): `post`,
    /// `retry` under a new ID, and `discard`. Tell [`Carrier::written`] what `Say::Written`
    /// says.
    pub posts: Vec<Post>,
    /// Nobody needs these any more, by [`Picked::source`](crate::Picked::source).
    pub frees: Vec<String>,
}

/// One for each account.
pub struct Carrier {
    number: u64,
    boards: Boards,
    readers: BTreeMap<String, Reader>,
    /// By the ticket of the request.
    asks: BTreeMap<u64, u64>,
    puts: BTreeMap<u64, u64>,
    /// By the operation.
    acts: BTreeMap<Id, u64>,
}

struct Asking<'a>(&'a mut Accounts, u64);

impl Asker for Asking<'_> {
    type Output = Option<(u64, Vec<Do>)>;

    fn ask<Q: Query>(self, question: &Q) -> Self::Output {
        self.0.ask(self.1, question)
    }
}

struct Changing<'a>(&'a mut Accounts, u64, Clock);

impl Changer for Changing<'_> {
    type Output = Option<(Id, Vec<Do>)>;

    fn change<C: Command>(self, command: &C) -> Self::Output {
        self.0.change(self.1, command, self.2)
    }
}

/// Nobody is signed in there any more, or the system has no chance to give.
fn unsent() -> Failure {
    Failure {
        code: Code::Invalid,
        message: "This couldn’t be sent. Try again.".to_owned(),
        retry_after_ms: None,
    }
}

impl Carrier {
    /// For the account with this number. Nothing if there is none. It can be made at any
    /// time: what the account heard before is looked up here.
    pub fn new(accounts: &mut Accounts, number: u64, now: Clock) -> Option<(Self, Step)> {
        let account = accounts.account(number)?;
        let (boards, first) = Boards::new(account.kept.user.clone());
        let online = account.is_online();
        let mut this = Self {
            number,
            boards,
            readers: BTreeMap::new(),
            asks: BTreeMap::new(),
            puts: BTreeMap::new(),
            acts: BTreeMap::new(),
        };
        let mut outs = VecDeque::from([first]);
        let clock = this.clock(accounts, now);
        if online {
            outs.push_back(this.boards.hear(&News::Link(Link::Online), clock));
        }
        let account = accounts.account(number)?;
        outs.push_back(this.boards.set_rights(account.lists.me(), clock));
        let step = this.carry(accounts, outs, now);
        Some((this, step))
    }

    /// Everything that there is to show.
    pub fn boards(&self) -> &Boards {
        &self.boards
    }

    fn clock(&self, accounts: &Accounts, now: Clock) -> Now {
        let account = accounts.account(self.number);
        let server = account.and_then(|account| account.server_time(now.ticks));
        Now {
            ticks: now.ticks,
            server: server.unwrap_or(now.unix),
        }
    }

    /// Lets a view do something, and does what comes of that.
    pub fn with(
        &mut self,
        accounts: &mut Accounts,
        now: Clock,
        call: impl FnOnce(&mut Boards, Now) -> Out,
    ) -> Step {
        while self.boards.needs_ids() {
            let Some(id) = accounts.new_id() else { break };
            self.boards.supply(id);
        }
        let clock = self.clock(accounts, now);
        let out = call(&mut self.boards, clock);
        self.carry(accounts, VecDeque::from([out]), now)
    }

    /// What [`Accounts::told`] said. What isn't about this account changes nothing.
    pub fn told(&mut self, accounts: &mut Accounts, told: &Told, now: Clock) -> Step {
        let clock = self.clock(accounts, now);
        let mut outs = VecDeque::new();
        match told {
            Told::News { number, news } if *number == self.number => {
                match news {
                    News::Done { op, output } => {
                        if let Some(act) = self.acts.remove(op) {
                            outs.push_back(self.boards.done(act, Ok(output.clone()), clock));
                        }
                    }
                    News::Failed { op, error } => {
                        if let Some(act) = self.acts.remove(op) {
                            outs.push_back(self.boards.done(act, Err(error.clone()), clock));
                        }
                    }
                    news => outs.push_back(self.boards.hear(news, clock)),
                }
                // The lists have used it already.
                let account = accounts.account(self.number);
                let me = account.and_then(|account| account.lists.me());
                outs.push_back(self.boards.set_rights(me, clock));
            }
            Told::Answer {
                number,
                ticket,
                answer,
            } if *number == self.number => {
                if let Some(ask) = self.asks.remove(ticket) {
                    outs.push_back(self.boards.answered(ask, answer.clone(), clock));
                } else if let Some(put) = self.puts.remove(ticket) {
                    let result = answer.as_ref().map(|_| ()).map_err(Clone::clone);
                    outs.push_back(self.boards.arrived(put, result, clock));
                }
            }
            _ => {}
        }
        if outs.is_empty() {
            outs.push_back(self.boards.tick(clock));
        }
        self.carry(accounts, outs, now)
    }

    /// Whether the outbox has a new card or a comment, by the ID of its posting.
    pub fn written(
        &mut self,
        accounts: &mut Accounts,
        id: &Id,
        result: Result<(), String>,
        now: Clock,
    ) -> Step {
        self.with(accounts, now, |boards, now| boards.written(id, result, now))
    }

    /// Everything that the outbox has now, as `Talks::posted` says it. Call it once after a
    /// start, and after each `Say::Posted`.
    pub fn posted(&mut self, accounts: &mut Accounts, all: &[Posted], now: Clock) -> Step {
        self.with(accounts, now, |boards, now| boards.posted(all, now))
    }

    /// What came of a job.
    pub fn back(&mut self, accounts: &mut Accounts, back: Back, now: Clock) -> Step {
        self.with(accounts, now, |boards, now| boards.back(back, now))
    }

    /// The time of [`Step::wake`] is over.
    pub fn tick(&mut self, accounts: &mut Accounts, now: Clock) -> Step {
        self.with(accounts, now, Boards::tick)
    }

    fn carry(&mut self, accounts: &mut Accounts, mut outs: VecDeque<Out>, now: Clock) -> Step {
        let mut step = Step::default();
        let clock = self.clock(accounts, now);
        while let Some(out) = outs.pop_front() {
            step.says.extend(out.says);
            step.wake = out.wake;
            for want in out.wants {
                match want {
                    Want::Store(job) => step.jobs.push(job),
                    Want::Follow { stream, from } => {
                        let found = accounts.follow(self.number, &stream, from, now);
                        if let Some((reader, dos)) = found {
                            step.dos.extend(dos);
                            if let Some(old) = self.readers.insert(stream, reader) {
                                step.dos.extend(accounts.unfollow(self.number, old, now));
                            }
                        }
                    }
                    Want::Leave(stream) => {
                        if let Some(reader) = self.readers.remove(&stream) {
                            step.dos.extend(accounts.unfollow(self.number, reader, now));
                        }
                    }
                    Want::Ask { ask, question } => {
                        match question.give(Asking(accounts, self.number)) {
                            Some((ticket, dos)) => {
                                self.asks.insert(ticket, ask);
                                step.dos.extend(dos);
                            }
                            None => {
                                outs.push_back(self.boards.answered(ask, Err(unsent()), clock));
                            }
                        }
                    }
                    Want::Change { act, act_on } => {
                        match act_on.give(Changing(accounts, self.number, now)) {
                            Some((op, dos)) => {
                                self.acts.insert(op, act);
                                step.dos.extend(dos);
                            }
                            None => outs.push_back(self.boards.done(act, Err(unsent()), clock)),
                        }
                    }
                    Want::Put { put, path, bytes } => {
                        match accounts.put(self.number, path, bytes) {
                            Some((ticket, dos)) => {
                                self.puts.insert(ticket, put);
                                step.dos.extend(dos);
                            }
                            None => outs.push_back(self.boards.arrived(put, Err(unsent()), clock)),
                        }
                    }
                    Want::Names(people) => {
                        step.dos.extend(accounts.ask_names(self.number, people));
                    }
                    Want::Post(post) => step.posts.push(post),
                    Want::Read(read) => step.reads.push(read),
                    Want::Free(source) => step.frees.push(source),
                }
            }
        }
        step
    }
}
