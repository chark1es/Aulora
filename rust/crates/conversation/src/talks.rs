//! Every open conversation of one account, together with its store and its connection. This
//! does what each [`Want`] says, so that an app only passes things on.
//!
//! It is told what happened and answers with a [`Step`]. Like everything here it has no
//! thread, clock, file or view.

use std::collections::{BTreeMap, BTreeSet};

use aulora_account::{Accounts, Bytes, Do, Now as Clock, Told};
use aulora_api::{
    Command, Failure, Id, Query,
    attachments::Variant,
    chat::{Heads, Message},
};
use aulora_api_client::{Link, News, Reader};
use aulora_client_chat::{
    Unsent,
    outbox::{Next as Leaving, Posted, Posting},
};
use aulora_client_emoji::{Recent, Tone};

use crate::{
    About, Added, Asker, Change, Changer, Conversation, Fill, Find, Index, Keep, Now, Out, Part,
    Picked, Place, Read, Rescued, Search, Slot, Want,
    conversation::below,
    drawer::{Back, Came, Job, Said, Work},
    files::Files,
};

/// The stream that everyone in a workspace can read.
const WORKSPACE: &str = "workspace";

const UNSAVED: &str = "This message couldn’t be saved. Try again.";

/// What an app has to do after a call, all of it before the next one. Afterwards take
/// [`Accounts::told`] too, as after every use of the accounts, and pass it on.
#[derive(Debug, Default)]
pub struct Step {
    /// For the network.
    pub dos: Vec<Do>,
    /// For the store, in this order, with [`Drawer::run`](crate::Drawer::run).
    pub jobs: Vec<Job>,
    /// For the views, in this order.
    pub says: Vec<Say>,
    /// Call [`Talks::tick`] after so many milliseconds. It replaces the last one, also with
    /// nothing.
    pub wake: Option<u64>,
    /// Read these parts of files that someone added, away from the main thread, and give each
    /// to [`Talks::read`].
    pub reads: Vec<Read>,
    /// Bytes of files that someone looks at or saves, from [`Talks::load`].
    pub parts: Vec<Part>,
    /// Nobody needs these any more, by [`Picked::source`]. A copy can be deleted.
    pub frees: Vec<String>,
}

/// What the views have to show.
#[derive(Clone, Debug, PartialEq)]
pub enum Say {
    /// A list has changed.
    Rows {
        channel: Id,
        place: Place,
        change: Change,
    },
    /// Bring this message into view, and give it the focus.
    Show {
        channel: Id,
        place: Place,
        message: Id,
    },
    /// Go to the end of the list.
    End { channel: Id, place: Place },
    /// Read it out.
    Speak(Box<Message>),
    /// Say why something didn't work.
    Tell(String),
    /// Access has ended, or a message is gone. Offer these words for copying, once.
    Rescue { channel: Id, words: Vec<Rescued> },
    /// Other messages wait to be sent than before.
    Unsent,
    /// The search has other results, or knows more.
    Found,
    /// What someone added to a message is different, or how far it is.
    Added,
    /// More is known of these files. See [`Talks::file`].
    Files(Vec<Id>),
    /// Send what is written there now, as if someone had asked for it again: every question
    /// about its files is answered. See [`Talks::press_send`].
    Send { channel: Id, slot: Slot },
    /// Once after a start: [`Talks::sources`] has all that is still needed.
    Sources,
    /// After [`Talks::pause`]: everything is written down.
    Rested,
    /// The device has this command of [`Talks::post`] now, or why not.
    Written { id: Id, result: Result<(), String> },
    /// [`Talks::posted`] says something else than before.
    Posted,
    /// [`Talks::recent`] is there now, or different.
    Recent,
}

/// Of the emojis.
enum Chosen {
    Emoji { emoji: String, name: String },
    Tone(Option<Tone>),
}

impl Chosen {
    fn mark(&self, recent: &mut Recent) {
        match self {
            Self::Emoji { emoji, name } => recent.used(emoji, name),
            Self::Tone(tone) => recent.tone = *tone,
        }
    }
}

/// What a press on Send means, from [`Talks::press_send`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pressed {
    /// Nothing is in the way. Send it now.
    Send,
    /// Give this file's question the focus.
    Asks(u64),
    /// It was the second press, so the message doesn't leave by itself any more.
    TakenBack,
}

struct Talk {
    talk: Conversation,
    reader: Option<Reader>,
    /// When to call its `tick`.
    wake: Option<u64>,
}

/// Whose answer it is.
enum Asked {
    Talk(Id, u64),
    Heads,
    Index,
    Search(u64),
}

/// Whether the store has been asked what has to leave.
#[derive(Clone, Copy, Default, PartialEq)]
enum Pump {
    #[default]
    Idle,
    Asked,
    /// Something came up meanwhile, so it has to be asked again.
    Again,
}

