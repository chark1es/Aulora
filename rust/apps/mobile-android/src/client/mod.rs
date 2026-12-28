//! What the app does with its servers, without Android, network or files. Each call says
//! what happened and gets back what to do about it. All of it runs in host tests.
//!
//! `enter` adds a workspace, `account` keeps one connected, `lists` holds what it shows,
//! and `view` describes the screens.

mod account;
mod enter;
mod lists;
pub mod view;

use std::collections::BTreeMap;

use aulora_api::{
    Code, Command, Failure, Id, Server,
    access::{Join, RedeemInvite, normalize_code},
    identity::{self, Device, RevokeSession, path},
};
use aulora_api_client::{
    Connection, Gate, Origin, Reply, Secret,
    sign_in::{Method, PendingVisit, Request, Session, Ticket},
};
use serde::{Deserialize, Serialize};

pub use self::account::Kept;
use self::{
    account::{Account, Work},
    enter::{Enter, Outcome},
    lists::{Need, Standing},
    view::{Action, Button, Kind, Row, Shape, Typed, View},
};

/// The version that a server's minimum is compared with.
pub const VERSION: &str = "2.0.0";

const RESET: &str = "This phone can’t open its saved sign-ins any more. Sign in again.";
const BUSY: &str = "This phone’s secure storage doesn’t answer, so your sign-ins can’t be opened now. \
    They’re still there.";
const UNSAVED: &str = "This phone couldn’t save your sign-in. You’ll have to sign in again after a \
    restart.";
const UNTOLD: &str = "You’re signed out on this phone, but the server couldn’t be told. End the \
    session from another device.";
const NO_INVITE: &str = "Enter the invite as you got it.";
const UNANSWERED: &str = "The server didn’t answer. Try again.";

/// Why Android won't trust a server's certificate. Nothing was sent to that server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Expired,
    NotYetValid,
    UnknownAuthority,
    WrongName,
    Revoked,
    Unreadable,
}

impl Refusal {
    pub fn message(self) -> &'static str {
        match self {
            Self::Expired => {
                "The server’s certificate has expired, so nothing was sent. Its operator has to \
                 renew it."
            }
            Self::NotYetValid => {
                "The server’s certificate isn’t valid yet, so nothing was sent. Check the date \
                 and time on this phone."
            }
            Self::UnknownAuthority => {
                "This phone doesn’t know who issued the server’s certificate, so nothing was \
                 sent. If your organization has its own certificate authority, install its \
                 certificate in Android’s security settings, then try again."
            }
            Self::WrongName => {
                "The server’s certificate is for another address, so nothing was sent. Check the \
                 address."
            }
            Self::Revoked => {
                "The server’s certificate was withdrawn, so nothing was sent. Ask its operator."
            }
            Self::Unreadable => {
                "The server’s certificate can’t be read, so nothing was sent. Ask its operator."
            }
        }
    }
}

/// One request, to a path on a server that is named apart from it.
#[derive(Clone, Debug)]
pub struct Ask {
    pub method: Method,
    pub path: String,
    /// JSON. It can hold a password.
    pub body: Option<Secret>,
}

