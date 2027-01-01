//! What the phones show and what a tap means, without a system, network or files. Each call
//! says what happened and gets back what to do about it. All of it runs in host tests.
//!
//! `aulora-account` keeps the accounts, connects them and signs people in. This knows where
//! someone is, and describes the screens: `enter` those of adding a workspace, `view` what a
//! screen is made of, and `panes` what is open.

pub mod account;
pub mod aim;
pub mod alerts;
pub mod apart;
pub mod arriving;
pub mod asking;
mod before;
pub mod board;
pub mod calling;
pub mod camera;
pub mod channels;
pub mod chat;
pub mod chores;
pub mod copies;
mod crew;
pub mod drive;
mod enter;
pub mod files;
mod finding;
pub mod fitting;
mod foryou;
pub mod hiding;
pub mod input;
pub mod keeping;
mod known;
mod licences;
mod log;
pub mod naming;
pub mod notes;
pub mod own_screen;
pub mod panes;
pub mod paper;
pub mod people;
pub mod pictures;
mod pins;
pub mod playing;
#[allow(dead_code, reason = "the first section uses all of it")]
pub mod prose;
mod reach;
pub mod reacting;
pub mod reopening;
pub mod review;
mod rooms;
mod rows;
mod searches;
mod sections;
pub mod seeing;
pub mod services;
pub mod setting;
mod sharing;
pub mod standing;
pub mod stores;
pub mod text;
mod threads;
mod ticks;
mod tuning;
pub mod unified;
pub mod view;

use std::collections::{BTreeMap, BTreeSet};

use aulora_account::{
    Account, Accounts, Chance, Do, Event, Gone, Lapse, Now, Refusal, Standing, Status, Told,
    explain,
};
use aulora_api::{Id, chat::Unread, identity::Device};
use aulora_api_client::{NOT_A_PAGE, is_link};
use aulora_client_chat::unread::{describe, label};
use aulora_client_edit::region::Region;
use aulora_connections::Order;
use aulora_conversation::{Slot, Talks};
use aulora_notices::Notices;
use aulora_settings::Page;
use serde::{Deserialize, Serialize};

/// The generated pictures, for whoever draws a [`Face`].
pub use aulora_client_avatars as avatars;

pub use self::rooms::Errand;
use self::{
    alerts::Alerts,
    arriving::Arriving,
    asking::{Ask, Pick},
    calling::Calling,
    chat::{Hint, Room, Wanted},
    files::Coming,
    finding::{Ahead, Finding},
    log::Log,
    panes::Panes,
    pictures::What,
    playing::Playing,
    reacting::Emojis,
    review::Review,
    rooms::Rooms,
    sections::{Outcome, Sections},
    services::Zone,
    sharing::Sharing,
    stores::{Backs, Stored},
    view::{Action, Badge, Button, Face, Kind, Open, Row, Shape, Spot, Typed, View},
};

const RESET: &str = "This phone can’t open its saved sign-ins any more. Sign in again.";
const BUSY: &str = "This phone’s secure storage doesn’t answer, so your sign-ins can’t be opened now. \
    They’re still there.";
const UNSAVED: &str = "This phone couldn’t save your sign-in. You’ll have to sign in again after a \
    restart.";
const UNTOLD: &str = "You’re signed out on this phone, but the server couldn’t be told. End the \
    session from another device.";

const UNDELETED: &str = "This phone couldn’t delete the sign-in that you left yet. It tries again when Aulora \
    starts, and doesn’t sign you in with it.";

const UNSETTLED: &str = "This phone couldn’t delete your sign-in yet, or write down that you signed out. Aulora \
    goes on trying while it is open. If it closes before that, you may still be signed in at the \
    next start.";

const UNOPENED: &str = "This phone can’t open the messages that it kept for this account. They stay \
    where they are, and new ones last until the app ends.";
const UNCLEARED: &str = "You’re signed out, but some of the data may still be on this phone. It goes when \
    you remove the app.";

/// How many events of the network the main thread takes at once, as on a desktop.
const AT_ONCE: usize = 32;
/// How many milliseconds it has for everything else, if there are more.
pub const TURN: u64 = 5;

/// What can be open in a workspace, on top of its channels.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Pane {
    /// The first screen of the account.
    Account,
    /// Something of it, on top of that.
    Own(account::Pane),
    /// A conversation, or a thread in it.
    Room(Room),
    /// What to do with a message.
    Message(Room, Id),
    /// Whether to delete it.
    Delete(Room, Id),
    /// All emojis, to react to it with one.
    Emoji(Room, Id),
    /// A file of a message, by its account.
    File(u64, Id),
    /// The film that plays, as large as the window.
    Film(u64, Id),
    /// Something about people, or about channels beside what is said in them.
    People(people::Pane),
    Channels(channels::Pane),
    /// Something about meetings, GitHub, or the accounts at other services.
    Services(services::Pane),
    Drive(drive::Pane),
    /// Words that couldn't be sent any more.
    Rescued,
    /// The search for messages.
    Search,
    /// The pinned messages of a channel.
    Pins(Room),
    /// The threads that someone follows.
    Threads,
    /// Something of a board.
    Board(board::Pane),
    /// Everything that waits for someone.
    ForYou,
    /// The call that someone is in, by its account.
    Call(u64),
    /// Before the call of this channel.
    Before(Id),
    /// Before a camera that shows what someone had hidden.
    Reveal,
    /// Whom they hear in a call, and what else can be changed in it.
    Adjust,
    /// What someone chose for calls on this phone.
    Tuning,
    /// What others made that is in the app.
    Licences,
    /// One of those.
    Licence(usize),
    /// Something of the notes.
    Notes(notes::Pane),
    /// Unsent messages of 1.x, or one of them.
    Earlier(arriving::At),
    /// Whether something should happen. Neither this nor the next one is ever in a file.
    #[serde(skip)]
    Ask(Box<Ask>),
    /// One out of several.
    #[serde(skip)]
    Pick(Box<Pick>),
}

impl Pane {
    /// Whether it is there again after a restart. Nobody should find a question that they
    /// don't remember, and what lies on such a pane goes with it.
    fn lasts(&self) -> bool {
        match self {
            Self::Account | Self::Room(_) | Self::Threads | Self::Tuning => true,
            Self::Board(pane) => pane.lasts(),
            Self::Notes(pane) => pane.lasts(),
            Self::Own(pane) => pane.lasts(),
            Self::People(pane) => pane.lasts(),
            Self::Channels(pane) => pane.lasts(),
            Self::Services(pane) => pane.lasts(),
            Self::Drive(pane) => pane.lasts(),
            Self::Message(..)
            | Self::Delete(..)
            | Self::Emoji(..)
            | Self::Call(_)
            | Self::File(..)
            | Self::Film(..)
            | Self::Rescued
            | Self::Search
            | Self::Pins(_)
            | Self::Before(_)
            | Self::Reveal
            | Self::Adjust
            | Self::ForYou
            | Self::Licences
            | Self::Licence(_)
            | Self::Earlier(_)
            | Self::Ask(_)
            | Self::Pick(_) => false,
        }
    }

