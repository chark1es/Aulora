//! Coming to 2.0: what 1.x has left on this phone, links that open the app, and a server that
//! wants a newer one.
//!
//! **Nothing of 1.x is ever sent by itself.** Its unsent messages stand in a list until the
//! person has put each of them into its conversation or put it away. `aulora-from-1x` reads
//! them, and the app does what is left to do on the disk: see [`Hint::Leave1x`].

mod links;

use std::collections::BTreeSet;

use aulora_account::{Account, Accounts, Act, Do, Now, Problem, Standing, Told};
use aulora_api::{
    Id,
    chat::{Locate, Located},
};
use aulora_conversation::Shelf;
use aulora_from_1x::{Past, UNREADABLE, Work};
use aulora_storage::Store;
use serde::{Deserialize, Serialize};

use self::links::Link;
use crate::{
    Client, Pane,
    chat::{Hint, Room},
    rooms::Errand,
    stores,
    view::{Action, Button, Kind, Row, Shape, Spot, View},
};

pub const TITLE: &str = "Unsent messages from the earlier app";
const ABOUT: &str = "Nothing here was sent, and Aulora never sends it for you.";
const NOTHING: &str = "There is nothing left here.";
const GONE: &str = "You can’t write in this conversation, or it isn’t here. You can still copy the \
    text.";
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

#[derive(Default)]
pub(crate) struct Arriving {
    /// Nothing until the app has read it.
    past: Option<Past>,
    /// The pages on top of everything else, for someone who isn't in a workspace.
    cover: Vec<At>,
    /// What someone has seen in full, or copied.
    seen: BTreeSet<String>,
    said: Option<&'static str>,
    /// The first message of a thread, whose channel the server is asked for.
    locating: Option<(u64, u64, String)>,
    moving: Vec<Moving>,
    invite: Option<Invite>,
    /// The server that a link has put into the field.
    linked: Option<String>,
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
            is_there: draft.contains(&self.text),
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

fn count_of(count: usize) -> String {
    format!("{TITLE} ({count})")
}

impl Arriving {
    fn works<'a>(&'a self, account: Option<&'a Account>) -> Vec<&'a Work> {
        let Some(past) = &self.past else {
            return vec![];
        };
        match account {
            Some(account) => past.work_of(&account.kept.user).collect(),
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

    /// What the first step of adding a workspace has beside the field for an address.
    pub fn on_first_step(&self, view: &mut View) {
        let mut text = view.shape.text.take().unwrap_or_default();
        let mut add = |more: &str| {
            text.push_str("\n\n");
            text.push_str(more);
        };
        if let Some(linked) = &self.linked {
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
        let is_invited = self.invite_of(account.number).is_some();
        if is_invited && view.shape.fields.contains(&Kind::Invite) {
            // Another text is another screen, so the field is built again with the code in it.
            let text = view.shape.text.get_or_insert_default();
            text.push_str("\n\n");
            text.push_str(FILLED_IN);
        }
        let count = self.works(Some(account)).len();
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

    /// The invite that a link brought for this account.
    pub fn invite_of(&self, account: u64) -> Option<&str> {
        let invite = self.invite.as_ref()?;
        (invite.owner == Some(account)).then_some(invite.code.as_str())
    }

    pub fn page(&self, account: Option<&Account>, at: &At, notice: Option<String>) -> View {
        let said = self.said.map(str::to_owned);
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
        if let Some(past) = &mut self.past {
            for account in accounts.all() {
                let _ = past.arrived(account.kept.origin.as_str());
            }
        }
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
    /// The app has read what 1.x left. Do that in another thread, with
    /// `aulora_from_1x_phone::find`.
    pub fn found_past(&mut self, past: Past, now: Now) -> Vec<Do> {
        self.arriving.past = Some(past);
        self.arriving.meet(&self.accounts);
        let mut out = vec![];
        self.settled(&mut out, now);
        out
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

    pub(crate) fn arrive(&mut self, account: Option<u64>, what: &Does, now: Now) -> Vec<Do> {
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
                self.arriving.said = text.is_some().then_some(COPIED);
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
        }
    }

    /// Looks for the conversation of an unsent message, and puts the text into its field.
    fn put_back(&mut self, account: u64, key: &str, now: Now) -> Vec<Do> {
        let mut moving = self.arriving.moving.iter();
        // The second of two quick taps.
        let is_moving = moving.any(|one| one.key == key) || self.arriving.locating.is_some();
        let Some(work) = self.arriving.work(key).filter(|_| !is_moving).cloned() else {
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
                self.arriving.said = Some(GONE);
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
            self.arriving.said = Some(GONE);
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
            Told::Left { number, .. } => {
                let invite = self.arriving.invite.as_ref();
                if invite.is_some_and(|invite| invite.owner == Some(*number)) {
                    self.arriving.invite = None;
                }
                self.arriving.moving.retain(|one| one.account != *number);
                let locating = self.arriving.locating.as_ref();
                if locating.is_some_and(|(account, ..)| account == number) {
                    self.arriving.locating = None;
                }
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
                    _ => self.arriving.said = Some(GONE),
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
