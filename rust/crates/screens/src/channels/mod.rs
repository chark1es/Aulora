//! Channels on a phone, beside what is said in them: the menu of a channel, making and changing
//! channels and categories, who can see one, the rights of roles there, and the colours of
//! roles. `aulora-people` and `aulora-settings` decide what is allowed. This says what each
//! screen shows and what a tap means.

mod colors;
mod rights;

use aulora_account::{Account, Do, Now, Once};
use aulora_api::{
    Command, Id,
    access::{
        AddChannelMember, ArchiveChannel, Category, Channel, ChannelKind, ChannelMembers,
        CreateCategory, CreateChannel, DeleteCategory, MoveChannel, Permission,
        RemoveChannelMember, SetPrivate, Staying, channel_link,
    },
    notifications::Mute,
};
use aulora_client_chat::merge::both;
use aulora_client_notices::{Chosen, Edit, Same, Scope};
use aulora_people::{Of, Offer, blocked, offers};
use aulora_settings::{Field, Page, Settings, Why, words};
use serde::{Deserialize, Serialize};

pub(crate) use self::colors::backgrounds;
pub use self::rights::Level;
use crate::{
    Client, Numbers,
    asking::{Ask, Choice, Pick},
    chat::Hint,
    keeping::Mark,
    paper::Paper,
    people::{self, Desk, Text},
    rows::List,
    view::{Action, Button, Kind, Row, Shape, Sign, View},
};

/// What the server takes, in characters.
pub(crate) const MAX_NAME: usize = 100;
pub(crate) const MAX_TOPIC: usize = 1024;
pub(crate) const MAX_REASON: usize = 500;

/// Where roles can have other rights than in the workspace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Place {
    Channel(Id),
    Category(Id),
}

impl Place {
    fn page(&self) -> Page {
        match self {
            Self::Channel(id) => Page::Channel(id.clone()),
            Self::Category(id) => Page::Category(id.clone()),
        }
    }
}

/// What can be open of channels.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pane {
    /// What a long press on a channel offers.
    Menu(Id),
    /// Every channel and category that this person can change.
    Manage,
    New,
    NewCategory,
    Edit(Id),
    Category(Id),
    /// Who is in a private channel.
    People(Id),
    /// Who can't see it, although they could.
    Blocked(Id),
    Rights(Place),
    /// Those of one role.
    Role(Place, Id),
    Colors,
    Color(Id),
}

/// What a tap means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Open(Pane),
    Do(Id, Offer),
    CopyLink(Id),
    /// Whether something from this channel makes itself heard.
    Mute(Id, Quiet),
    // About the channel that someone is making.
    Kind(ChannelKind),
    In(Option<Id>),
    NewPrivate(bool),
    Create,
    CreateCategory,
    // About one that is there.
    Private(Id, bool),
    Archive(Id, bool),
    Move(Id, Option<Id>),
    /// Lets someone into a private channel, or takes them out.
    Let(Id, Id, bool),
    MorePeople(Id),
    Block(Id, Id, bool),
    DeleteCategory(Id),
    Grant(Place, Id, Permission, Level),
    SaveRights(Place, Id),
    UndoRights(Place, Id),
    /// Puts this colour into the field.
    Color(Id, String),
}

/// For how long nothing from a channel makes itself heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quiet {
    Off,
    /// In milliseconds.
    For(i64),
    /// Until someone switches it on again.
    Ever,
}

const HOUR: i64 = 60 * 60 * 1000;
/// The same ones as on the desktop.
const QUIET: [(&str, Quiet); 3] = [
    ("For an hour", Quiet::For(HOUR)),
    ("For 8 hours", Quiet::For(8 * HOUR)),
    ("Until I change it", Quiet::Ever),
];

pub(crate) fn action(account: u64, act: Act) -> Action {
    Action::Channels(account, act)
}

fn open(account: u64, pane: Pane) -> Action {
    action(account, Act::Open(pane))
}

/// A channel that isn't there yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Making {
    pub name: String,
    pub topic: String,
    pub category_name: String,
    kind: ChannelKind,
    category: Option<Id>,
    private: bool,
}

impl Making {
    /// Takes in the words that were left before these. A choice is the newer one.
    pub fn take_in(&mut self, left: &Self) {
        let words = [
            (&mut self.name, &left.name),
            (&mut self.topic, &left.topic),
            (&mut self.category_name, &left.category_name),
        ];
        for (now, left) in words {
            *now = both("", now, left);
        }
    }
}

