//! What the phones show and what a tap means, without a system, network or files. Each call
//! says what happened and gets back what to do about it. All of it runs in host tests.
//!
//! `aulora-account` keeps the accounts, connects them and signs people in. This knows where
//! someone is, and describes the screens: `enter` those of adding a workspace, `view` what a
//! screen is made of, and `panes` what is open.

mod enter;
pub mod panes;
pub mod view;

use std::collections::BTreeMap;

use aulora_account::{
    Account, Accounts, Chance, Do, Event, Now, Refusal, Standing, Status, Told, explain,
};
use aulora_api::{
    Id,
    chat::Unread,
    identity::{self, Device},
};
use aulora_client_chat::unread::{describe, label};
use serde::{Deserialize, Serialize};

use self::{
    panes::Panes,
    view::{Action, Badge, Button, Kind, Open, Row, Shape, Spot, Typed, View},
};

const RESET: &str = "This phone can’t open its saved sign-ins any more. Sign in again.";
const BUSY: &str = "This phone’s secure storage doesn’t answer, so your sign-ins can’t be opened now. \
    They’re still there.";
const UNSAVED: &str = "This phone couldn’t save your sign-in. You’ll have to sign in again after a \
    restart.";
const UNTOLD: &str = "You’re signed out on this phone, but the server couldn’t be told. End the \
    session from another device.";

/// What can be open in a workspace, on top of its channels.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Pane {
    /// The devices that are signed in to the account.
    Account,
    /// Whether to end the session of another device, by its number.
    End(String),
}

/// Where someone was, for the next run of the app. It names servers, people and things by
/// their addresses and IDs, and has nothing that somebody wrote. So a plain file will do.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Place(Panes<String, Pane>);

/// A name for an account that lasts longer than its number.
fn lasting(account: &Account) -> String {
    format!("{} {}", account.kept.origin, account.kept.user)
}

/// Row ids by the account and what the row is for. They stay while others come and go.
#[derive(Default)]
struct Numbers {
    last: i64,
    ids: BTreeMap<(u64, String), i64>,
}

impl Numbers {
    fn of(&mut self, account: &Account, key: String) -> i64 {
        let id = self.ids.entry((account.number, key)).or_insert_with(|| {
            self.last += 1;
            self.last
        });
        *id
    }
}

pub struct Client {
    accounts: Accounts,
    /// What was typed while adding a workspace, for a field that may show it again.
    typed: Typed,
    /// Whether there was anything to go back to when someone began to add one.
    has_others: bool,
    panes: Panes<u64, Pane>,
    /// Where someone was in the last run, until the accounts are here.
    before: Place,
    /// What to do about a certificate whose issuer the phone doesn't know. It names the
    /// system's own settings.
    authority: &'static str,
    /// The row at the top of each list that someone left, and how much of it was above.
    spots: BTreeMap<Spot, (i64, f32)>,
    /// Said once, above the lists.
    notice: Option<String>,
    /// To do with the next answer, such as saving that a visit to the browser is over.
    owed: Vec<Do>,
    numbers: Numbers,
}

impl Client {
    /// `authority` is said about a certificate whose issuer the phone doesn't know, and says
    /// where its settings take one from an organization.
    pub fn new(device: Device, chance: Chance, authority: &'static str) -> (Self, Vec<Do>) {
        let (accounts, first) = Accounts::new(device, chance);
        let this = Self {
            accounts,
            typed: Typed::default(),
            has_others: false,
            panes: Panes::default(),
            before: Place::default(),
            authority,
            spots: BTreeMap::new(),
            notice: None,
            owed: vec![],
            numbers: Numbers::default(),
        };
        (this, first)
    }

    /// Lets the accounts decide, and then goes where that leads.
    fn run(&mut self, decide: impl FnOnce(&mut Accounts) -> Vec<Do>) -> Vec<Do> {
        let mut out = decide(&mut self.accounts);
        for told in self.accounts.told() {
            self.follow(told);
        }
        out.append(&mut self.owed);
        out
    }

