//! Coming to 2.0: what 1.x has left on this phone, links that open the app, and a server that
//! wants a newer one.
//!
//! **Nothing of 1.x is ever sent by itself.** Its unsent messages stand in a list until the
//! person has put each of them into its conversation or put it away. `aulora-from-1x` reads
//! them, and the app does what is left to do on the disk: see [`Hint::Leave1x`].

mod disk;
mod links;

use std::collections::{BTreeMap, BTreeSet};

use aulora_account::{Account, Accounts, Act, Do, Gone, Now, Problem, Standing, Told};
use aulora_api::{
    Failure, Id,
    chat::{Locate, Located},
    identity::{Mailed, Verify, path},
};
use aulora_api_client::{Gate, News, Secret, is_newer, sign_in::Request};
use aulora_conversation::Shelf;
use aulora_from_1x::{Past, UNREADABLE, Work};
use aulora_storage::Store;
use serde::{Deserialize, Serialize};

pub use self::disk::Disk;
use self::links::Link;
use crate::{
    Client, Pane,
    chat::{Hint, Room},
    rooms::Errand,
    stores,
    view::{Action, Button, Kind, Row, Shape, Spot, Typed, View},
};

// `update.sh` of the Android app looks for this title, for "Don’t show again" and "Don’t show it
// again", and for the names of workspaces. Change them there too.
pub const TITLE: &str = "Unsent messages from the earlier app";
const ABOUT: &str = "Aulora never sends any of this by itself. The earlier app may have sent \
    something after it wrote this list, so look in the conversation first.";
const NOTHING: &str = "There is nothing left here.";
const GONE: &str = "You can’t write in this conversation, or it isn’t here. You can still copy the \
    text.";
const UNOWNED: &str = "The earlier app didn’t note who wrote this";
const COPIED: &str = "Copied.";
const ONE_MOMENT: &str = "One moment…";
const AWAY: &str = "Copy it first if you still need it. This phone won’t show it again.";
const HERE_BEFORE: &str = "Your workspaces from the earlier app are below. Sign in to each of them \
    once more.";
const UNLISTED: &str = "You had workspaces in the earlier app, and this version can’t see which. \
    Enter their addresses again.";
const INVITED: &str = "Your invite is ready for as soon as you’re signed in.";
const BUSY: &str = "Finish this first, and then open the link again.";
const FILLED_IN: &str = "The invite from your link is filled in.";

/// How long an answer about versions holds, in milliseconds. A phone connects again and again.
const HOLDS: u64 = 10 * 60 * 1000;

/// What fits into a row of the list. Whatever is longer has to be opened to count as seen.
const IN_A_ROW: usize = 200;

/// What someone does here. The account is the workspace where they are, if they are in one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Does {
    /// Sign in to a workspace of 1.x again, by its address.
    SignIn(String),
    /// Opens the list of unsent messages.
    Open,
    /// One of them, by its key. The same holds for those below.
    One(String),
    /// Into the field of its conversation, below whatever is written there.
    Put(String),
    Copy(String),
    /// Asks first.
    Away(String),
    PutAway(String),
    /// The note about messages that this version can't read.
    HideNote,
    /// The page of this app in the phone's store.
    Store,
    /// Whether the server still wants a newer app.
    CheckVersion,
    /// Mails a code to the account's own address, which may join once that is confirmed.
    MailCode,
    /// The code from that mail is in its field.
    Confirm,
    ForgetCode,
}

/// A page about unsent messages.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum At {
    List,
    One(String),
    Away(String),
}

/// An invite from a link.
struct Invite {
    code: String,
    /// The account that it is for. It never goes to another one.
    owner: Option<u64>,
}

/// A text of 1.x on its way into a field.
struct Moving {
    account: u64,
    channel: Id,
    slot: aulora_conversation::Slot,
    key: String,
    text: String,
    /// Its store looks whether it has the draft.
    is_asked: bool,
}

/// What an account's server says about versions.
#[derive(Default)]
struct Version {
    /// When it was asked, on the clock that goes on.
    asked: u64,
    /// This app is older than what it takes.
    minimum: Option<String>,
    /// It takes this app, and would like that one more.
    newer: Option<String>,
}

/// Someone confirms their address, to join without an invite.
#[derive(Default)]
struct Confirming {
    account: u64,
    /// The request that is on its way.
    ticket: Option<u64>,
    /// The address, and what goes with the code. Nothing until the mail is.
    mailed: Option<(String, Secret)>,
}