impl Default for Making {
    fn default() -> Self {
        Self {
            name: String::new(),
            topic: String::new(),
            category_name: String::new(),
            kind: ChannelKind::Text,
            category: None,
            private: false,
        }
    }
}

pub(crate) const TOO_OLD: &str = "Aulora doesn’t know whether what you wanted to make is there. Look at the \
    channels before you make it again.";
const NEWER: &str =
    "It’s made as it was when you sent it. What you wrote since then is still here.";

/// How far something new is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Stage {
    /// The store doesn't have it yet, so it doesn't leave.
    Waits,
    Ready,
    Sent,
    /// Nobody knows whether the server has made it, such as because the app ended before the
    /// answer. The same one goes again, and the server makes it only once.
    #[default]
    Unclear,
}

/// A channel or a category that the server makes now. The store has it until there is a clear
/// answer.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Creating {
    pub once: Once,
    /// The form as it was.
    pub making: Making,
    #[serde(skip)]
    pub stage: Stage,
    /// The words with which the store was first given this.
    #[serde(skip)]
    pub given: Option<Mark>,
    /// Whether the channel opens then. Not if it went again by itself.
    #[serde(skip)]
    pub opens: bool,
}

impl Pane {
    /// Whether it is there again after a restart. What someone writes is kept apart from this.
    pub(crate) fn lasts(&self) -> bool {
        !matches!(self, Self::Menu(_))
    }

    pub(crate) fn settings_page(&self) -> Option<Page> {
        match self {
            Self::Manage | Self::New | Self::NewCategory => Some(Page::Channels),
            Self::Edit(id) | Self::People(id) | Self::Blocked(id) => {
                Some(Page::Channel(id.clone()))
            }
            Self::Category(id) => Some(Page::Category(id.clone())),
            Self::Rights(place) | Self::Role(place, _) => Some(place.page()),
            Self::Colors => Some(Page::Roles),
            Self::Color(role) => Some(Page::Role(role.clone())),
            Self::Menu(_) => None,
        }
    }

    /// The list whose search stands above this screen.
    pub(crate) fn list(&self) -> Option<Of> {
        matches!(self, Self::People(_) | Self::Blocked(_)).then_some(Of::Choice)
    }
}

/// It is only there until the new channel is.
pub(crate) fn is_making(pane: &crate::Pane) -> bool {
    matches!(pane, crate::Pane::Channels(Pane::New))
}

pub(crate) fn is_menu(pane: &crate::Pane) -> bool {
    matches!(pane, crate::Pane::Channels(Pane::Menu(_)))
}

/// The row at the top of a workspace for those who change its channels or roles.
pub(crate) fn rows(
    account: &Account,
    numbers: &mut Numbers,
    settings: &Settings,
    now: Now,
) -> Vec<Row> {
    let may = |page: &Page| settings.sees(account, page, now).is_ok();
    let mut list = List::new(account, numbers, "channels".into());
    if may(&Page::Channels) || may(&Page::Roles) {
        let to = open(account.number, Pane::Manage);
        list.tap("manage", "Manage channels", "", to, "Open");
    }
    list.rows
}

/// What a long press on a channel does.
pub(crate) fn menu_of(account: u64, channel: &Id) -> Action {
    open(account, Pane::Menu(channel.clone()))
}

fn ask(account: u64, title: String, text: &str, word: &str, is_danger: bool, then: Act) -> Action {
    let ask = Ask {
        title,
        text: text.to_owned(),
        word: word.to_owned(),
        is_danger,
        then: action(account, then),
    };
    Action::Ask(account, Box::new(ask))
}

fn listing(title: impl Into<String>, list: List<'_>) -> View {
    View {
        shape: Shape {
            title: title.into(),
            goes_back: true,
            is_list: true,
            ..Shape::default()
        },
        status: None,
        busy: false,
        rows: list.rows,
    }
}

fn writing(account: u64, title: impl Into<String>, paper: Paper, list: List<'_>) -> View {
    let mut view = listing(title, list);
    view.shape.is_list = false;
    view.shape.paper = Some((account, paper));
    view
}

/// For what somebody else deleted, or took away, while it was open.
fn gone() -> View {
    View {
        shape: Shape {
            title: "Channels".to_owned(),
            goes_back: true,
            is_list: true,
            ..Shape::default()
        },
        status: Some(Why::Gone.message()),
        busy: false,
        rows: vec![],
    }
}

