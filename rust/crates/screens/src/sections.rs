//! The parts of a workspace beside its conversations, such as its boards and its notes. Each
//! has a module of its own with what can be open in it, what a tap means, and its state for
//! every account. Here is what the client has to know of them, and nothing else.
//!
//! A new one adds a line to [`READY`], a field to [`Sections`] and to both of its lists, a
//! variant to `Pane` and to [`Action`], and one to [`Work`](crate::stores::Work) and
//! [`Backs`](crate::stores::Backs) if it keeps something in the store. If someone writes there,
//! it adds one to [`Paper`], and a line to [`Sections::on`] and [`Sections::on_mut`].

use aulora_account::{Account, Accounts, Do, Now, Standing, Told};
use aulora_api::{
    Id,
    access::{Section, SectionState},
};
use aulora_boards::Post;
use aulora_connections::Order;

use crate::{
    Errand, Numbers, Pane, board,
    chat::Hint,
    drive,
    files::Chore,
    input::Held,
    known::Knows,
    notes,
    paper::{At, Page, Paper, Typing},
    people,
    searches::Searches,
    services,
    setting::Desks,
    threads::Threads,
    view::{Action, Row},
};

/// What opens a section in this account.
type Opens = fn(u64) -> Action;

/// Whether a pane is one of those that something is about.
pub(crate) type Fits = fn(&Pane) -> bool;

/// Those that this version has, in the order of their rows, with their names.
const READY: &[(Section, &str, Opens)] = &[
    (Section::Meetings, "Meetings", services::open_meetings),
    (Section::Calendar, "Calendar", services::open_calendar),
    (Section::Github, "GitHub", services::open_github),
    (Section::Board, "Boards", |account| {
        Action::Board(account, board::Act::Open(board::Pane::List))
    }),
    (Section::Notes, "Notes", |account| {
        Action::Notes(account, notes::Act::Open(notes::Pane::Home))
    }),
];

/// What a section wants after a call.
#[derive(Debug, Default)]
pub(crate) struct Outcome {
    /// For the network.
    pub dos: Vec<Do>,
    /// For the stores, in order.
    pub errands: Vec<Errand>,
    pub chores: Vec<Chore>,
    pub hints: Vec<Hint>,
    /// Sentences for the person, on whatever is open.
    pub tells: Vec<String>,
    /// Words that nobody will receive any more, by their account.
    pub rescued: Vec<(u64, String)>,
    /// Closes the first pane of this account that fits, with everything on top of it.
    pub closes: Vec<(u64, Fits)>,
    /// Opens something in this account after that, such as what someone has just made. It
    /// takes nobody out of another workspace.
    pub opens: Vec<(u64, Pane)>,
    /// For the outbox of an account, in order.
    pub orders: Vec<(u64, Order)>,
    /// Meetings whose door has opened to someone who waited there.
    pub enters: Vec<(u64, Id)>,
    /// For the outbox that messages use, by their account.
    pub posts: Vec<(u64, Post)>,
}

impl Outcome {
    pub fn join(&mut self, other: Self) {
        self.dos.extend(other.dos);
        self.errands.extend(other.errands);
        self.chores.extend(other.chores);
        self.hints.extend(other.hints);
        self.tells.extend(other.tells);
        self.rescued.extend(other.rescued);
        self.closes.extend(other.closes);
        self.opens.extend(other.opens);
        self.orders.extend(other.orders);
        self.enters.extend(other.enters);
        self.posts.extend(other.posts);
    }
}

/// A section, with its state for every account.
///
/// When access ends, a section closes what it shows by itself, because only its own stream
/// says that for certain.
pub(crate) trait Part {
    /// Everything that the accounts say comes here once, after the conversations have heard
    /// it. [`Told::Ready`] and [`Told::SignedIn`] bring accounts, and [`Told::Left`] takes
    /// one away. The errand that opens a store was given before.
    fn told(&mut self, accounts: &mut Accounts, told: &Told, now: Now) -> Outcome;

    /// When it wants the next [`Part::tick`], on the clock that goes on.
    fn wake(&self) -> Option<u64>;

    /// The time has passed, for this section or for something else.
    fn tick(&mut self, accounts: &mut Accounts, now: Now) -> Outcome;

    /// Something is on its way that would be lost if the app ended now.
    fn is_busy(&self) -> bool;

    /// Nobody sees the app any more, or the system is about to stop it. So everything has to be
    /// written down now.
    fn pause(&mut self, accounts: &mut Accounts, now: Now) -> Outcome;

    /// After that, whether the store hasn't got everything yet.
    fn is_resting(&self) -> bool;

    /// The system lets the app go on after all.
    fn go_on(&mut self, accounts: &mut Accounts, now: Now) -> Outcome;

    // Only for a section where someone writes. It gets its own papers and no others.

    /// What the screen shows. Nothing if there is no such text any more.
    fn page(&self, _: &Accounts, _: (u64, &Paper), _: Now) -> Option<Page> {
        None
    }

