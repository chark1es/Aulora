//! The people of a workspace on a phone: who is there, someone's profile, a private note about
//! them, starting a conversation, one's own status, an invite, and moderation. `aulora-people`
//! and `aulora-settings` keep all of it current and decide what is allowed. This says what each
//! screen shows and what a tap means.

mod beside;
mod desks;
mod inside;
mod inviting;
mod moderation;
mod status;

use aulora_account::{Account, Accounts, Do, GroupKind, Lists, Now, Standing};
use aulora_api::{
    Id,
    access::{Permission, TimeOut},
    people::{Choice, GetProfile, MAX_NOTE, Person, Section, Status},
};
use aulora_people::{Choosing, Group, Of, People, Picture, Step, name, words};
use aulora_settings::{Page, Settings};
use serde::{Deserialize, Serialize};

pub use self::beside::Ink;
pub(crate) use self::{
    desks::{Desk, Desks, SLOT, Wanted},
    inside::{Inside, members_of},
};
use crate::{
    Client, Numbers, calling, channels, drive,
    paper::Paper,
    rows::List,
    threads,
    view::{Action, Button, Face, Kind, Row, Shape, Sign, Spot, View},
};

/// What can be open of people.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pane {
    Members,
    /// Those of a private channel or a conversation.
    In(Id),
    Person(Id),
    Note(Id),
    /// Why and for how long someone is banned.
    Ban(Id),
    Bans,
    /// Choosing people for a new conversation.
    New,
    /// One's own.
    Status,
    Invite,
}

/// Where a text belongs that someone writes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Text {
    Note(Id),
    Reason(Id),
    /// The name and the topic of a channel that isn't there yet.
    NewChannel,
    NewCategory,
}

impl Text {
    fn fields(&self) -> usize {
        if *self == Self::NewChannel { 2 } else { 1 }
    }

    fn label(&self, field: usize) -> &'static str {
        match self {
            Self::Note(_) => "Private note",
            Self::Reason(_) => "Reason, optional",
            Self::NewChannel if field == 1 => "Topic, optional",
            Self::NewChannel | Self::NewCategory => "Name",
        }
    }

    fn is_long(&self, field: usize) -> bool {
        matches!(self, Self::Note(_)) || (*self == Self::NewChannel && field == 1)
    }

    /// The most characters that the server takes.
    fn most(&self, field: usize) -> usize {
        match self {
            Self::Note(_) => MAX_NOTE,
            Self::Reason(_) => channels::MAX_REASON,
            Self::NewChannel if field == 1 => channels::MAX_TOPIC,
            Self::NewChannel | Self::NewCategory => channels::MAX_NAME,
        }
    }
}

/// What a tap means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Open(Pane),
    /// Shows more of the list that is open.
    More(Of),
    /// Loads who is in this channel once more, or those that are still missing.
    Inside(Id, bool),
    /// Opens the conversation with this person.
    Talk(Id),
    /// Takes someone into the new conversation, or out of it.
    Choose(Id),
    Start,
    SaveNote(Id),
    /// Goes on over what another device wrote.
    KeepNote(Id),
    UndoNote(Id),
    /// Without a duration the timeout ends.
    TimeOut(Id, Option<i64>),
    Kick(Id),
    /// Without a duration it holds until someone lifts it.
    Ban(Id, Option<i64>),
    Unban(Id),
    MoreBans,
    Status(Choice),
    /// How long what someone says about themselves stays, in milliseconds.
    StatusFor(Option<i64>),
    Invite(inviting::For),
    /// Hands the invite to the system, for another app.
    ShareInvite,
    CopyInvite,
}

pub(crate) fn action(account: u64, act: Act) -> Action {
    Action::People(account, act)
}

fn open(account: u64, pane: Pane) -> Action {
    action(account, Act::Open(pane))
}