#[derive(Default)]
pub(crate) struct Arriving {
    /// The version of this app. Empty until it has said so.
    pub own: &'static str,
    versions: BTreeMap<u64, Version>,
    confirming: Option<Confirming>,
    /// Nothing until the app has read it.
    past: Option<Past>,
    /// Whose account it is, and where. Once it is gone, nobody else can say that.
    people: BTreeMap<u64, (Id, String)>,
    /// The pages on top of everything else, for someone who isn't in a workspace.
    cover: Vec<At>,
    /// What someone has seen in full, or copied.
    seen: BTreeSet<String>,
    said: Option<String>,
    /// The first message of a thread, whose channel the server is asked for.
    locating: Option<(u64, u64, String)>,
    moving: Vec<Moving>,
    invite: Option<Invite>,
    /// The server that a link has put into the field.
    linked: Option<String>,
    /// How often a link has filled in a field.
    fills: u64,
    is_hidden: bool,
    /// What the app was already told to do, for the sign-ins of 1.x and for its messages.
    left: (bool, bool),
}

/// Whether a draft is on the disk. A store does this behind everything that it was given
/// before.
#[derive(Debug, PartialEq)]
pub struct Look {
    channel: Id,
    slot: aulora_conversation::Slot,
    key: String,
    text: String,
}

/// What came of a [`Look`].
#[derive(Debug, PartialEq)]
pub struct Looked {
    key: String,
    is_there: bool,
}

impl Look {
    pub(crate) fn run(self, store: &Store) -> Looked {
        let draft = Shelf::default().draft(store, &self.channel, &self.slot);
        Looked {
            // If nobody can tell, it isn't there yet, and stays in the list.
            is_there: draft.is_ok_and(|draft| draft.contains(&self.text)),
            key: self.key,
        }
    }
}

fn short(work: &Work) -> String {
    let text = work.for_copying();
    let mut short: String = text.chars().take(IN_A_ROW).collect();
    if short.len() < text.len() {
        short.push('…');
    }
    short
}

/// Whether this person wrote it. What 1.x knew no owner of is nobody's: put into a
/// conversation, it could go out in the wrong person's name. So it can only be copied.
fn is_by(work: &Work, account: &Account) -> bool {
    work.user.as_ref() == Some(&account.kept.user)
}

/// A row's own number. Its key begins with digits that nobody else has.
fn number(key: &str) -> i64 {
    let digits = key.bytes().take(15);
    let sum = digits.fold(0, |sum, byte| (sum << 4) | i64::from(byte & 15));
    sum | (1 << 60)
}

/// The name of a server without what is before it.
fn host(address: &str) -> &str {
    address.split_once("://").map_or(address, |(_, host)| host)
}

fn does(account: Option<u64>, does: Does) -> Action {
    Action::Arriving(account, does)
}

/// In place of a workspace whose server doesn't take this app any more.
fn too_old(account: &Account, minimum: &str) -> View {
    let of = Some(account.number);
    let text = format!(
        "{} needs version {minimum} of this app, or a newer one. What you have written stays on \
         this phone.",
        account.name()
    );
    View {
        shape: Shape {
            title: "Update Aulora".into(),
            text: Some(text),
            buttons: vec![
                Button::main(does(None, Does::Store), "Open the store"),
                Button::other(does(of, Does::CheckVersion), "Try again"),
                Button::other(Action::Switch, "Other workspaces"),
            ],
            goes_back: true,
            ..Shape::default()
        },
        status: None,
        busy: false,
        rows: vec![],
    }
}

fn count_of(count: usize) -> String {
    format!("{TITLE} ({count})")
}

impl Arriving {
    /// Someone begins to add a workspace, so whatever a link had filled in before is gone.
    pub fn begin(&mut self) {
        self.linked = None;
    }

    fn works<'a>(&'a self, account: Option<&'a Account>) -> Vec<&'a Work> {
        let Some(past) = &self.past else {
            return vec![];
        };
        match account {
            Some(account) => past.work().filter(|work| is_by(work, account)).collect(),
            None => past.work().collect(),
        }
    }

    fn work(&self, key: &str) -> Option<&Work> {
        self.past.as_ref()?.work().find(|work| work.key == key)
    }

    fn is_unreadable(&self) -> bool {
        !self.is_hidden && self.past.as_ref().is_some_and(Past::is_unreadable)
    }

    /// Whether there is a workspace of 1.x where nobody has signed in again.
    pub fn has_workspaces(&self) -> bool {
        let past = self.past.as_ref();
        past.is_some_and(|past| !past.workspaces().is_empty())
    }

    /// Whether a page about 1.x's messages lies on everything else.
    pub fn is_covering(&self) -> bool {
        !self.cover.is_empty()
    }

    /// Somebody goes to a place that it would lie on. The messages stay where they are.
    pub fn uncover(&mut self) {
        self.cover.clear();
    }