    /// The pages of settings that have to be open for it. `me` is whose account it is.
    fn settings_pages(&self, me: &Id) -> Vec<Page> {
        match self {
            Self::Account => vec![Page::Security],
            Self::Own(pane) => pane.page(me).into_iter().collect(),
            Self::People(pane) => pane.settings_page().into_iter().collect(),
            Self::Channels(pane) => pane.settings_page().into_iter().collect(),
            _ => vec![],
        }
    }

    fn room(&self) -> Option<&Room> {
        match self {
            Self::Room(room) => Some(room),
            _ => None,
        }
    }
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
    /// What the person of each account is called, also once its session is over.
    people: BTreeMap<u64, String>,
    /// Where someone was in the last run, until the accounts are here.
    before: Place,
    /// Whether what was open then may end the app.
    trial: reopening::Trial,
    /// What to do about a certificate whose issuer the phone doesn't know. It names the
    /// system's own settings.
    authority: &'static str,
    /// The row at the top of each list that someone left, and how much of it was above.
    spots: BTreeMap<Spot, (i64, f32)>,
    /// The search of each workspace where it is open.
    finding: BTreeMap<u64, Finding>,
    /// The accounts that fill their index now.
    ahead: BTreeMap<u64, Ahead>,
    ahead_wake: Option<u64>,
    /// Whether data and battery are to spare.
    is_spare: bool,
    /// Only while someone reads them.
    licences: Option<Notices>,
    /// Said once, above the lists.
    notice: Option<String>,
    /// To do with the next answer, such as saving that a visit to the browser is over.
    owed: Vec<Do>,
    numbers: Numbers,
    rooms: Rooms,
    sections: Sections,
    log: Log,
    /// The rooms whose conversations are open.
    shown: Vec<Room>,
    /// The one that someone looks at.
    seen: Option<Room>,
    /// Whether a window is shown.
    is_shown: bool,
    /// The message that the field of a room changes, instead of writing a new one.
    editing: BTreeMap<Room, Id>,
    /// What the field of each room has, as far as the app said so.
    written: BTreeMap<Room, (Slot, String)>,
    problems: BTreeMap<Room, String>,
    /// Where the caret is in the field of each room, in UTF-16 units.
    carets: BTreeMap<Room, usize>,
    /// The rooms where someone types a name and isn't offered all of them yet.
    naming: BTreeSet<Room>,
    /// Where someone was in each room. Nothing means at its end.
    readings: BTreeMap<Room, Option<(i64, f32)>>,
    emojis: Emojis,
    /// Files that a message waits for.
    coming: Coming,
    /// What someone wanted to send in each room before they had answered every question.
    sending: BTreeMap<Room, Wanted>,
    /// The threads where the next reply goes to the channel too.
    also: BTreeSet<Room>,
    /// The last message in view in each room.
    lasts: BTreeMap<Room, i64>,
    /// The file of a message that the app saved last, by its account.
    saved: Option<(u64, Id)>,
    calling: Calling,
    /// Where the phone is.
    zone: Zone,
    /// How people write numbers there.
    region: Region,
    /// For the outbox of an account, until someone passes them on.
    orders: Vec<(u64, Order)>,
    /// The meetings whose door has opened to this person, until they are in.
    entering: Vec<(u64, Id)>,
    /// Something from another app, until someone has chosen where it goes.
    sharing: Option<Sharing>,
    arriving: Arriving,
    /// The film or the sound that someone plays.
    playing: Option<Playing>,
    /// Nothing of the app shows in the phone's app switcher.
    hides: bool,
    /// The server of the offline demo. It does nothing until someone enters its address.
    review: Review,
    /// The accounts that still write something down after [`Client::pause`].
    resting: BTreeSet<u64>,
    /// Someone waits for [`Hint::Rested`].
    pauses: bool,
    /// By account, from conversations that are gone.
    rescued: Vec<(u64, String)>,
    hints: Vec<Hint>,
    /// Nothing until the app wants notices.
    alerts: Option<Alerts>,
    is_iphone: bool,
    /// The time of the last call, for what someone may do now.
    now: Now,
}

impl Client {
    /// `authority` is said about a certificate whose issuer the phone doesn't know, and says
    /// where its settings take one from an organization.
    pub fn new(device: Device, chance: Chance, authority: &'static str) -> (Self, Vec<Do>) {
        let log = Log::new(&device.platform);
        let is_iphone = device.platform == "ios";
        let (accounts, first) = Accounts::new(device, chance);
        let this = Self {
            accounts,
            typed: Typed::default(),
            has_others: false,
            panes: Panes::default(),
            people: BTreeMap::new(),
            before: Place::default(),
            trial: reopening::Trial::default(),
            authority,
            spots: BTreeMap::new(),
            finding: BTreeMap::new(),
            ahead: BTreeMap::new(),
            ahead_wake: None,
            is_spare: false,
            licences: None,
            notice: None,
            owed: vec![],
            numbers: Numbers::default(),
            rooms: Rooms::default(),
            sections: Sections::default(),
            log,
            shown: vec![],
            seen: None,
            is_shown: false,
            editing: BTreeMap::new(),
            written: BTreeMap::new(),
            problems: BTreeMap::new(),
            carets: BTreeMap::new(),
            naming: BTreeSet::new(),
            readings: BTreeMap::new(),
            emojis: Emojis::default(),
            coming: Coming::default(),
            sending: BTreeMap::new(),
            also: BTreeSet::new(),
            lasts: BTreeMap::new(),
            saved: None,
            calling: Calling::default(),
            zone: Zone::default(),
            region: Region::default(),
            orders: vec![],
            entering: vec![],
            sharing: None,
            arriving: Arriving::default(),
            playing: None,
            hides: false,
            review: Review::default(),
            resting: BTreeSet::new(),
            pauses: false,
            rescued: vec![],
            hints: vec![],
            alerts: None,
            is_iphone,
            now: Now { ticks: 0, unix: 0 },
        };
        (this, first)
    }

    /// Which version of the app this is, for a copy of the error log, and to compare with what a
    /// server recommends.
    pub fn version(&mut self, version: &'static str) {
        self.log.version(version);
        self.arriving.own = version;
    }

    /// Lets the accounts decide, and then goes where that leads.
    fn run(&mut self, now: Now, decide: impl FnOnce(&mut Accounts) -> Vec<Do>) -> Vec<Do> {
        let mut out = decide(&mut self.accounts);
        self.settled(&mut out, now);
        out
    }