/// The server's time, or this phone's until that is known.
pub(crate) fn time(account: &Account, now: Now) -> i64 {
    account.server_time(now.ticks).unwrap_or(now.unix)
}

/// What stands for someone in a row.
pub(crate) fn face(account: &Account, people: &People, user: &Id, name: &str) -> Face {
    let mut face = Face::new(user, name);
    if let Picture::Uploaded(file) = people.picture(user) {
        face.picture = Some((account.number, file));
    }
    face.status = people.presence(user).map(|presence| presence.status);
    face
}

/// A list that can grow, and what it says about itself.
fn listing(title: impl Into<String>, spot: Option<Spot>, list: List<'_>) -> View {
    View {
        shape: Shape {
            title: title.into(),
            goes_back: true,
            is_list: true,
            spot,
            ..Shape::default()
        },
        status: None,
        busy: false,
        rows: list.rows,
    }
}

impl Pane {
    /// Whether it is there again after a restart. What someone writes is kept apart from this.
    pub(crate) fn lasts(&self) -> bool {
        matches!(
            self,
            Self::Members | Self::In(_) | Self::Person(_) | Self::Note(_)
        )
    }

    pub(crate) fn settings_page(&self) -> Option<Page> {
        match self {
            Self::Person(user) | Self::Ban(user) => Some(Page::Person(user.clone())),
            Self::Bans => Some(Page::Bans),
            Self::Status => Some(Page::Profile),
            Self::Invite => Some(Page::Invites),
            Self::Members | Self::In(_) | Self::Note(_) | Self::New => None,
        }
    }

    /// The list whose search stands above this screen.
    pub(crate) fn list(&self) -> Option<Of> {
        match self {
            Self::Members => Some(Of::Members),
            Self::New => Some(Of::Choice),
            _ => None,
        }
    }

    fn wants(&self, wanted: &mut Wanted) {
        wanted.lists.extend(self.list());
        match self {
            Self::Note(about) => {
                wanted.notes.insert(about.clone());
                wanted.people.insert(about.clone());
            }
            Self::Person(user) | Self::Ban(user) => {
                wanted.people.insert(user.clone());
            }
            _ => {}
        }
    }
}

/// The rows at the top of a workspace that lead here.
pub(crate) fn rows(account: &Account, numbers: &mut Numbers) -> Vec<Row> {
    if account.lists.standing() != Standing::Member || account.lists.name().is_none() {
        return vec![];
    }
    let mut list = List::new(account, numbers, "people".into());
    let number = account.number;
    list.tap(
        "members",
        "Members",
        "",
        open(number, Pane::Members),
        "Open",
    );
    list.tap(
        "new",
        "New conversation",
        "",
        open(number, Pane::New),
        "Open",
    );
    list.rows
}

/// What a conversation with one other person shows beside its name.
pub(crate) fn dress(account: &Account, people: &People, channel: &Id, now: Now, row: &mut Row) {
    let Some(own) = account.lists.channel(channel) else {
        return;
    };
    let others = own.people.iter().filter(|user| **user != account.kept.user);
    let others: Vec<&Id> = others.collect();
    let [other] = others[..] else {
        return;
    };
    if !own.kind.is_direct() {
        return;
    }
    row.face = Some(face(account, people, other, &row.title));
    let saying = people.presence(other);
    let saying = saying.and_then(|presence| words::saying(presence, time(account, now)));
    if let Some(saying) = saying.filter(|_| row.detail.is_empty()) {
        saying.clone_into(&mut row.detail);
    }
}

fn heading(lists: &Lists, group: &Group<'_>) -> (String, Option<String>) {
    let (title, color) = match group.section {
        Section::All => return ("Found".to_owned(), None),
        Section::Online => ("Here now", None),
        Section::Offline => (words::status(Status::Offline), None),
        Section::Role(id) => {
            let role = lists.roles().iter().find(|role| role.id == *id);
            role.map_or(("Role", None), |role| {
                (role.name.as_str(), role.color.clone())
            })
        }
    };
    let title = match group.count {
        Some(count) => format!("{title}, {count}"),
        None => title.to_owned(),
    };
    (title, color)
}