    /// What the first step of adding a workspace has beside the field for an address.
    pub fn on_first_step(&self, view: &mut View) {
        let mut text = view.shape.text.take().unwrap_or_default();
        let mut add = |more: &str| {
            text.push_str("\n\n");
            text.push_str(more);
        };
        if let Some(linked) = &self.linked {
            view.shape.filled = self.fills;
            add(&format!(
                "A link has filled in {}. Go on only if you know it.",
                host(linked)
            ));
        }
        if self.invite.as_ref().is_some_and(|it| it.owner.is_none()) {
            add(INVITED);
        }
        let buttons = &mut view.shape.buttons;
        if let Some(past) = &self.past {
            if !past.workspaces().is_empty() {
                add(HERE_BEFORE);
            } else if past.is_unlisted() {
                add(UNLISTED);
            }
            for one in past.elsewhere() {
                add(&one.words());
            }
            for one in past.workspaces() {
                let sign_in = does(None, Does::SignIn(one.address.clone()));
                let label = if one.name == one.address {
                    host(&one.address).to_owned()
                } else {
                    format!("{} ({})", one.name, host(&one.address))
                };
                buttons.push(Button::other(sign_in, label));
            }
            let count = self.works(None).len();
            if count > 0 {
                buttons.push(Button::other(does(None, Does::Open), count_of(count)));
            }
        }
        if self.is_unreadable() {
            add(UNREADABLE);
            buttons.push(Button::other(does(None, Does::HideNote), "Hide this note"));
        }
        view.shape.text = Some(text);
    }

    /// Below the workspaces where someone is signed in.
    pub fn below_workspaces(&self, rows: &mut Vec<Row>) {
        let Some(past) = &self.past else { return };
        let count = self.works(None).len();
        if past.workspaces().is_empty() && count == 0 {
            return;
        }
        rows.push(Row {
            id: -2,
            title: "From the earlier app".into(),
            is_heading: true,
            ..Row::default()
        });
        for one in past.workspaces() {
            let sum = one.address.bytes().fold(7_i64, |sum, byte| {
                sum.wrapping_mul(31).wrapping_add(i64::from(byte))
            });
            rows.push(Row {
                // Below zero, where no account has its number.
                id: sum | i64::MIN,
                title: one.name.clone(),
                detail: format!("{} · Not signed in yet", host(&one.address)),
                tap: Some((does(None, Does::SignIn(one.address.clone())), "Sign in")),
                ..Row::default()
            });
        }
        if count > 0 {
            rows.push(Row {
                id: -3,
                title: count_of(count),
                tap: Some((does(None, Does::Open), "Open")),
                ..Row::default()
            });
        }
    }

    /// On the first screen of a workspace: above its channels, or beside the field for an
    /// invite.
    pub fn on_first_screen(&self, account: &Account, view: &mut View) {
        let of = Some(account.number);
        let version = self.versions.get(&account.number);
        if let Some(minimum) = version.and_then(|version| version.minimum.as_ref()) {
            *view = too_old(account, minimum);
            return;
        }
        let confirming = self.confirming.as_ref();
        if let Some(it) = confirming.filter(|it| of == Some(it.account)) {
            let is_outside = view.shape.fields.contains(&Kind::Invite);
            if is_outside && let Some((address, _)) = &it.mailed {
                view.shape.title = "Confirm your address".into();
                view.shape.text = Some(format!("Enter the code that was mailed to {address}."));
                view.shape.fields = vec![Kind::Code];
                view.shape.buttons = vec![
                    Button::main(does(of, Does::Confirm), "Confirm and join"),
                    Button::other(does(of, Does::MailCode), "Send another one"),
                    Button::other(does(of, Does::ForgetCode), "Cancel"),
                ];
            }
            if is_outside {
                view.busy |= it.ticket.is_some();
                let status = view.busy.then(|| ONE_MOMENT.to_owned());
                view.status = status.or_else(|| self.said.clone()).or(view.status.take());
            }
        }
        let is_invited = self.invite_of(account.number).is_some();
        if is_invited && view.shape.fields.contains(&Kind::Invite) {
            view.shape.filled = self.fills;
            let text = view.shape.text.get_or_insert_default();
            text.push_str("\n\n");
            text.push_str(FILLED_IN);
        }
        let count = self.works(Some(account)).len();
        let newer = version.and_then(|version| version.newer.as_ref());
        if let Some(newer) = newer.filter(|_| view.shape.is_list) {
            let row = Row {
                id: -4,
                title: "A newer Aulora is there".into(),
                detail: format!("Version {newer}"),
                tap: Some((does(None, Does::Store), "Open the store")),
                ..Row::default()
            };
            view.rows.insert(0, row);
        }
        if view.shape.is_list && count > 0 {
            let row = Row {
                id: -3,
                title: count_of(count),
                tap: Some((does(Some(account.number), Does::Open), "Open")),
                ..Row::default()
            };
            view.rows.insert(0, row);
        }
    }