    /// After anything that can have changed something: goes where it leads, and keeps the
    /// conversations in step.
    fn settled(&mut self, out: &mut Vec<Do>, now: Now) {
        self.now = now;
        // The disk knows it now, so nothing brings them back.
        for number in self.accounts.parted() {
            out.extend(self.accounts.sign_out(number, now));
        }
        loop {
            // Before anyone is told something: whoever isn't listening yet would miss it.
            if let Some(calls) = &mut self.calling.calls {
                out.extend(calls.follow_accounts(&mut self.accounts, now));
            }
            // It can make the accounts say more.
            out.extend(self.sync(now));
            let told = self.accounts.told();
            if told.is_empty() {
                // Only now: the connection may just have turned out to be gone, and then what
                // this phone knows about a door can be old.
                if self.enter_opened() {
                    continue;
                }
                let ahead = self.look_ahead(now);
                if ahead.is_empty() && self.rooms.says.is_empty() {
                    let notices = self.look_at_notices(now);
                    if notices.is_empty() {
                        break;
                    }
                    out.extend(notices);
                }
                out.extend(ahead);
                continue;
            }
            for told in told {
                out.extend(self.rooms.told(&mut self.accounts, &told, now));
                out.extend(self.notices_told(&told, now));
                let outcome = self.sections.told(&mut self.accounts, &told, now);
                out.extend(self.take(outcome));
                if let Some(calls) = &mut self.calling.calls {
                    out.extend(calls.told(&told, &mut self.accounts, now));
                }
                self.told_arriving(&told, now);
                self.follow(told);
            }
        }
        out.extend(self.follow_persons());
        self.follow_trial(now);
        self.check_rest();
        self.check_call();
        self.check_arriving();
        self.check_playing();
        self.check_lapsed();
        out.append(&mut self.owed);
        self.ask_demo(out, now);
        self.log.sent(out);
    }

    /// Keeps what the person of each account is called, and asks for it where that tells two of them
    /// apart.
    fn follow_persons(&mut self) -> Vec<Do> {
        let mut nameless = vec![];
        for account in self.accounts.all() {
            let me = &account.kept.user;
            if let Some(name) = account.lists.name_of(me) {
                if self.people.get(&account.number).map(String::as_str) != Some(name) {
                    self.people.insert(account.number, name.to_owned());
                }
            } else if account.is_online()
                && account.lists.name().is_some()
                && self.beside(account).next().is_some()
            {
                nameless.push((account.number, me.clone()));
            }
        }
        let mut out = vec![];
        for (number, me) in nameless {
            // It is only asked for once.
            out.extend(self.accounts.ask_names(number, vec![me]));
        }
        out
    }

    /// The other accounts at the same server.
    fn beside<'a>(&'a self, own: &'a Account) -> impl Iterator<Item = &'a Account> {
        let all = self.accounts.all().iter();
        all.filter(move |other| other.number != own.number && other.host() == own.host())
    }

    fn person(&self, account: &Account) -> Option<&str> {
        self.people.get(&account.number).map(String::as_str)
    }

    /// What an account is called where somebody has to tell it from the others: its workspace, with
    /// the person if two are at that server, and with the server if another workspace has the same
    /// name.
    pub(crate) fn title_of(&self, account: &Account) -> String {
        let name = account.name();
        let mut more = vec![];
        if self.beside(account).next().is_some() {
            let id = &account.kept.user;
            more.push(match self.person(account) {
                Some(person) if self.beside(account).any(|o| self.person(o) == Some(person)) => {
                    format!("{person}, {id}")
                }
                Some(person) => person.to_owned(),
                // Nobody has said it yet, or nobody can any more.
                None => id.to_string(),
            });
        }
        let is_elsewhere = |other: &Account| other.host() != account.host() && other.name() == name;
        if self.accounts.all().iter().any(is_elsewhere) {
            more.push(account.host().to_owned());
        }
        if more.is_empty() {
            name.to_owned()
        } else {
            format!("{name} ({})", more.join(", "))
        }
    }

    /// Whether somebody signs out there, and the phone's disk hasn't said yet that it knows. What
    /// anybody wrote there now would go with the account, and nobody would ask them about it.
    pub(crate) fn is_leaving(&self, account: u64) -> bool {
        let account = self.accounts.account(account);
        account.is_some_and(Account::is_leaving)
    }

    /// Whatever leads into an account without a session, such as a notice, ends at its first
    /// screen. Only its question about removing it is on top of that. Nothing at all is while
    /// somebody signs out.
    fn check_lapsed(&mut self) {
        for account in self.accounts.all() {
            let leaves = account.is_leaving();
            if leaves || account.lapse().is_some() {
                let goes = |pane: &Pane| leaves || !matches!(pane, Pane::Ask(_));
                self.panes.cut_in(&account.number, goes);
            }
        }
    }

    /// The offline demo answers at once, so nothing for it ever reaches the network.
    fn ask_demo(&mut self, out: &mut Vec<Do>, now: Now) {
        let asks: Vec<Do> = out.extract_if(.., |one| self.review.takes(one)).collect();
        if asks.is_empty() {
            return;
        }
        for ask in asks {
            for event in self.review.carry_out(ask, now) {
                out.extend(self.accounts.handle(event, now));
            }
        }
        // What came of that can lead to more questions.
        self.settled(out, now);
    }

    /// Passes on what a section wants, and returns what is for the network.
    fn take(&mut self, outcome: Outcome) -> Vec<Do> {
        let Outcome {
            mut dos,
            errands,
            chores,
            hints,
            tells,
            rescued,
            closes,
            opens,
            orders,
            enters,
            posts,
        } = outcome;
        self.orders.extend(orders);
        self.entering.extend(enters);
        self.rooms.errands.extend(errands);
        self.rooms.chores.extend(chores);
        self.hints.extend(hints);
        for text in tells {
            self.tell(&text);
        }
        for (account, goes) in closes {
            self.panes.cut_in(&account, goes);
        }
        for (account, pane) in opens {
            if self.has(account) {
                self.panes.add(account, pane);
            }
        }
        for (account, words) in rescued {
            if self.has(account) && !words.trim().is_empty() {
                self.rescued.push((account, words));
                // Also behind whatever else is open now. Nobody is taken away from that.
                self.panes.add(account, Pane::Rescued);
            }
        }
        for (account, post) in posts {
            dos.extend(self.post(account, post));
        }
        dos
    }

    /// What to do with the stores. Ask after every call that returns something to do.
    pub fn errands(&mut self) -> Vec<Errand> {
        std::mem::take(&mut self.rooms.errands)
    }

    /// What to do at once with the screen. Ask after drawing.
    pub fn hints(&mut self) -> Vec<Hint> {
        std::mem::take(&mut self.hints)
    }