/// Both of them in one line, without what is empty.
fn line(parts: &[&str]) -> String {
    let parts = parts.iter().copied().filter(|part| !part.is_empty());
    parts.collect::<Vec<_>>().join(" · ")
}

/// Whether they are there is in their face, which a screen reader reads too.
fn describe(account: &Account, people: &People, person: &Person, now: i64) -> String {
    let presence = people.presence(&person.user);
    let saying = presence.and_then(|presence| words::saying(presence, now));
    let standing = words::standing(person, account.lists.roles(), now);
    line(&[saying.unwrap_or_default(), &standing])
}

/// What a list of people says about itself.
fn state(people: &People, of: Of) -> Option<String> {
    let listed = people.listed(of);
    if listed.loading {
        let words = if listed.old {
            "You’re offline, and this list isn’t here yet."
        } else {
            "Loading…"
        };
        return Some(words.to_owned());
    }
    if let Some(problem) = listed.problem {
        return Some(problem.to_owned());
    }
    if listed.old {
        return Some("You’re offline, so this list can be old.".to_owned());
    }
    let is_empty = listed.groups.is_empty() && !listed.more;
    is_empty.then(|| "Nobody has a name like this.".to_owned())
}

pub(crate) fn more(account: u64, people: &People, of: Of, list: &mut List<'_>) {
    if people.listed(of).more {
        let more = action(account, Act::More(of));
        list.tap("more", "Show more", "", more, "Show");
    }
}

/// Someone in a list, which leads to their profile.
pub(crate) fn person_row(
    account: &Account,
    people: &People,
    person: &Person,
    now: i64,
    list: &mut List<'_>,
) {
    let user = &person.user;
    let called = name(person);
    let title = if *user == account.kept.user {
        format!("{called} (you)")
    } else {
        called.to_owned()
    };
    let detail = describe(account, people, person, now);
    let to = open(account.number, Pane::Person(user.clone()));
    let row = list.tap(&format!("person {user}"), title, detail, to, "Open profile");
    row.face = Some(face(account, people, user, called));
}

fn members(
    account: &Account,
    numbers: &mut Numbers,
    desk: &Desk,
    settings: &Settings,
    now: Now,
) -> View {
    let number = account.number;
    let (people, time) = (&desk.people, time(account, now));
    let mut list = List::new(account, numbers, "members".into());
    for group in &people.listed(Of::Members).groups {
        let (title, color) = heading(&account.lists, group);
        let row = list.row(&format!("section {:?}", group.section), title, "");
        row.is_heading = true;
        row.color = color;
        for person in &group.people {
            person_row(account, people, person, time, &mut list);
        }
    }
    more(number, people, Of::Members, &mut list);
    let mut view = listing("Members", Some(Spot::Members(number)), list);
    view.shape.fields = vec![Kind::Find];
    if settings.sees(account, &Page::Invites, now).is_ok() {
        let button = Button::other(open(number, Pane::Invite), "Invite");
        view.shape.buttons.push(button);
    }
    if settings.sees(account, &Page::Bans, now).is_ok() {
        let button = Button::other(open(number, Pane::Bans), "Bans");
        view.shape.buttons.push(button);
    }
    view.status = state(people, Of::Members);
    view
}