    /// Whether this account's server doesn't take this app any more.
    pub fn is_too_old(&self, account: u64) -> bool {
        let version = self.versions.get(&account);
        version.is_some_and(|version| version.minimum.is_some())
    }

    /// The invite that a link brought for this account.
    pub fn invite_of(&self, account: u64) -> Option<&str> {
        let invite = self.invite.as_ref()?;
        (invite.owner == Some(account)).then_some(invite.code.as_str())
    }

    pub fn page(&self, account: Option<&Account>, at: &At, notice: Option<String>) -> View {
        let said = self.said.clone();
        match at {
            At::List => self.list(account, notice.or(said)),
            At::One(key) => self.one(account, key, notice.or(said)),
            At::Away(key) => View {
                shape: Shape {
                    title: "Put this message away?".into(),
                    text: Some(AWAY.into()),
                    buttons: vec![
                        Button::danger(
                            does(
                                account.map(|account| account.number),
                                Does::PutAway(key.clone()),
                            ),
                            "Don’t show it again",
                        ),
                        Button::other(Action::Back, "Cancel"),
                    ],
                    goes_back: true,
                    ..Shape::default()
                },
                status: None,
                busy: false,
                rows: vec![],
            },
        }
    }

    /// Where it belongs: the conversation, or the server if nobody is signed in there.
    fn place(account: Option<&Account>, work: &Work) -> Option<String> {
        let Some(account) = account else {
            return work.host().map(str::to_owned);
        };
        let channel = account.lists.channel(work.channel.as_ref()?)?;
        Some(account.lists.title(channel))
    }

    fn about(account: Option<&Account>, work: &Work) -> String {
        let parts = [
            Some(work.state.words().to_owned()),
            Self::place(account, work),
            work.reason.clone(),
            work.user.is_none().then(|| UNOWNED.to_owned()),
        ];
        parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }

    fn list(&self, account: Option<&Account>, status: Option<String>) -> View {
        let of = account.map(|account| account.number);
        let mut rows = vec![Row {
            id: -1,
            detail: ABOUT.into(),
            ..Row::default()
        }];
        let works = self.works(account);
        let empty = works.is_empty().then(|| NOTHING.to_owned());
        rows.extend(works.into_iter().map(|work| Row {
            id: number(&work.key),
            title: short(work),
            detail: Self::about(account, work),
            at: work.at,
            tap: Some((does(of, Does::One(work.key.clone())), "Open")),
            ..Row::default()
        }));
        View {
            shape: Shape {
                title: TITLE.into(),
                goes_back: true,
                is_list: true,
                spot: Some(Spot::Earlier(of)),
                ..Shape::default()
            },
            status: status.or(empty),
            busy: false,
            rows,
        }
    }

    fn one(&self, account: Option<&Account>, key: &str, status: Option<String>) -> View {
        let of = account.map(|account| account.number);
        let work = self.work(key);
        let mut buttons = vec![];
        if let Some(work) = work {
            let has_text = !work.text.trim().is_empty();
            if of.is_some() && has_text && (work.channel.is_some() || work.thread.is_some()) {
                let put = does(of, Does::Put(key.into()));
                buttons.push(Button::main(put, "Put into the conversation"));
            }
            buttons.push(Button::other(does(of, Does::Copy(key.into())), "Copy"));
            let away = does(of, Does::Away(key.into()));
            buttons.push(Button::danger(away, "Don’t show again"));
        }
        let text = work.map(|work| {
            let about = Self::about(account, work);
            format!("{about}\n\n{}", work.for_copying())
        });
        let is_locating = self.locating.as_ref().is_some_and(|(.., own)| own == key);
        View {
            shape: Shape {
                title: "Unsent message".into(),
                text: Some(text.unwrap_or_else(|| NOTHING.into())),
                buttons,
                goes_back: true,
                ..Shape::default()
            },
            status: if is_locating {
                Some(ONE_MOMENT.into())
            } else {
                status
            },
            busy: is_locating,
            rows: vec![],
        }
    }

    fn see(&mut self, key: &str) {
        self.seen.insert(key.to_owned());
    }

    fn done(&mut self, key: &str) {
        if let Some(past) = &mut self.past {
            // If it can't be written down, it is offered once more after a restart.
            let _ = past.done(key);
        }
    }

