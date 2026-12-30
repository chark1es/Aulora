//! The notices of all accounts of an app.

use std::mem;

use aulora_account::{Do, Now, Told};
use aulora_api::{
    Command, Id,
    chat::{MarkRead, SeeThread, SeeThreads},
    notifications::{Reason, SetBroadcasts, SetConnections, SetDnd, SetLevel, SetMute, SetReviews},
    people::SetStatus,
};
use aulora_api_client::News;
use aulora_client_chat::unread::Total;

use crate::{
    Back, Choices, Cue, Edit, Host, Inbox, Notice, Outcome, Place, Settings, Step, View,
    account::{Cx, One, Shared, Words, prefix},
    book::Came,
    choices::{One as Single, split},
    table::Table,
};

/// For the icon of the app: over all accounts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Badge {
    /// What is meant for this person. `aulora_client_chat::unread::label` writes it.
    pub count: u32,
    /// There are other messages.
    pub dot: bool,
}

/// One for the whole app, whatever windows it has. So each thing is announced once.
#[derive(Default)]
pub struct Notices {
    ones: Table<u64, One>,
    shared: Shared,
}

impl Notices {
    /// `zone` is how many minutes the local time is ahead of UTC.
    pub fn new(settings: Settings, zone: i32) -> Self {
        Self {
            ones: Table::default(),
            shared: Shared {
                settings,
                zone,
                ..Shared::default()
            },
        }
    }

    // What happened.

    /// Pass on all of [`Accounts::told`], after every use of the accounts. Also call it if
    /// nothing was told: the accounts can know more than before.
    pub fn told(&mut self, accounts: &mut dyn Host, told: &[Told], now: Now) -> Step {
        let mut step = Step::default();
        self.meet(accounts, &mut step);
        for one in told {
            match one {
                Told::News { number, news } => {
                    self.with(accounts, *number, &mut step, now, |one, cx| {
                        one.hear(news, cx);
                    });
                }
                Told::Answer {
                    number,
                    ticket,
                    answer,
                } => {
                    self.with(accounts, *number, &mut step, now, |one, cx| {
                        one.answered(*ticket, answer, cx);
                    });
                }
                // `meet` has seen who is there.
                Told::Ready { .. }
                | Told::SignedIn { .. }
                | Told::Left { .. }
                | Told::Lapsed { .. }
                | Told::Fetched { .. }
                | Told::Returned { .. }
                | Told::Version { .. }
                | Told::Unsaved
                | Told::Untold
                | Told::Undeleted { .. } => {}
            }
        }
        // Nobody types, talks or moves a cursor in a way that matters here.
        let idle = |told: &Told| {
            matches!(
                told,
                Told::News {
                    news: News::Signal { .. },
                    ..
                }
            )
        };
        if !told.is_empty() && told.iter().all(idle) {
            step.wake = self.wake(accounts, now);
            return step;
        }
        self.finish(accounts, step, now)
    }

    /// Whether the accounts know something that this doesn't yet, for an app that can't call
    /// [`Notices::told`] after each use of them. It is quick. Then call it with nothing.
    pub fn is_behind(&self, accounts: &dyn Host) -> bool {
        let all = accounts.numbers();
        let behind = |number: &u64| match (self.ones.get(number), accounts.account(*number)) {
            (Some(one), Some(own)) => one.is_behind(own),
            _ => true,
        };
        self.ones.len() != all.len() || all.iter().any(behind)
    }

    /// What came of a [`Job`](crate::Job).
    pub fn back(&mut self, accounts: &mut dyn Host, back: Back, now: Now) -> Step {
        let mut step = Step::default();
        self.with(
            accounts,
            back.account,
            &mut step,
            now,
            |one, cx| match back.what {
                Came::Opened { book, list } => one.opened(book, *list, cx),
                Came::TookIn => one.took_in(cx.step),
            },
        );
        self.finish(accounts, step, now)
    }

    /// How the IDs of all notices begin that belong to someone who is signed in.
    pub fn begins(accounts: &dyn Host) -> Vec<String> {
        let numbers = accounts.numbers().into_iter();
        let all = numbers.filter_map(|number| Some(prefix(accounts.account(number)?)));
        all.collect()
    }

    /// Call it when [`Step::wake`] says so. Unlike the others it takes any [`Host`] by its type,
    /// so that an app can pass this method on as it is.
    pub fn tick(&mut self, accounts: &mut impl Host, now: Now) -> Step {
        self.finish(accounts, Step::default(), now)
    }

