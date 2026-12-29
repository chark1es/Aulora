//! Joins [`Drive`] with an account's connection, so that an app only passes things on. The phones
//! use it as it is, and the desktop through `aulora_feature::Access::run`.

use std::collections::BTreeMap;

use aulora_account::{Account, Accounts, Bytes, Do, Now as Clock, Told};
use aulora_api::{Command, Id, Query};
use aulora_api_client::{News, Reader};
use aulora_client_files::viewer::Can;

use crate::{Asker, Back, Changer, Drive, Job, Now, Out, Part, Read, Say, To, Unfinished, Want};

/// What an app has to do after a call, all of it before the next one. Afterwards take
/// [`Accounts::told`] too, and pass it on.
#[derive(Debug, Default)]
pub struct Step {
    /// For the network.
    pub dos: Vec<Do>,
    /// For the store, in this order, with [`Keeper::run`](crate::Keeper::run).
    pub jobs: Vec<Job>,
    /// For the views, in this order.
    pub says: Vec<Say>,
    /// For the disk, away from the main thread.
    pub disk: Vec<Disk>,
    /// Call [`Drive::tick`] after so many milliseconds. It replaces the last one, also with
    /// nothing.
    pub wake: Option<u64>,
}

impl Step {
    fn join(&mut self, next: Self) {
        self.dos.extend(next.dos);
        self.jobs.extend(next.jobs);
        self.says.extend(next.says);
        self.disk.extend(next.disk);
        self.wake = next.wake;
    }
}

/// Something to do with files of the device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Disk {
    /// See [`Want::Read`].
    Read(Read),
    /// See [`Want::Reserve`].
    Reserve { load: u64, to: To, name: String },
    /// See [`Want::Write`].
    Write(Part),
    /// See [`Want::Look`].
    Look { load: u64, there: Unfinished },
    /// See [`Want::Free`].
    Free(String),
    /// See [`Want::Drop`].
    Drop(Unfinished),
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

/// The files of one account, together with its connection.
pub struct Runner {
    number: u64,
    drive: Drive,
    readers: BTreeMap<String, Reader>,
    /// The account's tickets, and which question of [`Drive`] each is for.
    asks: BTreeMap<u64, u64>,
    acts: BTreeMap<Id, u64>,
}

impl Runner {
    /// For the account with this number, which belongs to `me`.
    pub fn new(accounts: &mut Accounts, number: u64, me: Id, can: Can, now: Clock) -> (Self, Step) {
        let (drive, first) = Drive::new(me, can, accounts.chance());
        let mut this = Self {
            number,
            drive,
            readers: BTreeMap::new(),
            asks: BTreeMap::new(),
            acts: BTreeMap::new(),
        };
        let mut step = this.carry(accounts, first, now);
        // Mostly the connection is there long before somebody opens the files.
        if let Some(epoch) = accounts.account(number).and_then(Account::epoch) {
            let user = this.drive.me().clone();
            let welcome = News::Welcome { epoch, user };
            let next = this.call(accounts, now, |drive, now| drive.hear(&welcome, now));
            step.join(next);
        }
        (this, step)
    }

    pub fn drive(&self) -> &Drive {
        &self.drive
    }

    fn clock(&self, accounts: &Accounts, now: Clock) -> Now {
        let account = accounts.account(self.number);
        let server = account.and_then(|account| account.server_time(now.ticks));
        Now {
            ticks: now.ticks,
            server: server.unwrap_or(now.unix),
        }
    }

    /// Lets a view use the files, and does what comes of that.
    pub fn with<R>(
        &mut self,
        accounts: &mut Accounts,
        now: Clock,
        call: impl FnOnce(&mut Drive, Now) -> (R, Out),
    ) -> (R, Step) {
        let clock = self.clock(accounts, now);
        let (result, out) = call(&mut self.drive, clock);
        (result, self.carry(accounts, out, now))
    }

    /// The same for a call that gives nothing else.
    pub fn call(
        &mut self,
        accounts: &mut Accounts,
        now: Clock,
        call: impl FnOnce(&mut Drive, Now) -> Out,
    ) -> Step {
        let clock = self.clock(accounts, now);
        let out = call(&mut self.drive, clock);
        self.carry(accounts, out, now)
    }