    fn follow(&mut self, told: Told) {
        match told {
            Told::Ready { lost } => {
                self.return_there();
                self.has_others = !self.accounts.all().is_empty();
                let resumed = self.accounts.enter().and_then(|enter| enter.rules());
                if let Some(rules) = resumed {
                    let address = rules.origin().as_str().to_owned();
                    self.typed.put(Kind::Address, address);
                } else if !self.has_others {
                    self.begin();
                }
                if lost {
                    self.tell(RESET);
                }
            }
            Told::SignedIn { number, removed } => {
                self.typed = Typed::default();
                self.notice = removed.as_ref().and_then(explain);
                // An older sign-in to the same account may have gone.
                self.forget();
                self.panes.go(Some(number));
            }
            Told::Left {
                name, by_server, ..
            } => {
                self.notice = by_server.then(|| format!("You were signed out of {name}."));
                self.forget();
                if self.accounts.all().is_empty() && self.accounts.enter().is_none() {
                    self.begin();
                    if let Some(notice) = self.notice.take() {
                        self.tell(&notice);
                    }
                }
            }
            // No conversation is open yet.
            Told::News { .. } | Told::Answer { .. } => {}
            Told::Unsaved => self.tell(UNSAVED),
            Told::Untold => self.tell(UNTOLD),
        }
    }

    /// Opens what was open in the last run, for the accounts that are still here.
    fn return_there(&mut self) {
        let all = self.accounts.all();
        let number = |name: &String| {
            let own = all.iter().find(|account| lasting(account) == *name);
            own.map(|account| account.number)
        };
        self.panes = std::mem::take(&mut self.before).0.rename(number);
        let is_nowhere = self.panes.here().is_none();
        if let [only] = all
            && is_nowhere
        {
            self.panes.go(Some(only.number));
        }
        let here = self.panes.here().copied();
        if let Some(here) = here.filter(|_| self.panes.top() == Some(&Pane::Account)) {
            self.owed.extend(self.accounts.ask_sessions(here));
        }
    }

    /// The last run left this. Call it before anything has happened.
    pub fn resume(&mut self, before: Place) {
        self.before = before;
    }

    /// Where someone is now. Nothing until the accounts are here: what the last run left
    /// still counts then.
    pub fn place(&self) -> Option<Place> {
        if !self.accounts.is_ready() {
            return None;
        }
        let mut panes = self.panes.clone();
        // Nobody should find a question that they don't remember.
        panes.cut(|pane| matches!(pane, Pane::End(_)));
        let name = |number: &u64| self.accounts.account(*number).map(lasting);
        Some(Place(panes.rename(name)))
    }

    /// Drops everything about accounts that aren't here any more.
    fn forget(&mut self) {
        let there = self.accounts.all();
        let is_there = |number: u64| there.iter().any(|account| account.number == number);
        self.panes.retain(|number| is_there(*number));
        self.numbers.ids.retain(|(number, _), _| is_there(*number));
        self.spots
            .retain(|spot, _| spot.account().is_none_or(is_there));
    }

    /// Someone goes away from a list. `top` is its first row in view, and how much of that
    /// is above the list.
    pub fn leave_spot(&mut self, spot: Spot, top: Option<(i64, f32)>) {
        // A list closes after its account has gone.
        let gone = |number| self.accounts.account(number).is_none();
        match top.filter(|_| !spot.account().is_some_and(gone)) {
            Some(top) => self.spots.insert(spot, top),
            None => self.spots.remove(&spot),
        };
    }

    /// Where someone was in a list that they come back to.
    pub fn spot(&self, spot: Spot) -> Option<(i64, f32)> {
        self.spots.get(&spot).copied()
    }

    /// Shows the first step of adding a workspace, which covers everything else.
    fn begin(&mut self) {
        self.typed = Typed::default();
        self.has_others = !self.accounts.all().is_empty();
        self.owed.extend(self.accounts.begin());
    }