    /// On an iPhone, when the app comes to the front: what the process that a push woke left
    /// for this account, see [`Job::run_apart`](crate::Job::run_apart). Its file can go once
    /// [`Step::taken`] has the account.
    pub fn reopened(
        &mut self,
        accounts: &mut dyn Host,
        number: u64,
        ledger: &str,
        now: Now,
    ) -> Step {
        let mut step = Step::default();
        self.with(accounts, number, &mut step, now, |one, _| {
            one.take_over(ledger);
        });
        self.finish(accounts, step, now)
    }

    /// Everything that is in front of someone now, over all windows. Empty if no window has the
    /// focus. Nothing in there is announced, and it counts as seen.
    pub fn front(&mut self, accounts: &mut dyn Host, front: Vec<View>, now: Now) -> Step {
        let mut step = Step::default();
        self.shared.front = front;
        for view in self.shared.front.clone() {
            self.with(accounts, view.account, &mut step, now, |one, cx| {
                one.saw(&view.place, cx);
            });
        }
        self.finish(accounts, step, now)
    }

    /// The difference between local time and UTC in minutes. Tell it at every start, and when
    /// it changes.
    pub fn zone(&mut self, accounts: &mut dyn Host, zone: i32, now: Now) -> Step {
        self.shared.zone = zone;
        self.finish(accounts, Step::default(), now)
    }

    /// A push woke a phone. `wake` is the ID in it, if it had one. [`Step::woken`] says what
    /// came of it, now or after a later call. It needs no live connection.
    pub fn woken(
        &mut self,
        accounts: &mut dyn Host,
        number: u64,
        wake: Option<Id>,
        now: Now,
    ) -> Step {
        let mut step = Step::default();
        self.meet(accounts, &mut step);
        if self.ones.contains_key(&number) {
            self.with(accounts, number, &mut step, now, |one, cx| {
                one.woken(wake, cx);
            });
        } else {
            step.woken.push((wake, Outcome::Nothing));
        }
        self.finish(accounts, step, now)
    }

    /// A silent push came: something that this device may still show is over. It shows nothing, and
    /// [`Step::woken`] says when that is done. Call [`Notices::reopened`] before it, where another
    /// process shows notices too.
    pub fn hushed(
        &mut self,
        accounts: &mut dyn Host,
        number: u64,
        wake: Option<Id>,
        now: Now,
    ) -> Step {
        let mut step = Step::default();
        self.meet(accounts, &mut step);
        if self.ones.contains_key(&number) {
            self.with(accounts, number, &mut step, now, |one, cx| {
                one.hushed(wake, cx);
            });
        } else {
            step.woken.push((wake, Outcome::Nothing));
        }
        self.finish(accounts, step, now)
    }

    /// Somebody comes back to an app on a phone. Asks the same in every account, once it is
    /// connected: a silent push can get lost, and none comes during a pause.
    pub fn came_back(&mut self, accounts: &mut dyn Host, now: Now) -> Step {
        let mut step = Step::default();
        self.meet(accounts, &mut step);
        let numbers: Vec<u64> = self.ones.keys().copied().collect();
        for number in numbers {
            self.with(accounts, number, &mut step, now, |one, _| {
                one.look_at_over();
            });
        }
        self.finish(accounts, step, now)
    }

    // What someone does.

    /// Someone clicked on a notice, or put it away. Returns where it leads. Right after a start
    /// the answer can still be on its way from the store: then there is nothing, so ask again
    /// after the next [`Notices::back`].
    pub fn touched(
        &mut self,
        accounts: &mut dyn Host,
        id: &str,
        now: Now,
    ) -> (Option<(u64, Place)>, Step) {
        let mut step = Step::default();
        let mut found = None;
        let own = self
            .ones
            .iter()
            .find_map(|(number, one)| Some((*number, one.own_id(id)?.to_owned())));
        if let Some((number, id)) = own {
            self.with(accounts, number, &mut step, now, |one, cx| {
                found = one.touched(&id, cx).map(|place| (number, place));
            });
            // The system has taken it away already.
            step.hides.clear();
        }
        (found, self.finish(accounts, step, now))
    }

    /// Whose notice this is, by [`Notice::id`](crate::Notice::id). Nothing if nobody is signed in
    /// to that account any more.
    pub fn whose(&self, id: &str) -> Option<u64> {
        let mut all = self.ones.iter();
        all.find_map(|(number, one)| one.own_id(id).map(|_| *number))
    }