    /// What [`Accounts::told`] said. What isn't about this account changes nothing.
    pub fn told(&mut self, accounts: &mut Accounts, told: &Told, now: Clock) -> Step {
        let clock = self.clock(accounts, now);
        let out = match told {
            Told::News { number, news } if *number == self.number => match news {
                News::Done { op, output } => match self.acts.remove(op) {
                    Some(act) => self.drive.done(act, Ok(output.clone()), clock),
                    None => return self.idle(accounts, now),
                },
                News::Failed { op, error } => match self.acts.remove(op) {
                    Some(act) => self.drive.done(act, Err(error.clone()), clock),
                    None => return self.idle(accounts, now),
                },
                news => self.drive.hear(news, clock),
            },
            Told::Answer {
                number,
                ticket,
                answer,
            } if *number == self.number => match self.asks.remove(ticket) {
                Some(ask) => self.drive.answered(ask, answer.clone(), clock),
                None => return self.idle(accounts, now),
            },
            Told::Fetched {
                number,
                ticket,
                bytes,
            } if *number == self.number => match self.asks.remove(ticket) {
                Some(ask) => self.drive.fetched(ask, bytes.clone(), clock),
                None => return self.idle(accounts, now),
            },
            _ => return self.idle(accounts, now),
        };
        self.carry(accounts, out, now)
    }

    /// Nothing happened, and the time to wake stays the same.
    fn idle(&mut self, accounts: &mut Accounts, now: Clock) -> Step {
        let clock = self.clock(accounts, now);
        let out = self.drive.tick(clock);
        self.carry(accounts, out, now)
    }

    pub fn back(&mut self, accounts: &mut Accounts, back: Back, now: Clock) -> Step {
        self.call(accounts, now, |drive, now| drive.back(back, now))
    }

    pub fn tick(&mut self, accounts: &mut Accounts, now: Clock) -> Step {
        self.call(accounts, now, Drive::tick)
    }

    pub fn read(
        &mut self,
        accounts: &mut Accounts,
        read: &Read,
        bytes: Option<Bytes>,
        now: Clock,
    ) -> Step {
        self.call(accounts, now, |drive, now| drive.read(read, bytes, now))
    }

    /// The app lets the files of this account go, such as with its last window.
    pub fn close(self, accounts: &mut Accounts, now: Clock) -> Vec<Do> {
        let readers = self.readers.into_values();
        let ends = readers.flat_map(|reader| accounts.unfollow(self.number, reader, now));
        ends.collect()
    }

    /// Does what the files want. A request that can't leave, because the account is gone, has no
    /// answer either: everything ends with the account.
    fn carry(&mut self, accounts: &mut Accounts, out: Out, now: Clock) -> Step {
        let number = self.number;
        let mut step = Step {
            says: out.says,
            wake: out.wake,
            ..Step::default()
        };
        for want in out.wants {
            match want {
                Want::Store(job) => step.jobs.push(job),
                Want::Follow(stream) => {
                    if let Some((reader, dos)) = accounts.follow(number, &stream, None, now) {
                        step.dos.extend(dos);
                        if let Some(old) = self.readers.insert(stream, reader) {
                            step.dos.extend(accounts.unfollow(number, old, now));
                        }
                    }
                }
                Want::Leave(stream) => {
                    if let Some(reader) = self.readers.remove(&stream) {
                        step.dos.extend(accounts.unfollow(number, reader, now));
                    }
                }
                Want::Ask { ask, question } => {
                    let sent = question.give(Asking(accounts, number));
                    self.sent(ask, sent, &mut step);
                }
                Want::Send { ask, order } => {
                    let sent = accounts.call(number, order.request());
                    self.sent(ask, sent, &mut step);
                }
                Want::Put { ask, path, bytes } => {
                    let sent = accounts.put(number, path, bytes);
                    self.sent(ask, sent, &mut step);
                }
                Want::Fetch { ask, path, range } => {
                    let sent = accounts.fetch(number, &path, Some(range));
                    self.sent(ask, sent, &mut step);
                }
                Want::Change { act, act_on } => {
                    if let Some((op, dos)) = act_on.give(Changing(accounts, number, now)) {
                        self.acts.insert(op, act);
                        step.dos.extend(dos);
                    }
                }
                Want::Read(read) => step.disk.push(Disk::Read(read)),
                Want::Write(part) => step.disk.push(Disk::Write(part)),
                Want::Reserve { load, to, name } => {
                    step.disk.push(Disk::Reserve { load, to, name });
                }
                Want::Look { load, there } => step.disk.push(Disk::Look { load, there }),
                Want::Free(source) => step.disk.push(Disk::Free(source)),
                Want::Drop(there) => step.disk.push(Disk::Drop(there)),
            }
        }
        step
    }

    fn sent(&mut self, ask: u64, sent: Option<(u64, Vec<Do>)>, step: &mut Step) {
        if let Some((ticket, dos)) = sent {
            self.asks.insert(ticket, ask);
            step.dos.extend(dos);
        }
    }
}