    /// Someone is signed in there now.
    fn meet(&mut self, accounts: &Accounts) {
        for account in accounts.all() {
            let kept = &account.kept;
            let person = (kept.user.clone(), kept.origin.as_str().to_owned());
            self.people.insert(account.number, person);
        }
        let Some(past) = &mut self.past else { return };
        for account in accounts.all() {
            let _ = past.arrived(account.kept.origin.as_str());
            let _ = past.returned(&account.kept.user);
        }
        if accounts.is_ready() {
            // Only now is it known who still has an account. 1.x never runs here again.
            let _ = past.forget_again(false);
        }
    }

    /// An account has left this phone. If somebody deleted it, what 1.x has of it goes too.
    /// Signing out and a session that ends change nothing of that, because people come back.
    fn part(&mut self, number: u64, why: Gone) -> Option<Hint> {
        let (user, address) = self.people.remove(&number)?;
        match why {
            Gone::SignedOut | Gone::ByServer => return None,
            Gone::Deleted | Gone::PerhapsDeleted => {}
        }
        if let Some(past) = &mut self.past {
            // It is only our own copy. The app sees to all the rest, and says what is left.
            let _ = past.forget(&user, &address, false);
        }
        Some(Hint::Forget1x { user, address })
    }

    /// What there is to do on the disk, once for each run of the app.
    fn leave(&mut self) -> Option<Hint> {
        let past = self.past.as_ref()?;
        let sign_ins = past.work().all(|work| self.seen.contains(&work.key));
        let messages = past.work().next().is_none() && !self.is_unreadable();
        let next = (sign_ins, messages);
        if !sign_ins || next == self.left {
            return None;
        }
        self.left = next;
        Some(Hint::Leave1x { messages })
    }
}

impl Client {
    /// The app has read what 1.x left: see [`Disk`].
    pub fn found_past(&mut self, past: Past, now: Now) -> Vec<Do> {
        self.arriving.past = Some(past);
        self.arriving.meet(&self.accounts);
        let mut out = vec![];
        self.settled(&mut out, now);
        out
    }

    /// Everybody who is signed in, for [`Disk::signed_in`]. Nothing until that is known.
    pub fn signed_in(&self) -> Option<Vec<String>> {
        let all = self.accounts.all().iter();
        let all = all.map(|account| account.kept.user.as_str().to_owned());
        self.accounts.is_ready().then(|| all.collect())
    }

    /// The words of [`Disk::left_behind`], after whatever is said about the deletion already.
    pub fn say_left_behind(&mut self, words: &str) {
        let problem = || Some(self.accounts.enter()?.problem()?.message().to_owned());
        let said = self.notice.clone().or_else(problem);
        let text = said.map_or_else(|| words.to_owned(), |said| format!("{said} {words}"));
        self.tell(&text);
    }

    /// Hands on what someone chose for this phone in 1.x: the `choices` of [`Disk::found`]. Call it
    /// at every start, also with nothing. True once everything of it was on the disk already when
    /// the app started. Only then may 1.x's text go, with [`Disk::took_choices`].
    pub fn choices_from_1x(&mut self, text: Option<&str>, now: Now) -> (Vec<Do>, bool) {
        let out = text.map_or_else(Vec::new, |text| self.sounds_from_1x(text, now));
        // An empty one can't be read, today or later.
        let sounds = self.has_sounds_of_1x() || text.is_none_or(str::is_empty);
        let calls = self.calls_from_1x(text);
        (out, sounds && calls)
    }

    /// The page about 1.x's messages that lies on everything.
    pub(crate) fn earlier(&self) -> Option<View> {
        let at = self.arriving.cover.last()?;
        Some(self.arriving.page(None, at, None))
    }

    /// The steps of adding a workspace, with what stands beside the first one.
    pub(crate) fn entering(&self) -> Option<View> {
        let enter = self.accounts.enter()?;
        let mut view = crate::enter::view(enter, self.has_others, self.authority);
        if enter.rules().is_none() {
            if enter.problem() == Some(Problem::OldApp) {
                let store = does(None, Does::Store);
                view.shape
                    .buttons
                    .push(Button::other(store, "Update Aulora"));
            }
            self.arriving.on_first_step(&mut view);
        }
        Some(view)
    }

    /// Goes back from a page that lies on everything. False if there is none.
    pub(crate) fn leave_earlier(&mut self) -> bool {
        self.arriving.said = None;
        self.arriving.cover.pop().is_some()
    }

    fn open_page(&mut self, account: Option<u64>, at: At) {
        match account {
            Some(account) => {
                self.panes.push(account, Pane::Earlier(at));
            }
            None if self.arriving.cover.last() == Some(&at) => {}
            None => self.arriving.cover.push(at),
        }
    }