    /// The app has something to say that no server tells of, such as that a long task is done.
    /// It is decided like everything else: not while this device is quiet, and not if the place
    /// is in front of someone. `route` names that place for the app, with IDs and no content. A
    /// later one for the same place replaces it.
    pub fn tell(
        &mut self,
        accounts: &mut dyn Host,
        number: u64,
        route: &str,
        title: &str,
        words: &str,
        now: Now,
    ) -> Step {
        let mut step = Step::default();
        self.meet(accounts, &mut step);
        self.with(accounts, number, &mut step, now, |one, cx| {
            one.tell(route, title, words, cx);
        });
        self.finish(accounts, step, now)
    }

    /// What [`Notices::tell`] said about this place doesn't hold any more, such as after
    /// someone lost what it leads to.
    pub fn take_back(
        &mut self,
        accounts: &mut dyn Host,
        number: u64,
        route: &str,
        now: Now,
    ) -> Step {
        let mut step = Step::default();
        self.with(accounts, number, &mut step, now, |one, cx| {
            one.take_back(route, cx);
        });
        self.finish(accounts, step, now)
    }

    /// What [`Notices::tell`] would show at the moment `at`, by this device's clock, for a system
    /// that takes a notice beforehand and shows it while the app is stopped. Nothing if this device
    /// is quiet then, or if what the person chose keeps it back. It changes nothing.
    ///
    /// Look again whenever something of that is different, and hand over all of them anew: nobody
    /// here takes them away. Before [`Choices::is_known`] nobody can say which there are.
    pub fn later(
        &self,
        accounts: &dyn Host,
        number: u64,
        route: &str,
        said: (&str, &str),
        at: i64,
        now: Now,
    ) -> Option<Notice> {
        let account = accounts.account(number)?;
        let server = account.server_time(now.ticks).unwrap_or(now.unix);
        let one = self.ones.get(&number)?;
        let times = (at, at + (server - now.unix));
        one.later(accounts, &self.shared, route, said, times)
    }

    /// This person doesn't want to answer the call. So they didn't miss it.
    pub fn declined(&mut self, accounts: &mut dyn Host, number: u64, call: &Id, now: Now) -> Step {
        let mut step = Step::default();
        self.with(accounts, number, &mut step, now, |one, cx| {
            one.decline(call, cx);
        });
        self.finish(accounts, step, now)
    }

    /// Someone has the list of this account open, or closed it. Only then it has words.
    pub fn list(&mut self, accounts: &mut dyn Host, number: u64, open: bool, now: Now) -> Step {
        if let Some(one) = self.ones.get_mut(&number) {
            one.listed = open;
        }
        let mut step = Step::default();
        self.with(accounts, number, &mut step, now, |one, cx| one.listed(cx));
        self.finish(accounts, step, now)
    }

    /// Loads the next older threads, if [`Inbox::more_threads`] says that there are some. They
    /// stay until [`Notices::list`] closes the list.
    pub fn older(&mut self, accounts: &mut dyn Host, number: u64, now: Now) -> Step {
        let mut step = Step::default();
        self.with(accounts, number, &mut step, now, One::older);
        self.finish(accounts, step, now)
    }

    /// Marks one entry as seen, on every device. For a message that is the channel up to there.
    pub fn see(&mut self, accounts: &mut dyn Host, number: u64, id: &str, now: Now) -> Step {
        let mut step = Step::default();
        let Some(one) = self.ones.get_mut(&number) else {
            return self.finish(accounts, step, now);
        };
        if let Some(message) = id.strip_prefix("message:") {
            let all = one.words.iter().find_map(|(channel, words)| {
                let mut all = words.messages.iter();
                let found = all.find(|own| own.id.as_str() == message)?;
                Some((channel.clone(), found.seq))
            });
            if let Some((channel, seq)) = all {
                mark(accounts, one, &MarkRead { channel, seq }, now, &mut step);
            }
        } else if let Some(channel) = id.strip_prefix("channel:").and_then(Id::new) {
            // It stands for all that waits there, also for what isn't here.
            if let Some(seq) = one.words.get(&channel).and_then(Words::until) {
                mark(accounts, one, &MarkRead { channel, seq }, now, &mut step);
            }
        } else if let Some(thread) = id.strip_prefix("thread:").and_then(Id::new) {
            let said = one.said.get(&thread);
            let said = said.and_then(|said| said.message.as_ref());
            if let Some(seq) = said.map(|message| message.seq) {
                mark(accounts, one, &SeeThread { thread, seq }, now, &mut step);
            } else {
                self.with(accounts, number, &mut step, now, |one, _| {
                    one.see_thread(&thread);
                });
            }
        } else {
            let ids = [id.to_owned()];
            self.with(accounts, number, &mut step, now, |one, cx| {
                one.see(&ids, cx);
            });
        }
        self.finish(accounts, step, now)
    }

