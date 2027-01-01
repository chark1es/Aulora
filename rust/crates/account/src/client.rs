//! Everyone who is signed in on this device, and someone who is adding a workspace.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use aulora_api::{
    Call, Code, Command, Failure, Id, Query, SessionOver,
    access::{Join, RedeemInvite, normalize_code},
    identity::{DeleteAccount, Device, RevokeSession, SignIn as Progress, path},
};
use aulora_api_client::{
    Connection, Effect, Reader, Reply, Secret,
    sign_in::{Method, PendingVisit, Request, Session},
};

use crate::{
    Account, Act, Ask, Asked, Bytes, Chance, Departed, Do, Enter, Event, Gone, Kept, Lapse, Now,
    Once, Refusal, Remembered, Saved, Tickets, Timer, Told, Unopened,
    account::{Work, query, query_by_name},
    enter::Outcome,
    once::Makes,
};

/// How long until the next try to delete a sign-in, in milliseconds.
const LEAVE_AGAIN: u64 = 2_000;
const NO_INVITE: &str = "Enter the invite as you got it.";
const UNANSWERED: &str = "The server didn’t answer. Try again.";

/// Decides what to do about what happens. Each call returns that, in order, and
/// [`Accounts::told`] says what an app may want to show because of it.
pub struct Accounts {
    device: Device,
    chance: Chance,
    tickets: Tickets,
    accounts: Vec<Account>,
    /// Someone is adding a workspace.
    enter: Option<Enter>,
    /// What is saved of someone who is in the browser.
    visit: Option<PendingVisit>,
    /// Whether the saved sign-ins are here.
    ready: bool,
    /// They are there and can't be opened now.
    stuck: bool,
    /// Whether a window is shown.
    visible: bool,
    /// Whether everything is heard without one. See [`Accounts::keep_hearing`].
    hears: bool,
    /// The way back from the browser, if it came before they were.
    arrived: Option<(String, i64)>,
    /// Which sessions each [`Do::Keep`] on its way leaves behind, by its ticket.
    leaving: BTreeMap<u64, Vec<Id>>,
    /// Those whose sign-in is neither deleted nor written down as left. The next start would sign
    /// them in again.
    unsettled: Vec<Id>,
    /// See [`Accounts::hold`].
    held: BTreeSet<u64>,
    /// New sign-ins to those, by the number of the one before.
    late: Vec<(u64, Session)>,
    makes: Makes,
    told: Vec<Told>,
}

impl Accounts {
    /// `device` is what the person sees in the list of sessions.
    pub fn new(device: Device, chance: Chance) -> (Self, Vec<Do>) {
        let this = Self {
            device,
            chance,
            tickets: Tickets::default(),
            accounts: vec![],
            enter: None,
            visit: None,
            ready: false,
            stuck: false,
            visible: false,
            hears: false,
            arrived: None,
            leaving: BTreeMap::new(),
            unsettled: vec![],
            held: BTreeSet::new(),
            late: vec![],
            makes: Makes::default(),
            told: vec![],
        };
        (this, vec![Do::Recall])
    }

    /// In the order in which they were added. One with an [`Account::lapse`] waits for its person
    /// to sign in again.
    pub fn all(&self) -> &[Account] {
        &self.accounts
    }

    pub fn account(&self, number: u64) -> Option<&Account> {
        self.accounts.iter().find(|a| a.number == number)
    }

    /// The same without those that only wait for their person to sign in again.
    pub fn signed_in(&self) -> impl Iterator<Item = &Account> {
        self.accounts.iter().filter(|own| own.lapse().is_none())
    }

    /// This one, if anything may still be sent for it.
    fn signed_in_as(&self, number: u64) -> Option<&Account> {
        self.account(number).filter(|own| own.is_active())
    }

    /// Shows the lists that this device has kept of an account, until its server says something.
    /// [`Lists::remembered`](crate::Lists::remembered) is what to keep.
    pub fn remember_lists(&mut self, number: u64, lists: Remembered) {
        let account = self.accounts.iter_mut().find(|own| own.number == number);
        // Nothing of an account without a session is shown.
        if let Some(account) = account.filter(|own| own.lapse().is_none()) {
            account.lists.remember(lists);
        }
    }

    /// Someone is adding a workspace.
    pub fn enter(&self) -> Option<&Enter> {
        self.enter.as_ref()
    }

    /// Whether the saved sign-ins are here, which takes an instant.
    pub fn is_ready(&self) -> bool {
        self.ready
    }

    /// The saved sign-ins are there and can't be opened now. Offer
    /// [`Accounts::recall_again`] and [`Accounts::start_over`].
    pub fn is_stuck(&self) -> bool {
        self.stuck
    }

    /// How many requests and saves wait for an answer.
    pub fn waiting(&self) -> usize {
        self.tickets.waiting.len()
    }

    /// What there is to say since the last call, in order. Take it after each other one.
    pub fn told(&mut self) -> Vec<Told> {
        std::mem::take(&mut self.told)
    }