    /// Goes back to the list.
    fn close_pages(&mut self, account: Option<u64>) {
        match account {
            Some(account) => {
                let is_one = |pane: &Pane| matches!(pane, Pane::Earlier(at) if *at != At::List);
                self.panes.cut_in(&account, is_one);
            }
            None => self.arriving.cover.retain(|at| *at == At::List),
        }
    }

    pub(crate) fn do_arriving(
        &mut self,
        account: Option<u64>,
        what: &Does,
        typed: &Typed,
        now: Now,
    ) -> Vec<Do> {
        self.notice = None;
        self.arriving.said = None;
        match what {
            Does::SignIn(address) => {
                if self.accounts.enter().is_none() {
                    self.begin();
                }
                self.arriving.linked = None;
                self.typed.put(Kind::Address, address.clone());
                self.accounts.act(Act::Address(address), now)
            }
            Does::Open => {
                self.spots.remove(&Spot::Earlier(account));
                let of = account.and_then(|number| self.accounts.account(number));
                let works = self.arriving.works(of).into_iter();
                let fits = |work: &&Work| work.for_copying().chars().count() <= IN_A_ROW;
                let seen: Vec<String> = works.filter(fits).map(|work| work.key.clone()).collect();
                self.arriving.seen.extend(seen);
                self.open_page(account, At::List);
                vec![]
            }
            Does::One(key) => {
                self.arriving.see(key);
                self.open_page(account, At::One(key.clone()));
                vec![]
            }
            Does::Copy(key) => {
                let text = self.arriving.work(key).map(Work::for_copying);
                self.arriving.see(key);
                self.arriving.said = text.is_some().then(|| COPIED.to_owned());
                self.hints.extend(text.map(Hint::Copy));
                vec![]
            }
            Does::Away(key) => {
                self.open_page(account, At::Away(key.clone()));
                vec![]
            }
            Does::PutAway(key) => {
                self.arriving.done(key);
                self.close_pages(account);
                vec![]
            }
            Does::Put(key) => match account {
                Some(account) => self.put_back(account, key, now),
                None => vec![],
            },
            Does::HideNote => {
                self.arriving.is_hidden = true;
                vec![]
            }
            Does::Store => {
                self.hints.push(Hint::Store);
                vec![]
            }
            Does::CheckVersion => {
                account.map_or_else(Vec::new, |account| self.ask_version(account, now))
            }
            Does::MailCode => {
                let request = Request::post(path::VERIFY_OWN, &serde_json::json!({}));
                account.map_or_else(Vec::new, |account| self.confirm(account, request))
            }
            Does::Confirm => {
                let confirming = self.arriving.confirming.as_ref();
                let mailed = confirming.and_then(|it| it.mailed.as_ref());
                let (Some(account), Some((_, proof))) = (account, mailed) else {
                    return vec![];
                };
                // People type and paste codes in groups.
                let code: String = typed.get(Kind::Code).split_whitespace().collect();
                if code.is_empty() {
                    self.arriving.said = Some("Enter the code.".into());
                    return vec![];
                }
                let verify = Verify {
                    proof: proof.expose().to_owned(),
                    code,
                    // It starts no session.
                    device: Default::default(),
                };
                let request = Request::post(path::VERIFY, &verify);
                self.confirm(account, request)
            }
            Does::ForgetCode => {
                self.arriving.confirming = None;
                vec![]
            }
        }
    }

    /// Asks an account's server which version of this app it takes.
    fn ask_version(&mut self, account: u64, now: Now) -> Vec<Do> {
        let known = self.arriving.versions.entry(account).or_default();
        known.asked = now.ticks;
        self.accounts.ask_version(account).into_iter().collect()
    }

    /// One step of confirming the address of an account. The second of two quick taps does
    /// nothing.
    fn confirm(&mut self, account: u64, request: Request) -> Vec<Do> {
        let known = self.arriving.confirming.take();
        let mut known = known.filter(|it| it.account == account).unwrap_or_default();
        let mut out = vec![];
        if known.ticket.is_none()
            && let Some((ticket, send)) = self.accounts.call(account, request)
        {
            known.account = account;
            known.ticket = Some(ticket);
            out = send;
        }
        self.arriving.confirming = Some(known);
        out
    }

    /// What came of that.
    fn confirmed(&mut self, answer: &Result<String, Failure>, now: Now) {
        let Some(it) = &mut self.arriving.confirming else {
            return;
        };
        it.ticket = None;
        let account = it.account;
        match answer {
            Err(failure) => self.arriving.said = Some(failure.message.clone()),
            Ok(text) => match serde_json::from_str::<Mailed>(text) {
                Ok(mailed) => it.mailed = Some((mailed.email, Secret::new(mailed.proof))),
                // The code was right, and that is all it says.
                Err(_) => {
                    self.arriving.confirming = None;
                    let out = self.accounts.join(account, None, now);
                    self.owed.extend(out);
                }
            },
        }
    }

