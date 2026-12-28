//! A [`Notebook`] together with the connections of [`Accounts`]. This does what each
//! [`Want`] says, so that an app only passes things on. It has no thread, clock, network or
//! file either.

use std::collections::{BTreeMap, VecDeque};

use aulora_account::{Account, Accounts, Do, Now as Clock, Told};
use aulora_api::{Code, Command, Failure, Id, Query, access::Addon};
use aulora_api_client::{Link, News, Reader};

use crate::{Asker, Back, Changer, Job, Notebook, Now, Out, Rescued, STREAM, Say, Want};

/// What an app has to do after a call, all of it before the next one. Afterwards take
/// [`Accounts::told`] too, as after every use of the accounts, and pass it on.
#[derive(Debug, Default)]
pub struct Step {
    /// For the network.
    pub dos: Vec<Do>,
    /// For the store, in this order, with [`Keeper::run`](crate::Keeper::run). Give what it
    /// returns to [`Runner::back`].
    pub jobs: Vec<Job>,
    /// For the views, in this order.
    pub says: Vec<Say>,
    /// Call [`Runner::tick`] after so many milliseconds. It replaces the last one, also with
    /// nothing.
    pub wake: Option<u64>,
}

/// One for each account.
pub struct Runner {
    number: u64,
    book: Notebook,
    reader: Option<Reader>,
    /// By the ticket of the accounts.
    asks: BTreeMap<u64, u64>,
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

/// The account is gone, or the system gave no chance for an ID.
fn nobody() -> Failure {
    Failure {
        code: Code::Unavailable,
        message: "This couldn’t be sent. Try again.".into(),
        retry_after_ms: None,
    }
}

impl Runner {
    /// For the account with this number, which belongs to `me`.
    pub fn new(accounts: &mut Accounts, number: u64, me: Id, now: Clock) -> (Self, Step) {
        let (book, first) = Notebook::new(me);
        let mut this = Self {
            number,
            book,
            reader: None,
            asks: BTreeMap::new(),
            acts: BTreeMap::new(),
        };
        let mut step = Step::default();
        this.apply(accounts, first, now, &mut step);
        // The connection can have been there for long.
        if accounts.account(number).is_some_and(Account::is_online) {
            let link = News::Link(Link::Online);
            this.hear(accounts, &link, now, &mut step);
        }
        (this, step)
    }

    /// The account is gone from this device. See [`Notebook::leave`].
    pub fn leave(&mut self) -> Vec<Rescued> {
        self.book.leave()
    }

    pub fn book(&self) -> &Notebook {
        &self.book
    }

    /// The clocks as the notebook has them, for its questions that need one.
    pub fn clock(&self, accounts: &Accounts, now: Clock) -> Now {
        let account = accounts.account(self.number);
        let server = account.and_then(|account| account.server_time(now.ticks));
        Now {
            ticks: now.ticks,
            server: server.unwrap_or(now.unix),
        }
    }

    /// Lets a view use the notes, and does what comes of that. It returns what `call` returns
    /// beside it, such as the number of an act.
    pub fn with<T>(
        &mut self,
        accounts: &mut Accounts,
        now: Clock,
        call: impl FnOnce(&mut Notebook, Now) -> (T, Out),
    ) -> (T, Step) {
        let mut step = Step::default();
        let clock = self.clock(accounts, now);
        let (value, out) = call(&mut self.book, clock);
        self.apply(accounts, out, now, &mut step);
        (value, step)
    }

    /// What [`Accounts::told`] said. What isn't about this account changes nothing.
    pub fn told(&mut self, accounts: &mut Accounts, told: &Told, now: Clock) -> Step {
        let mut step = Step::default();
        match told {
            Told::News { number, news } if *number == self.number => {
                self.hear(accounts, news, now, &mut step);
            }
            Told::Answer {
                number,
                ticket,
                answer,
            } if *number == self.number => {
                if let Some(ask) = self.asks.remove(ticket) {
                    let clock = self.clock(accounts, now);
                    let out = self.book.answered(ask, answer.clone(), clock);
                    self.apply(accounts, out, now, &mut step);
                }
            }
            _ => {}
        }
        // Whatever it was, the timer stays.
        let clock = self.clock(accounts, now);
        let out = self.book.finish(Out::default(), clock);
        self.apply(accounts, out, now, &mut step);
        step
    }