    /// Says something on whatever is open.
    fn tell(&mut self, text: &str) {
        if !self.accounts.say(text) {
            self.notice = Some(text.to_owned());
        }
    }

    pub fn handle(&mut self, event: Event, now: Now) -> Vec<Do> {
        self.run(|accounts| accounts.handle(event, now))
    }

    /// The system opened the app with this address. It isn't from this app, so it can
    /// be anything.
    pub fn returned(&mut self, address: String, now: Now) -> Vec<Do> {
        self.run(|accounts| accounts.returned(&address, now))
    }

    pub fn no_browser(&mut self) -> Vec<Do> {
        self.accounts.no_browser()
    }

    /// A window is shown, or none is any more.
    pub fn shown(&mut self, shown: bool, now: Now) -> Vec<Do> {
        self.run(|accounts| accounts.shown(shown, now))
    }

    /// Whether someone is still signed in to this account.
    pub fn has(&self, account: u64) -> bool {
        self.accounts.account(account).is_some()
    }

    /// The network came, or went.
    pub fn network(&mut self, there: bool, now: Now) -> Vec<Do> {
        self.run(|accounts| accounts.network(there, now))
    }

    pub fn remember(&mut self, typed: &Typed) {
        if self.accounts.enter().is_some() {
            self.typed.keep(typed);
        }
    }

    /// What a field may show again after a rotation.
    pub fn typed(&self, kind: Kind) -> &str {
        match self.accounts.enter() {
            Some(_) => self.typed.get(kind),
            None => "",
        }
    }

    pub fn act(&mut self, action: &Action, typed: &Typed, now: Now) -> Vec<Do> {
        if self.accounts.is_stuck() {
            return self.run(|accounts| match action {
                Action::Retry => accounts.recall_again(),
                // Someone would rather start over.
                _ => accounts.start_over(now),
            });
        }
        match action {
            Action::Back => {
                self.back();
                return std::mem::take(&mut self.owed);
            }
            Action::AddWorkspace => {
                self.notice = None;
                self.begin();
                return std::mem::take(&mut self.owed);
            }
            Action::OpenWorkspace(number) => {
                self.notice = None;
                self.panes.go(Some(*number));
                // What someone left open there may be old by now.
                if self.panes.top() == Some(&Pane::Account) {
                    return self.run(|accounts| accounts.ask_sessions(*number));
                }
                return vec![];
            }
            Action::Switch => {
                self.notice = None;
                self.panes.go(None);
                return vec![];
            }
            Action::OpenAccount(number) => {
                self.notice = None;
                self.panes.push(*number, Pane::Account);
                self.spots.remove(&Spot::Devices(*number));
                return self.run(|accounts| accounts.ask_sessions(*number));
            }
            Action::SignOut(number) => return self.run(|accounts| accounts.sign_out(*number, now)),
            Action::EndSession(number, session) => {
                self.panes.push(*number, Pane::End(session.clone()));
                return vec![];
            }
            _ => {}
        }
        self.remember(typed);
        if let Some(enter) = self.accounts.enter() {
            let Some(act) = enter::meaning(enter, action, typed) else {
                return vec![];
            };
            return self.run(|accounts| accounts.act(act, now));
        }
        let Some(number) = self.panes.here().copied() else {
            return vec![];
        };
        match (action, self.panes.top().cloned()) {
            (Action::Continue, Some(Pane::End(session))) => {
                self.panes.back();
                let Some(session) = Id::new(session) else {
                    return vec![];
                };
                self.run(|accounts| accounts.end_session(number, session, now))
            }
            (Action::Continue, None) => {
                let invite = typed.get(Kind::Invite);
                self.run(|accounts| accounts.join(number, Some(invite), now))
            }
            (Action::Join, None) => self.run(|accounts| accounts.join(number, None, now)),
            _ => vec![],
        }
    }

    /// False if there is nothing to go back to. Android then leaves the app.
    pub fn back(&mut self) -> bool {
        if self.accounts.enter().is_some() {
            if let Some(out) = self.accounts.back() {
                self.owed.extend(out);
                return true;
            }
            if self.accounts.all().is_empty() {
                return false;
            }
            self.owed.extend(self.accounts.cancel());
            return true;
        }
        self.notice = None;
        self.panes.back()
    }

