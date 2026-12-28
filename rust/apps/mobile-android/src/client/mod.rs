//! What the app does with its servers, without Android, network or files. Each call says
//! what happened and gets back what to do about it. All of it runs in host tests.
//!
//! `aulora-account` keeps the accounts, connects them and signs people in. This half knows
//! where someone is, and describes the screens: `enter` those of adding a workspace, and
//! `view` what a screen is made of.

mod enter;
pub mod view;

use std::collections::BTreeMap;

use aulora_account::{Account, Accounts, Standing, Status, Told, explain};
pub use aulora_account::{Chance, Do, Event, Kept, Now, Refusal, Saved, Timer, Unopened};
use aulora_api::{
    Id,
    identity::{self, Device},
};

use self::view::{Action, Button, Kind, Row, Shape, Typed, View};

/// The version that a server's minimum is compared with.
pub const VERSION: &str = "2.0.0";

const RESET: &str = "This phone can’t open its saved sign-ins any more. Sign in again.";
const BUSY: &str = "This phone’s secure storage doesn’t answer, so your sign-ins can’t be opened now. \
    They’re still there.";
const UNSAVED: &str = "This phone couldn’t save your sign-in. You’ll have to sign in again after a \
    restart.";
const UNTOLD: &str = "You’re signed out on this phone, but the server couldn’t be told. End the \
    session from another device.";
const AUTHORITY: &str = "This phone doesn’t know who issued the server’s certificate, so nothing \
    was sent. If your organization has its own certificate authority, install its certificate in \
    Android’s security settings, then try again.";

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
    place: Place,
    /// Said once, above the lists.
    notice: Option<String>,
    /// To do with the next answer, such as saving that a visit to the browser is over.
    owed: Vec<Do>,
    numbers: Numbers,
}

impl Client {
    pub fn new(device: Device, chance: Chance) -> (Self, Vec<Do>) {
        let (accounts, first) = Accounts::new(device, chance);
        let this = Self {
            accounts,
            typed: Typed::default(),
            has_others: false,
            place: Place::Workspaces,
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
                if let [only] = self.accounts.all() {
                    self.place = Place::Channels(only.number);
                }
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
                self.place = Place::Channels(number);
            }
            Told::Left {
                number,
                name,
                by_server,
            } => {
                self.notice = by_server.then(|| format!("You were signed out of {name}."));
                self.numbers
                    .ids
                    .retain(|(account, _), _| *account != number);
                let was_here = match &self.place {
                    Place::Workspaces => false,
                    Place::Channels(at) | Place::Account(at) | Place::End(at, _) => *at == number,
                };
                if was_here {
                    self.place = Place::Workspaces;
                }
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
                self.place = Place::Channels(*number);
                return vec![];
            }
            Action::OpenAccount(number) => {
                self.notice = None;
                self.place = Place::Account(*number);
                return self.run(|accounts| accounts.ask_sessions(*number));
            }
            Action::SignOut(number) => return self.run(|accounts| accounts.sign_out(*number, now)),
            Action::EndSession(number, session) => {
                self.place = Place::End(*number, session.clone());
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
        match (action, self.place.clone()) {
            (Action::Continue, Place::End(number, session)) => {
                self.place = Place::Account(number);
                let Some(session) = Id::new(session) else {
                    return vec![];
                };
                self.run(|accounts| accounts.end_session(number, session, now))
            }
            (Action::Continue, Place::Channels(number)) => {
                let invite = typed.get(Kind::Invite);
                self.run(|accounts| accounts.join(number, Some(invite), now))
            }
            (Action::Join, Place::Channels(number)) => {
                self.run(|accounts| accounts.join(number, None, now))
            }
            _ => vec![],
        }
    }

    /// False if there is nothing to go back to, and Android should leave the app.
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
        if self.accounts.is_stuck() {
            return Some(stuck());
        }
        if !self.accounts.is_ready() {
            return None;
        }
        if let Some(enter) = self.accounts.enter() {
            return Some(enter::view(enter, self.has_others));
        }
        let notice = self.notice.clone();
        let (Place::Channels(number) | Place::Account(number) | Place::End(number, _)) =
            &self.place
        else {
            return Some(self.workspaces(notice));
        };
        let (number, place) = (*number, self.place.clone());
        let account = self.accounts.account(number)?;
        let numbers = &mut self.numbers;
        Some(match place {
            Place::End(_, session) => ending(account, &session),
            Place::Account(_) => devices(account, numbers),
            _ if account.lists.standing() == Standing::Outside => joining(account),
            _ => channels(account, numbers, notice),
        })
    }

    fn workspaces(&self, notice: Option<String>) -> View {
        let rows = self.accounts.all().iter().map(|account| Row {
            id: account.number as i64,
            title: account.name().to_owned(),
            detail: match account.status() {
                Some(status) => format!("{} · {}", account.host(), state(status)),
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
            ("accounts", self.accounts.all().len() as u64),
            ("waiting", self.accounts.waiting() as u64),
        ]
    }
}

/// Android’s own words where they say more than those for any device.
fn refusal(refusal: Refusal) -> &'static str {
    match refusal {
        Refusal::UnknownAuthority => AUTHORITY,
        other => other.message(),
    }
}

fn state(status: Status) -> &'static str {
    match status {
        Status::Refused(why) => refusal(why),
        other => other.message(),
    }
}

fn channels(account: &Account, numbers: &mut Numbers, notice: Option<String>) -> View {
    let status = account.status().map(|status| state(status).to_owned());
    let mut rows = vec![];
    for group in account.lists.groups() {
        rows.push(Row {
            id: numbers.of(account, format!("group {:?}", group.kind)),
            title: group.title,
            detail: String::new(),
            is_heading: true,
            tap: None,
        });
        for entry in group.channels {
            rows.push(Row {
                id: numbers.of(account, format!("channel {}", entry.id)),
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
        account
            .problem
            .clone()
            .or(offline.map(|status| state(status).to_owned()))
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
fn devices(account: &Account, numbers: &mut Numbers) -> View {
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

#[cfg(test)]
mod tests;