    /// Whether the workspace in front wants a newer app.
    pub(crate) fn is_too_old(&self) -> bool {
        let here = self.panes.here();
        here.is_some_and(|here| self.arriving.is_too_old(*here))
    }

    /// Looks for the conversation of an unsent message, and puts the text into its field.
    fn put_back(&mut self, account: u64, key: &str, now: Now) -> Vec<Do> {
        let mut moving = self.arriving.moving.iter();
        // The second of two quick taps.
        let is_moving = moving.any(|one| one.key == key) || self.arriving.locating.is_some();
        let work = self.arriving.work(key).filter(|_| !is_moving);
        let owner = self.accounts.account(account);
        let is_theirs = |work: &&Work| owner.is_some_and(|owner| is_by(work, owner));
        let Some(work) = work.filter(is_theirs).cloned() else {
            return vec![];
        };
        if let Some(channel) = work.channel.clone() {
            return self.put_into(account, channel, work, now);
        }
        // The draft of a reply only names the first message of its thread.
        let asked = work.thread.clone().and_then(|message| {
            let question = Locate { message };
            self.accounts.ask(account, &question)
        });
        match asked {
            Some((ticket, out)) => {
                self.arriving.locating = Some((account, ticket, key.to_owned()));
                out
            }
            None => {
                self.arriving.said = Some(GONE.to_owned());
                vec![]
            }
        }
    }

    fn put_into(&mut self, account: u64, channel: Id, work: Work, now: Now) -> Vec<Do> {
        let above = Room {
            account,
            channel,
            thread: None,
        };
        let may = self.rights(&above, now, |rights| rights.send().is_ok());
        if may != Some(true) {
            self.arriving.said = Some(GONE.to_owned());
            return vec![];
        }
        // Whoever goes back from there comes to the channels, and not to a message that isn't
        // in the list any more.
        self.panes
            .cut_in(&account, |pane| matches!(pane, Pane::Earlier(_)));
        let mut out = self.open_room(&above, now);
        let room = Room {
            thread: work.thread.clone(),
            ..above
        };
        if room.thread.is_some() {
            out.extend(self.open_room(&room, now));
        }
        self.arriving.moving.push(Moving {
            account,
            channel: room.channel.clone(),
            slot: room.slot(),
            key: work.key,
            text: work.text.clone(),
            is_asked: false,
        });
        out.extend(self.add_below(&room, work.text, now));
        self.hints.push(Hint::Write(room));
        out
    }

    /// Asks the store about each text that is in its field now.
    fn follow_moved(&mut self) {
        for one in &mut self.arriving.moving {
            let talk = self.rooms.get(one.account, &one.channel);
            let is_written = talk.is_some_and(|talk| talk.draft(&one.slot).contains(&one.text));
            // In a store that lasts only until the app ends, it isn't safe.
            if one.is_asked || !is_written || self.rooms.unopened.contains(&one.account) {
                continue;
            }
            one.is_asked = true;
            let look = Look {
                channel: one.channel.clone(),
                slot: one.slot.clone(),
                key: one.key.clone(),
                text: one.text.clone(),
            };
            self.rooms.errands.push(Errand::Run {
                account: one.account,
                work: stores::Work::Arriving(look),
            });
        }
    }

    /// A store has looked. What it doesn't have stays in the list.
    pub(crate) fn looked(&mut self, looked: &Looked) {
        self.arriving.moving.retain(|one| one.key != looked.key);
        if looked.is_there {
            self.arriving.done(&looked.key);
        }
    }

    /// After everything else: what 1.x left can be over now.
    pub(crate) fn check_arriving(&mut self) {
        self.follow_moved();
        // It is for whoever isn't in yet.
        let owner = self.arriving.invite.as_ref().and_then(|it| it.owner);
        let owner = owner.and_then(|owner| self.accounts.account(owner));
        if owner.is_some_and(|owner| owner.lists.standing() == Standing::Member) {
            self.arriving.invite = None;
        }
        let hint = self.arriving.leave();
        self.hints.extend(hint);
    }