    /// Runs `act` for one account with a session that nobody leaves, and then sees to every account that is over.
    fn with(
        &mut self,
        find: impl Fn(&Account) -> bool,
        act: impl FnOnce(&mut Account, &mut Tickets) -> Vec<Do>,
    ) -> Vec<Do> {
        let mut marks = false;
        let mut present = self.accounts.iter_mut().filter(|own| own.is_active());
        let mut out = match present.find(|account| find(account)) {
            Some(account) => {
                let before = account.kept.deleting;
                let mut out = act(account, &mut self.tickets);
                out.extend(account.clear_up(&mut self.tickets));
                marks = account.kept.deleting != before;
                out
            }
            None => vec![],
        };
        self.pass_on();
        while let Some(at) = self.accounts.iter().position(|account| account.over) {
            let mut gone = self.accounts.remove(at);
            out.extend(gone.close());
            let keep = match gone.fate() {
                Err(why) => self.left(&gone, why),
                Ok(why) => {
                    // Nothing that it showed goes along, and no answer that is on its way.
                    let kept = gone.lapsed(why);
                    let rest = Account::new(gone.number, kept, self.chance.unit);
                    if why == Lapse::Unknown {
                        // Some refusals come without their reason, and the server may know it.
                        out.push(rest.ask_why(&mut self.tickets));
                    }
                    self.accounts.insert(at, rest);
                    self.lapsed(at, why)
                }
            };
            out.push(keep);
            // Both write down all of them.
            marks = false;
        }
        if marks {
            out.push(self.keep(Asked::Mark));
        }
        out
    }

    /// Hands the app what the connections said.
    fn pass_on(&mut self) {
        for account in &mut self.accounts {
            let number = account.number;
            for news in account.news.drain(..) {
                self.makes.hear(number, &news);
                self.told.push(Told::News { number, news });
            }
        }
    }

    /// After an account is gone from the list. Its sign-in doesn't stay, here or on disk.
    fn left(&mut self, gone: &Account, why: Gone) -> Do {
        self.goes(gone, why);
        self.keep_without(vec![gone.kept.session.clone()], Asked::Nothing)
    }

    fn goes(&mut self, gone: &Account, why: Gone) {
        self.makes.forget(gone.number);
        self.told.push(Told::Left {
            number: gone.number,
            name: gone.name().to_owned(),
            why,
        });
    }

    /// After an account has lost its session, and stays.
    fn lapsed(&mut self, at: usize, why: Lapse) -> Do {
        let account = &self.accounts[at];
        self.makes.lose(account.number);
        self.told.push(Told::Lapsed {
            number: account.number,
            name: account.name().to_owned(),
            why,
        });
        self.keep(Asked::Nothing)
    }

    /// Asks for each account without a session whether it is gone for good meanwhile.
    fn ask_lapsed(&mut self) -> Vec<Do> {
        // Whoever leaves takes it from here in any case.
        let lapsed = |own: &&Account| own.lapse().is_some() && !own.is_leaving();
        let lapsed = self.accounts.iter().filter(lapsed);
        lapsed.map(|own| own.ask_why(&mut self.tickets)).collect()
    }

    /// The answer to that. Without a reason everything stays as it is.
    fn still_over(&mut self, number: u64, reason: Option<SessionOver>) -> Vec<Do> {
        let lapsed = |own: &Account| own.number == number && own.lapse().is_some();
        let Some(at) = self.accounts.iter().position(lapsed) else {
            return vec![];
        };
        let why = match reason {
            None => return vec![],
            Some(SessionOver::Ended) => {
                let gone = self.accounts.remove(at);
                return vec![self.left(&gone, Gone::ByServer)];
            }
            Some(SessionOver::PasswordChanged) => Lapse::PasswordChanged,
            Some(SessionOver::RanOut) => Lapse::RanOut,
        };
        match &mut self.accounts[at].kept.lapsed {
            Some(lapsed) if lapsed.why != why => lapsed.why = why,
            _ => return vec![],
        }
        vec![self.lapsed(at, why)]
    }

    fn keep(&mut self, then: Asked) -> Do {
        self.keep_without(vec![], then)
    }

    fn keep_without(&mut self, mut gone: Vec<Id>, then: Asked) -> Do {
        // Whoever is signing out must not come back, whatever this is about.
        let (leave, stay): (Vec<_>, Vec<_>) = self.accounts.iter().partition(|a| a.is_leaving());
        let accounts = stay.into_iter().map(|a| a.kept.clone()).collect();
        let leave = leave.into_iter().map(|a| &a.kept.session);
        for own in self.unsettled.iter().chain(leave) {
            if !gone.contains(own) {
                gone.push(own.clone());
            }
        }
        let ticket = self.tickets.ask(then);
        if !gone.is_empty() {
            self.leaving.insert(ticket, gone.clone());
        }
        Do::Keep {
            ticket,
            saved: Saved {
                accounts,
                visit: self.visit.clone(),
            },
            gone,
        }
    }

    /// A visit that nobody waits for any more must not go on after a restart.
    fn end_visit(&mut self) -> Option<Do> {
        let waits = self.enter.as_ref().is_some_and(Enter::is_visiting);
        if waits || self.visit.take().is_none() {
            return None;
        }
        Some(self.keep(Asked::Nothing))
    }

    pub fn handle(&mut self, event: Event, now: Now) -> Vec<Do> {
        let mut out = self.happened(event, now);
        // One that was on hold can be gone by itself.
        out.extend(self.arrive_late(now));
        out
    }