impl From<Request> for Ask {
    fn from(request: Request) -> Self {
        Self {
            method: request.method,
            path: request.path.to_owned(),
            body: request.body,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Timer {
    /// An account's connection.
    Live(u64),
    /// Questions that an account asks again.
    Again(u64),
}

/// What to do, in order.
#[derive(Debug)]
pub enum Do {
    /// Read what [`Do::Keep`] wrote.
    Recall,
    /// Seal it and write it. The ticket comes back with [`Event::Saved`].
    Keep {
        ticket: u64,
        saved: Saved,
    },
    /// See which version a server runs.
    Check {
        ticket: u64,
        origin: Origin,
    },
    Send {
        ticket: u64,
        origin: Origin,
        token: Option<Secret>,
        ask: Ask,
    },
    /// Open the live connection.
    Open {
        socket: u64,
        origin: Origin,
        token: Secret,
    },
    Frame {
        socket: u64,
        text: String,
    },
    /// Says nothing more about it.
    Close {
        socket: u64,
    },
    /// Replaces an earlier one for the same timer.
    Wake {
        timer: Timer,
        after: u64,
    },
    /// Open a page in the system browser.
    Browse(String),
}

/// Why the saved sign-ins can't be opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unopened {
    /// Not now. Another try may work.
    Busy,
    /// Never again, such as after the phone's secure storage was reset.
    Lost,
}

/// What happened.
pub enum Event {
    Recalled(Result<Saved, Unopened>),
    Saved {
        ticket: u64,
        /// False if it lasts only until the app ends.
        kept: bool,
    },
    Checked {
        ticket: u64,
        gate: Gate,
        refused: Option<Refusal>,
    },
    Replied {
        ticket: u64,
        /// Nothing if nobody answered.
        reply: Option<Reply>,
        refused: Option<Refusal>,
    },
    Received {
        socket: u64,
        frame: Server,
    },
    /// The socket ended, or never opened.
    Closed {
        socket: u64,
        refused: Option<Refusal>,
    },
    /// The server doesn't know the token.
    Unauthorized {
        socket: u64,
    },
    Woke(Timer),
}

/// Everything that outlives the app.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub accounts: Vec<Kept>,
    /// The browser is in front, and Android may end the app meanwhile.
    pub visit: Option<PendingVisit>,
}

/// What a request was for.
#[derive(Debug)]
enum Asked {
    Check,
    SignIn(Ticket),
    Need(u64, Need),
    Sessions(u64),
    SignOut,
    /// The session that a newer sign-in to the same account replaced.
    Nothing,
    /// The page to open once the visit is saved.
    Browse(String),
}

/// Numbers for requests and sockets. None is used twice.
#[derive(Default)]
struct Tickets {
    last: u64,
    waiting: BTreeMap<u64, Asked>,
}

impl Tickets {
    fn next(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    fn ask(&mut self, asked: Asked) -> u64 {
        let ticket = self.next();
        self.waiting.insert(ticket, asked);
        ticket
    }
}

/// Where someone is.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Place {
    Workspaces,
    /// The channels of an account.
    Channels(u64),
    /// The devices that are signed in to it.
    Account(u64),
    /// Whether to end the session of another device, with the device's name.
    End(u64, String),
}

/// Where chance comes from. Tests use their own.
#[derive(Clone, Copy)]
pub struct Chance {
    /// 0 to 1, for pauses.
    pub unit: fn() -> f64,
    /// Fit for secrets. Nothing if the system has none to give.
    pub bytes: fn() -> Option<[u8; 64]>,
}

pub struct Client {
    device: Device,
    chance: Chance,
    tickets: Tickets,
    accounts: Vec<Account>,
    /// Someone is adding a workspace, which covers everything else.
    enter: Option<Enter>,
    place: Place,
    /// Said once, above the lists.
    notice: Option<String>,
    /// Whether the saved sign-ins are here.
    ready: bool,
    /// They are there and can't be opened now.
    stuck: bool,
    /// Whether a window is shown.
    visible: bool,
    /// The way back from the browser, if it came before they were.
    arrived: Option<(String, i64)>,
}

/// The two clocks. `ticks` goes on while the phone sleeps, and nobody can set it.
#[derive(Clone, Copy, Debug)]
pub struct Now {
    pub ticks: u64,
    /// Unix milliseconds.
    pub unix: i64,
}

impl Client {
    pub fn new(device: Device, chance: Chance) -> (Self, Vec<Do>) {
        let this = Self {
            device,
            chance,
            tickets: Tickets::default(),
            accounts: vec![],
            enter: None,
            place: Place::Workspaces,
            notice: None,
            ready: false,
            stuck: false,
            visible: false,
            arrived: None,
        };
        (this, vec![Do::Recall])
    }

    fn account(&mut self, number: u64) -> Option<&mut Account> {
        self.accounts.iter_mut().find(|a| a.number == number)
    }