fn menu(
    account: &Account,
    numbers: &mut Numbers,
    desk: &Desk,
    settings: &Settings,
    (id, notices): (&Id, Option<Chosen>),
    now: Now,
) -> View {
    let Some(channel) = account.lists.channel(id) else {
        return gone();
    };
    let number = account.number;
    let title = account.lists.title(channel);
    let mut list = List::new(account, numbers, format!("menu {id}"));
    // Nothing is known of them before the server has said it.
    if let Some(chosen) = notices {
        mute(number, id, &chosen, people::time(account, now), &mut list);
    }
    for offer in offers(account, id, people::time(account, now)) {
        let label = offer.label(channel.kind);
        let does = Act::Do(id.clone(), offer);
        let question = offer.question(channel, &title);
        let is_danger = question.is_some();
        let does = match question {
            Some(asked) => ask(number, asked.title, asked.text, asked.yes, true, does),
            None => action(number, does),
        };
        list.tap(label, label, "", does, label).is_danger = is_danger;
    }
    if account.readable().iter().any(|(own, _)| own == id) {
        let pins = Action::OpenPins(number, id.clone());
        list.tap("pins", "Pinned messages", "", pins, "Open");
    }
    // For whoever can't swipe to them.
    if people::members_of(account, id).is_some() {
        let members = Action::OpenMembers(number, id.clone());
        list.tap("members", "Members", "", members, "Open");
    }
    if !channel.kind.is_direct() {
        let copy = action(number, Act::CopyLink(id.clone()));
        list.tap("link", "Copy link", "", copy, "Copy");
    }
    if settings
        .sees(account, &Page::Channel(id.clone()), now)
        .is_ok()
    {
        let to = open(number, Pane::Edit(id.clone()));
        list.tap("edit", "Edit channel", "", to, "Open");
    }
    let mut view = listing(title, list);
    view.shape.text = channel
        .topic
        .clone()
        .filter(|topic| !topic.trim().is_empty());
    view.busy = desk.people.is_acting(id);
    view
}

/// Switches the notices of one channel off, or on again.
fn mute(number: u64, id: &Id, chosen: &Chosen, now: i64, list: &mut List<'_>) {
    let saving = if chosen.saving { "Saving…" } else { "" };
    let holds = match chosen.mute {
        Same::Yes(Some(mute)) if mute.applies(now) => Some(mute),
        _ => None,
    };
    if let Some(mute) = holds {
        let on = action(number, Act::Mute(id.clone(), Quiet::Off));
        let row = list.tap("mute", "Unmute", saving, on, "Unmute");
        if let Mute::Until(at) = mute {
            row.at = Some(at);
        }
        return;
    }
    let options = QUIET.iter().map(|(label, quiet)| {
        let then = Act::Mute(id.clone(), *quiet);
        Choice::new(*label, false, action(number, then))
    });
    let pick = Pick {
        title: "Mute".to_owned(),
        text: Some("Nothing from here makes a sound or shows a notice.".to_owned()),
        options: options.collect(),
    };
    let pick = Action::Pick(number, Box::new(pick));
    list.tap("mute", "Mute", saving, pick, "Choose for how long");
}

fn manage(account: &Account, numbers: &mut Numbers, settings: &Settings, now: Now) -> View {
    let number = account.number;
    let mut list = List::new(account, numbers, "manage".into());
    if settings.sees(account, &Page::Roles, now).is_ok() {
        let to = open(number, Pane::Colors);
        list.tap("colors", "Role colors", "", to, "Open");
    }
    let sees = settings.sees(account, &Page::Channels, now).is_ok();
    if sees {
        list.tap("new", "New channel", "", open(number, Pane::New), "Open");
        let to = open(number, Pane::NewCategory);
        list.tap("new category", "New category", "", to, "Open");
    }
    let mut channels: Vec<&Channel> = account.lists.channels().collect();
    channels.retain(|one| !one.kind.is_direct());
    channels.sort_by_key(|one| (one.archived, one.position, &one.id));
    let mut categories: Vec<&Category> = account.lists.categories().iter().collect();
    categories.sort_by_key(|one| (one.position, &one.id));
    let is_known = |id: &Id| categories.iter().any(|one| one.id == *id);
    let add = |list: &mut List<'_>, category: Option<&Id>| {
        for one in &channels {
            // One whose category isn't here stands with those that have none.
            let own = one.category.as_ref().filter(|id| is_known(id));
            let page = Page::Channel(one.id.clone());
            if own == category && settings.sees(account, &page, now).is_ok() {
                let detail = if one.archived { "Archived" } else { "" };
                let to = open(number, Pane::Edit(one.id.clone()));
                let title = account.lists.title(one);
                list.tap(&format!("channel {}", one.id), title, detail, to, "Open");
            }
        }
    };
    list.heading("Channels");
    add(&mut list, None);
    for category in &categories {
        let row = list.row(
            &format!("heading {}", category.id),
            category.name.as_str(),
            "",
        );
        row.is_heading = true;
        if sees {
            let to = open(number, Pane::Category(category.id.clone()));
            list.tap(
                &format!("category {}", category.id),
                "Edit this category",
                "",
                to,
                "Open",
            );
        }
        add(&mut list, Some(&category.id));
    }
    listing("Manage channels", list)
}