    fn happened(&mut self, event: Event, now: Now) -> Vec<Do> {
        match event {
            Event::Recalled(saved) => self.recalled(saved, now),
            Event::Saved { ticket, kept, gone } if self.leaving.contains_key(&ticket) => {
                self.has_left(ticket, kept, gone, now)
            }
            Event::Saved { ticket, kept, .. } => match self.tickets.waiting.remove(&ticket) {
                // Without the file it still works, unless the system ends the app meanwhile.
                Some(Asked::Browse(page)) => {
                    let enter = self.enter.as_ref();
                    let waits = enter.is_some_and(|enter| enter.still_opens(ticket));
                    waits.then_some(Do::Browse(page)).into_iter().collect()
                }
                Some(Asked::Mark) => vec![],
                _ => {
                    if !kept {
                        self.told.push(Told::Unsaved);
                    }
                    vec![]
                }
            },
            Event::Checked {
                ticket,
                gate,
                refused,
            } => {
                let asked = self.tickets.waiting.remove(&ticket);
                if let Some(Asked::Version(number)) = asked {
                    if self.account(number).is_some() {
                        self.told.push(Told::Version { number, gate });
                    }
                    return vec![];
                }
                self.entering(now, |enter, tickets| {
                    enter.checked(ticket, gate, refused, tickets)
                })
            }
            Event::Replied {
                ticket,
                reply,
                refused,
            } => self.replied(ticket, reply, refused, now),
            Event::Fetched {
                ticket,
                status,
                bytes,
            } => {
                self.fetched(ticket, status, bytes);
                vec![]
            }
            Event::Received { socket, frame } => self.with(
                |account| account.has_socket(socket),
                |account, tickets| account.received(frame, now.ticks, tickets),
            ),
            Event::Closed { socket, refused } => self.with(
                |account| account.has_socket(socket),
                |account, tickets| account.closed(refused, now.ticks, tickets),
            ),
            Event::Unauthorized { socket, reason } => self.with(
                |account| account.has_socket(socket),
                |account, tickets| account.refused(reason, now.ticks, tickets),
            ),
            Event::Woke(Timer::Live(number)) => self.with(
                |account| account.number == number,
                |account, tickets| account.act(now.ticks, tickets, Connection::tick),
            ),
            Event::Woke(Timer::Again(number)) => self.with(
                |account| account.number == number,
                |account, tickets| account.retry(tickets),
            ),
            Event::Woke(Timer::Counts(number)) => self.with(
                |account| account.number == number,
                |account, tickets| account.count_again(tickets),
            ),
            // Whoever is here has heard already whether their own sign-in is kept.
            Event::Woke(Timer::Leave) if !self.unsettled.is_empty() => {
                vec![self.keep(Asked::Mark)]
            }
            Event::Woke(Timer::Leave) => vec![],
        }
    }

    /// Whether the next start could still sign somebody in who has left: also while nobody has said
    /// yet that it can't. The app tries again by itself, so wait for it before the end.
    pub fn is_leaving(&self) -> bool {
        !self.unsettled.is_empty()
            || !self.leaving.is_empty()
            || self.accounts.iter().any(Account::is_leaving)
    }

    /// Who can go now. Call it after each other call, and then [`Accounts::sign_out`] for each.
    pub fn parted(&self) -> Vec<u64> {
        let parted = self.accounts.iter().filter(|a| a.parting == Some(true));
        parted.map(|a| a.number).collect()
    }

    /// What came of leaving some sessions out of the saved ones.
    fn has_left(&mut self, ticket: u64, kept: bool, how: Departed, now: Now) -> Vec<Do> {
        let gone = self.leaving.remove(&ticket).unwrap_or_default();
        let is_new = gone.iter().any(|own| !self.unsettled.contains(own));
        self.unsettled.retain(|own| !gone.contains(own));
        let mut out = vec![];
        if how == Departed::Unsure {
            self.unsettled.extend(gone);
            let timer = Timer::Leave;
            out.push(Do::Wake {
                timer,
                after: LEAVE_AGAIN,
            });
        } else {
            let mine = |a: &&mut Account| a.is_leaving() && gone.contains(&a.kept.session);
            for account in self.accounts.iter_mut().filter(mine) {
                account.parting = Some(true);
            }
        }
        if how != Departed::Gone && is_new {
            let noted = how == Departed::Noted;
            self.told.push(Told::Undeleted { noted });
        }
        // And what it means for everybody else.
        let gone = Departed::Gone;
        out.extend(self.happened(Event::Saved { ticket, kept, gone }, now));
        out
    }

    /// Tries again to open the saved sign-ins.
    pub fn recall_again(&mut self) -> Vec<Do> {
        if !std::mem::take(&mut self.stuck) {
            return vec![];
        }
        vec![Do::Recall]
    }

    /// Someone would rather sign in again than wait for the saved sign-ins. The next
    /// sign-in replaces them.
    pub fn start_over(&mut self, now: Now) -> Vec<Do> {
        if !self.stuck {
            return vec![];
        }
        self.recalled(Err(Unopened::Lost), now)
    }

    fn recalled(&mut self, saved: Result<Saved, Unopened>, now: Now) -> Vec<Do> {
        self.stuck = saved == Err(Unopened::Busy);
        if self.stuck {
            return vec![];
        }
        self.ready = true;
        self.told.push(Told::Ready {
            lost: saved.is_err(),
        });
        let saved = saved.unwrap_or_default();
        let mut out = vec![];
        for kept in saved.accounts {
            let (_, more) = self.add(kept, now);
            out.extend(more);
        }
        self.visit = saved.visit;
        let visit = self.visit.clone();
        let visit = visit.filter(|visit| !visit.is_over(now.unix));
        if let Some(visit) = visit {
            let device = self.device.clone();
            let (enter, first) = Enter::resume(device, visit, &mut self.tickets);
            self.enter = Some(enter);
            out.push(first);
        }
        if let Some((address, unix)) = self.arrived.take() {
            out.extend(self.returned(&address, Now { unix, ..now }));
        }
        out.extend(self.end_visit());
        out
    }