    /// Runs `act` for one account, and then removes every account that is over.
    fn with(
        &mut self,
        find: impl Fn(&Account) -> bool,
        act: impl FnOnce(&mut Account, &mut Tickets) -> Vec<Do>,
    ) -> Vec<Do> {
        let mut out = match self.accounts.iter_mut().find(|account| find(account)) {
            Some(account) => act(account, &mut self.tickets),
            None => vec![],
        };
        while let Some(at) = self.accounts.iter().position(|account| account.over) {
            let mut gone = self.accounts.remove(at);
            self.notice = Some(format!("You were signed out of {}.", gone.name()));
            out.extend(gone.close());
            out.extend(self.left(gone.number));
        }
        out
    }

    /// After an account is gone from the list. Nothing of it stays, here or on disk.
    fn left(&mut self, number: u64) -> Vec<Do> {
        let was_here = match &self.place {
            Place::Workspaces => false,
            Place::Channels(at) | Place::Account(at) | Place::End(at, _) => *at == number,
        };
        if was_here {
            self.place = Place::Workspaces;
        }
        if self.accounts.is_empty() && self.enter.is_none() {
            let notice = self.notice.take();
            self.enter = Some(Enter::new(self.device.clone(), false, notice));
        }
        vec![self.keep(None, Asked::Nothing)]
    }

    fn keep(&mut self, visit: Option<PendingVisit>, then: Asked) -> Do {
        let accounts = self.accounts.iter().map(|a| a.kept.clone()).collect();
        Do::Keep {
            ticket: self.tickets.ask(then),
            saved: Saved { accounts, visit },
        }
    }

    pub fn handle(&mut self, event: Event, now: Now) -> Vec<Do> {
        match event {
            Event::Recalled(saved) => self.recalled(saved, now),
            Event::Saved { ticket, kept } => match self.tickets.waiting.remove(&ticket) {
                // Without the file it still works, unless Android ends the app meanwhile.
                Some(Asked::Browse(page)) => vec![Do::Browse(page)],
                _ => {
                    if !kept && !self.accounts.is_empty() {
                        self.tell(UNSAVED);
                    }
                    vec![]
                }
            },
            Event::Checked {
                ticket,
                gate,
                refused,
            } => {
                self.tickets.waiting.remove(&ticket);
                self.enter(now, |enter, tickets| {
                    enter.checked(ticket, gate, refused, tickets)
                })
            }
            Event::Replied {
                ticket,
                reply,
                refused,
            } => self.replied(ticket, reply, refused, now),
            Event::Received { socket, frame } => self.with(
                |account| account.has_socket(socket),
                |account, tickets| account.received(frame, now.ticks, tickets),
            ),
            Event::Closed { socket, refused } => self.with(
                |account| account.has_socket(socket),
                |account, tickets| account.closed(refused, now.ticks, tickets),
            ),
            Event::Unauthorized { socket } => self.with(
                |account| account.has_socket(socket),
                |account, tickets| account.act(now.ticks, tickets, |live, _| live.refused()),
            ),
            Event::Woke(Timer::Live(number)) => self.with(
                |account| account.number == number,
                |account, tickets| account.act(now.ticks, tickets, Connection::tick),
            ),
            Event::Woke(Timer::Again(number)) => self.with(
                |account| account.number == number,
                |account, tickets| account.retry(tickets),
            ),
        }
    }

    fn recalled(&mut self, saved: Result<Saved, Unopened>, now: Now) -> Vec<Do> {
        self.stuck = saved == Err(Unopened::Busy);
        if self.stuck {
            return vec![];
        }
        self.ready = true;
        let notice = saved.is_err().then(|| RESET.to_owned());
        let saved = saved.unwrap_or_default();
        let mut out = vec![];
        for kept in saved.accounts {
            let (_, more) = self.add(kept, now);
            out.extend(more);
        }
        if let [only] = &self.accounts[..] {
            self.place = Place::Channels(only.number);
        }
        let has_others = !self.accounts.is_empty();
        let visit = saved.visit.filter(|visit| !visit.is_over(now.unix));
        if let Some(visit) = visit {
            let device = self.device.clone();
            let (enter, first) = Enter::resume(device, has_others, visit, &mut self.tickets);
            self.enter = Some(enter);
            out.push(first);
        } else if !has_others {
            self.enter = Some(Enter::new(self.device.clone(), false, notice));
        }
        if let Some((address, unix)) = self.arrived.take() {
            out.extend(self.returned(address, Now { unix, ..now }));
        }
        out
    }