/// Where a channel can stand. `act` is what a tap on one of them means.
fn categories(account: &Account, chosen: Option<&Id>, act: impl Fn(Option<Id>) -> Act) -> Action {
    let number = account.number;
    let none = Choice::new("No category", chosen.is_none(), action(number, act(None)));
    let mut all: Vec<&Category> = account.lists.categories().iter().collect();
    all.sort_by_key(|one| (one.position, &one.id));
    let others = all.into_iter().map(|one| {
        let is_chosen = chosen == Some(&one.id);
        let then = action(number, act(Some(one.id.clone())));
        Choice::new(one.name.as_str(), is_chosen, then)
    });
    let pick = Pick {
        title: "Category".to_owned(),
        text: None,
        options: std::iter::once(none).chain(others).collect(),
    };
    Action::Pick(number, Box::new(pick))
}

fn category_name(account: &Account, id: Option<&Id>) -> String {
    let mut all = account.lists.categories().iter();
    let found = all.find(|one| Some(&one.id) == id);
    found.map_or_else(|| "No category".to_owned(), |one| one.name.clone())
}

fn problem(settings: &Settings, page: &Page) -> Option<String> {
    let offline = (!settings.is_online()).then_some("You’re offline, so nothing can be changed.");
    let problem = settings.problem(page).or(offline);
    problem.map(str::to_owned)
}

fn making(
    account: &Account,
    numbers: &mut Numbers,
    desk: &Desk,
    settings: &Settings,
    now: Now,
) -> View {
    let (number, new) = (account.number, &desk.making);
    let mut list = List::new(account, numbers, "new channel".into());
    list.heading("Kind");
    for (kind, label, detail) in [
        (ChannelKind::Text, "Text", ""),
        (
            ChannelKind::Announcement,
            "Announcements",
            "For news that most people only read",
        ),
        (ChannelKind::Voice, "Voice", "For calls"),
    ] {
        let act = action(number, Act::Kind(kind));
        let row = list.tap(label, label, detail, act, "Choose");
        row.check = Some(new.kind == kind);
        row.sign = Sign::One;
    }
    list.heading("Place");
    // Somebody can have deleted it meanwhile.
    let known = account.lists.categories().iter();
    let known = known
        .map(|one| &one.id)
        .find(|id| Some(*id) == new.category.as_ref());
    let pick = categories(account, known, Act::In);
    let place = category_name(account, known);
    list.tap("category", "Category", place, pick, "Choose");
    let act = action(number, Act::NewPrivate(!new.private));
    let detail = "Only people whom you let in can see it";
    let row = list.tap("private", "Private channel", detail, act, "Change");
    row.check = Some(new.private);
    row.sign = Sign::Switch;
    let mut view = writing(number, "New channel", Paper::People(Text::NewChannel), list);
    making_state::<CreateChannel>(account, desk, settings, now, &mut view);
    view
}

fn making_state<C: Command>(
    account: &Account,
    desk: &Desk,
    settings: &Settings,
    now: Now,
    view: &mut View,
) {
    let page = Page::Channels;
    let creating = desk.creating.as_ref();
    view.busy = creating.is_some_and(|one| one.stage != Stage::Unclear && one.once.is::<C>());
    view.status = if let Err(why) = settings.sees(account, &page, now) {
        Some(why.message())
    } else if view.busy {
        Some("Creating…".to_owned())
    } else {
        problem(settings, &page)
    };
}

fn making_category(
    account: &Account,
    numbers: &mut Numbers,
    desk: &Desk,
    settings: &Settings,
    now: Now,
) -> View {
    let list = List::new(account, numbers, "new category".into());
    let paper = Paper::People(Text::NewCategory);
    let mut view = writing(account.number, "New category", paper, list);
    making_state::<CreateCategory>(account, desk, settings, now, &mut view);
    view
}