/// One for each account.
pub struct Talks {
    number: u64,
    me: Id,
    talks: BTreeMap<Id, Talk>,
    /// Text of conversations that nobody has open any more. It goes below a draft that the
    /// store still looks for.
    late: BTreeMap<Id, BTreeMap<Slot, String>>,
    asks: BTreeMap<u64, Asked>,
    acts: BTreeMap<Id, (Id, u64)>,
    /// That of the connection while it is there.
    epoch: Option<i64>,
    unsent: Vec<Unsent>,
    pump: Pump,
    /// When something may be due again.
    again: Option<u64>,
    index: Index,
    index_reader: Option<(Id, Reader)>,
    index_wake: Option<u64>,
    search: Search,
    files: Files,
    /// What the outbox has of `unsent`.
    outbox: Vec<Unsent>,
    /// The commands in it that aren't messages.
    posted: Vec<Posted>,
    recent: Recent,
    /// What someone chose before the store had answered. Nothing once it has.
    early: Option<Vec<Chosen>>,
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

impl Talks {
    /// For the account with this number, which belongs to `me`.
    pub fn new(number: u64, me: Id) -> (Self, Step) {
        let files = Files::new(number, &me);
        let first = files.first();
        let this = Self {
            number,
            me,
            talks: BTreeMap::new(),
            late: BTreeMap::new(),
            asks: BTreeMap::new(),
            acts: BTreeMap::new(),
            epoch: None,
            unsent: vec![],
            pump: Pump::Idle,
            again: None,
            index: Index::default(),
            index_reader: None,
            index_wake: None,
            search: Search::default(),
            files,
            outbox: vec![],
            posted: vec![],
            recent: Recent::default(),
            early: Some(vec![]),
        };
        let step = Step {
            jobs: vec![Job(Work::Refresh), first, Job(Work::Recent)],
            ..Step::default()
        };
        (this, step)
    }

    pub fn get(&self, channel: &Id) -> Option<&Conversation> {
        self.talks.get(channel).map(|talk| &talk.talk)
    }

    /// Everything that waits to be sent, in order.
    pub fn unsent(&self) -> &[Unsent] {
        &self.unsent
    }

    /// What is written in the conversations that are open, and not sent. The store has the
    /// others: see [`has_unsent_words`](crate::has_unsent_words).
    pub fn written(&self) -> impl Iterator<Item = &str> {
        let late = self.late.values().flat_map(BTreeMap::values);
        let late = late.map(String::as_str);
        let open = self.talks.values().flat_map(|talk| talk.talk.written());
        open.chain(late.filter(|text| !text.trim().is_empty()))
    }

    pub fn search(&self) -> &Search {
        &self.search
    }

    /// How many channels the search knows in full, and how many there are.
    pub fn searched(&self) -> (usize, usize) {
        self.index.progress()
    }

    fn clock(&self, accounts: &Accounts, now: Clock) -> Now {
        let account = accounts.account(self.number);
        let server = account.and_then(|account| account.server_time(now.ticks));
        Now {
            ticks: now.ticks,
            server: server.unwrap_or(now.unix),
        }
    }

    /// Opens a conversation, for its first view. Others share it.
    pub fn open(&mut self, accounts: &mut Accounts, channel: &Id, now: Clock) -> Step {
        let mut step = Step::default();
        if accounts.account(self.number).is_some() && !self.talks.contains_key(channel) {
            let (mut talk, first) = Conversation::new(channel.clone(), self.me.clone());
            talk.waits(&self.unsent);
            talk.attached(self.files.slots(channel));
            talk.wait_again(self.late.remove(channel).unwrap_or_default());
            let talk = Talk {
                talk,
                reader: None,
                wake: None,
            };
            self.talks.insert(channel.clone(), talk);
            self.apply(accounts, channel, first, now, &mut step);
        }
        self.finish(step, now)
    }

    /// The last view of a conversation is gone. What someone wrote in it is kept.
    pub fn close(&mut self, accounts: &mut Accounts, channel: &Id, now: Clock) -> Step {
        let mut step = Step::default();
        if let Some(mut talk) = self.talks.remove(channel) {
            let late = talk.talk.leave_waiting();
            if !late.is_empty() {
                self.late.insert(channel.clone(), late);
            }
            if let Some(reader) = talk.reader {
                step.dos = accounts.unfollow(self.number, reader, now);
            }
            let own = |asked: &Asked| matches!(asked, Asked::Talk(of, _) if of == channel);
            self.asks.retain(|_, asked| !own(asked));
            self.acts.retain(|_, (of, _)| of != channel);
        }
        self.finish(step, now)
    }