    /// Marks everything as seen that is in the list now. What came since isn't among it.
    pub fn see_all(&mut self, accounts: &mut dyn Host, number: u64, now: Now) -> Step {
        let mut step = Step::default();
        let Some(one) = self.ones.get_mut(&number) else {
            return self.finish(accounts, step, now);
        };
        let words = one.words.iter();
        let read: Vec<(Id, i64)> = words
            .filter_map(|(channel, words)| Some((channel.clone(), words.until()?)))
            .collect();
        let threads = one.threads.iter().chain(one.older.iter().flatten());
        let threads = threads.filter(|one| one.mentioned);
        let threads = threads.filter_map(|one| Some(one.root.replies.as_ref()?.last_at));
        let until = threads.max();
        for (channel, seq) in read {
            mark(accounts, one, &MarkRead { channel, seq }, now, &mut step);
        }
        if let Some(until) = until {
            mark(accounts, one, &SeeThreads { until }, now, &mut step);
        }
        self.with(accounts, number, &mut step, now, One::see_rest);
        self.finish(accounts, step, now)
    }

    /// Changes a choice on the server. [`Choices`] has it at once, and says that it is being
    /// saved. If the server refuses it, it goes back and [`Step::says`] has the reason.
    pub fn choose(&mut self, accounts: &mut dyn Host, number: u64, edit: &Edit, now: Now) -> Step {
        let mut step = Step::default();
        let (Some(one), Some(account)) = (self.ones.get_mut(&number), accounts.account(number))
        else {
            return self.finish(accounts, step, now);
        };
        for single in split(&one.choices, account.lists(), edit) {
            match send(accounts, number, &single, now) {
                Some((op, dos)) => {
                    step.dos.extend(dos);
                    one.choices.sent(op, single);
                }
                None => step.says = vec!["This couldn’t be sent. Try again.".into()],
            }
        }
        step.changed = true;
        self.finish(accounts, step, now)
    }

    /// Changes what is chosen for this device. The app keeps it.
    pub fn set(&mut self, accounts: &mut dyn Host, settings: Settings, now: Now) -> Step {
        self.shared.settings = settings;
        let step = Step {
            changed: true,
            ..Step::default()
        };
        self.finish(accounts, step, now)
    }

    // What there is.

    pub fn settings(&self) -> &Settings {
        &self.shared.settings
    }

    /// Until when this device is quiet, in Unix milliseconds.
    pub fn quiet_until(&self, now: Now) -> Option<i64> {
        self.shared.settings.quiet_until(now.unix, self.shared.zone)
    }

    /// Whether this device is quiet at the moment `at`, by its own clock, for what
    /// [`Notices::later`] made. It needs nothing that a server says.
    pub fn is_quiet_at(&self, at: i64) -> bool {
        let Shared { settings, zone, .. } = &self.shared;
        settings.silences(Reason::Mention, at, *zone)
    }

    /// How loud a call of this account may ring now, in percent. Nothing if it has to be silent:
    /// for quiet hours, a pause, Do Not Disturb, or because its sound is off.
    pub fn ringtone(&self, number: u64, now: Now) -> Option<u8> {
        let Shared { settings, zone, .. } = &self.shared;
        let one = self.ones.get(&number)?;
        let is_silent = !settings.sounds.has(Cue::Ring)
            || settings.silences(Reason::Call, now.unix, *zone)
            || one.choices.disturbs(Reason::Call);
        (!is_silent).then_some(settings.sounds.volume)
    }

    /// Why a call that rings may have no notice, for a log of the system. It says only whether
    /// something is so, and nothing about anybody.
    pub fn ring_state(&self, accounts: &dyn Host, number: u64, call: &Id, now: Now) -> String {
        let Shared { settings, zone, .. } = &self.shared;
        let is_quiet = settings.silences(Reason::Call, now.unix, *zone);
        let one = self.ones.get(&number);
        let state = one.map(|one| one.ring_state(call, server(accounts, number, now)));
        let state = state.unwrap_or_else(|| "no account".to_owned());
        format!("quiet={is_quiet} {state}")
    }

    /// Nothing without the account.
    pub fn choices(&self, number: u64) -> Option<&Choices> {
        self.ones.get(&number).map(|one| &one.choices)
    }

    /// For you, in one account.
    pub fn inbox(&self, accounts: &dyn Host, number: u64, now: Now) -> Option<Inbox> {
        let account = accounts.account(number)?;
        let one = self.ones.get(&number)?;
        Some(one.inbox(account, server(accounts, number, now)))
    }

    /// The numbers of one account.
    pub fn waiting(&self, accounts: &dyn Host, number: u64, now: Now) -> Total {
        let one = self.ones.get(&number).zip(accounts.account(number));
        one.map_or_else(Total::default, |(one, account)| {
            one.waiting(account, server(accounts, number, now))
        })
    }