fn edit(account: &Account, numbers: &mut Numbers, settings: &Settings, id: &Id, now: Now) -> View {
    let page = Page::Channel(id.clone());
    let channel = account.lists.channel(id);
    let Some(channel) = channel.filter(|_| settings.sees(account, &page, now).is_ok()) else {
        return gone();
    };
    let number = account.number;
    let title = account.lists.title(channel);
    let mut list = List::new(account, numbers, format!("edit {id}"));
    let staying = settings.answer(&Staying {
        channel: id.clone(),
    });
    let (text, word) = if channel.private {
        (Some(words::OPENED.to_owned()), "Make public")
    } else {
        let people = staying.value;
        (
            people.map(|all| words::staying(all, account)),
            "Make private",
        )
    };
    let row = if let Some(text) = text {
        let then = Act::Private(id.clone(), !channel.private);
        let asks = ask(
            number,
            format!("{word}: {title}?"),
            &text,
            word,
            false,
            then,
        );
        list.tap("private", "Private channel", "", asks, word)
    } else {
        // Nobody closes a channel without having read who stays in it.
        let why = staying.problem.unwrap_or("Looking who would stay in it…");
        list.row("private", "Private channel", why)
    };
    row.check = Some(channel.private);
    row.sign = Sign::Switch;
    if channel.private {
        let to = open(number, Pane::People(id.clone()));
        list.tap("people", "Who is in it", "", to, "Open");
    }
    let to = open(number, Pane::Blocked(id.clone()));
    list.tap(
        "blocked",
        "Blocked people",
        "They can’t see this channel",
        to,
        "Open",
    );
    let to = open(number, Pane::Rights(Place::Channel(id.clone())));
    list.tap(
        "rights",
        "Rights of roles",
        "What each role may do here",
        to,
        "Open",
    );
    let chosen = channel.category.as_ref();
    let pick = categories(account, chosen, |category| Act::Move(id.clone(), category));
    list.tap(
        "category",
        "Category",
        category_name(account, chosen),
        pick,
        "Choose",
    );
    if channel.archived {
        let act = action(number, Act::Archive(id.clone(), false));
        list.tap("archive", "Restore channel", "", act, "Restore");
    } else {
        let asks = ask(
            number,
            format!("Archive {title}?"),
            "It goes to the end of everybody’s list, and nobody can write there. You can restore it.",
            "Archive",
            true,
            Act::Archive(id.clone(), true),
        );
        list.tap("archive", "Archive channel", "", asks, "Archive")
            .is_danger = true;
    }
    let fields = vec![Field::Name, Field::About];
    let mut view = writing(
        number,
        "Edit channel",
        Paper::Setting(page.clone(), fields),
        list,
    );
    view.busy = settings.is_busy(&page);
    view.status = problem(settings, &page);
    view
}

fn category(
    account: &Account,
    numbers: &mut Numbers,
    settings: &Settings,
    id: &Id,
    now: Now,
) -> View {
    let page = Page::Category(id.clone());
    if settings.sees(account, &page, now).is_err() {
        return gone();
    }
    let number = account.number;
    let name = category_name(account, Some(id));
    let mut list = List::new(account, numbers, format!("category {id}"));
    let to = open(number, Pane::Rights(Place::Category(id.clone())));
    let detail = "What each role may do in its channels";
    list.tap("rights", "Rights of roles", detail, to, "Open");
    let asks = ask(
        number,
        format!("Delete {name}?"),
        "Its channels stay, without a category.",
        "Delete",
        true,
        Act::DeleteCategory(id.clone()),
    );
    list.tap("delete", "Delete category", "", asks, "Delete")
        .is_danger = true;
    let paper = Paper::Setting(page.clone(), vec![Field::Name]);
    let mut view = writing(number, "Edit category", paper, list);
    view.busy = settings.is_busy(&page);
    view.status = problem(settings, &page);
    view
}