/// People to choose from, those that are chosen already first. `chosen` says whether someone
/// is, and `act` what a tap on them means.
pub(crate) fn choice(
    account: &Account,
    people: &People,
    chosen: &[Id],
    act: impl Fn(&Id) -> Action,
    list: &mut List<'_>,
) {
    let mut add = |user: &Id, called: &str, is_chosen: bool| {
        let words = if is_chosen { "Take out" } else { "Choose" };
        let row = list.tap(&format!("person {user}"), called, "", act(user), words);
        row.check = Some(is_chosen);
        row.sign = Sign::Tick;
        row.face = Some(face(account, people, user, called));
    };
    for user in chosen {
        let known = people.person(user).map(name);
        let called = known.unwrap_or_else(|| account.lists.called(user));
        add(user, called, true);
    }
    for person in people
        .listed(Of::Choice)
        .groups
        .iter()
        .flat_map(|g| &g.people)
    {
        let is_new = !chosen.contains(&person.user);
        if is_new && Choosing::offers(person, &account.kept.user) {
            add(&person.user, name(person), false);
        }
    }
    more(account.number, people, Of::Choice, list);
}

/// What a list to choose from says about itself.
pub(crate) fn choice_state(people: &People) -> Option<String> {
    state(people, Of::Choice)
}

fn starting(account: &Account, numbers: &mut Numbers, desk: &Desk) -> View {
    let number = account.number;
    let mut list = List::new(account, numbers, "new conversation".into());
    let act = |user: &Id| action(number, Act::Choose(user.clone()));
    let chosen = desk.choosing.chosen();
    choice(account, &desk.people, chosen, act, &mut list);
    let mut view = listing("New conversation", None, list);
    view.shape.fields = vec![Kind::Find];
    let problem = desk.choosing.problem();
    if problem.is_none() {
        let button = Button::main(action(number, Act::Start), desk.choosing.label());
        view.shape.buttons.push(button);
    }
    view.busy = desk.people.is_starting();
    view.status = if view.busy {
        Some("Starting…".to_owned())
    } else {
        choice_state(&desk.people).or(problem)
    };
    view
}

fn profile(
    account: &Account,
    numbers: &mut Numbers,
    desk: &Desk,
    settings: &Settings,
    user: &Id,
    now: Now,
) -> View {
    let (number, people, time) = (account.number, &desk.people, time(account, now));
    let is_me = *user == account.kept.user;
    let seen = settings.answer(&GetProfile { user: user.clone() });
    let found = seen.value;
    // The stream is faster than the answer.
    let person = people.person(user).or(found.map(|profile| &profile.person));
    let called = person
        .map_or_else(|| account.lists.called(user), name)
        .to_owned();
    let mut list = List::new(account, numbers, format!("profile {user}"));
    let is_here = person.is_some_and(|person| person.member.is_some());
    if let Some(person) = person {
        let detail = describe(account, people, person, time);
        list.row("who", called.clone(), detail).face = Some(face(account, people, user, &called));
    }
    if let Some(profile) = found.filter(|_| is_here) {
        let bio = profile.bio.as_deref().map(str::trim).unwrap_or_default();
        if !bio.is_empty() {
            list.heading("About");
            list.row("bio", "", bio);
        }
        let presence = people.presence(user);
        // It says when they were here before that, if they have come or gone since.
        let is_same = presence.is_some_and(|now| now.version == profile.person.presence.version);
        let is_away = presence.is_some_and(|now| now.status == Status::Offline);
        if let Some(at) = profile.last_online_at.filter(|_| is_same && is_away) {
            list.row("last", "Last online", "").at = Some(at);
        }
        if let Some(member) = &profile.person.member {
            list.row("joined", "Joined", "").at = Some(member.joined_at);
        }
    }
    if is_me {
        list.tap(
            "status",
            "Status",
            "What others see",
            open(number, Pane::Status),
            "Open",
        );
    } else if is_here {
        list.tap(
            "talk",
            "Message",
            "",
            action(number, Act::Talk(user.clone())),
            "Open",
        );
    }
    if !is_me {
        let note = people.note(user);
        let detail = if note.changed {
            "Not saved yet"
        } else {
            "Only you can see it"
        };
        let to = open(number, Pane::Note(user.clone()));
        list.tap("note", "Private note", detail, to, "Open");
    }
    if let Some(member) = person.and_then(|person| person.member.as_ref()) {
        moderation::offer(account, settings, member, &called, now, &mut list);
    }
    let page = Page::Person(user.clone());
    let mut view = listing(called, None, list);
    view.busy = settings.is_busy(&page) || people.is_starting();
    let problem = settings.problem(&page).or(seen.problem);
    view.status = if view.busy {
        Some("One moment…".to_owned())
    } else if person.is_some() && !is_here {
        Some("This person isn’t in the workspace any more.".to_owned())
    } else if let Some(problem) = problem {
        Some(problem.to_owned())
    } else if found.is_none() {
        let offline = "You’re offline, so there is nothing more to see here.";
        let words = if settings.is_online() {
            "Loading…"
        } else {
            offline
        };
        Some(words.to_owned())
    } else {
        None
    };
    view
}