    /// Call [`Client::tick`] when the clock that goes on is there. It is another one after
    /// every call.
    pub fn wake(&self) -> Option<u64> {
        let wakes = [
            self.rooms.wake(),
            self.sections.wake(),
            self.finding_wake(),
            self.emojis.wake(),
            self.ringing_wake(),
            self.notices_wake(),
            self.trial_wake(),
        ];
        wakes.into_iter().flatten().min()
    }

    pub fn tick(&mut self, now: Now) -> Vec<Do> {
        let mut out = self.rooms.tick(&mut self.accounts, now);
        let outcome = self.sections.tick(&mut self.accounts, now);
        out.extend(self.take(outcome));
        out.extend(self.find_due(now));
        out.extend(self.notices_due(now));
        self.say_found(now);
        self.settled(&mut out, now);
        out
    }

    /// A store has something to say.
    pub fn stored(&mut self, stored: Stored, now: Now) -> Vec<Do> {
        let mut out = match stored {
            Stored::Back { account, backs } => match backs {
                Backs::Chat(backs) => self.rooms.back(&mut self.accounts, account, backs, now),
                Backs::Boards(Some(back)) => {
                    let desks = &mut self.sections.board;
                    let outcome = desks.back(&mut self.accounts, account, *back, now);
                    self.take(outcome)
                }
                Backs::Boards(None) => vec![],
                Backs::BoardsRest => {
                    self.sections.board.rested(account);
                    vec![]
                }
                Backs::Notes(backs) => {
                    let accounts = &mut self.accounts;
                    let outcome = self.sections.notes.back(accounts, account, backs, now);
                    self.take(outcome)
                }
                Backs::Arriving(looked) => {
                    self.looked(&looked);
                    vec![]
                }
                Backs::Settings(back) => {
                    self.sections.setting.back(account, &back);
                    vec![]
                }
                Backs::Services(back) => {
                    let desks = &mut self.sections.services;
                    let outcome = desks.back(&mut self.accounts, account, back, now);
                    self.take(outcome)
                }
                Backs::Drive(Some(back)) => {
                    let desks = &mut self.sections.drive;
                    let outcome = desks.back(&mut self.accounts, account, back, now);
                    self.take(outcome)
                }
                Backs::Drive(None) => vec![],
                Backs::Words(back) => self.kept_words(account, back, now),
            },
            Stored::Remembered(back) => self.remembered(back, now),
            Stored::Unopened(account) => {
                self.rooms.unopened.insert(account);
                let what = "The messages on this phone can’t be opened";
                self.log.add(what, String::new(), None, now);
                self.tell(UNOPENED);
                vec![]
            }
            Stored::Uncleared => {
                let what = "Some data is still here after signing out";
                self.log.add(what, String::new(), None, now);
                self.tell(UNCLEARED);
                vec![]
            }
        };
        self.settled(&mut out, now);
        out
    }

    /// The store has something to say about words that it keeps.
    fn kept_words(&mut self, account: u64, back: keeping::Back, now: Now) -> Vec<Do> {
        let keeping::Back { slot, what } = back;
        let (sections, accounts) = (&mut self.sections, &mut self.accounts);
        let outcome = match slot {
            drive::SLOT => Outcome {
                tells: sections
                    .drive
                    .kept(account, what, now)
                    .into_iter()
                    .collect(),
                ..Outcome::default()
            },
            searches::SLOT => Outcome {
                tells: sections
                    .searches
                    .back(account, what, now)
                    .into_iter()
                    .collect(),
                ..Outcome::default()
            },
            known::SLOT => {
                sections.known.back(accounts, account, what, now);
                Outcome::default()
            }
            setting::SLOT => sections.setting.kept(accounts, account, what, now),
            _ => {
                debug_assert_eq!(slot, people::SLOT);
                sections.people.back(accounts, account, what, now)
            }
        };
        self.take(outcome)
    }

    fn follow(&mut self, told: Told) {
        match told {
            Told::Ready { lost } => {
                self.return_there();
                self.begin_trial();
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
                number, name, why, ..
            } => {
                // It has nothing to write down any more.
                self.rested(number);
                self.saved.take_if(|(own, _)| *own == number);
                let ended = why == Gone::ByServer;
                let ended = ended.then(|| format!("You were signed out of {name}."));
                self.notice = why.farewell(&name).or(ended);
                self.forget();
                if self.accounts.all().is_empty() && self.accounts.enter().is_none() {
                    self.begin();
                    if let Some(notice) = self.notice.take() {
                        self.tell(&notice);
                    }
                }
            }
            Told::Lapsed { number, name, why } => {
                self.saved.take_if(|(own, _)| *own == number);
                self.panes.cut_in(&number, |_| true);
                // Its own screen says it. This is for whoever is somewhere else.
                let is_here = self.panes.here() == Some(&number);
                let own = self.accounts.account(number);
                let name = own.map_or(name, |own| self.title_of(own));
                self.notice = (!is_here).then(|| format!("{name}: {}", why.message()));
                // What somebody typed a moment ago must be there for the next sign-in.
                let now = self.now;
                let written = self.sections.pause(&mut self.accounts, now);
                let out = self.take(written);
                self.owed.extend(out);
                if self.is_shown {
                    let others = self.sections.go_on(&mut self.accounts, now);
                    let out = self.take(others);
                    self.owed.extend(out);
                }
            }
            Told::News { .. } | Told::Answer { .. } | Told::Fetched { .. } => {}
            // Both are for `arriving`.
            Told::Returned { .. } | Told::Version { .. } => {}
            Told::Unsaved => self.tell(UNSAVED),
            Told::Untold => self.tell(UNTOLD),
            Told::Undeleted { noted: true } => self.tell(UNDELETED),
            Told::Undeleted { noted: false } => self.tell(UNSETTLED),
        }
        self.only_for_members();
    }

    /// Opens what was open in the last run, for the accounts that are still here.
    fn return_there(&mut self) {
        let all = self.accounts.all();
        let number = |name: &String| {
            let own = all.iter().find(|account| lasting(account) == *name);
            own.map(|account| account.number)
        };
        self.panes = std::mem::take(&mut self.before).0.rename(number);
        for (account, pane) in self.panes.all_mut() {
            if let Pane::Room(room) = pane {
                room.account = *account;
            }
        }
        let is_nowhere = self.panes.here().is_none();
        if let [only] = all
            && is_nowhere
        {
            self.panes.go(Some(only.number));
        }
    }