/// Who is in a private channel, or who is blocked from any. Both are people to choose from.
fn choosing(
    account: &Account,
    numbers: &mut Numbers,
    desk: &Desk,
    settings: &Settings,
    pane: &Pane,
    now: Now,
) -> View {
    let (Pane::People(id) | Pane::Blocked(id)) = pane else {
        return gone();
    };
    let page = Page::Channel(id.clone());
    if settings.sees(account, &page, now).is_err() {
        return gone();
    }
    let number = account.number;
    let blocks = matches!(pane, Pane::Blocked(_));
    let (chosen, more, late) = if blocks {
        let found = settings.overrides(&page);
        let chosen = found.map(|all| blocked(all));
        (chosen, false, None)
    } else {
        let (channel, before) = (id.clone(), None);
        let seen = settings.list(&ChannelMembers { channel, before });
        (seen.value.cloned(), seen.more, seen.problem)
    };
    let is_here = chosen.is_some();
    let mut chosen = chosen.unwrap_or_default();
    // Leaving is in the menu of the channel, with a question first.
    chosen.retain(|user| *user != account.kept.user);
    let name = if blocks { "blocked" } else { "in" };
    let mut list = List::new(account, numbers, format!("{name} {id}"));
    if more {
        let act = action(number, Act::MorePeople(id.clone()));
        list.tap("more in it", "Show more who are in it", "", act, "Show");
    }
    if is_here {
        let act = |user: &Id| {
            let turns = !chosen.contains(user);
            action(
                number,
                if blocks {
                    Act::Block(id.clone(), user.clone(), turns)
                } else {
                    Act::Let(id.clone(), user.clone(), turns)
                },
            )
        };
        people::choice(account, &desk.people, &chosen, act, &mut list);
    }
    let title = if blocks {
        "Blocked people"
    } else {
        "Who is in it"
    };
    let mut view = listing(title, list);
    view.shape.fields = vec![Kind::Find];
    view.busy = settings.is_busy(&page) || desk.people.is_acting(id);
    view.status = if let Some(problem) = settings.problem(&page).or(late) {
        Some(problem.to_owned())
    } else if is_here {
        people::choice_state(&desk.people)
    } else {
        Some("Loading…".to_owned())
    };
    view
}

impl Client {
    pub(crate) fn channels_view(
        &mut self,
        account: u64,
        pane: &Pane,
        notice: Option<String>,
    ) -> Option<View> {
        let now = self.now;
        let own = self.accounts.account(account)?;
        let notices = match pane {
            Pane::Menu(id) => self.notice_choices(account).and_then(|choices| {
                let scope = Scope::Channel(id.clone());
                choices.of(&own.lists, &scope, people::time(own, now))
            }),
            _ => None,
        };
        let desk = self.sections.people.of(account)?;
        let settings = self.sections.setting.of(account)?;
        let numbers = &mut self.numbers;
        let mut view = match pane {
            Pane::Menu(id) => menu(own, numbers, desk, settings, (id, notices), now),
            Pane::Manage => manage(own, numbers, settings, now),
            Pane::New => making(own, numbers, desk, settings, now),
            Pane::NewCategory => making_category(own, numbers, desk, settings, now),
            Pane::Edit(id) => edit(own, numbers, settings, id, now),
            Pane::Category(id) => category(own, numbers, settings, id, now),
            Pane::People(_) | Pane::Blocked(_) => choosing(own, numbers, desk, settings, pane, now),
            Pane::Rights(place) => rights::roles(own, numbers, settings, place, now),
            Pane::Role(place, role) => rights::role(own, numbers, settings, place, role, now),
            Pane::Colors => colors::list(own, numbers, settings, now),
            Pane::Color(role) => colors::one(own, numbers, settings, role, now),
        };
        view.status = notice.or(view.status);
        Some(view)
    }

    fn mute(&mut self, account: u64, channel: &Id, quiet: Quiet, now: Now) -> Vec<Do> {
        let Some(own) = self.accounts.account(account) else {
            return vec![];
        };
        let mute = match quiet {
            Quiet::Off => None,
            Quiet::Ever => Some(Mute::Forever),
            Quiet::For(time) => Some(Mute::Until(people::time(own, now) + time)),
        };
        let edit = Edit::Mute(Scope::Channel(channel.clone()), mute);
        self.choose_notices(account, &edit, now)
    }

    /// Changes something on this page.
    fn change<C: Command>(&mut self, account: u64, page: &Page, command: C, now: Now) -> Vec<Do> {
        self.with_settings(account, now, |settings, accounts, now| {
            settings.change(accounts, page, command, now)
        })
    }