fn note(account: &Account, desk: &Desk, about: &Id) -> View {
    let person = desk.people.person(about).map(name);
    let called = person.unwrap_or_else(|| account.lists.called(about));
    let note = desk.people.note(about);
    let status = if note.problem.is_some() {
        note.problem
    } else if note.loading {
        let is_online = account.is_online();
        let words = if is_online {
            "Loading…"
        } else {
            "You’re offline, and this note isn’t here yet."
        };
        Some(words.to_owned())
    } else if note.damaged {
        let words = "The server can’t open the note that you had. What you save takes its place.";
        Some(words.to_owned())
    } else {
        None
    };
    View {
        shape: Shape {
            title: "Private note".to_owned(),
            text: Some(format!("About {called}. Only you can see it.")),
            goes_back: true,
            paper: Some((account.number, Paper::People(Text::Note(about.clone())))),
            ..Shape::default()
        },
        status,
        busy: false,
        rows: vec![],
    }
}

impl Client {
    /// Adds the people and what someone can do with a channel to the first screen of a workspace.
    pub(crate) fn dress(&mut self, number: u64, view: &mut View) {
        let now = self.now;
        let Some(account) = self.accounts.account(number) else {
            return;
        };
        let desk = self.sections.people.of(number);
        let settings = self.sections.setting.of(number);
        let (Some(desk), Some(settings)) = (desk, settings) else {
            return;
        };
        if account.lists.standing() != Standing::Member {
            return;
        }
        for row in &mut view.rows {
            let tap = row.tap.as_ref().map(|(tap, _)| tap);
            if let Some(badge) = tap.and_then(|tap| self.waits_behind(number, tap)) {
                row.badge = Some(badge);
            }
            let Some((Action::OpenChannel(_, channel), _)) = &row.tap else {
                continue;
            };
            let channel = channel.clone();
            row.more = Some(channels::menu_of(number, &channel));
            dress(account, &desk.people, &channel, now, row);
            // A voice channel is there for its call, and its page leads to the messages too.
            if let Some(Button { action, .. }) = self.call_button(number, &channel)
                && matches!(action, Action::Call(_, calling::Act::Look(_)))
            {
                row.tap = Some((action, "Open"));
            }
        }
        let mut own = threads::rows(account, &mut self.numbers);
        own.extend(drive::rows(account, &mut self.numbers));
        own.extend(rows(account, &mut self.numbers));
        own.extend(channels::rows(account, &mut self.numbers, settings, now));
        // Below the sections, and above the channels.
        let first = view.rows.iter().position(|row| row.is_heading);
        let at = first.unwrap_or(view.rows.len());
        view.rows.splice(at..at, own);
    }

    /// Lets the people of an account decide something, and passes on what they want.
    pub(crate) fn with_people(
        &mut self,
        account: u64,
        now: Now,
        act: impl FnOnce(&mut People, &mut Accounts, Now) -> Step,
    ) -> Vec<Do> {
        let outcome = self
            .sections
            .people
            .call(&mut self.accounts, account, now, act);
        self.take(outcome)
    }