    fn hear(&mut self, accounts: &mut Accounts, news: &News, now: Clock, step: &mut Step) {
        let clock = self.clock(accounts, now);
        let result = match news {
            News::Done { op, output } => Some((op, Ok(output.clone()))),
            News::Failed { op, error } => Some((op, Err(error.clone()))),
            _ => None,
        };
        let out = match result {
            Some((op, result)) => match self.acts.remove(op) {
                Some(act) => self.book.done(act, result, clock),
                None => return,
            },
            None => self.book.hear(news, clock),
        };
        self.apply(accounts, out, now, step);
        // The account has used the news already.
        let Some(lists) = accounts.account(self.number).map(|own| &own.lists) else {
            return;
        };
        let workspace = lists.workspace();
        let addon = workspace.map(|own| own.addons.contains(&Addon::Notes));
        let out = self.book.allow(lists.me(), addon, clock);
        self.apply(accounts, out, now, step);
    }

    /// What came of the jobs, in their order.
    pub fn back(&mut self, accounts: &mut Accounts, backs: Vec<Back>, now: Clock) -> Step {
        let mut step = Step::default();
        let clock = self.clock(accounts, now);
        let out = self.book.back(backs, clock);
        self.apply(accounts, out, now, &mut step);
        step
    }

    pub fn tick(&mut self, accounts: &mut Accounts, now: Clock) -> Step {
        let mut step = Step::default();
        let clock = self.clock(accounts, now);
        let out = self.book.tick(clock);
        self.apply(accounts, out, now, &mut step);
        step
    }

    fn apply(&mut self, accounts: &mut Accounts, out: Out, now: Clock, step: &mut Step) {
        let mut outs = VecDeque::from([out]);
        while let Some(out) = outs.pop_front() {
            step.wake = out.wake;
            for say in out.says {
                if !step.says.contains(&say) {
                    step.says.push(say);
                }
            }
            for want in out.wants {
                let failed = self.want(accounts, want, now, step);
                outs.extend(failed);
            }
        }
    }

    /// What comes of it if it can't be done.
    fn want(
        &mut self,
        accounts: &mut Accounts,
        want: Want,
        now: Clock,
        step: &mut Step,
    ) -> Option<Out> {
        match want {
            Want::Follow(from) => {
                self.unfollow(accounts, now, step);
                let (reader, dos) = accounts.follow(self.number, STREAM, from, now)?;
                self.reader = Some(reader);
                step.dos.extend(dos);
            }
            Want::Unfollow => self.unfollow(accounts, now, step),
            Want::Keep(job) => step.jobs.push(job),
            Want::Ask { ask, question } => match question.give(Asking(accounts, self.number)) {
                Some((ticket, dos)) => {
                    self.asks.insert(ticket, ask);
                    step.dos.extend(dos);
                }
                None => {
                    let clock = self.clock(accounts, now);
                    return Some(self.book.answered(ask, Err(nobody()), clock));
                }
            },
            Want::Change { act, act_on } => {
                match act_on.give(Changing(accounts, self.number, now)) {
                    Some((op, dos)) => {
                        self.acts.insert(op, act);
                        step.dos.extend(dos);
                    }
                    None => {
                        let clock = self.clock(accounts, now);
                        return Some(self.book.done(act, Err(nobody()), clock));
                    }
                }
            }
        }
        None
    }

    fn unfollow(&mut self, accounts: &mut Accounts, now: Clock, step: &mut Step) {
        if let Some(reader) = self.reader.take() {
            step.dos.extend(accounts.unfollow(self.number, reader, now));
        }
    }
}