    fn add(&mut self, kept: Kept, now: Now) -> (u64, Vec<Do>) {
        let number = self.tickets.next();
        let mut account = Account::new(number, kept, self.chance.unit);
        let mut out = account.start(now.ticks, &mut self.tickets);
        if !self.visible {
            // The app was left before the sign-ins were here.
            out.extend(account.background(now.ticks, &mut self.tickets));
        }
        self.accounts.push(account);
        (number, out)
    }

    /// Runs a step of adding a workspace, if someone is still doing that.
    fn enter(
        &mut self,
        now: Now,
        step: impl FnOnce(&mut Enter, &mut Tickets) -> Outcome,
    ) -> Vec<Do> {
        let Some(enter) = &mut self.enter else {
            return vec![];
        };
        match step(enter, &mut self.tickets) {
            Outcome::Nothing => vec![],
            Outcome::Do(one) => vec![one],
            Outcome::Visit(page, visit) => vec![self.keep(Some(visit), Asked::Browse(page))],
            Outcome::Done(session) => self.signed_in(*session, now),
        }
    }

    fn signed_in(&mut self, session: Session, now: Now) -> Vec<Do> {
        self.enter = None;
        self.notice = session.removed.as_ref().and_then(enter::explain);
        let kept = Kept::from(session);
        let mut out = vec![];
        let same = |account: &Account| {
            account.kept.origin == kept.origin && account.kept.user == kept.user
        };
        // The same account again. Its older session would only lie around.
        if let Some(at) = self.accounts.iter().position(same) {
            let mut old = self.accounts.remove(at);
            out.extend(old.leave(now.ticks, &mut self.tickets));
            out.push(old.send(sign_out(), Asked::Nothing, &mut self.tickets));
        }
        let (number, more) = self.add(kept, now);
        self.place = Place::Channels(number);
        // Before anything else, in case the app ends now.
        out.insert(0, self.keep(None, Asked::Nothing));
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
        match asked {
            Asked::SignIn(ticket) => self.enter(now, |enter, tickets| {
                enter.replied(ticket, reply, refused, tickets)
            }),
            Asked::Need(number, need) => self.with(
                |account| account.number == number,
                |account, tickets| account.answered(need, answer(reply), now.ticks, tickets),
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
                        account.unauthorized(now.ticks, tickets)
                    }
                    Err(failure) => {
                        account.problem = Some(failure.message);
                        vec![]
                    }
                },
            ),
            Asked::SignOut => {
                let told = match answer(reply) {
                    Ok(_) => true,
                    // It was over already.
                    Err(failure) => failure.code == Code::SignInRequired,
                };
                if !told {
                    self.tell(UNTOLD);
                }
                vec![]
            }
            Asked::Check | Asked::Nothing | Asked::Browse(_) => vec![],
        }
    }

    /// Says something on whatever is open.
    fn tell(&mut self, text: &str) {
        match &mut self.enter {
            Some(enter) => enter.say(text),
            None => self.notice = Some(text.to_owned()),
        }
    }

    /// The system opened the app with this address. It isn't from this app, so it can
    /// be anything.
    pub fn returned(&mut self, address: String, now: Now) -> Vec<Do> {
        if !self.ready {
            self.arrived = Some((address, now.unix));
            return vec![];
        }
        self.enter(now, |enter, tickets| {
            enter.returned(&address, now.unix, tickets)
        })
    }

    pub fn no_browser(&mut self) {
        if let Some(enter) = &mut self.enter {
            enter.stuck();
        }
    }

    fn everyone(&mut self, mut act: impl FnMut(&mut Account, &mut Tickets) -> Vec<Do>) -> Vec<Do> {
        let mut out = vec![];
        for account in &mut self.accounts {
            out.extend(act(account, &mut self.tickets));
        }
        out
    }

    /// A window is shown, or none is any more.
    pub fn shown(&mut self, shown: bool, now: Now) -> Vec<Do> {
        self.visible = shown;
        self.everyone(|account, tickets| {
            if shown {
                account.foreground(now.ticks, tickets)
            } else {
                account.background(now.ticks, tickets)
            }
        })
    }

    /// The network came, or went.
    pub fn network(&mut self, there: bool, now: Now) -> Vec<Do> {
        self.everyone(|account, tickets| {
            let decide = if there {
                Connection::nudge
            } else {
                Connection::offline
            };
            account.act(now.ticks, tickets, decide)
        })
    }

    pub fn remember(&mut self, typed: &Typed) {
        if let Some(enter) = &mut self.enter {
            enter.remember(typed);
        }
    }

    /// What a field may show again after a rotation.
    pub fn typed(&self, kind: Kind) -> &str {
        self.enter.as_ref().map_or("", |enter| enter.typed(kind))
    }

    pub fn act(&mut self, action: &Action, typed: &Typed, now: Now) -> Vec<Do> {
        if self.stuck {
            self.stuck = false;
            return match action {
                Action::Retry => vec![Do::Recall],
                // Someone would rather start over. The next sign-in replaces the file.
                _ => self.recalled(Err(Unopened::Lost), now),
            };
        }
        match action {
            Action::Back => {
                self.back();
                return vec![];
            }
            Action::AddWorkspace => {
                self.notice = None;
                let has_others = !self.accounts.is_empty();
                self.enter = Some(Enter::new(self.device.clone(), has_others, None));
                return vec![];
            }
            Action::OpenWorkspace(number) => {
                self.notice = None;
                self.place = Place::Channels(*number);
                return vec![];
            }
            Action::OpenAccount(number) => {
                self.notice = None;
                self.place = Place::Account(*number);
                let number = *number;
                return self.with(
                    |account| account.number == number,
                    |account, tickets| vec![account.ask_sessions(tickets)],
                );
            }
            Action::SignOut(number) => return self.sign_out(*number, now),
            Action::EndSession(number, session) => {
                self.place = Place::End(*number, session.clone());
                return vec![];
            }
            _ => {}
        }
        if self.enter.is_some() {
            let random = (self.chance.bytes)();
            return self.enter(now, |enter, tickets| {
                enter.act(action, typed, now.unix, random, tickets)
            });
        }
        match (action, self.place.clone()) {
            (Action::Continue, Place::End(number, session)) => {
                self.place = Place::Account(number);
                self.end(number, session, now)
            }
            (Action::Continue | Action::Join, Place::Channels(number)) => {
                self.join(number, action, typed, now)
            }
            _ => vec![],
        }
    }

    /// Ends the session of another device.
    fn end(&mut self, number: u64, session: String, now: Now) -> Vec<Do> {
        let Some(session) = Id::new(session) else {
            return vec![];
        };
        let command = RevokeSession {
            session: session.clone(),
        };
        self.change(number, Work::End(session), &command, now)
    }

    fn change<C: Command>(&mut self, number: u64, work: Work, command: &C, now: Now) -> Vec<Do> {
        let bytes = (self.chance.bytes)();
        let op = bytes.and_then(|bytes| Id::new(hex(&bytes[..16])));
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

    /// Joins the workspace, with an invite unless the action says that none is needed.
    fn join(&mut self, number: u64, action: &Action, typed: &Typed, now: Now) -> Vec<Do> {
        if *action == Action::Join {
            return self.change(number, Work::Join, &Join {}, now);
        }
        let code = normalize_code(typed.get(Kind::Invite));
        if code.is_empty() {
            if let Some(account) = self.account(number) {
                account.problem = Some(NO_INVITE.into());
            }
            return vec![];
        }
        self.change(number, Work::Join, &RedeemInvite { code }, now)
    }

    fn sign_out(&mut self, number: u64, now: Now) -> Vec<Do> {
        let Some(at) = self.accounts.iter().position(|a| a.number == number) else {
            return vec![];
        };
        // From this phone first, whether or not the server can be told.
        let mut gone = self.accounts.remove(at);
        let mut out = gone.leave(now.ticks, &mut self.tickets);
        out.push(gone.send(sign_out(), Asked::SignOut, &mut self.tickets));
        self.notice = None;
        out.extend(self.left(number));
        out
    }

    /// False if there is nothing to go back to, and Android should leave the app.
    pub fn back(&mut self) -> bool {
        if let Some(enter) = &mut self.enter {
            if enter.back() {
                return true;
            }
            if self.accounts.is_empty() {
                return false;
            }
            self.enter = None;
            return true;
        }
        self.notice = None;
        self.place = match &self.place {
            Place::Workspaces => return false,
            Place::Channels(_) => Place::Workspaces,
            Place::Account(number) => Place::Channels(*number),
            Place::End(number, _) => Place::Account(*number),
        };
        true
    }

    /// What is on screen now. Nothing until the saved sign-ins are here, which takes an
    /// instant.
    pub fn view(&mut self) -> Option<View> {
        if self.stuck {
            return Some(stuck());
        }
        if !self.ready {
            return None;
        }
        if let Some(enter) = &self.enter {
            return Some(enter.view());
        }
        let notice = self.notice.clone();
        let (Place::Channels(number) | Place::Account(number) | Place::End(number, _)) =
            &self.place
        else {
            return Some(self.workspaces(notice));
        };
        let (number, place) = (*number, self.place.clone());
        let account = self.account(number)?;
        Some(match place {
            Place::End(_, session) => ending(account, &session),
            Place::Account(_) => devices(account),
            _ if account.lists.standing() == Standing::Outside => joining(account),
            _ => channels(account, notice),
        })
    }

    fn workspaces(&self, notice: Option<String>) -> View {
        let rows = self.accounts.iter().map(|account| Row {
            id: account.number as i64,
            title: account.name().to_owned(),
            detail: match account.status() {
                Some(status) => format!("{} · {status}", account.host()),
                None => account.host().to_owned(),
            },
            is_heading: false,
            tap: Some((Action::OpenWorkspace(account.number), "Open")),
        });
        View {
            shape: Shape {
                title: "Workspaces".into(),
                text: None,
                fields: vec![],
                buttons: vec![Button::other(Action::AddWorkspace, "Add")],
                goes_back: false,
                is_list: true,
            },
            status: notice,
            busy: false,
            rows: rows.collect(),
        }
    }

    /// Numbers for `adb shell dumpsys activity`.
    pub fn report(&self) -> [(&'static str, u64); 2] {
        [
            ("accounts", self.accounts.len() as u64),
            ("waiting", self.tickets.waiting.len() as u64),
        ]
    }
}

fn channels(account: &mut Account, notice: Option<String>) -> View {
    let status = account.status().map(str::to_owned);
    let rows = account.lists.rows();
    let empty = rows.is_empty() && account.lists.name().is_some();
    let empty = empty.then(|| "No channels yet.".to_owned());
    View {
        shape: Shape {
            title: account.name().to_owned(),
            text: None,
            fields: vec![],
            buttons: vec![Button::other(
                Action::OpenAccount(account.number),
                "Account",
            )],
            goes_back: true,
            is_list: true,
        },
        status: notice.or(status).or(empty),
        busy: false,
        rows,
    }
}

/// For someone who is signed in, and not in the workspace.
fn joining(account: &Account) -> View {
    let found = account.joining.as_ref();
    let banned = found.is_some_and(|found| found.banned);
    let listed = found.filter(|found| found.allowlisted && !found.banned);
    let open = listed.is_some_and(|found| found.email_verified)
        || found.is_some_and(|found| !found.invite_only && !found.banned);
    let mut text = String::from(if banned {
        "This account can’t join. Ask an owner of the workspace."
    } else {
        "You’re signed in, but not in this workspace yet. Paste the invite that you got, as a \
         link or a code."
    });
    if let Some(found) = listed.filter(|found| !found.email_verified) {
        let address = found.email_hint.as_deref().unwrap_or("your address");
        text += &format!(
            "\n\nWithout an invite, {address} may join once it is confirmed. You can do that in a \
             browser."
        );
    }
    let mut buttons = vec![];
    if !banned {
        buttons.push(Button::main(Action::Continue, "Join with an invite"));
    }
    if open {
        buttons.push(Button::other(Action::Join, "Join without one"));
    }
    buttons.push(Button::other(
        Action::OpenAccount(account.number),
        "Account",
    ));
    let busy = account.is_joining();
    let status = if busy {
        Some("Joining…".to_owned())
    } else {
        let offline = account.status().filter(|_| !account.is_online());
        account.problem.clone().or(offline.map(str::to_owned))
    };
    View {
        shape: Shape {
            title: found.map_or_else(
                || "Join the workspace".into(),
                |found| format!("Join {}", found.workspace),
            ),
            text: Some(text),
            fields: if banned { vec![] } else { vec![Kind::Invite] },
            buttons,
            goes_back: true,
            is_list: false,
        },
        status,
        busy,
        rows: vec![],
    }
}

fn stuck() -> View {
    View {
        shape: Shape {
            title: "Aulora".into(),
            text: Some(BUSY.into()),
            fields: vec![],
            buttons: vec![
                Button::main(Action::Retry, "Try again"),
                Button::other(Action::Continue, "Sign in again instead"),
            ],
            goes_back: false,
            is_list: false,
        },
        status: None,
        busy: false,
        rows: vec![],
    }
}

/// The devices that are signed in, this one first.
fn devices(account: &mut Account) -> View {
    let ids = account.number_sessions();
    let mut sessions: Vec<(i64, &identity::Session)> = ids
        .into_iter()
        .zip(account.sessions.iter().flatten())
        .collect();
    sessions.sort_by_key(|(_, session)| !session.current);
    let rows = sessions.iter().map(|(id, session)| Row {
        id: *id,
        title: device_name(session),
        detail: if session.current {
            "This phone".into()
        } else if account.is_ending(&session.id) {
            "Signing out…".into()
        } else {
            platform(&session.device.platform).into()
        },
        is_heading: false,
        tap: (!session.current).then(|| {
            let id = session.id.as_str().to_owned();
            (Action::EndSession(account.number, id), "Sign out")
        }),
    });
    let loading = account.sessions.is_none().then(|| "Loading…".to_owned());
    View {
        shape: Shape {
            title: "Signed-in devices".into(),
            text: None,
            fields: vec![],
            buttons: vec![Button::other(Action::SignOut(account.number), "Sign out")],
            goes_back: true,
            is_list: true,
        },
        status: account.problem.clone().or(loading),
        busy: false,
        rows: rows.collect(),
    }
}

fn ending(account: &Account, session: &str) -> View {
    let mut sessions = account.sessions.iter().flatten();
    let found = sessions.find(|other| other.id.as_str() == session);
    let name = found.map_or_else(|| "this device".into(), device_name);
    View {
        shape: Shape {
            title: format!("Sign out {name}?"),
            text: Some("It has to sign in again to see anything.".into()),
            fields: vec![],
            buttons: vec![
                Button::main(Action::Continue, "Sign out"),
                Button::other(Action::Back, "Cancel"),
            ],
            goes_back: true,
            is_list: false,
        },
        status: None,
        busy: false,
        rows: vec![],
    }
}

fn device_name(session: &identity::Session) -> String {
    let name = session.device.name.trim();
    if name.is_empty() {
        "Unnamed device".into()
    } else {
        name.into()
    }
}

fn platform(name: &str) -> &str {
    match name {
        "android" => "Android",
        "ios" => "iPhone or iPad",
        "macos" => "Mac",
        "windows" => "Windows",
        "linux" => "Linux",
        "web" => "Browser",
        other => other,
    }
}

fn sign_out() -> Ask {
    Ask {
        method: Method::Post,
        path: path::SIGN_OUT.into(),
        body: Some(Secret::new("{}")),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The text of a good answer, or why there is none.
fn answer(reply: Option<Reply>) -> Result<String, Failure> {
    let unavailable = || Failure {
        code: Code::Unavailable,
        message: UNANSWERED.into(),
        retry_after_ms: None,
    };
    match reply {
        Some(reply) if reply.status == 200 => Ok(reply.body),
        // A proxy in front of the server answers with a page of its own.
        Some(reply) => Err(serde_json::from_str(&reply.body).unwrap_or_else(|_| unavailable())),
        None => Err(unavailable()),
    }
}

#[cfg(test)]
mod tests;