    fn add(&mut self, kept: Kept, now: Now) -> (u64, Vec<Do>) {
        let number = self.tickets.next();
        let mut account = Account::new(number, kept, self.chance.unit);
        if account.lapse().is_some() {
            let out = vec![account.ask_why(&mut self.tickets)];
            self.accounts.push(account);
            return (number, out);
        }
        let mut out = account.start(now.ticks, &mut self.tickets);
        if !self.visible {
            // The app was left before the sign-ins were here.
            out.extend(account.background(self.hears, now.ticks, &mut self.tickets));
        }
        self.accounts.push(account);
        self.pass_on();
        (number, out)
    }

    /// Runs a step of adding a workspace, if someone is still doing that.
    fn entering(
        &mut self,
        now: Now,
        step: impl FnOnce(&mut Enter, &mut Tickets) -> Outcome,
    ) -> Vec<Do> {
        let Some(enter) = &mut self.enter else {
            return vec![];
        };
        let mut out = match step(enter, &mut self.tickets) {
            Outcome::Nothing => vec![],
            Outcome::Do(one) => vec![one],
            Outcome::Visit(page, visit) => {
                self.visit = Some(visit);
                let keep = self.keep(Asked::Browse(page));
                if let (Do::Keep { ticket, .. }, Some(enter)) = (&keep, &mut self.enter) {
                    enter.opens(*ticket);
                }
                vec![keep]
            }
            Outcome::Done(session) => self.arrived_with(*session, now),
        };
        out.extend(self.end_visit());
        out
    }

    /// Somebody decides whether this account goes from here, and the app still looks what that costs.
    /// Whoever signs in to it again meanwhile comes only after the decision: a new sign-in would go on
    /// with everything that the old one has, such as what it hasn't sent. So [`Told::SignedIn`] waits
    /// for [`Accounts::release`] or [`Accounts::leave`]. Nothing else waits: what leaves meanwhile is
    /// for whoever carries it out, such as `Desk::hold`.
    pub fn hold(&mut self, number: u64) {
        if self.account(number).is_some() {
            self.held.insert(number);
        }
    }

    /// The account stays, or another sign-in takes its place now.
    pub fn release(&mut self, number: u64, now: Now) -> Vec<Do> {
        self.held.remove(&number);
        self.arrive_late(now)
    }

    /// Takes in everybody who had to wait for a decision that is there by now.
    fn arrive_late(&mut self, now: Now) -> Vec<Do> {
        let accounts = &self.accounts;
        let is_here = |number: &u64| accounts.iter().any(|own| own.number == *number);
        self.held.retain(is_here);
        let late = std::mem::take(&mut self.late);
        let (waits, comes): (Vec<_>, Vec<_>) = late
            .into_iter()
            .partition(|(number, _)| self.held.contains(number));
        self.late = waits;
        let all = comes.into_iter();
        all.flat_map(|(_, session)| self.take_in(session, now))
            .collect()
    }

    /// Someone has just signed in.
    fn arrived_with(&mut self, session: Session, now: Now) -> Vec<Do> {
        self.enter = None;
        let held = self.accounts.iter().find(|own| {
            let is_same = own.kept.origin == session.origin && own.kept.user == session.user;
            is_same && self.held.contains(&own.number)
        });
        if let Some(number) = held.map(|own| own.number) {
            self.late.push((number, session));
            return vec![];
        }
        self.visit = None;
        self.take_in(session, now)
    }

    fn take_in(&mut self, session: Session, now: Now) -> Vec<Do> {
        let removed = session.removed.clone();
        let kept = Kept::from(session);
        let (mut out, mut gone) = (vec![], vec![]);
        let same = |account: &Account| {
            account.kept.origin == kept.origin && account.kept.user == kept.user
        };
        // The same account again. Its older session would only lie around.
        if let Some(at) = self.accounts.iter().position(same) {
            let mut old = self.accounts.remove(at);
            out.extend(old.leave(now.ticks, &mut self.tickets));
            if old.lapse().is_none() {
                out.push(old.send(sign_out(), Asked::Nothing, &mut self.tickets));
            }
            if old.is_leaving() {
                // They have signed out here before, and this device was only slow to forget it. What it
                // has kept is marked to go, so this ends first, and the new sign-in begins with nothing.
                self.goes(&old, Gone::SignedOut);
                gone.push(old.kept.session);
            }
        }
        let before = self.told.len();
        let (number, more) = self.add(kept, now);
        // Its connection has said something by now. Whoever hears that has to know the account, and
        // to have a store for it.
        self.told.insert(before, Told::SignedIn { number, removed });
        // Before anything else, in case the app ends now.
        out.insert(0, self.keep_without(gone, Asked::Nothing));
        out.extend(more);
        out
    }