    pub(crate) fn people_view(
        &mut self,
        account: u64,
        pane: &Pane,
        notice: Option<String>,
    ) -> Option<View> {
        let now = self.now;
        let own = self.accounts.account(account)?;
        let desk = self.sections.people.of(account)?;
        let settings = self.sections.setting.of(account)?;
        let numbers = &mut self.numbers;
        let mut view = match pane {
            Pane::Members => members(own, numbers, desk, settings, now),
            Pane::In(channel) => {
                let inside = &self.sections.inside;
                inside::view(own, numbers, &desk.people, inside, channel, now)
            }
            Pane::Person(user) => profile(own, numbers, desk, settings, user, now),
            Pane::Note(about) => note(own, desk, about),
            Pane::Ban(user) => moderation::ban(own, numbers, desk, user),
            Pane::Bans => moderation::bans(own, numbers, desk, settings, now),
            Pane::New => starting(own, numbers, desk),
            Pane::Status => status::view(own, numbers, settings, now),
            Pane::Invite => inviting::view(own, numbers, settings, now),
        };
        view.status = notice.or(view.status);
        Some(view)
    }

    /// The list whose search stands above the screen on top.
    pub(crate) fn found_people(&self) -> Option<(u64, Of)> {
        let of = match self.panes.top()? {
            crate::Pane::People(pane) => pane.list(),
            crate::Pane::Channels(pane) => pane.list(),
            crate::Pane::Services(pane) => pane.list(),
            crate::Pane::Drive(pane) => pane.list(),
            _ => None,
        };
        Some((*self.panes.here()?, of?))
    }

    pub(crate) fn people_act(&mut self, account: u64, act: &Act, now: Now) -> Vec<Do> {
        self.notice = None;
        match act {
            Act::Open(pane) => {
                match pane {
                    Pane::Members => _ = self.spots.remove(&Spot::Members(account)),
                    Pane::In(_) => _ = self.spots.remove(&Spot::Inside(account)),
                    _ => {}
                }
                if let Some(desk) = self.sections.people.of_mut(account)
                    && *pane == Pane::New
                {
                    desk.choosing = Choosing::default();
                }
                self.panes.push(account, crate::Pane::People(pane.clone()));
                vec![]
            }
            Act::More(of) => self.with_people(account, now, |people, accounts, now| {
                people.more(accounts, *of, now)
            }),
            Act::Inside(channel, more) => self.load_inside(account, channel, *more),
            Act::Talk(user) => {
                let mut who = Choosing::default();
                who.toggle(user.clone());
                self.with_people(account, now, |people, accounts, now| {
                    people.talk_to(accounts, &who, now)
                })
            }
            Act::Choose(user) => {
                if let Some(desk) = self.sections.people.of_mut(account) {
                    desk.choosing.toggle(user.clone());
                }
                vec![]
            }
            Act::Start => {
                let desk = self.sections.people.of(account);
                let who = desk.map(|desk| desk.choosing.clone()).unwrap_or_default();
                self.with_people(account, now, |people, accounts, now| {
                    people.talk_to(accounts, &who, now)
                })
            }
            Act::SaveNote(about) => self.with_people(account, now, |people, accounts, now| {
                people.save_note(accounts, about, now)
            }),
            Act::KeepNote(about) => self.with_people(account, now, |people, accounts, now| {
                people.insist_note(about);
                people.tick(accounts, now)
            }),
            Act::UndoNote(about) => self.with_people(account, now, |people, accounts, now| {
                people.undo_note(about);
                people.tick(accounts, now)
            }),
            Act::TimeOut(user, duration_ms) => {
                let command = TimeOut {
                    user: user.clone(),
                    duration_ms: *duration_ms,
                };
                self.moderate(account, Permission::Timeout, user, command, now)
            }
            Act::Kick(user) => self.kick(account, user, now),
            Act::Ban(user, duration) => self.ban(account, user, *duration, now),
            Act::Unban(user) => self.unban(account, user, now),
            Act::MoreBans => self.more_bans(account, now),
            Act::Status(choice) => self.set_status(account, *choice, now),
            Act::StatusFor(time) => self.keep_status_for(account, *time, now),
            Act::Invite(time) => self.invite(account, *time, now),
            Act::ShareInvite => self.hand_over_invite(account, true),
            Act::CopyInvite => self.hand_over_invite(account, false),
        }
    }