    /// What this field has, for as long as its screen is open. Nothing before someone has
    /// been there.
    fn held(&mut self, _: At<'_>) -> Option<&mut Held> {
        None
    }

    /// The field has this now. See [`Held::wrote`].
    fn wrote(&mut self, _: &mut Accounts, _: At<'_>, _: Typing, _: Now) -> Outcome {
        Outcome::default()
    }

    /// Someone took one of the names on offer.
    fn take_offer(&mut self, _: &mut Accounts, _: At<'_>, _: &str, _: Now) -> Outcome {
        Outcome::default()
    }
}

/// The state of all of them.
#[derive(Default)]
pub(crate) struct Sections {
    pub board: board::Desks,
    pub notes: notes::Desks,
    pub setting: Desks,
    pub people: people::Desks,
    pub inside: people::Inside,
    pub threads: Threads,
    pub searches: Searches,
    pub services: services::Desks,
    pub known: Knows,
    pub drive: drive::Desks,
}

impl Sections {
    fn all(&self) -> [&dyn Part; 10] {
        [
            &self.board,
            &self.notes,
            &self.setting,
            &self.people,
            &self.inside,
            &self.threads,
            &self.searches,
            &self.services,
            &self.known,
            &self.drive,
        ]
    }

    fn all_mut(&mut self) -> [&mut dyn Part; 10] {
        [
            &mut self.board,
            &mut self.notes,
            &mut self.setting,
            &mut self.people,
            &mut self.inside,
            &mut self.threads,
            &mut self.searches,
            &mut self.services,
            &mut self.known,
            &mut self.drive,
        ]
    }

    /// The section that this text belongs to.
    pub fn on(&self, paper: &Paper) -> &dyn Part {
        match paper {
            Paper::Board(_) => &self.board,
            Paper::Note(_) | Paper::NoteName(_) => &self.notes,
            Paper::Setting(..) => &self.setting,
            Paper::People(_) => &self.people,
            Paper::Services(_) => &self.services,
            Paper::Drive(_) => &self.drive,
        }
    }

    pub fn on_mut(&mut self, paper: &Paper) -> &mut dyn Part {
        match paper {
            Paper::Board(_) => &mut self.board,
            Paper::Note(_) | Paper::NoteName(_) => &mut self.notes,
            Paper::Setting(..) => &mut self.setting,
            Paper::People(_) => &mut self.people,
            Paper::Services(_) => &mut self.services,
            Paper::Drive(_) => &mut self.drive,
        }
    }

    fn each(&mut self, mut call: impl FnMut(&mut dyn Part) -> Outcome) -> Outcome {
        let mut all = Outcome::default();
        for part in self.all_mut() {
            all.join(call(part));
        }
        all
    }

    pub fn told(&mut self, accounts: &mut Accounts, told: &Told, now: Now) -> Outcome {
        self.each(|part| part.told(accounts, told, now))
    }

    pub fn wake(&self) -> Option<u64> {
        self.all().iter().filter_map(|part| part.wake()).min()
    }

    pub fn tick(&mut self, accounts: &mut Accounts, now: Now) -> Outcome {
        self.each(|part| part.tick(accounts, now))
    }

    pub fn is_busy(&self) -> bool {
        self.all().iter().any(|part| part.is_busy())
    }

    pub fn pause(&mut self, accounts: &mut Accounts, now: Now) -> Outcome {
        self.each(|part| part.pause(accounts, now))
    }

    pub fn is_resting(&self) -> bool {
        self.all().iter().any(|part| part.is_resting())
    }

    pub fn go_on(&mut self, accounts: &mut Accounts, now: Now) -> Outcome {
        self.each(|part| part.go_on(accounts, now))
    }
}

/// Whether this person has no place in the workspace. Then nothing of it may stay on the phone.
pub(crate) fn is_outside(accounts: &Accounts, account: u64) -> bool {
    let account = accounts.account(account);
    account.is_some_and(|own| own.lists.standing() == Standing::Outside)
}

/// Whether the workspace has this part, and this person may see it.
pub(crate) fn is_there(account: &Account, section: Section) -> bool {
    let sections = account.lists.me().map(|me| me.sections.as_slice());
    let mut sections = sections.unwrap_or_default().iter();
    sections.any(|(own, state)| *own == section && *state == SectionState::Available)
}

/// The rows above the channels of a workspace.
pub(crate) fn rows(account: &Account, numbers: &mut Numbers) -> Vec<Row> {
    let there = READY
        .iter()
        .filter(|(section, ..)| is_there(account, *section));
    let row = |(_, title, open): &(Section, &str, Opens)| Row {
        id: numbers.of(account, format!("section {title}")),
        title: (*title).to_owned(),
        detail: String::new(),
        at: None,
        is_heading: false,
        badge: None,
        tap: Some((open(account.number), "Open")),
        ..Row::default()
    };
    there.map(row).collect()
}