    fn replied(
        &mut self,
        ticket: u64,
        reply: Option<Reply>,
        refused: Option<Refusal>,
        now: Now,
    ) -> Vec<Do> {
        let Some(asked) = self.tickets.waiting.remove(&ticket) else {
            return vec![];
        };
        let reason = reply.as_ref().and_then(Reply::over);
        match asked {
            Asked::SignIn {
                attempt,
                ticket,
                origin,
            } => {
                let token = reply.as_ref().and_then(session_token);
                let mut out = self.entering(now, |enter, tickets| {
                    enter.replied(attempt, ticket, reply, refused, tickets)
                });
                // Nobody waited for this session any more. Without this it would stay in
                // the person's list as a device that they don't know.
                let is_late = |token: &Secret| {
                    let mut late = self.late.iter();
                    late.any(|(_, session)| session.token.as_ref() == Some(token))
                };
                if let Some(token) = token
                    && self.accounts.iter().all(|it| it.kept.token != token)
                    && !is_late(&token)
                {
                    out.push(Do::Send {
                        ticket: self.tickets.ask(Asked::Nothing),
                        origin,
                        token: Some(token),
                        ask: sign_out(),
                    });
                }
                out
            }
            Asked::Need(number, need) => self.with(
                |account| account.number == number,
                |account, tickets| {
                    account.reason = reason;
                    account.answered(need, answer(reply), now.ticks, tickets)
                },
            ),
            Asked::Sessions(number) => self.with(
                |account| account.number == number,
                |account, tickets| match answer(reply) {
                    Ok(text) => {
                        account.sessions = serde_json::from_str(&text).ok();
                        if account.sessions.is_none() {
                            account.problem = Some(UNANSWERED.into());
                        }
                        vec![]
                    }
                    Err(failure) if failure.code == Code::SignInRequired => {
                        account.reason = reason;
                        account.unauthorized(now.ticks, tickets)
                    }
                    Err(failure) => {
                        account.problem = Some(failure.message);
                        vec![]
                    }
                },
            ),
            Asked::StillThere(number) => self.with(
                |account| account.number == number,
                |account, tickets| {
                    account.has_asked();
                    match answer(reply) {
                        Ok(_) => {
                            account.is_there();
                            vec![]
                        }
                        Err(failure) if failure.code == Code::SignInRequired => {
                            account.reason = reason;
                            account.unauthorized(now.ticks, tickets)
                        }
                        // Still nobody knows, until the server says anything else.
                        Err(_) => vec![],
                    }
                },
            ),
            Asked::StillOver(number) => self.still_over(number, reason),
            Asked::SignOut => {
                let told = match answer(reply) {
                    Ok(_) => true,
                    // It was over already.
                    Err(failure) => failure.code == Code::SignInRequired,
                };
                if !told {
                    self.told.push(Told::Untold);
                }
                vec![]
            }
            Asked::App(number) => {
                if self.signed_in_as(number).is_none() {
                    // It left or lapsed meanwhile, which was told.
                    return vec![];
                }
                let answer = answer(reply);
                let ended = matches!(&answer, Err(why) if why.code == Code::SignInRequired);
                self.told.push(Told::Answer {
                    number,
                    ticket,
                    answer,
                });
                self.with(
                    |account| ended && account.number == number,
                    |account, tickets| {
                        account.reason = reason;
                        account.unauthorized(now.ticks, tickets)
                    },
                )
            }
            Asked::Check
            | Asked::Version(_)
            | Asked::Mark
            | Asked::Nothing
            | Asked::Browse(_)
            | Asked::Bytes(_) => vec![],
        }
    }

    fn fetched(&mut self, ticket: u64, status: u16, bytes: Option<Bytes>) {
        let Some(Asked::Bytes(number)) = self.tickets.waiting.remove(&ticket) else {
            return;
        };
        if self.signed_in_as(number).is_none() {
            return;
        }
        let bytes = match bytes {
            Some(bytes) if matches!(status, 200 | 206) => Ok(bytes),
            // Why not is in words, as for any other question.
            bytes => {
                let body = bytes.and_then(|bytes| String::from_utf8(bytes.0).ok());
                let reply = body.map(|body| Reply { status: 0, body });
                Err(answer(reply).err().unwrap_or_else(unanswered))
            }
        };
        self.told.push(Told::Fetched {
            number,
            ticket,
            bytes,
        });
    }

    /// Someone starts to add a workspace, from the first step.
    pub fn begin(&mut self) -> Vec<Do> {
        self.enter = Some(Enter::new(self.device.clone()));
        self.end_visit().into_iter().collect()
    }

    /// Someone signs in again to an account that has an [`Account::lapse`], at its server. The
    /// steps are those of adding a workspace. The account goes on with what is kept of it, under
    /// a new number. Somebody else can sign in there as well, and then this one stays as it is.
    pub fn begin_again(&mut self, number: u64, now: Now) -> Vec<Do> {
        let Some(origin) = self.account(number).map(|own| own.kept.origin.to_string()) else {
            return vec![];
        };
        let mut out = self.begin();
        out.extend(self.act(Act::Address(&origin), now));
        out
    }

    /// Someone would rather not add a workspace.
    pub fn cancel(&mut self) -> Vec<Do> {
        self.enter = None;
        self.end_visit().into_iter().collect()
    }

    /// One step back while adding a workspace. Nothing from the first step, and without
    /// one.
    pub fn back(&mut self) -> Option<Vec<Do>> {
        let went = self.enter.as_mut().is_some_and(Enter::back);
        went.then(|| self.end_visit().into_iter().collect())
    }

    pub fn act(&mut self, act: Act<'_>, now: Now) -> Vec<Do> {
        let random = (self.chance.bytes)();
        self.entering(now, |enter, tickets| {
            enter.act(act, now.unix, random, tickets)
        })
    }

    /// Says something where the problems of adding a workspace are, until the next step.
    /// False if nobody is adding one.
    pub fn say(&mut self, text: &str) -> bool {
        let Some(enter) = &mut self.enter else {
            return false;
        };
        enter.say(text);
        true
    }

    /// The system opened the app with this address. It isn't from this app, so it can
    /// be anything. [`Told::Returned`] passes on what no sign-in waits for.
    pub fn returned(&mut self, address: &str, now: Now) -> Vec<Do> {
        if !self.ready {
            self.arrived = Some((address.to_owned(), now.unix));
            return vec![];
        }
        if !self
            .enter
            .as_ref()
            .is_some_and(|enter| enter.awaits(address))
        {
            let address = Secret::new(address);
            self.told.push(Told::Returned { address });
            return vec![];
        }
        self.entering(now, |enter, tickets| {
            enter.returned(address, now.unix, tickets)
        })
    }