    pub(crate) fn told_arriving(&mut self, told: &Told, now: Now) {
        match told {
            Told::Ready { .. } => self.arriving.meet(&self.accounts),
            Told::SignedIn { number, .. } => {
                self.arriving.meet(&self.accounts);
                self.arriving.linked = None;
                self.arriving.cover.clear();
                if let Some(invite) = &mut self.arriving.invite {
                    invite.owner.get_or_insert(*number);
                }
            }
            Told::Left { number, why, .. } => {
                let hint = self.arriving.part(*number, *why);
                self.hints.extend(hint);
                let invite = self.arriving.invite.as_ref();
                if invite.is_some_and(|invite| invite.owner == Some(*number)) {
                    self.arriving.invite = None;
                }
                self.arriving.moving.retain(|one| one.account != *number);
                self.arriving.versions.remove(number);
                let confirming = self.arriving.confirming.as_ref();
                if confirming.is_some_and(|it| it.account == *number) {
                    self.arriving.confirming = None;
                }
                let locating = self.arriving.locating.as_ref();
                if locating.is_some_and(|(account, ..)| account == number) {
                    self.arriving.locating = None;
                }
            }
            Told::News {
                number,
                news: News::Welcome { .. },
            } => {
                let known = self.arriving.versions.get(number);
                if known.is_none_or(|known| now.ticks >= known.asked + HOLDS) {
                    let out = self.ask_version(*number, now);
                    self.owed.extend(out);
                }
            }
            Told::Version { number, gate } => {
                let own = self.arriving.own;
                let known = self.arriving.versions.entry(*number).or_default();
                match gate {
                    Gate::OldClient { minimum } => known.minimum = Some(minimum.clone()),
                    Gate::Open(config) => {
                        known.minimum = None;
                        let newer = config.recommended_client_version.clone();
                        known.newer = newer.filter(|newer| is_newer(newer, own));
                    }
                    // Nobody has said anything new.
                    Gate::OldServer | Gate::Offline | Gate::Unknown => {}
                }
            }
            Told::Answer { ticket, answer, .. }
                if self.arriving.confirming.as_ref().and_then(|it| it.ticket) == Some(*ticket) =>
            {
                self.confirmed(answer, now);
            }
            Told::Answer { ticket, answer, .. } => {
                let locating = self.arriving.locating.take();
                let Some((account, asked, key)) = locating else {
                    return;
                };
                if asked != *ticket {
                    self.arriving.locating = Some((account, asked, key));
                    return;
                }
                let found = answer.as_ref().ok();
                let found = found.and_then(|text| serde_json::from_str::<Located>(text).ok());
                match (found, self.arriving.work(&key).cloned()) {
                    (Some(found), Some(work)) => {
                        let out = self.put_into(account, found.message.channel, work, now);
                        self.owed.extend(out);
                    }
                    _ => self.arriving.said = Some(GONE.to_owned()),
                }
            }
            Told::Returned { address } => self.linked(address.expose()),
            _ => {}
        }
    }

    /// A link has opened the app.
    fn linked(&mut self, address: &str) {
        match links::parse(address) {
            None => {}
            Some(Link::Connect(origin)) => {
                let all = self.accounts.all();
                let known = all.iter().find(|account| account.kept.origin == origin);
                let known = known.map(|account| account.number);
                // Nobody loses what they are typing at a later step.
                if self.is_signing_in() {
                    self.tell(BUSY);
                } else if let Some(known) = known {
                    let out = self.accounts.cancel();
                    self.owed.extend(out);
                    self.arriving.cover.clear();
                    self.panes.go(Some(known));
                } else {
                    self.begin();
                    self.arriving.cover.clear();
                    let address = origin.as_str().to_owned();
                    self.typed.put(Kind::Address, address.clone());
                    self.arriving.linked = Some(address);
                    self.arriving.fills += 1;
                }
            }
            Some(Link::Invite(code)) => self.invited(code),
        }
    }

    fn is_signing_in(&self) -> bool {
        let enter = self.accounts.enter();
        enter.is_some_and(|enter| enter.rules().is_some())
    }

    fn invited(&mut self, code: String) {
        let outside = |account: &&Account| account.lists.standing() == Standing::Outside;
        let here = self
            .panes
            .here()
            .and_then(|here| self.accounts.account(*here));
        let any = || self.accounts.all().iter().find(outside);
        let owner = here.filter(outside).or_else(any);
        let owner = owner.map(|account| account.number);
        self.arriving.invite = Some(Invite { code, owner });
        self.arriving.fills += 1;
        if self.is_signing_in() {
            // It waits for the end of that.
            return;
        }
        if let Some(owner) = owner {
            if self.accounts.enter().is_some() {
                let out = self.accounts.cancel();
                self.owed.extend(out);
            }
            self.arriving.cover.clear();
            self.panes.go(Some(owner));
        } else if self.accounts.enter().is_none() {
            // It can be for a server that isn't here yet.
            self.begin();
        }
    }
}