    pub(crate) fn channels_act(&mut self, account: u64, act: &Act, now: Now) -> Vec<Do> {
        self.notice = None;
        match act {
            Act::Open(pane) => {
                // What a menu leads to takes its place.
                self.panes.cut_in(&account, is_menu);
                self.panes
                    .push(account, crate::Pane::Channels(pane.clone()));
                vec![]
            }
            Act::Do(channel, offer) => {
                self.panes.cut_in(&account, is_menu);
                self.with_people(account, now, |people, accounts, now| {
                    people.act(accounts, channel, *offer, now)
                })
            }
            Act::CopyLink(channel) => {
                self.panes.cut_in(&account, is_menu);
                if let Some(own) = self.accounts.account(account) {
                    let link = channel_link(own.kept.origin.as_str(), channel);
                    self.hints.push(Hint::Copy(link));
                }
                vec![]
            }
            Act::Mute(channel, quiet) => {
                self.panes.cut_in(&account, is_menu);
                self.mute(account, channel, *quiet, now)
            }
            Act::Kind(kind) => self.make(account, now, |new| new.kind = *kind),
            Act::In(category) => self.make(account, now, |new| new.category.clone_from(category)),
            Act::NewPrivate(private) => self.make(account, now, |new| new.private = *private),
            Act::Create => self.create_channel(account, now),
            Act::CreateCategory => {
                let Some(desk) = self.sections.people.of(account) else {
                    return vec![];
                };
                let name = desk.making.category_name.trim().to_owned();
                self.create(account, CreateCategory { name }, now)
            }
            Act::Private(channel, private) => {
                let command = SetPrivate {
                    channel: channel.clone(),
                    private: *private,
                    members: vec![],
                };
                self.change(account, &Page::Channel(channel.clone()), command, now)
            }
            Act::Archive(channel, archived) => {
                let command = ArchiveChannel {
                    channel: channel.clone(),
                    archived: *archived,
                };
                self.change(account, &Page::Channel(channel.clone()), command, now)
            }
            Act::Move(channel, category) => {
                let command = MoveChannel {
                    channel: channel.clone(),
                    category: category.clone(),
                    before: None,
                };
                self.change(account, &Page::Channel(channel.clone()), command, now)
            }
            Act::Let(channel, user, comes) => {
                let page = Page::Channel(channel.clone());
                let (channel, user) = (channel.clone(), user.clone());
                if *comes {
                    self.change(account, &page, AddChannelMember { channel, user }, now)
                } else {
                    self.change(account, &page, RemoveChannelMember { channel, user }, now)
                }
            }
            Act::MorePeople(channel) => {
                let (channel, before) = (channel.clone(), None);
                self.with_settings(account, now, |settings, accounts, now| {
                    settings.more(accounts, &ChannelMembers { channel, before }, now)
                })
            }
            Act::Block(channel, user, blocks) => {
                let page = Page::Channel(channel.clone());
                let settings = self.sections.setting.of(account);
                let known = settings.and_then(|settings| settings.overrides(&page).cloned());
                // The list as a whole goes out, so it has to be here.
                let Some(known) = known else {
                    return vec![];
                };
                self.with_people(account, now, |people, accounts, now| {
                    people.block(accounts, channel, &known, user, *blocks, now)
                })
            }
            Act::DeleteCategory(category) => {
                let page = Page::Category(category.clone());
                let category = category.clone();
                self.change(account, &page, DeleteCategory { category }, now)
            }
            Act::Grant(place, role, permission, level) => {
                self.grant(account, place, role, *permission, *level, now)
            }
            Act::SaveRights(place, role) => {
                let (page, field) = (place.page(), Field::ForRole(role.clone()));
                self.with_settings(account, now, |settings, accounts, now| {
                    settings.save_some(accounts, &page, &[field], now)
                })
            }
            Act::UndoRights(place, role) => {
                let (page, field) = (place.page(), Field::ForRole(role.clone()));
                self.with_settings(account, now, |settings, accounts, now| {
                    settings.undo(&page, &field);
                    settings.tick(accounts, now)
                })
            }
            Act::Color(role, color) => {
                let page = Page::Role(role.clone());
                self.write_setting(account, &page, Field::Color, color.clone(), now)
            }
        }
    }

    /// Puts something into a field of the settings without saving it.
    fn write_setting(
        &mut self,
        account: u64,
        page: &Page,
        field: Field,
        text: String,
        now: Now,
    ) -> Vec<Do> {
        self.with_settings(account, now, |settings, accounts, now| {
            if let Some(own) = accounts.account(account) {
                settings.write(own, page, field, text);
            }
            settings.tick(accounts, now)
        })
    }

    fn make(&mut self, account: u64, now: Now, change: impl FnOnce(&mut Making)) -> Vec<Do> {
        if let Some(desk) = self.sections.people.of_mut(account) {
            change(&mut desk.making);
            desk.remember(now);
        }
        vec![]
    }