    /// No browser opened the page of [`Do::Browse`].
    pub fn no_browser(&mut self) -> Vec<Do> {
        if let Some(enter) = &mut self.enter {
            enter.stuck();
        }
        self.end_visit().into_iter().collect()
    }

    fn everyone(&mut self, mut act: impl FnMut(&mut Account, &mut Tickets) -> Vec<Do>) -> Vec<Do> {
        let mut out = vec![];
        let present = self.accounts.iter_mut();
        for account in present.filter(|own| own.is_active()) {
            out.extend(act(account, &mut self.tickets));
        }
        self.pass_on();
        out
    }

    /// For an app that goes on without a window and tells its person about new messages, such
    /// as from the tray of a computer. Then no stream rests while no window is shown, and the
    /// counts go on. Call it once, before the first [`Accounts::shown`]. A phone never does:
    /// there a push says that something is new.
    pub fn keep_hearing(&mut self, on: bool) {
        self.hears = on;
    }

    /// A window is shown, or none is any more.
    pub fn shown(&mut self, shown: bool, now: Now) -> Vec<Do> {
        self.visible = shown;
        let hears = self.hears;
        let mut out = self.everyone(|account, tickets| {
            if shown {
                account.foreground(now.ticks, tickets)
            } else {
                account.background(hears, now.ticks, tickets)
            }
        });
        if shown {
            out.extend(self.ask_lapsed());
        }
        out
    }

    /// The network came, or went.
    pub fn network(&mut self, there: bool, now: Now) -> Vec<Do> {
        let mut out = self.everyone(|account, tickets| {
            let decide = if there {
                Connection::nudge
            } else {
                Connection::offline
            };
            account.act(now.ticks, tickets, decide)
        });
        if there {
            out.extend(self.ask_lapsed());
        }
        out
    }

    /// Asks an account's server again which version it runs, and which one it wants of this
    /// app. [`Told::Version`] says it. Nothing without the account.
    pub fn ask_version(&mut self, number: u64) -> Option<Do> {
        let origin = self.signed_in_as(number)?.kept.origin.clone();
        let ticket = self.tickets.ask(Asked::Version(number));
        Some(Do::Check { ticket, origin })
    }

    /// Asks which devices are signed in to an account. They come in
    /// [`Account::sessions`].
    pub fn ask_sessions(&mut self, number: u64) -> Vec<Do> {
        self.with(
            |account| account.number == number,
            |account, tickets| vec![account.ask_sessions(tickets)],
        )
    }

    /// Ends the session of another device.
    pub fn end_session(&mut self, number: u64, session: Id, now: Now) -> Vec<Do> {
        let command = RevokeSession {
            session: session.clone(),
        };
        self.work(number, Work::End(session), &command, now)
    }

    fn work<C: Command>(&mut self, number: u64, work: Work, command: &C, now: Now) -> Vec<Do> {
        let op = self.new_id();
        self.with(
            |account| account.number == number,
            |account, tickets| match op {
                Some(op) => account.change(op, work, command, now.ticks, tickets),
                None => {
                    account.problem = Some(UNANSWERED.into());
                    vec![]
                }
            },
        )
    }

    /// For something new. Nothing if the system has no chance to give.
    pub fn new_id(&self) -> Option<Id> {
        let bytes = (self.chance.bytes)()?;
        Id::new(hex(&bytes[..16]))
    }

    /// Fit for a secret that this device makes, such as the code of an invite. Nothing if the
    /// system has no chance to give.
    pub fn random(&self) -> Option<[u8; 64]> {
        (self.chance.bytes)()
    }

    /// Where these accounts take their chance from, for a crate that makes its own IDs.
    pub fn chance(&self) -> Chance {
        self.chance
    }

    /// Finds out what these people are called, if nobody has asked yet. Afterwards
    /// [`Lists::called`](crate::Lists::called) knows.
    pub fn ask_names(&mut self, number: u64, people: Vec<Id>) -> Vec<Do> {
        self.with(
            |account| account.number == number,
            |account, tickets| account.ask_names(people, tickets),
        )
    }

    /// Follows a stream of an account's connection. What it says comes in [`Told::News`].
    /// `from` is the last event that the app has, or nothing for a fresh snapshot. Several
    /// readers can follow one stream, and share it. Give the reader back to
    /// [`Accounts::unfollow`]. Nothing without the account.
    pub fn follow(
        &mut self,
        number: u64,
        stream: &str,
        from: Option<i64>,
        now: Now,
    ) -> Option<(Reader, Vec<Do>)> {
        let mut reader = None;
        let out = self.with(
            |account| account.number == number,
            |account, tickets| {
                let (own, out) = account.follow(stream, from, now.ticks, tickets);
                reader = Some(own);
                out
            },
        );
        Some((reader?, out))
    }

    /// The view that followed a stream is gone.
    pub fn unfollow(&mut self, number: u64, reader: Reader, now: Now) -> Vec<Do> {
        self.live(number, now, |live, now| live.unsubscribe(reader, now))
    }

    /// Tells the others on a stream something that nobody keeps, such as that someone types.
    pub fn signal(
        &mut self,
        number: u64,
        stream: &str,
        kind: &str,
        data: serde_json::Value,
        now: Now,
    ) -> Vec<Do> {
        self.live(number, now, |live, _| live.signal(stream, kind, data))
    }