    /// The last run left this. Call it before anything has happened. An app uses
    /// [`reopening::Note`] for it.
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
        panes.cut(|pane| !pane.lasts());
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
        self.rescued.retain(|(number, _)| is_there(*number));
        self.people.retain(|number, _| is_there(*number));
        let unanswered = self.coming.retain(is_there);
        self.orders.retain(|(number, _)| is_there(*number));
        self.entering.retain(|(number, _)| is_there(*number));
        // Another sign-in to the same account goes on with the folder that these copies are in.
        for ((account, file), picked) in unanswered {
            self.free_copy(account, file, picked.source);
        }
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
        self.arriving.begin();
        self.has_others = !self.accounts.all().is_empty();
        self.owed.extend(self.accounts.begin());
    }

    /// Opens a link of a message, or an address that a server gave. Both can be anything.
    pub(crate) fn open_address(&mut self, address: &str) {
        if is_link(address) {
            self.hints.push(Hint::Open(address.to_owned()));
        } else {
            self.tell(NOT_A_PAGE);
        }
    }

    /// Says something on whatever is open.
    fn tell(&mut self, text: &str) {
        if !self.accounts.say(text) {
            self.notice = Some(text.to_owned());
        }
    }

    /// Takes a part of what the network has, and says whether there may be more. Then come back
    /// after [`TURN`], and let the main thread do something else before that. A server that never
    /// stops sending would otherwise leave no time for a tap, not even for signing out of it.
    ///
    /// `take` is [`Net::some_events`](aulora_account::thread::Net::some_events).
    pub fn hear_some(
        &mut self,
        take: impl FnOnce(usize) -> (Vec<Event>, bool),
        now: Now,
    ) -> (Vec<Do>, bool) {
        let (events, more) = take(AT_ONCE);
        let mut out = vec![];
        for event in events {
            out.extend(self.handle(event, now));
        }
        (out, more)
    }

    pub fn handle(&mut self, event: Event, now: Now) -> Vec<Do> {
        self.log.heard(&event, now);
        self.run(now, |accounts| accounts.handle(event, now))
    }

    /// The system opened the app with this address. It isn't from this app, so it can
    /// be anything.
    pub fn returned(&mut self, address: String, now: Now) -> Vec<Do> {
        self.run(now, |accounts| accounts.returned(&address, now))
    }

    pub fn no_browser(&mut self) -> Vec<Do> {
        self.sections.setting.no_browser();
        let mut out = self.leave_visits(true, self.now);
        out.extend(self.accounts.no_browser());
        out
    }

    /// A window is shown, or none is any more.
    pub fn shown(&mut self, shown: bool, now: Now) -> Vec<Do> {
        self.is_shown = shown;
        if !shown {
            self.leave_trial();
            self.unsee();
            self.close_camera();
            // Nobody holds a button of an app that isn't there.
            self.hold_to_talk(false);
        }
        self.follow_notice();
        let mut out = vec![];
        if !shown {
            // The system can end the app from now on, and Android says nothing before it does.
            // Files and calls go on.
            let outcome = self.sections.pause(&mut self.accounts, now);
            out.extend(self.take(outcome));
            for account in self.rooms.accounts() {
                out.extend(self.rooms.act(account, now, |talks| talks.write_again(now)));
            }
            if let Some(seen) = self.seen.take() {
                out.extend(self.leave(&seen, now));
            }
        }
        if shown {
            self.owe_sweep();
        }
        out.extend(self.run(now, |accounts| accounts.shown(shown, now)));
        if shown {
            out.extend(self.look_at_over(now));
            self.take_sound_back();
        }
        out
    }

    /// Whether someone is still signed in to this account.
    pub fn has(&self, account: u64) -> bool {
        self.accounts.account(account).is_some()
    }

    /// The network came, or went.
    pub fn network(&mut self, there: bool, now: Now) -> Vec<Do> {
        self.run(now, |accounts| accounts.network(there, now))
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
            None if kind == Kind::Invite => {
                let here = self.panes.here();
                let invite = here.and_then(|here| self.arriving.invite_of(*here));
                invite.unwrap_or_default()
            }
            None => "",
        }
    }

    pub fn act(&mut self, action: &Action, typed: &Typed, now: Now) -> Vec<Do> {
        if ticks::is_felt(action) {
            self.hints.push(Hint::Tick);
        }
        let mut out = self.decide(action, typed, now);
        self.settled(&mut out, now);
        out
    }

    fn decide(&mut self, action: &Action, typed: &Typed, now: Now) -> Vec<Do> {
        if self.accounts.is_stuck() {
            return self.run(now, |accounts| match action {
                Action::Retry => accounts.recall_again(),
                // Someone would rather start over.
                _ => accounts.start_over(now),
            });
        }
        // From a screen that was still there for a moment.
        let account = action.works_in();
        if account.is_some_and(|account| self.is_leaving(account)) {
            return vec![];
        }
        self.remember_search(action, now);
        match action {
            Action::Back => {
                self.back();
                return vec![];
            }
            Action::AddWorkspace => {
                self.notice = None;
                self.begin();
                return vec![];
            }
            Action::OpenWorkspace(number) => {
                self.notice = None;
                self.panes.go(Some(*number));
                // What someone left open there may be old by now.
                return self.refresh_own(*number, now);
            }
            Action::Switch => {
                self.notice = None;
                self.panes.go(None);
                return vec![];
            }
            Action::OpenAccount(number) => {
                self.notice = None;
                self.panes.push(*number, Pane::Account);
                self.spots.remove(&Spot::Account(*number));
                return vec![];
            }
            Action::SignInAgain(number) => {
                let origin = self.accounts.account(*number).map(|own| &own.kept.origin);
                let Some(address) = origin.map(|origin| origin.as_str().to_owned()) else {
                    return vec![];
                };
                self.notice = None;
                self.begin();
                self.typed.put(Kind::Address, address);
                return self.run(now, |accounts| accounts.begin_again(*number, now));
            }
            Action::SignOut(number) => {
                // Its screen goes at once, and the disk can take long.
                self.leave_call(*number);
                self.rooms.errands.push(Errand::Mark(*number));
                return self.run(now, |accounts| accounts.leave(*number, now));
            }
            Action::Ask(number, ask) => {
                self.notice = None;
                self.panes.push(*number, Pane::Ask(ask.clone()));
                return vec![];
            }
            Action::Pick(number, pick) => {
                self.notice = None;
                self.panes.push(*number, Pane::Pick(pick.clone()));
                return vec![];
            }
            Action::Chosen(at) => {
                let Some(Pane::Pick(pick)) = self.panes.top().cloned() else {
                    return vec![];
                };
                let Some(choice) = pick.options.get(*at) else {
                    return vec![];
                };
                self.panes.back();
                self.hints.push(Hint::Tick);
                return self.decide(&choice.then, typed, now);
            }
            Action::Own(number, act) => return self.own_act(*number, act, now),
            Action::Setting(number, act) => return self.setting_act(*number, act, now),
            Action::People(number, act) => return self.people_act(*number, act, now),
            Action::Channels(number, act) => return self.channels_act(*number, act, now),
            Action::Services(number, act) => return self.services_act(*number, act, now),
            Action::Drive(number, act) => return self.drive_act(*number, act, now),
            Action::OpenChannel(account, channel) => {
                self.notice = None;
                // Someone may have come to the page before its call from there.
                if self.panes.top() == Some(&Pane::Before(channel.clone())) {
                    self.panes.back();
                }
                let room = Room {
                    account: *account,
                    channel: channel.clone(),
                    thread: None,
                };
                self.panes.push(*account, Pane::Room(room));
                return vec![];
            }
            Action::Arriving(account, does) => {
                self.remember(typed);
                return self.do_arriving(*account, does, typed, now);
            }
            Action::ShareIn(account, channel) => {
                return self.share_in(*account, channel, now);
            }
            Action::OpenSearch(number) => {
                self.notice = None;
                self.spots.remove(&Spot::Search(*number));
                self.panes.push(*number, Pane::Search);
                return vec![];
            }
            Action::SearchFor(_, words) => return self.search(words, now),
            Action::SearchIn(number, scope) => {
                self.search_in(*number, *scope);
                return vec![];
            }
            Action::ForgetSearches(number) => {
                self.sections.searches.forget(*number, now);
                return vec![];
            }
            Action::MoreResults(number) => return self.more_results(*number, now),
            Action::OpenPins(account, channel) => return self.open_pins(*account, channel, now),
            Action::OpenMembers(account, channel) => {
                return self.open_beside(*account, channel, now);
            }
            Action::MorePins(account, channel) => {
                let room = Room {
                    account: *account,
                    channel: channel.clone(),
                    thread: None,
                };
                return self.ask_pins(&room, true, now);
            }
            Action::OpenThreads(account) => return self.open_threads(*account),
            Action::MoreThreads(account) => {
                let threads = &mut self.sections.threads;
                return threads.ask(&mut self.accounts, *account, true);
            }
            Action::OpenThread(account, channel, root) => {
                self.open_thread(*account, channel, root);
                return vec![];
            }
            Action::OpenMessage(account, channel, message) => {
                self.notice = None;
                // Whoever comes from the pinned messages is back in the conversation then.
                self.panes
                    .cut_in(account, |pane| matches!(pane, Pane::Pins(_)));
                let room = Room {
                    account: *account,
                    channel: channel.clone(),
                    thread: None,
                };
                return self.open_message(room, message.clone(), now);
            }
            Action::Call(account, act) => {
                self.notice = None;
                self.do_in_call(*account, act);
                return vec![];
            }
            Action::OpenCall(account) => {
                self.panes.push(*account, Pane::Call(*account));
                return vec![];
            }
            Action::OpenTuning(number) => {
                self.notice = None;
                self.panes.push(*number, Pane::Tuning);
                return vec![];
            }
            Action::OpenLicences(number) => {
                self.notice = None;
                self.spots.remove(&Spot::Licences(*number));
                self.panes.push(*number, Pane::Licences);
                return vec![];
            }
            Action::OpenLicence(number, at) => {
                self.panes.push(*number, Pane::Licence(*at));
                return vec![];
            }
            Action::Message(room, message, does) => {
                self.notice = None;
                return self.does(room, message, does, now);
            }
            Action::Jump(room, jump) => {
                self.notice = None;
                return self.jump(room, *jump, now);
            }
            Action::Follow(room, on) => {
                self.notice = None;
                return self.follow_thread(room, *on, now);
            }
            Action::Board(account, act) => return self.board_act(*account, act, now),
            Action::OpenSaved(account, file) => {
                self.notice = None;
                self.hints.push(Hint::OpenSaved(*account, file.clone()));
                return vec![];
            }
            Action::SaveFile(account, file) => {
                self.notice = None;
                let hint = self.saving(*account, file);
                self.hints.extend(hint);
                return vec![];
            }
            Action::Play(account, file) => return self.play(*account, file, now),
            Action::Watch(account, file) => {
                let film = match file {
                    What::Message(file, _) => Pane::Film(*account, file.clone()),
                    What::Drive(file, _) | What::Page(file, ..) => {
                        Pane::Drive(drive::Pane::Film(file.clone()))
                    }
                };
                self.panes.push(*account, film);
                return vec![];
            }
            Action::StopPlaying => {
                self.stop_playing();
                return vec![];
            }
            Action::Notes(account, act) => return self.notes_act(*account, act, now),
            Action::CopyRescued => {
                let here = self.panes.here();
                let own = self.rescued.iter().filter(|(own, _)| Some(own) == here);
                let words: Vec<&str> = own.map(|(_, words)| words.as_str()).collect();
                // All at once, because each copy takes the place of the one before.
                self.hints.push(Hint::Copy(words.join("\n\n")));
                return vec![];
            }
            Action::OpenForYou(_)
            | Action::GoTo(..)
            | Action::SeeAll(_)
            | Action::OlderThreads(_)
            | Action::AllowNotices
            | Action::NoNotices
            | Action::OpenNoticeSettings
            | Action::WakeBy(_)
            | Action::TryNotice(_) => return self.about_notices(action, now),
            _ => {}
        }
        self.remember(typed);
        if let Some(enter) = self.accounts.enter() {
            let Some(act) = enter::meaning(enter, action, typed) else {
                return vec![];
            };
            return self.run(now, |accounts| accounts.act(act, now));
        }
        let here = self.panes.here().copied();
        let Some(number) = here.filter(|here| !self.is_leaving(*here)) else {
            return vec![];
        };
        match (action, self.panes.top().cloned()) {
            (Action::Continue, Some(Pane::Own(pane))) => self.own_go_on(number, &pane, typed, now),
            (Action::Continue, Some(Pane::Ask(ask))) => {
                self.panes.back();
                self.decide(&ask.then, typed, now)
            }
            (Action::Continue, Some(Pane::Delete(room, message))) => {
                self.panes.back();
                self.delete(&room, message, now)
            }
            (Action::Continue, None) => {
                let invite = typed.get(Kind::Invite);
                self.run(now, |accounts| accounts.join(number, Some(invite), now))
            }
            (Action::Join, None) => self.run(now, |accounts| accounts.join(number, None, now)),
            _ => vec![],
        }
    }

    /// False if there is nothing to go back to. Android then leaves the app.
    pub fn back(&mut self) -> bool {
        if self.sharing.take().is_some() {
            self.notice = None;
            return true;
        }
        if self.leave_earlier() {
            return true;
        }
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
        if self.is_too_old() {
            // Whatever else is open there can't be seen.
            self.panes.go(None);
            return true;
        }
        self.panes.back()
    }

    /// The phone went back by itself, as an iPhone does after a swipe. The stack of this
    /// account's workspace has so many screens now, with its first one.
    pub fn settle(&mut self, account: u64, screens: usize, now: Now) -> Vec<Do> {
        if !self.panes.settle(&account, screens).is_empty() {
            self.notice = None;
            self.check_playing();
        }
        // Whatever was closed ends here, as after a tap. Otherwise the same search would open
        // with the words from before, and nobody would save what was written there.
        let mut out = vec![];
        self.settled(&mut out, now);
        out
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
        if let Some(view) = self.choosing_place(self.notice.clone()) {
            return Some(view);
        }
        if let Some(view) = self.earlier().or_else(|| self.entering()) {
            return Some(view);
        }
        let here = self.panes.here().copied();
        let Some(account) = here.and_then(|here| self.accounts.account(here)) else {
            return Some(self.workspaces(self.notice.clone()));
        };
        let number = account.number;
        let notice = self.notice.clone();
        let is_open = !self.arriving.is_too_old(number);
        if let Some(pane) = self.panes.top().filter(|_| is_open).cloned() {
            return self.opened(number, &pane, notice);
        }
        self.first(number, notice)
    }

    /// The first screen of a workspace.
    fn first(&mut self, number: u64, notice: Option<String>) -> Option<View> {
        let several = self.has_several();
        let account = self.accounts.account(number)?;
        let title = self.title_of(account);
        if account.is_leaving() {
            return Some(leaving(account, title, several, notice));
        }
        if let Some(why) = account.lapse() {
            return Some(lapsed(account, title, why, several, notice));
        }
        let calls = self.in_calls(number);
        let above = self.above_channels(number);
        let account = self.accounts.account(number)?;
        let numbers = &mut self.numbers;
        let mut view = first(
            account,
            &calls,
            numbers,
            several,
            notice,
            above,
            self.authority,
        );
        if view.shape.is_list {
            view.shape.title = title;
        }
        self.dress(number, &mut view);
        // Last, because it can take the place of all that.
        if let Some(account) = self.accounts.account(number) {
            self.arriving.on_first_screen(account, &mut view);
        }
        Some(view)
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
        let sharing = self.choosing_place(self.notice.clone());
        let cover = sharing.or_else(|| self.earlier());
        let cover = cover.or_else(|| self.entering());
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
        let number = account.number;
        let panes = if self.arriving.is_too_old(number) {
            vec![]
        } else {
            self.panes.open(&number).to_vec()
        };
        let own = notice.clone().filter(|_| panes.is_empty());
        let mut screens: Vec<View> = self.first(number, own).into_iter().collect();
        for (at, pane) in panes.iter().enumerate() {
            let notice = notice.clone().filter(|_| at + 1 == panes.len());
            screens.extend(self.opened(number, pane, notice));
        }
        Some(Open {
            cover,
            workspaces: self.workspaces(None),
            stack: Some((number, screens)),
        })
    }

    /// What is open on top of the first screen of a workspace.
    fn opened(&mut self, account: u64, pane: &Pane, notice: Option<String>) -> Option<View> {
        let own = match pane {
            Pane::Account => Some(None),
            Pane::Own(pane) => Some(Some(pane)),
            _ => None,
        };
        if let Some(own) = own {
            return self.own_view(account, own, notice);
        }
        match pane {
            Pane::Board(pane) => return self.board_view(account, pane, notice),
            Pane::Notes(pane) => return self.notes_view(account, pane, notice),
            Pane::People(pane) => return self.people_view(account, pane, notice),
            Pane::Channels(pane) => return self.channels_view(account, pane, notice),
            Pane::Services(pane) => return self.services_view(account, pane, notice),
            Pane::Drive(pane) => return self.drive_view(account, pane, notice),
            Pane::Reveal => return Some(self.reveal_view(account)),
            Pane::Before(channel) => return self.before_view(account, channel, notice),
            Pane::Tuning => return self.tuning_view(account, notice),
            Pane::Adjust => return self.adjust_view(account, notice),
            Pane::Pins(room) => return self.pins_view(room, notice),
            Pane::Threads => return self.threads_view(account, notice),
            Pane::Search => return self.search_view(account),
            _ => {}
        }
        let account = self.accounts.account(account)?;
        Some(match pane {
            // Their screens are above.
            Pane::Account
            | Pane::Own(_)
            | Pane::Board(_)
            | Pane::People(_)
            | Pane::Channels(_)
            | Pane::Services(_)
            | Pane::Before(_)
            | Pane::Reveal
            | Pane::Adjust
            | Pane::Tuning
            | Pane::Pins(_)
            | Pane::Threads
            | Pane::Drive(_)
            | Pane::Search => {
                return None;
            }
            Pane::Room(room) => {
                let status = account.status();
                // It comes by itself then, and nothing of it is here until that.
                let is_away = matches!(status, Some(Status::Connecting | Status::Offline));
                let status = if is_away && self.is_missing(room) {
                    Some(chat::MISSING.to_owned())
                } else {
                    status.map(|status| state(status, self.authority).to_owned())
                };
                // What someone writes here would be gone with the app.
                let trouble = self.rooms.talks(account.number).and_then(Talks::trouble);
                let status = trouble.map(str::to_owned).or(status);
                self.room(room, notice, status)
            }
            Pane::Message(room, message) => self.choices(room, message, self.now),
            Pane::File(number, file) => self.file(*number, file, notice),
            Pane::Film(number, file) => self.film(*number, file, notice),
            Pane::ForYou => {
                let number = account.number;
                self.for_you(number)
            }
            Pane::Licences => {
                let notices = self.licences.get_or_insert_with(Notices::of_this_app);
                licences::list(account.number, notices)
            }
            Pane::Licence(at) => {
                let notices = self.licences.get_or_insert_with(Notices::of_this_app);
                licences::page(notices, *at)
            }
            Pane::Delete(..) => chat::deleting(),
            Pane::Notes(_) => return None,
            Pane::Earlier(at) => self.arriving.page(Some(account), at, notice),
            Pane::Ask(ask) => asking::question(ask),
            Pane::Pick(pick) => asking::choices(pick),
            Pane::Emoji(..) => reacting::view(notice),
            Pane::Call(_) => self.call_view(notice),
            Pane::Rescued => {
                let own = self
                    .rescued
                    .iter()
                    .filter(|(own, _)| *own == account.number);
                let words: Vec<&str> = own.map(|(_, words)| words.as_str()).collect();
                chat::rescued(&words.join("\n\n"))
            }
        })
    }

    /// Whether there is another workspace to go to.
    fn has_several(&self) -> bool {
        self.accounts.all().len() > 1 || self.arriving.has_workspaces()
    }

    fn workspaces(&self, notice: Option<String>) -> View {
        let rows = self.accounts.all().iter().map(|account| Row {
            id: account.number as i64,
            title: self.title_of(account),
            detail: match account.status() {
                Some(status) => {
                    format!("{} · {}", account.host(), state(status, self.authority))
                }
                None => account.host().to_owned(),
            },
            at: None,
            is_heading: false,
            badge: waiting(account),
            tap: Some((Action::OpenWorkspace(account.number), "Open")),
            face: workspace_face(account),
            ..Row::default()
        });
        let mut rows: Vec<Row> = rows.collect();
        self.arriving.below_workspaces(&mut rows);
        View {
            shape: Shape {
                title: "Workspaces".into(),
                text: None,
                fields: vec![],
                buttons: vec![Button::other(Action::AddWorkspace, "Add")],
                goes_back: false,
                is_list: true,
                spot: Some(Spot::Workspaces),
                ..Shape::default()
            },
            status: notice,
            busy: false,
            rows,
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

/// Its logo, or the picture that stands for it. Nothing until the workspace has said who it is.
fn workspace_face(account: &Account) -> Option<Face> {
    let about = account.lists.workspace()?;
    Some(Face {
        seed: about.icon_seed.clone(),
        picture: about.logo.clone().map(|logo| (account.number, logo)),
        is_square: true,
        ..Face::new(&about.id, &about.name)
    })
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

/// The first screen of a workspace. `calls` says of its channels how many are in a call.
fn first(
    account: &Account,
    calls: &BTreeMap<Id, String>,
    numbers: &mut Numbers,
    several: bool,
    notice: Option<String>,
    above: Vec<Row>,
    authority: &'static str,
) -> View {
    if account.lists.standing() == Standing::Outside {
        joining(account, authority)
    } else {
        channels(account, calls, numbers, several, notice, above, authority)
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
    calls: &BTreeMap<Id, String>,
    numbers: &mut Numbers,
    several: bool,
    notice: Option<String>,
    above: Vec<Row>,
    authority: &'static str,
) -> View {
    let status = account.status();
    let status = status.map(|status| state(status, authority).to_owned());
    let mut rows = sections::rows(account, numbers);
    let groups = account.lists.groups();
    let empty = groups.is_empty() && account.lists.name().is_some();
    for group in groups {
        rows.push(Row {
            id: numbers.of(account, format!("group {:?}", group.kind)),
            title: group.title,
            detail: String::new(),
            at: None,
            is_heading: true,
            badge: None,
            tap: None,
            ..Row::default()
        });
        for entry in group.channels {
            let call = calls.get(&entry.id).map(String::as_str);
            let detail = Some(entry.detail.as_str()).filter(|detail| !detail.is_empty());
            let detail: Vec<&str> = call.into_iter().chain(detail).collect();
            rows.push(Row {
                id: numbers.of(account, format!("channel {}", entry.id)),
                badge: account.unread(&entry.id).and_then(unread),
                title: entry.title,
                detail: detail.join(" · "),
                at: None,
                is_heading: false,
                tap: Some((Action::OpenChannel(account.number, entry.id), "Open")),
                ..Row::default()
            });
        }
    }
    let empty = empty.then(|| "No channels yet.".to_owned());
    rows.splice(0..0, above);
    let mut buttons = vec![Button::other(Action::OpenSearch(account.number), "Search")];
    let account_button = Action::OpenAccount(account.number);
    buttons.extend(with_switch(several, account_button, "Account"));
    View {
        shape: Shape {
            title: account.name().to_owned(),
            text: None,
            fields: vec![],
            buttons,
            goes_back: true,
            is_list: true,
            spot: Some(Spot::Channels(account.number)),
            ..Shape::default()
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
        text += &format!("\n\nWithout an invite, {address} may join once it is confirmed.");
    }
    let mut buttons = vec![];
    if !banned {
        buttons.push(Button::main(Action::Continue, "Join with an invite"));
    }
    if open {
        buttons.push(Button::other(Action::Join, "Join without one"));
    }
    if listed.is_some_and(|found| !found.email_verified) {
        let mail = Action::Arriving(Some(account.number), arriving::Does::MailCode);
        buttons.push(Button::other(mail, "Confirm by mail"));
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
            ..Shape::default()
        },
        status,
        busy,
        rows: vec![],
    }
}

/// While somebody signs out. Nothing else of the account is shown any more.
fn leaving(account: &Account, title: String, several: bool, notice: Option<String>) -> View {
    let switch = several.then(|| Button::other(Action::Switch, "Switch"));
    let status = account.status().map(|status| status.message().to_owned());
    View {
        shape: Shape {
            title,
            text: Some("This phone deletes everything of this workspace.".into()),
            buttons: switch.into_iter().collect(),
            goes_back: true,
            ..Shape::default()
        },
        status: notice.or(status),
        busy: true,
        rows: vec![],
    }
}

/// For someone whose session is over. Nothing else of the account is shown until they sign in.
/// `name` says which account it is, because what isn't sent goes with the right one only.
fn lapsed(
    account: &Account,
    name: String,
    why: Lapse,
    several: bool,
    notice: Option<String>,
) -> View {
    let ask = Ask {
        title: format!("Remove {name} from this phone?"),
        text:
            "Everything of it on this phone is deleted, also what you haven’t sent. You can sign \
               in again at any time."
                .into(),
        word: "Remove".into(),
        is_danger: true,
        then: Action::SignOut(account.number),
    };
    let ask = Action::Ask(account.number, Box::new(ask));
    let mut buttons = vec![Button::main(
        Action::SignInAgain(account.number),
        "Sign in again",
    )];
    buttons.extend(with_switch(several, ask, "Remove from this phone"));
    let text = "What you haven’t sent is still on this phone, and is there again after that.";
    View {
        shape: Shape {
            title: name,
            text: Some(format!("{}\n\n{text}", why.message())),
            fields: vec![],
            buttons,
            goes_back: true,
            is_list: false,
            spot: None,
            ..Shape::default()
        },
        status: notice,
        busy: false,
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
            ..Shape::default()
        },
        status: None,
        busy: false,
        rows: vec![],
    }
}

/// Asks first, because what isn't sent goes with the account.
fn signing_out(account: &Account, loss: account::Loss) -> Action {
    let ask = Ask {
        title: format!("Sign out of {}?", account.name()),
        text: loss.before("You can sign in again at any time."),
        word: "Sign out".into(),
        is_danger: true,
        then: Action::SignOut(account.number),
    };
    Action::Ask(account.number, Box::new(ask))
}

/// Made-up files of cameras, as the tests of the cleaner have them.
#[cfg(test)]
#[path = "../../client-clean/tests/files/mod.rs"]
mod photos;
#[cfg(test)]
mod tests;