    /// Lets a view use its conversation, and does what comes of that. Nothing happens if it
    /// isn't open.
    pub fn with(
        &mut self,
        accounts: &mut Accounts,
        channel: &Id,
        now: Clock,
        call: impl FnOnce(&mut Conversation, Now) -> Out,
    ) -> Step {
        let mut step = Step::default();
        let clock = self.clock(accounts, now);
        if let Some(talk) = self.talks.get_mut(channel) {
            let out = call(&mut talk.talk, clock);
            self.apply(accounts, channel, out, now, &mut step);
        }
        self.finish(step, now)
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
                let step = &mut step;
                if self.files.answered(accounts, *ticket, answer, now, step) {
                    self.go_files(accounts, now, step);
                } else {
                    self.answered(accounts, *ticket, answer.clone(), now, step);
                }
            }
            Told::Fetched {
                number,
                ticket,
                bytes,
            } if *number == self.number => {
                self.files.fetched(accounts, *ticket, bytes, now, &mut step);
            }
            _ => {}
        }
        self.finish(step, now)
    }

    fn hear(&mut self, accounts: &mut Accounts, news: &News, now: Clock, step: &mut Step) {
        let clock = self.clock(accounts, now);
        match news {
            News::Welcome { epoch, .. } => {
                self.epoch = Some(*epoch);
                step.jobs.push(Job(Work::Authorize));
                self.pump(now, step);
                self.files.online(accounts, now, step);
                self.go_files(accounts, now, step);
            }
            News::Link(link) if *link != Link::Online => {
                self.epoch = None;
                self.again = None;
                self.files.offline();
                step.says.push(Say::Added);
                step.jobs.push(Job(Work::Offline));
            }
            News::Done { op, output } => {
                self.settled(accounts, op, Said::Done(output.clone()), now, step);
            }
            News::Failed { op, error } => {
                self.settled(accounts, op, Said::Failed(error.clone()), now, step);
            }
            News::Absent { op } => self.settled(accounts, op, Said::Absent, now, step),
            _ => {}
        }
        if let News::Closed { stream, .. } = news {
            let channel = stream.strip_prefix("chat:").and_then(Id::new);
            // Everything about the workspace goes with it. An open conversation has its own
            // words to rescue first, and says itself what the store has to forget.
            if stream == WORKSPACE {
                step.jobs
                    .push(Job(Work::Leave(format!("user:{}", self.me))));
                // An answer that is on its way is for nobody any more either.
                self.search.find("", vec![]);
                self.files.leave(accounts, None, now, step);
                step.says.push(Say::Found);
            } else if channel.as_ref().is_none_or(|id| self.get(id).is_none()) {
                step.jobs.push(Job(Work::Purge(stream.clone())));
            }
            if let Some(channel) = channel {
                self.search.forget(&channel);
                self.files.leave(accounts, Some(&channel), now, step);
                step.says.push(Say::Found);
            }
        }
        for channel in self.talks.keys().cloned().collect::<Vec<_>>() {
            let Some(talk) = self.talks.get_mut(&channel) else {
                continue;
            };
            let out = talk.talk.hear(news, clock);
            self.apply(accounts, &channel, out, now, step);
        }
        if matches!(news, News::Closed { .. }) {
            // Only now, so that a conversation could hand its unsent words back.
            self.go_files(accounts, now, step);
        }
        let (fills, wake) = self.index.hear(news, clock);
        self.fill(accounts, fills, wake, now, step);
    }

    /// The server has answered a change, or a message that was on its way.
    fn settled(
        &mut self,
        accounts: &mut Accounts,
        op: &Id,
        said: Said,
        now: Clock,
        step: &mut Step,
    ) {
        if self.files.settled(accounts, op, &said, now, step) {
            self.go_files(accounts, now, step);
        } else if let Some((channel, act)) = self.acts.remove(op) {
            let result = match said {
                Said::Failed(failure) => Err(failure),
                Said::Done(_) | Said::Absent => Ok(()),
            };
            let clock = self.clock(accounts, now);
            if let Some(talk) = self.talks.get_mut(&channel) {
                let out = talk.talk.done(act, result, clock);
                self.apply(accounts, &channel, out, now, step);
            }
        } else if self.unsent.iter().any(|unsent| unsent.id == *op)
            || self.posted.iter().any(|posted| posted.id == *op)
        {
            let op = op.clone();
            let now = now.ticks;
            step.jobs.push(Job(Work::Answered { op, said, now }));
        }
    }

    fn answered(
        &mut self,
        accounts: &mut Accounts,
        ticket: u64,
        answer: Result<String, Failure>,
        now: Clock,
        step: &mut Step,
    ) {
        let clock = self.clock(accounts, now);
        match self.asks.remove(&ticket) {
            Some(Asked::Talk(channel, ask)) => {
                if let Some(talk) = self.talks.get_mut(&channel) {
                    let out = talk.talk.answered(ask, answer, clock);
                    self.apply(accounts, &channel, out, now, step);
                }
            }
            Some(Asked::Heads) => {
                let (fills, wake) = self.index.headed(answer, clock);
                self.fill(accounts, fills, wake, now, step);
            }
            Some(Asked::Index) => {
                let (fills, wake) = self.index.answered(answer, clock);
                self.fill(accounts, fills, wake, now, step);
            }
            Some(Asked::Search(ask)) => {
                self.search.answered(ask, answer);
                step.says.push(Say::Found);
            }
            None => {}
        }
    }

    /// What came of jobs, in their order.
    pub fn back(&mut self, accounts: &mut Accounts, backs: Vec<Back>, now: Clock) -> Step {
        let mut step = Step::default();
        for back in backs {
            self.came(accounts, back.0, now, &mut step);
        }
        self.finish(step, now)
    }

    fn came(&mut self, accounts: &mut Accounts, came: Came, now: Clock, step: &mut Step) {
        let clock = self.clock(accounts, now);
        let mut to =
            |this: &mut Self, channel: Id, call: &mut dyn FnMut(&mut Conversation) -> Out| {
                if let Some(talk) = this.talks.get_mut(&channel) {
                    let out = call(&mut talk.talk);
                    this.apply(accounts, &channel, out, now, step);
                }
            };
        match came {
            Came::Opened(channel, mut kept) => {
                to(self, channel, &mut |talk| talk.opened(kept.take(), clock));
            }
            Came::Draft(channel, slot, text) => {
                let late = self.late.get_mut(&channel);
                if let Some(added) = late.and_then(|late| late.remove(&slot)) {
                    let text = below(&text, &added);
                    let keep = Keep::Draft { slot, text };
                    step.jobs.push(Job(Work::Keep(channel, keep)));
                    return;
                }
                let mut found = Some((slot, text));
                to(self, channel, &mut |talk| match found.take() {
                    Some((slot, text)) => talk.found_draft(slot, text, clock),
                    None => Out::default(),
                });
                // Something in it may have waited for its text.
                self.go_files(accounts, now, step);
            }
            Came::Unfinished(channel, found) => {
                to(self, channel, &mut |talk| {
                    talk.found_unfinished(&found, clock)
                });
            }
            Came::Older {
                channel,
                ask,
                mut found,
            } => to(self, channel, &mut |talk| {
                talk.found_older(ask, found.take(), clock)
            }),
            Came::Saved {
                channel,
                id,
                result,
            } => {
                if self.files.holds(&id) {
                    // Its words are kept there, whatever came of this.
                    self.files.saved(&id, result, step);
                    self.go_files(accounts, now, step);
                } else {
                    to(self, channel, &mut |talk| {
                        talk.saved(&id, result.map_err(str::to_owned), clock)
                    });
                }
                self.pump(now, step);
            }
            Came::Retried(result) => {
                if let Err(why) = result {
                    step.says.push(Say::Tell(why.to_owned()));
                }
                self.pump(now, step);
            }
            Came::Posted { id, result } => {
                let result = result.map_err(str::to_owned);
                step.says.push(Say::Written { id, result });
                self.pump(now, step);
            }
            Came::Recent(text) => {
                self.recent = Recent::from_text(text.as_deref());
                let early = self.early.take().unwrap_or_default();
                for chosen in &early {
                    chosen.mark(&mut self.recent);
                }
                if !early.is_empty() {
                    step.jobs.push(Job(Work::KeepRecent(self.recent.to_text())));
                }
                step.says.push(Say::Recent);
            }
            Came::Unsent(unsent, posted) => {
                if self.posted != posted {
                    self.posted = posted;
                    step.says.push(Say::Posted);
                }
                self.outbox = unsent;
                self.gather(step);
            }
            Came::Files(waiting) => {
                self.files.found(*waiting, step);
                self.go_files(accounts, now, step);
            }
            Came::KeptFiles {
                messages,
                kept,
                rests,
            } => {
                let mut jobs = vec![];
                for (channel, id, slot) in messages {
                    if kept {
                        // Only now, so that a crash can leave the words twice, but never not
                        // at all. Someone can have gone on writing.
                        let text = self.get(&channel).map(|talk| talk.draft(&slot).to_owned());
                        let text = text.unwrap_or_default();
                        let draft = Keep::Draft { slot, text };
                        jobs.push(Job(Work::Keep(channel.clone(), draft)));
                    } else if self.files.holds(&id) {
                        self.files.unhold(&id);
                    } else {
                        // The outbox has it already.
                        continue;
                    }
                    let result = || kept.then_some(()).ok_or_else(|| UNSAVED.to_owned());
                    to(self, channel, &mut |talk| talk.saved(&id, result(), clock));
                }
                step.jobs.extend(jobs);
                if !kept {
                    self.go_files(accounts, now, step);
                }
                if rests {
                    step.says.push(Say::Rested);
                }
            }
            Came::Leave {
                epoch,
                now: leaving,
                again,
            } => {
                self.leave(accounts, epoch, leaving, now, step);
                self.again = again.map(|again| now.ticks + again.as_millis() as u64);
                if std::mem::take(&mut self.pump) == Pump::Again {
                    self.pump(now, step);
                }
            }
            Came::Answered => self.pump(now, step),
            Came::Cursor(channel, from) => self.index_follows(accounts, channel, from, now, step),
            Came::Next(next, progress) => {
                let before = self.index.progress();
                let (fills, wake) = self.index.next(next, progress, clock);
                if self.index.progress() != before {
                    step.says.push(Say::Found);
                }
                self.fill(accounts, fills, wake, now, step);
            }
            Came::Looked(ask, found) => {
                let find = self.search.looked(ask, found);
                self.find(accounts, find, step);
                step.says.push(Say::Found);
            }
        }
    }

    /// The time of [`Step::wake`] is over.
    pub fn tick(&mut self, accounts: &mut Accounts, now: Clock) -> Step {
        let mut step = Step::default();
        let clock = self.clock(accounts, now);
        let over = |at: Option<u64>| at.is_some_and(|at| at <= now.ticks);
        let due: Vec<Id> = self
            .talks
            .iter()
            .filter(|(_, talk)| over(talk.wake))
            .map(|(channel, _)| channel.clone())
            .collect();
        for channel in due {
            if let Some(talk) = self.talks.get_mut(&channel) {
                let out = talk.talk.tick(clock);
                self.apply(accounts, &channel, out, now, &mut step);
            }
        }
        if over(self.again) {
            self.again = None;
            self.pump(now, &mut step);
        }
        if over(self.index_wake) {
            let (fills, wake) = self.index.tick(clock);
            self.fill(accounts, fills, wake, now, &mut step);
        }
        if over(self.files.wake()) {
            self.files.tick(accounts, now, &mut step);
            self.go_files(accounts, now, &mut step);
        }
        self.finish(step, now)
    }

    /// Everything that waits, also for its files. Those come last, as they leave last.
    fn gather(&mut self, step: &mut Step) {
        // For a moment one can be in both.
        let mut unsent = self.outbox.clone();
        let held = self.files.unsent();
        unsent.extend(held.filter(|held| self.outbox.iter().all(|it| it.id != held.id)));
        if self.unsent != unsent {
            self.unsent = unsent;
            for talk in self.talks.values_mut() {
                talk.talk.waits(&self.unsent);
            }
            step.says.push(Say::Unsent);
        }
    }

    /// Lets everything about files go on that can, after every change.
    fn go_files(&mut self, accounts: &mut Accounts, now: Clock, step: &mut Step) {
        // After a restart someone can answer before the conversation is open, or before its draft
        // has come from the store.
        let talks = &self.talks;
        let granted = self.files.granted(|channel, slot, text| {
            let talk = talks.get(channel);
            talk.is_some_and(|talk| text.is_empty() || talk.talk.has_draft(slot))
        });
        for (channel, slot, text) in granted {
            let talk = self.get(&channel);
            // Otherwise half a sentence could leave with the last answer.
            let is_same = talk.is_some_and(|talk| talk.draft(&slot) == text);
            // Without the file nothing may be left of it.
            let is_empty = text.trim().is_empty() && !self.files.is_attached(&channel, &slot);
            if is_same && !is_empty {
                step.says.push(Say::Send { channel, slot });
            }
        }
        self.files.drive(accounts, now, step);
        for (channel, talk) in &mut self.talks {
            talk.talk.attached(self.files.slots(channel));
        }
        self.gather(step);
    }

    fn apply(
        &mut self,
        accounts: &mut Accounts,
        channel: &Id,
        out: Out,
        now: Clock,
        step: &mut Step,
    ) {
        if let Some(talk) = self.talks.get_mut(channel) {
            talk.wake = out.wake.map(|after| now.ticks + after);
        }
        let own = || channel.clone();
        // Whether its message waits for files.
        let mut held = false;
        step.says
            .extend(out.rows.into_iter().map(|(place, change)| Say::Rows {
                channel: own(),
                place,
                change,
            }));
        for want in out.wants {
            let job = match want {
                Want::Open => Work::Open(own()),
                Want::Draft(slot) => Work::Draft(own(), slot),
                Want::Unfinished => Work::Unfinished(own()),
                Want::Older { ask, before } => Work::Older {
                    channel: own(),
                    ask,
                    before,
                },
                Want::Keep(keep) => Work::Keep(own(), keep),
                Want::Send {
                    id,
                    message,
                    copy,
                    slot: Some(slot),
                } if self.files.is_attached(channel, &slot) => {
                    held = true;
                    self.files.hold(id, *message, copy, &slot);
                    continue;
                }
                Want::Send {
                    id,
                    message,
                    copy,
                    slot,
                } => Work::Send {
                    id,
                    message,
                    copy,
                    slot,
                },
                Want::Follow(from) => {
                    let stream = format!("chat:{channel}");
                    if let Some((reader, dos)) = accounts.follow(self.number, &stream, from, now)
                        && let Some(talk) = self.talks.get_mut(channel)
                    {
                        step.dos.extend(dos);
                        // Only after the new one, so that the stream goes on.
                        if let Some(old) = talk.reader.replace(reader) {
                            step.dos.extend(accounts.unfollow(self.number, old, now));
                        }
                    }
                    continue;
                }
                Want::Ask { ask, question } => {
                    if let Some((ticket, dos)) = question.give(Asking(accounts, self.number)) {
                        self.asks.insert(ticket, Asked::Talk(own(), ask));
                        step.dos.extend(dos);
                    }
                    continue;
                }
                Want::Change { act, act_on } => {
                    if let Some((op, dos)) = act_on.give(Changing(accounts, self.number, now)) {
                        self.acts.insert(op, (own(), act));
                        step.dos.extend(dos);
                    }
                    continue;
                }
                Want::Signal(typing) => {
                    let stream = format!("chat:{channel}");
                    if let Ok(data) = serde_json::to_value(typing) {
                        let dos = accounts.signal(self.number, &stream, "typing", data, now);
                        step.dos.extend(dos);
                    }
                    continue;
                }
                Want::Show { place, message } => {
                    step.says.push(Say::Show {
                        channel: own(),
                        place,
                        message,
                    });
                    continue;
                }
                Want::End(place) => {
                    let channel = own();
                    step.says.push(Say::End { channel, place });
                    continue;
                }
                Want::Speak(message) => {
                    step.says.push(Say::Speak(message));
                    continue;
                }
                Want::Tell(text) => {
                    step.says.push(Say::Tell(text));
                    continue;
                }
                Want::Rescue(words) => {
                    let channel = own();
                    step.says.push(Say::Rescue { channel, words });
                    continue;
                }
            };
            step.jobs.push(Job(job));
        }
        if held {
            self.go_files(accounts, now, step);
        }
    }

    // Sending.

    /// Asks the store what has to leave. Never twice at a time.
    fn pump(&mut self, now: Clock, step: &mut Step) {
        let Some(epoch) = self.epoch else { return };
        if self.pump == Pump::Idle {
            self.pump = Pump::Asked;
            let now = now.ticks;
            step.jobs.push(Job(Work::Due { epoch, now }));
        } else {
            self.pump = Pump::Again;
        }
    }

    fn leave(
        &mut self,
        accounts: &mut Accounts,
        epoch: i64,
        leaving: Vec<Leaving>,
        now: Clock,
        step: &mut Step,
    ) {
        if leaving.is_empty() {
            return;
        }
        let mut count = 0;
        // What was found for an earlier connection goes back. The store has rules of its own for
        // what may leave first on a new one.
        let own = |_: &&Leaving| self.epoch == Some(epoch);
        for next in leaving.iter().take_while(own) {
            let call = next.call.clone();
            let dos = if next.check {
                accounts.check(self.number, call, now)
            } else {
                accounts.transmit(self.number, call, now)
            };
            // Too many are on their way, or the connection is gone.
            if dos.is_empty() {
                break;
            }
            step.dos.extend(dos);
            count += 1;
        }
        step.jobs.push(Job(Work::Left { leaving, count }));
    }

    /// Tries a failed message again, as a new one with the ID `id`.
    pub fn retry(&mut self, accounts: &mut Accounts, failed: Id, id: Id, now: Clock) -> Step {
        let mut step = Step::default();
        if self.files.holds(&failed) {
            self.files.retry(&failed);
            self.go_files(accounts, now, &mut step);
        } else {
            step.jobs.push(Job(Work::Retry { failed, id }));
        }
        self.finish(step, now)
    }

    /// Gives up a message that failed.
    pub fn discard(&mut self, accounts: &mut Accounts, id: Id, now: Clock) -> Step {
        let mut step = Step::default();
        if self.files.holds(&id) {
            self.files.give_up(accounts, &id, now, &mut step);
            self.go_files(accounts, now, &mut step);
        } else {
            step.jobs.push(Job(Work::Discard(id)));
        }
        self.finish(step, now)
    }

    // Other commands that have to survive a crash.

    /// Stores a command, and sends it until the server has answered, also after a restart.
    /// [`Say::Written`] says whether the device has it. Those of one stream leave in their
    /// order. What came of it shows in its stream, and [`Talks::posted`] has it until then.
    pub fn post(&mut self, posting: Posting, now: Clock) -> Step {
        let step = Step {
            jobs: vec![Job(Work::Post(Box::new(posting)))],
            ..Step::default()
        };
        self.finish(step, now)
    }

    /// Commands that the server doesn't have yet, and those that it refused, with the reason.
    /// [`Talks::retry`] and [`Talks::discard`] are for those too.
    pub fn posted(&self) -> &[Posted] {
        &self.posted
    }

    // Emojis.

    /// The emojis that this person used last on this device, and their skin tone. Empty until
    /// the store has answered. [`Say::Recent`] says when that is.
    pub fn recent(&self) -> &Recent {
        &self.recent
    }

    /// Someone has chosen this emoji, for a message or a reaction. `name` is what a screen
    /// reader says for it, from the picker or [`Recent::quick`].
    pub fn used(&mut self, emoji: &str, name: &str, now: Clock) -> Step {
        let (emoji, name) = (emoji.to_owned(), name.to_owned());
        self.choose(Chosen::Emoji { emoji, name }, now)
    }

    /// The skin tone for every emoji that takes one, until someone chooses another.
    pub fn set_tone(&mut self, tone: Option<Tone>, now: Clock) -> Step {
        self.choose(Chosen::Tone(tone), now)
    }

    fn choose(&mut self, chosen: Chosen, now: Clock) -> Step {
        let mut step = Step::default();
        let before = self.recent.clone();
        chosen.mark(&mut self.recent);
        if let Some(early) = &mut self.early {
            // The store has older ones, which must not be lost.
            early.push(chosen);
        } else if self.recent != before {
            step.jobs.push(Job(Work::KeepRecent(self.recent.to_text())));
        }
        if self.recent != before {
            step.says.push(Say::Recent);
        }
        self.finish(step, now)
    }

    // Files. A message can be sent before its files are there. It waits for them, also after a
    // restart, and later messages don't wait for it.

    /// The files that someone has added in this place.
    pub fn added(&self, channel: &Id, slot: &Slot) -> Vec<Added> {
        self.files.added(channel, slot)
    }

    /// Whether this file still belongs to a message that isn't sent yet.
    pub fn has(&self, file: u64) -> bool {
        self.files.has(file)
    }

    /// The files that an unsent message waits for. Empty for any other.
    pub fn waits_for(&self, message: &Id) -> Vec<Added> {
        self.files.with(message)
    }

    /// The largest file that the server takes. Nothing until it has said so.
    pub fn largest(&self) -> Option<u64> {
        self.files.largest()
    }

    /// Asks for it anew, such as when someone begins to choose a file. An owner can change it.
    pub fn ask_largest(&mut self, accounts: &mut Accounts, now: Clock) -> Step {
        self.change_files(accounts, now, |files, accounts, step| {
            files.ask_largest(accounts, step);
        })
    }

    /// Someone adds a file. It shows at once, and [`Talks::picked`] follows as soon as the app
    /// has it, or [`Talks::lost`]. Nothing if the message is full, which is said.
    pub fn add(
        &mut self,
        accounts: &mut Accounts,
        channel: &Id,
        slot: &Slot,
        name: String,
        now: Clock,
    ) -> (Option<u64>, Step) {
        let mut step = Step::default();
        let file = self.files.add(accounts, channel, slot, name, &mut step);
        self.go_files(accounts, now, &mut step);
        (file, self.finish(step, now))
    }

    /// The app has the file now. Also for one that failed, if someone chooses it again.
    pub fn picked(
        &mut self,
        accounts: &mut Accounts,
        file: u64,
        picked: Picked,
        now: Clock,
    ) -> Step {
        self.change_files(accounts, now, |files, _, step| {
            files.picked(file, picked, false, step);
        })
    }

    /// The same for one that may say where it was taken, if the app couldn't take that out.
    /// It stays here with [`Going::Asks`](crate::Going::Asks), also after a restart, and so
    /// does a message with it, until someone calls [`Talks::send_anyway`] or
    /// [`Talks::remove`].
    pub fn ask_about(
        &mut self,
        accounts: &mut Accounts,
        file: u64,
        picked: Picked,
        now: Clock,
    ) -> Step {
        self.change_files(accounts, now, |files, _, step| {
            files.picked(file, picked, true, step);
        })
    }

    /// Someone sends such a file all the same. The answer counts for this one file.
    pub fn send_anyway(&mut self, accounts: &mut Accounts, file: u64, now: Clock) -> Step {
        self.change_files(accounts, now, |files, _, step| {
            files.send_anyway(file);
            step.says.push(Say::Added);
        })
    }

    /// The first file in this place that somebody has to answer for.
    pub fn question(&self, channel: &Id, slot: &Slot) -> Option<u64> {
        self.files.question(channel, slot)
    }

    /// Call it for each press on Send, before anything else, and do what it says. While a file
    /// has an open question, everything stays in the field. [`Say::Send`] comes after the last
    /// answer. A second press takes that back, and so does a change of the text: whoever goes
    /// on writing presses Send again.
    pub fn press_send(
        &mut self,
        accounts: &mut Accounts,
        channel: &Id,
        slot: &Slot,
        now: Clock,
    ) -> (Pressed, Step) {
        let wished = self.is_wanted(channel, slot);
        let text = self.get(channel).map(|talk| talk.draft(slot).to_owned());
        let pressed = match self.files.question(channel, slot) {
            None => Pressed::Send,
            Some(_) if wished => Pressed::TakenBack,
            Some(file) => Pressed::Asks(file),
        };
        let step = match pressed {
            Pressed::Send => self.finish(Step::default(), now),
            Pressed::TakenBack => self.take_back(accounts, channel, slot, now),
            Pressed::Asks(_) => self.change_files(accounts, now, |files, _, step| {
                files.wish(channel, slot, text.unwrap_or_default());
                step.says.push(Say::Added);
            }),
        };
        (pressed, step)
    }

    /// They changed their mind, such as with Escape on the question. The question stays.
    pub fn take_back(
        &mut self,
        accounts: &mut Accounts,
        channel: &Id,
        slot: &Slot,
        now: Clock,
    ) -> Step {
        self.change_files(accounts, now, |files, _, step| {
            files.take_back(channel, slot);
            step.says.push(Say::Added);
        })
    }

    /// Whether what is written there leaves by itself after the last answer.
    pub fn is_wanted(&self, channel: &Id, slot: &Slot) -> bool {
        let wished = self.files.wished(channel, slot);
        wished.is_some() && wished == self.get(channel).map(|talk| talk.draft(slot))
    }

    /// The app couldn't get the file. `why` is for the person.
    pub fn lost(&mut self, accounts: &mut Accounts, file: u64, why: String, now: Clock) -> Step {
        self.change_files(accounts, now, |files, _, step| {
            files.lost(file, why);
            step.says.push(Say::Added);
        })
    }

    /// Tries a file again that failed.
    pub fn send_again(&mut self, accounts: &mut Accounts, file: u64, now: Clock) -> Step {
        self.change_files(accounts, now, |files, _, step| {
            files.again(file);
            step.says.push(Say::Added);
        })
    }

    /// Takes a file away. A message that waits for it goes without it.
    pub fn remove(&mut self, accounts: &mut Accounts, file: u64, now: Clock) -> Step {
        self.change_files(accounts, now, |files, accounts, step| {
            files.remove(accounts, file, now, step);
        })
    }

    /// What the app read for one of [`Step::reads`]. Nothing if it can't read that any more.
    pub fn read(
        &mut self,
        accounts: &mut Accounts,
        read: &Read,
        bytes: Option<Bytes>,
        now: Clock,
    ) -> Step {
        self.change_files(accounts, now, |files, accounts, step| {
            files.read(accounts, read, bytes, now, step);
        })
    }

    /// All that is still needed, by [`Picked::source`]. Complete after [`Say::Sources`].
    pub fn sources(&self) -> impl Iterator<Item = &str> {
        self.files.sources()
    }

    /// Whether anything is still being sent or loaded.
    pub fn is_busy(&self) -> bool {
        self.files.is_busy()
            || self.outbox.iter().any(|unsent| unsent.failed.is_none())
            || self.posted.iter().any(|posted| posted.failed.is_none())
    }

    /// The system is about to stop the app. No new part leaves, and one that breaks off isn't
    /// a failure. [`Say::Rested`] follows once everything is written down.
    pub fn pause(&mut self, accounts: &mut Accounts, now: Clock) -> Step {
        self.change_files(accounts, now, |files, _, _| files.pause())
    }

    pub fn go_on(&mut self, accounts: &mut Accounts, now: Clock) -> Step {
        self.change_files(accounts, now, |files, _, _| files.go_on())
    }

    /// What is known of a file in a message.
    pub fn file(&self, file: &Id) -> About<'_> {
        self.files.about(file)
    }

    /// Finds out about the files of messages in this channel. [`Say::Files`] follows.
    pub fn describe(
        &mut self,
        accounts: &mut Accounts,
        channel: &Id,
        files: Vec<Id>,
        now: Clock,
    ) -> Step {
        let mut step = Step::default();
        self.files.describe(accounts, channel, files, &mut step);
        self.finish(step, now)
    }

    /// Loads a file, or the small picture of it. [`Step::parts`] brings it, under the number
    /// that this returns.
    pub fn load(
        &mut self,
        accounts: &mut Accounts,
        file: &Id,
        variant: Variant,
        now: Clock,
    ) -> (u64, Step) {
        let mut step = Step::default();
        let load = self.files.load(accounts, file, variant, now, &mut step);
        (load, self.finish(step, now))
    }

    /// The app is done with the last part, so the next one can come.
    pub fn wrote(&mut self, accounts: &mut Accounts, load: u64, now: Clock) -> Step {
        let mut step = Step::default();
        self.files.fetch(accounts, load, now, &mut step);
        self.finish(step, now)
    }

    /// Nobody wants the rest any more.
    pub fn stop(&mut self, load: u64) {
        self.files.stop(load);
    }

    fn change_files(
        &mut self,
        accounts: &mut Accounts,
        now: Clock,
        change: impl FnOnce(&mut Files, &mut Accounts, &mut Step),
    ) -> Step {
        let mut step = Step::default();
        change(&mut self.files, accounts, &mut step);
        self.go_files(accounts, now, &mut step);
        self.finish(step, now)
    }

    // The search.

    /// Fills the index of the search. See [`Index::run`] and [`Index::set_slow`].
    pub fn read_ahead(
        &mut self,
        accounts: &mut Accounts,
        channels: Vec<(Id, Option<i64>)>,
        slow: bool,
        now: Clock,
    ) -> Step {
        let mut step = Step::default();
        if self.epoch.is_some() {
            let clock = self.clock(accounts, now);
            let open: BTreeSet<Id> = self.talks.keys().cloned().collect();
            self.index.set_slow(slow, clock);
            let (fills, wake) = self.index.run(channels, open, clock);
            self.fill(accounts, fills, wake, now, &mut step);
        }
        self.finish(step, now)
    }

    /// Stops that, such as when nobody searches any more. What is in the index stays.
    pub fn rest(&mut self, accounts: &mut Accounts, now: Clock) -> Step {
        let mut step = Step::default();
        let fills = self.index.stop();
        self.fill(accounts, fills, None, now, &mut step);
        self.finish(step, now)
    }

    fn fill(
        &mut self,
        accounts: &mut Accounts,
        fills: Vec<Fill>,
        wake: Option<u64>,
        now: Clock,
        step: &mut Step,
    ) {
        self.index_wake = wake.map(|after| now.ticks + after);
        for fill in fills {
            match fill {
                // Without an account nothing goes on here anyway.
                Fill::Heads => {
                    if let Some((ticket, dos)) = accounts.ask(self.number, &Heads {}) {
                        self.asks.insert(ticket, Asked::Heads);
                        step.dos.extend(dos);
                    }
                }
                Fill::Follow(channel) => step.jobs.push(Job(Work::Cursor(channel))),
                Fill::Unfollow(channel) => {
                    let own = |(of, _): &mut (Id, Reader)| *of == channel;
                    if let Some((_, reader)) = self.index_reader.take_if(own) {
                        step.dos.extend(accounts.unfollow(self.number, reader, now));
                    }
                }
                Fill::Keep(channel, keep) => step.jobs.push(Job(Work::Keep(channel, keep))),
                Fill::Next(channels) => step.jobs.push(Job(Work::Next(channels))),
                Fill::Ask(archive) => match accounts.ask(self.number, &archive) {
                    Some((ticket, dos)) => {
                        self.asks.insert(ticket, Asked::Index);
                        step.dos.extend(dos);
                    }
                    None => step.jobs.push(Job(Work::Fill(None))),
                },
                Fill::Save(page) => step.jobs.push(Job(Work::Fill(page))),
            }
        }
    }

    /// The store has said from where the index follows a channel.
    fn index_follows(
        &mut self,
        accounts: &mut Accounts,
        channel: Id,
        from: Option<i64>,
        now: Clock,
        step: &mut Step,
    ) {
        // It can have gone on to another one meanwhile.
        if !self.index.visits(&channel) {
            return;
        }
        let stream = format!("chat:{channel}");
        if let Some((reader, dos)) = accounts.follow(self.number, &stream, from, now) {
            self.index_reader = Some((channel, reader));
            step.dos.extend(dos);
        }
    }

    /// Looks for messages with all of these words. See [`Search::find`].
    pub fn look_for(&mut self, words: &str, channels: Vec<Id>, now: Clock) -> Step {
        let mut step = Step::default();
        let find = self.search.find(words, channels);
        self.look(find, &mut step);
        step.says.push(Say::Found);
        self.finish(step, now)
    }

    /// The next page of the results.
    pub fn more_results(&mut self, now: Clock) -> Step {
        let mut step = Step::default();
        let find = self.search.more();
        self.look(find, &mut step);
        self.finish(step, now)
    }

    fn look(&self, find: Option<Find>, step: &mut Step) {
        if let Some(Find::Look {
            ask,
            words,
            channels,
            after,
        }) = find
        {
            step.jobs.push(Job(Work::Look {
                ask,
                words,
                channels,
                after,
            }));
        }
    }

    fn find(&mut self, accounts: &mut Accounts, find: Option<Find>, step: &mut Step) {
        if let Some(Find::Ask { ask, question }) = find
            && let Some((ticket, dos)) = question.give(Asking(accounts, self.number))
        {
            self.asks.insert(ticket, Asked::Search(ask));
            step.dos.extend(dos);
        }
    }

    fn finish(&self, mut step: Step, now: Clock) -> Step {
        let talks = self.talks.values().filter_map(|talk| talk.wake);
        let all = talks.chain(self.again).chain(self.index_wake);
        let all = all.chain(self.files.wake());
        step.wake = all.min().map(|at| at.saturating_sub(now.ticks));
        step
    }
}