    /// The phone went back by itself, as an iPhone does after a swipe. The stack of this
    /// account's workspace has so many screens now, with its first one.
    pub fn settle(&mut self, account: u64, screens: usize) {
        if !self.panes.settle(&account, screens).is_empty() {
            self.notice = None;
        }
    }

    /// What is on screen now. Nothing until the saved sign-ins are here, which takes an
    /// instant.
    pub fn view(&mut self) -> Option<View> {
        if self.accounts.is_stuck() {
            return Some(stuck());
        }
        if !self.accounts.is_ready() {
            return None;
        }
        if let Some(enter) = self.accounts.enter() {
            return Some(enter::view(enter, self.has_others, self.authority));
        }
        let here = self.panes.here().copied();
        let Some(account) = here.and_then(|here| self.accounts.account(here)) else {
            return Some(self.workspaces(self.notice.clone()));
        };
        let several = self.accounts.all().len() > 1;
        Some(match self.panes.top() {
            Some(pane) => opened(account, pane, &mut self.numbers, several),
            None => {
                let notice = self.notice.clone();
                first(account, &mut self.numbers, several, notice, self.authority)
            }
        })
    }

    /// Every screen that is open, for a phone that keeps those below the top one, such as to
    /// show them during a swipe. [`Client::view`] is the one on top.
    pub fn open(&mut self) -> Option<Open> {
        if self.accounts.is_stuck() {
            return Some(Open {
                cover: Some(stuck()),
                workspaces: self.workspaces(None),
                stack: None,
            });
        }
        if !self.accounts.is_ready() {
            return None;
        }
        let enter = self.accounts.enter();
        let cover = enter.map(|enter| enter::view(enter, self.has_others, self.authority));
        let here = self.panes.here().copied();
        let account = here.and_then(|here| self.accounts.account(here));
        // Said once, so only where someone looks.
        let notice = self.notice.clone().filter(|_| cover.is_none());
        let Some(account) = account else {
            return Some(Open {
                cover,
                workspaces: self.workspaces(notice),
                stack: None,
            });
        };
        let several = self.accounts.all().len() > 1;
        let panes = self.panes.open(&account.number);
        let mut screens = vec![first(
            account,
            &mut self.numbers,
            several,
            notice.filter(|_| panes.is_empty()),
            self.authority,
        )];
        for pane in panes {
            screens.push(opened(account, pane, &mut self.numbers, several));
        }
        let number = account.number;
        Some(Open {
            cover,
            workspaces: self.workspaces(None),
            stack: Some((number, screens)),
        })
    }

    fn workspaces(&self, notice: Option<String>) -> View {
        let rows = self.accounts.all().iter().map(|account| Row {
            id: account.number as i64,
            title: account.name().to_owned(),
            detail: match account.status() {
                Some(status) => {
                    format!("{} · {}", account.host(), state(status, self.authority))
                }
                None => account.host().to_owned(),
            },
            is_heading: false,
            badge: waiting(account),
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
                spot: Some(Spot::Workspaces),
            },
            status: notice,
            busy: false,
            rows: rows.collect(),
        }
    }