    /// Opens what the screens of every account need, and closes the rest.
    pub(crate) fn follow_people(&mut self, now: Now) -> Vec<Do> {
        let mut out = vec![];
        for account in self.sections.people.accounts() {
            let mut wanted = Wanted::default();
            let Some(own) = self.accounts.account(account) else {
                continue;
            };
            let is_outside = own.lists.standing() == Standing::Outside;
            if is_outside {
                // Nothing about anybody there may stay in sight.
                self.panes.cut_in(&account, |pane| {
                    matches!(pane, crate::Pane::People(_) | crate::Pane::Channels(_))
                });
            }
            let me = &own.kept.user;
            if self.panes.here() == Some(&account) && !is_outside {
                // Those beside the conversations on the first screen.
                let groups = own.lists.groups().into_iter();
                let groups = groups.filter(|group| group.kind == GroupKind::Conversations);
                let directs = groups.flat_map(|group| group.channels);
                let directs = directs.filter_map(|entry| own.lists.channel(&entry.id));
                let directs = directs.filter(|channel| channel.people.len() <= 2);
                let people = directs.flat_map(|channel| channel.people.iter());
                wanted.people = people.filter(|user| *user != me).cloned().collect();
            }
            // A conversation can stay open meanwhile. Whoever comes back to it needs its people
            // again, because they are forgotten outside: so nobody is wanted until then.
            let open = self.panes.open(&account).iter();
            for pane in open.filter(|_| !is_outside) {
                match pane {
                    crate::Pane::People(Pane::In(channel)) => {
                        let who = inside::who(own, &self.sections.inside, channel);
                        wanted.people.extend(who.into_iter().flatten().cloned());
                    }
                    crate::Pane::People(pane) => pane.wants(&mut wanted),
                    crate::Pane::Channels(pane) => wanted.lists.extend(pane.list()),
                    crate::Pane::Services(pane) => {
                        self.wanted_by_services(account, pane, &mut wanted);
                    }
                    crate::Pane::Drive(pane) => {
                        wanted.lists.extend(pane.list());
                        let file = pane.shared();
                        let desk = self.sections.drive.of(account);
                        let file = desk.zip(file).and_then(|(desk, file)| desk.known(file));
                        let people = file.into_iter().flat_map(|file| &file.people);
                        wanted.people.extend(people.map(|own| own.user.clone()));
                    }
                    crate::Pane::Room(room) => {
                        wanted.people.extend(beside::authors(&self.rooms, room));
                    }
                    crate::Pane::Pins(room) => {
                        wanted.people.extend(beside::pinners(&self.rooms, room));
                    }
                    crate::Pane::Search => {
                        let found = self.rooms.talks(account).into_iter();
                        let found = found.flat_map(|talks| &talks.search().messages);
                        wanted.people.extend(found.map(|one| one.author.clone()));
                    }
                    crate::Pane::Before(channel) => {
                        let call = self.call_in(account, channel).into_iter();
                        let seats = call.flat_map(|call| &call.participants);
                        let known = seats.filter(|row| row.guest.is_none());
                        wanted.people.extend(known.map(|row| row.user.clone()));
                    }
                    crate::Pane::Threads => {
                        let authors = self.sections.threads.authors(account);
                        wanted.people.extend(authors.cloned());
                    }
                    _ => {}
                }
            }
            let desks = &mut self.sections.people;
            let outcome = desks.follow(&mut self.accounts, account, wanted, now);
            out.extend(self.take(outcome));
        }
        out
    }
}