    /// The part of [`Notices::waiting`] that is in channels and conversations, for an app whose
    /// chat has a number of its own.
    pub fn in_chat(&self, accounts: &dyn Host, number: u64, now: Now) -> Total {
        let one = self.ones.get(&number).zip(accounts.account(number));
        one.map_or_else(Total::default, |(one, account)| {
            one.in_chat(account, server(accounts, number, now))
        })
    }

    pub fn badge(&self, accounts: &dyn Host, now: Now) -> Badge {
        if !self.shared.settings.badge {
            return Badge::default();
        }
        let all = self.ones.keys();
        let all = all.map(|number| self.waiting(accounts, *number, now));
        all.fold(Badge::default(), |badge, one| Badge {
            count: badge.count.saturating_add(one.for_you),
            dot: badge.dot || one.activity,
        })
    }

    // Behind it.

    /// Sees who is signed in.
    fn meet(&mut self, accounts: &dyn Host, step: &mut Step) {
        let gone = |number: &u64| accounts.account(*number).is_none();
        let gone: Vec<u64> = self.ones.keys().copied().filter(gone).collect();
        for number in gone {
            if let Some(one) = self.ones.remove(&number) {
                one.leave(step);
            }
        }
        for number in accounts.numbers() {
            let Some(account) = accounts.account(number) else {
                continue;
            };
            self.ones.get_or(number, || {
                step.changed = true;
                One::new(number, account, step)
            });
        }
    }

    fn with(
        &mut self,
        accounts: &mut dyn Host,
        number: u64,
        step: &mut Step,
        now: Now,
        call: impl FnOnce(&mut One, &mut Cx<'_>),
    ) {
        if let Some(one) = self.ones.get_mut(&number) {
            let shared = &mut self.shared;
            call(
                one,
                &mut Cx {
                    accounts,
                    shared,
                    step,
                    now,
                },
            );
        }
    }

    fn finish(&mut self, accounts: &mut dyn Host, mut step: Step, now: Now) -> Step {
        self.meet(accounts, &mut step);
        let numbers: Vec<u64> = self.ones.keys().copied().collect();
        for number in numbers {
            self.with(accounts, number, &mut step, now, One::look);
        }
        // What was shown and taken away in one call was never there.
        let hides = mem::take(&mut step.hides);
        step.shows.retain(|notice| !hides.contains(&notice.id));
        step.hides = hides;
        step.wake = self.wake(accounts, now);
        step
    }

    fn wake(&self, accounts: &dyn Host, now: Now) -> Option<u64> {
        let ones = self.ones.iter();
        let due = ones.filter_map(|(number, one)| one.due(now, server(accounts, *number, now)));
        let settings = &self.shared.settings;
        let quiet = settings.next_change(now.unix, self.shared.zone);
        let quiet = quiet.and_then(|at| u64::try_from(at - now.unix).ok());
        let due = due.min().map(|at| at.saturating_sub(now.ticks));
        due.into_iter().chain(quiet).min()
    }
}

fn server(accounts: &dyn Host, number: u64, now: Now) -> i64 {
    let account = accounts.account(number);
    let time = account.and_then(|account| account.server_time(now.ticks));
    time.unwrap_or(now.unix)
}

pub(crate) fn mark<C: Command>(
    accounts: &mut dyn Host,
    one: &mut One,
    command: &C,
    now: Now,
    step: &mut Step,
) {
    if let Some((op, dos)) = accounts.change(one.number, command, now) {
        step.dos.extend(dos);
        one.sent(op);
    }
}

fn send(accounts: &mut dyn Host, number: u64, single: &Single, now: Now) -> Option<(Id, Vec<Do>)> {
    match single.clone() {
        Single::Level(channel, level) => accounts.change(number, &SetLevel { channel, level }, now),
        Single::Mute(channel, mute) => accounts.change(number, &SetMute { channel, mute }, now),
        Single::NoBroadcasts(channel, no_broadcasts) => {
            let command = SetBroadcasts {
                channel,
                no_broadcasts,
            };
            accounts.change(number, &command, now)
        }
        Single::Dnd(silences) => accounts.change(number, &SetDnd { silences }, now),
        Single::NoReviews(no_reviews) => accounts.change(number, &SetReviews { no_reviews }, now),
        Single::NoConnections(no_connections) => {
            accounts.change(number, &SetConnections { no_connections }, now)
        }
        Single::Status(choice) => accounts.change(number, &SetStatus { choice }, now),
    }
}