    /// Asks a question for an account. [`Told::Answer`] brings the answer, with this
    /// ticket. Nobody asks it again: a failure with [`Code::Unavailable`] may pass.
    pub fn ask<Q: Query>(&mut self, number: u64, question: &Q) -> Option<(u64, Vec<Do>)> {
        self.put_question(number, query(question))
    }

    /// The same for a caller that has the query only as its name and its JSON.
    pub fn ask_by_name(
        &mut self,
        number: u64,
        name: &str,
        args: &serde_json::Value,
    ) -> Option<(u64, Vec<Do>)> {
        self.put_question(number, query_by_name(name, args))
    }

    fn put_question(&mut self, number: u64, ask: Ask) -> Option<(u64, Vec<Do>)> {
        self.signed_in_as(number)?;
        let at = self.accounts.iter().position(|a| a.number == number)?;
        let asked = Asked::App(number);
        let send = self.accounts[at].send(ask, asked, &mut self.tickets);
        let Do::Send { ticket, .. } = send else {
            return None;
        };
        Some((ticket, vec![send]))
    }

    /// Sends a request that is no command because it carries something secret, such as a
    /// password. The answer comes as for [`Accounts::ask`]. Nobody sends it again: without an
    /// answer it may have worked, so ask the server how things are.
    pub fn call(&mut self, number: u64, request: Request) -> Option<(u64, Vec<Do>)> {
        self.put_question(number, request.into())
    }

    /// Sends a part of a file to a path of [`aulora_api::attachments::part`]. The answer comes as
    /// for [`Accounts::ask`], and is empty.
    pub fn put(&mut self, number: u64, path: String, bytes: Bytes) -> Option<(u64, Vec<Do>)> {
        let kept = self.signed_in_as(number)?.kept.clone();
        let ticket = self.tickets.ask(Asked::App(number));
        let put = Do::Put {
            ticket,
            origin: kept.origin,
            token: kept.token,
            path,
            bytes,
        };
        Some((ticket, vec![put]))
    }

    /// Gets the bytes at an address that the server gave, such as in
    /// [`Attachment::url`](aulora_api::attachments::Attachment::url), or this part of them.
    /// [`Told::Fetched`] brings them. Without a part it can be a small picture only.
    pub fn fetch(
        &mut self,
        number: u64,
        path: &str,
        range: Option<Range<u64>>,
    ) -> Option<(u64, Vec<Do>)> {
        // Anything else could name another server.
        let path = path.starts_with('/').then(|| path.to_owned())?;
        let origin = self.signed_in_as(number)?.kept.origin.clone();
        let ticket = self.tickets.ask(Asked::Bytes(number));
        let fetch = Do::Fetch {
            ticket,
            origin,
            path,
            range,
        };
        Some((ticket, vec![fetch]))
    }

    /// Changes something, under an operation of its own. It is sent again until there is an
    /// answer, which is [`News::Done`] or [`News::Failed`] with this ID. After
    /// [`DeleteAccount`], [`Told::Left`] says what became of the account. It is lost if the
    /// app ends. For what has to survive that, see [`Accounts::once`] and
    /// [`Accounts::transmit`]. If it makes something new, and nobody knows what became of the
    /// same one a moment ago, this is that one again. Nothing without the account, or if the
    /// system has no chance to give.
    ///
    /// [`News::Done`]: aulora_api_client::News::Done
    /// [`News::Failed`]: aulora_api_client::News::Failed
    pub fn change<C: Command>(
        &mut self,
        number: u64,
        command: &C,
        now: Now,
    ) -> Option<(Id, Vec<Do>)> {
        let args = serde_json::to_value(command).ok()?;
        self.put_change(number, C::NAME, args, C::LARGE, now)
    }

    /// The same for a caller that has the command only as its name and its JSON. Not for a large
    /// one, see [`Command::LARGE`].
    pub fn change_by_name(
        &mut self,
        number: u64,
        name: &str,
        args: serde_json::Value,
        now: Now,
    ) -> Option<(Id, Vec<Do>)> {
        self.put_change(number, name, args, false, now)
    }

    fn put_change(
        &mut self,
        number: u64,
        name: &str,
        args: serde_json::Value,
        large: bool,
        now: Now,
    ) -> Option<(Id, Vec<Do>)> {
        self.signed_in_as(number)?;
        let op = match self.makes.again(number, name, &args, now.ticks) {
            Some(op) => op,
            None => {
                let op = self.new_id()?;
                self.makes.left(number, &op, name, &args, now.ticks);
                op
            }
        };
        let own = op.clone();
        // Whoever sends it. An account that is deleted must not leave anything behind.
        let mut out = if name == DeleteAccount::NAME {
            self.begin_deletion(number, &op)
        } else {
            vec![]
        };
        out.extend(self.live(number, now, |live, now| {
            if large {
                live.large_command(own, name, args, now)
            } else {
                live.command(own, name, args, now)
            }
        }));
        Some((op, out))
    }

    /// A command for [`Accounts::run`]. Write it down first. Nothing without the account, or if
    /// the system has no chance to give.
    pub fn once<C: Command>(&self, number: u64, command: &C, now: Now) -> Option<Once> {
        // It is sent by its name later, and nobody hears of its size then.
        const { assert!(!C::LARGE) };
        let account = self.signed_in_as(number)?;
        Some(Once {
            op: self.new_id()?,
            at: account.server_time(now.ticks).unwrap_or(now.unix),
            name: C::NAME.to_owned(),
            args: serde_json::to_value(command).ok()?,
        })
    }