    /// Numbers for whoever looks at the app from outside.
    pub fn report(&self) -> [(&'static str, u64); 2] {
        [
            ("accounts", self.accounts.all().len() as u64),
            ("waiting", self.accounts.waiting() as u64),
        ]
    }
}

/// The button of a list, and beside it the way to the other workspaces if there are any.
fn with_switch(several: bool, action: Action, label: &str) -> Vec<Button> {
    let mut buttons = vec![Button::other(action, label)];
    if several {
        buttons.push(Button::other(Action::Switch, "Switch"));
    }
    buttons
}

/// The system's own words where they say more than those for any device.
fn refusal(refusal: Refusal, authority: &'static str) -> &'static str {
    match refusal {
        Refusal::UnknownAuthority => authority,
        other => other.message(),
    }
}

fn state(status: Status, authority: &'static str) -> &'static str {
    match status {
        Status::Refused(why) => refusal(why, authority),
        other => other.message(),
    }
}

/// The first screen of a workspace.
fn first(
    account: &Account,
    numbers: &mut Numbers,
    several: bool,
    notice: Option<String>,
    authority: &'static str,
) -> View {
    if account.lists.standing() == Standing::Outside {
        joining(account, authority)
    } else {
        channels(account, numbers, several, notice, authority)
    }
}

/// What is open on top of that.
fn opened(account: &Account, pane: &Pane, numbers: &mut Numbers, several: bool) -> View {
    match pane {
        Pane::Account => devices(account, numbers, several),
        Pane::End(session) => ending(account, session),
    }
}

/// What waits in one channel.
fn unread(one: &Unread) -> Option<Badge> {
    let for_you = one.mentions + one.threads;
    Some(Badge {
        count: (for_you > 0).then(|| label(for_you)),
        spoken: describe(one)?,
    })
}

/// What waits in a whole workspace.
fn waiting(account: &Account) -> Option<Badge> {
    let total = account.waiting();
    let count = (total.for_you > 0).then(|| label(total.for_you));
    let spoken = match &count {
        Some(count) => format!("{count} for you"),
        None if total.activity => "new messages".into(),
        None => return None,
    };
    Some(Badge { count, spoken })
}

fn channels(
    account: &Account,
    numbers: &mut Numbers,
    several: bool,
    notice: Option<String>,
    authority: &'static str,
) -> View {
    let status = account.status();
    let status = status.map(|status| state(status, authority).to_owned());
    let mut rows = vec![];
    for group in account.lists.groups() {
        rows.push(Row {
            id: numbers.of(account, format!("group {:?}", group.kind)),
            title: group.title,
            detail: String::new(),
            is_heading: true,
            badge: None,
            tap: None,
        });
        for entry in group.channels {
            rows.push(Row {
                id: numbers.of(account, format!("channel {}", entry.id)),
                badge: account.unread(&entry.id).and_then(unread),
                title: entry.title,
                detail: entry.detail,
                is_heading: false,
                tap: None,
            });
        }
    }
    let empty = rows.is_empty() && account.lists.name().is_some();
    let empty = empty.then(|| "No channels yet.".to_owned());
    View {
        shape: Shape {
            title: account.name().to_owned(),
            text: None,
            fields: vec![],
            buttons: with_switch(several, Action::OpenAccount(account.number), "Account"),
            goes_back: true,
            is_list: true,
            spot: Some(Spot::Channels(account.number)),
        },
        status: notice.or(status).or(empty),
        busy: false,
        rows,
    }
}

/// For someone who is signed in, and not in the workspace.
fn joining(account: &Account, authority: &'static str) -> View {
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
        account
            .problem
            .clone()
            .or(offline.map(|status| state(status, authority).to_owned()))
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
            spot: None,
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
            spot: None,
        },
        status: None,
        busy: false,
        rows: vec![],
    }
}

/// The devices that are signed in, this one first.
fn devices(account: &Account, numbers: &mut Numbers, several: bool) -> View {
    let mut sessions: Vec<&identity::Session> = account.sessions.iter().flatten().collect();
    sessions.sort_by_key(|session| !session.current);
    let rows = sessions.into_iter().map(|session| Row {
        id: numbers.of(account, format!("session {}", session.id)),
        title: device_name(session),
        detail: if session.current {
            "This phone".into()
        } else if account.is_ending(&session.id) {
            "Signing out…".into()
        } else {
            platform(&session.device.platform).into()
        },
        is_heading: false,
        badge: None,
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
            buttons: with_switch(several, Action::SignOut(account.number), "Sign out"),
            goes_back: true,
            is_list: true,
            spot: Some(Spot::Devices(account.number)),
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
            spot: None,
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

#[cfg(test)]
mod tests;