    fn create_channel(&mut self, account: u64, now: Now) -> Vec<Do> {
        let own = self.accounts.account(account);
        let desk = self.sections.people.of(account);
        let (Some(own), Some(desk)) = (own, desk) else {
            return vec![];
        };
        let new = &desk.making;
        let mut known = own.lists.categories().iter().map(|one| &one.id);
        let topic = new.topic.trim();
        let command = CreateChannel {
            kind: new.kind,
            name: new.name.trim().to_owned(),
            topic: (!topic.is_empty()).then(|| topic.to_owned()),
            category: known.find(|&id| Some(id) == new.category.as_ref()).cloned(),
            private: new.private,
            members: vec![],
            roles: vec![],
            overrides: vec![],
        };
        self.create(account, command, now)
    }

    /// Its form outlasts the app, so the store has to have it before it leaves.
    fn create<C: Command>(&mut self, account: u64, command: C, now: Now) -> Vec<Do> {
        let own = self.accounts.account(account);
        let once = own.filter(|own| own.is_online());
        let once = once.and_then(|_| self.accounts.once(account, &command, now));
        let Some(once) = once else {
            // Nothing leaves now, and the page says why.
            return self.change(account, &Page::Channels, command, now);
        };
        let desk = self.sections.people.of_mut(account);
        let outcome = desk.map(|desk| desk.create(once));
        self.take(outcome.unwrap_or_default())
    }

    /// Sends what the store has by now.
    fn send_making(&mut self, account: u64, now: Now) -> Vec<Do> {
        let own = self.accounts.account(account);
        let Some(server) = own
            .filter(|own| own.is_online())
            .map(|own| people::time(own, now))
        else {
            return vec![];
        };
        let Some(desk) = self.sections.people.of_mut(account) else {
            return vec![];
        };
        let Some(creating) = &mut desk.creating else {
            return vec![];
        };
        if creating.stage != Stage::Ready {
            return vec![];
        }
        if creating.once.is_old(server) {
            desk.creating = None;
            desk.remember(now);
            self.tell(TOO_OLD);
            return vec![];
        }
        creating.stage = Stage::Sent;
        let (once, opens) = (creating.once.clone(), creating.opens);
        self.with_settings(account, now, |settings, accounts, now| {
            settings.run(accounts, once, opens, now)
        })
    }

    /// Whatever was made is there, so nobody has to write it again. What the server refused
    /// stays in the fields.
    pub(crate) fn follow_making(&mut self, now: Now) -> Vec<Do> {
        let mut out = vec![];
        for account in self.sections.people.accounts() {
            out.extend(self.send_making(account, now));
            let Some(own) = self.sections.setting.desk_mut(account) else {
                continue;
            };
            let Some(desk) = self.sections.people.of_mut(account) else {
                continue;
            };
            let settings = &own.settings;
            let is_over = |creating: &mut Creating| {
                let name = match creating.once.is::<CreateCategory>() {
                    true => CreateCategory::NAME,
                    false => CreateChannel::NAME,
                };
                creating.stage == Stage::Sent && !settings.is_doing(&Page::Channels, name)
            };
            let Some(mut made) = desk.creating.take_if(is_over) else {
                continue;
            };
            let is_made = std::mem::take(&mut own.made);
            // It can also be over because this person may not make any more, or because nobody
            // answers.
            if !is_made && !settings.has_refused(&made.once.op) {
                made.stage = Stage::Unclear;
                desk.creating = Some(made);
                continue;
            }
            desk.remember(now);
            if !is_made {
                continue;
            }
            let (before, new) = (made.making, &mut desk.making);
            let is_same = if made.once.is::<CreateCategory>() {
                let is_same = new.category_name == before.category_name;
                if is_same {
                    new.category_name.clear();
                    self.panes.cut_in(&account, |pane| {
                        matches!(pane, crate::Pane::Channels(Pane::NewCategory))
                    });
                }
                is_same
            } else {
                let category_name = std::mem::take(&mut new.category_name);
                let is_same = *new
                    == Making {
                        category_name: String::new(),
                        ..before
                    };
                if is_same {
                    *new = Making::default();
                    self.panes.cut_in(&account, is_making);
                }
                new.category_name = category_name;
                is_same
            };
            desk.remember(now);
            if !is_same {
                self.tell(NEWER);
            }
        }
        out
    }
}

/// The buttons for what isn't saved on a screen that has no field.
fn unsaved(account: u64, save: Act, undo: Act) -> Vec<Button> {
    vec![
        Button::main(action(account, save), "Save"),
        Button::other(action(account, undo), "Discard changes"),
    ]
}