    /// Sends a command that the app has written down, as [`Accounts::change`] does, but under its
    /// own ID. [`is_unclear`](crate::is_unclear) says whether to run the same one again after a
    /// failure. Not while it has no answer yet. Nothing without the account.
    pub fn run(&mut self, number: u64, once: &Once, now: Now) -> Option<Vec<Do>> {
        self.signed_in_as(number)?;
        let Once { op, name, args, .. } = once.clone();
        Some(self.live(number, now, |live, now| live.command(op, &name, args, now)))
    }

    /// Before the command, in case the app ends now.
    fn begin_deletion(&mut self, number: u64, op: &Id) -> Vec<Do> {
        let mut accounts = self.accounts.iter_mut();
        if let Some(account) = accounts.find(|account| account.number == number) {
            account.deletes(op.clone());
        }
        vec![self.keep(Asked::Mark)]
    }

    /// Sends an operation that the app keeps itself, such as in an outbox, once. It left if
    /// this returns anything.
    pub fn transmit(&mut self, number: u64, call: Call, now: Now) -> Vec<Do> {
        self.live(number, now, |live, now| live.transmit(call, now))
    }

    /// Asks what became of such an operation. The same as for [`Accounts::transmit`]
    /// holds, and the answer can also be [`News::Absent`].
    ///
    /// [`News::Absent`]: aulora_api_client::News::Absent
    pub fn check(&mut self, number: u64, call: Call, now: Now) -> Vec<Do> {
        self.live(number, now, |live, now| live.check(call, now))
    }

    fn live(
        &mut self,
        number: u64,
        now: Now,
        decide: impl FnOnce(&mut Connection, u64) -> Vec<Effect>,
    ) -> Vec<Do> {
        self.with(
            |account| account.number == number,
            |account, tickets| account.act(now.ticks, tickets, decide),
        )
    }

    /// Joins the workspace. `invite` is a link or a code as someone got it, or nothing if
    /// the workspace takes this account without one.
    pub fn join(&mut self, number: u64, invite: Option<&str>, now: Now) -> Vec<Do> {
        let Some(invite) = invite else {
            return self.work(number, Work::Join, &Join {}, now);
        };
        let code = normalize_code(invite);
        if code.is_empty() {
            let mut accounts = self.accounts.iter_mut();
            if let Some(account) = accounts.find(|a| a.number == number) {
                account.problem = Some(NO_INVITE.into());
            }
            return vec![];
        }
        self.work(number, Work::Join, &RedeemInvite { code }, now)
    }

    /// Someone signs out here, or removes an account that has an [`Account::lapse`]. It stays in the
    /// list and [is leaving](Account::is_leaving) until this device can't sign them in again, also
    /// if the app ends right then: nobody may believe that before it is true. [`Accounts::parted`]
    /// says when it is.
    ///
    /// The connection ends now, and nothing can be sent for the account from here on. They have
    /// agreed that what isn't sent is lost, so nobody may read it later.
    pub fn leave(&mut self, number: u64, now: Now) -> Vec<Do> {
        self.held.remove(&number);
        let account = self.accounts.iter_mut().find(|a| a.number == number);
        let Some(account) = account.filter(|a| !a.is_leaving()) else {
            return vec![];
        };
        let mut out = account.part(now.ticks, &mut self.tickets);
        self.pass_on();
        out.push(self.keep(Asked::Nothing));
        // Whoever has signed in again since the yes begins with nothing.
        out.extend(self.arrive_late(now));
        out
    }

    /// Ends the session of an account that has [`parted`](Accounts::parted), and takes it from the
    /// list. Without [`Accounts::leave`] before that, this device still has to forget the sign-in.
    pub fn sign_out(&mut self, number: u64, now: Now) -> Vec<Do> {
        let Some(at) = self.accounts.iter().position(|a| a.number == number) else {
            return vec![];
        };
        // From this device first, whether or not the server can be told.
        let mut gone = self.accounts.remove(at);
        let mut out = gone.leave(now.ticks, &mut self.tickets);
        if gone.lapse().is_none() {
            out.push(gone.send(sign_out(), Asked::SignOut, &mut self.tickets));
        }
        if gone.parting == Some(true) {
            self.goes(&gone, Gone::SignedOut);
            // Ahead of what this device couldn't do for it, so that nobody misses that.
            self.told.rotate_right(1);
        } else {
            out.push(self.left(&gone, Gone::SignedOut));
        }
        out
    }
}

fn sign_out() -> Ask {
    Ask {
        method: Method::Post,
        path: path::SIGN_OUT.into(),
        body: Some(Secret::new("{}")),
    }
}

/// The token in an answer that signs someone in.
fn session_token(reply: &Reply) -> Option<Secret> {
    if reply.status != 200 {
        return None;
    }
    match serde_json::from_str(&reply.body) {
        Ok(Progress::Session { token, .. }) => token.map(Secret::new),
        _ => None,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unanswered() -> Failure {
    Failure {
        code: Code::Unavailable,
        message: UNANSWERED.into(),
        retry_after_ms: None,
    }
}

/// The text of a good answer, or why there is none.
fn answer(reply: Option<Reply>) -> Result<String, Failure> {
    match reply {
        // The second has nothing to say, such as about a part of a file that arrived.
        Some(reply) if matches!(reply.status, 200 | 204) => Ok(reply.body),
        // A proxy in front of the server answers with a page of its own.
        Some(reply) => Err(serde_json::from_str(&reply.body).unwrap_or_else(|_| unanswered())),
        None => Err(unanswered()),
    }
}

#[cfg(test)]
mod tests;
