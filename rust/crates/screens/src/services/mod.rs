//! What `aulora-connections` keeps for a workspace, as the phones show it: its planned meetings,
//! GitHub, and the accounts at other services.
//! The rules and most of the words are those of `aulora-client-connections`. This says what each
//! screen shows and what a tap means.

mod calendar;
mod connect;
mod desks;
mod event;
mod github;
mod linked;
mod meetings;
mod plan;
mod reply;
mod seen;
mod times;

use aulora_account::{Account, Accounts, Do, Now, Standing};
use aulora_api::{
    Id,
    access::Permission,
    calendar::{Answer, Reach},
    connections::{Access, Service as Connected},
    github::Kind as Sort,
    meetings::Meeting,
};
use aulora_calls::{Calls, Service, words};
use aulora_client_connections::{
    calendar::{Asked, View as Days},
    day::{Date, local},
    meeting::Door,
    words::DRAFTED,
};
use aulora_connections::{Order, Services, Shown, Stage, Step, Subject};
use aulora_conversation::Talks;
use aulora_media::{control::JoinTarget, engine::CallView};
use serde::{Deserialize, Serialize};

pub(crate) use self::{
    calendar::{is_about, leads_to, route},
    desks::Desks,
};
pub use self::{
    event::{Line, Put},
    linked::Card,
    plan::{Choose, Set},
    reply::Reply,
};
use crate::{
    Client,
    asking::{Ask, Choice, Pick},
    chat::Hint,
    people::{self, Wanted, time},
    sections::Outcome,
    view::{Action, Badge, Spot, View},
};

const NO_BROWSER: &str = "No browser opened. Try again.";
const NO_CALLS: &str = "This phone can’t make calls right now.";
const NO_CHANCE: &str = "This phone can’t do that right now. Try again.";

/// What can be open of these.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pane {
    /// The meetings that are still to come or running.
    Meetings,
    /// Those that are over.
    Past,
    Meeting(Id),
    /// The form for a meeting. There is one at a time, and its draft says what it is about.
    Plan,
    /// Choosing who is invited to it, one by one or by their role.
    Invite,
    Roles,
    /// The accounts at other services.
    Connections,
    /// Before one of them is disconnected.
    Leave(Connected),
    /// Whether the right account came back from the browser.
    Confirm,
    /// What waits for them on GitHub.
    GitHub,
    Repositories,
    /// So many days, around this one. Without one that is today, whenever someone looks.
    Calendar(Days, Option<Date>),
    /// An event by one of its days and its [`Key::mark`](aulora_client_connections::calendar::Key).
    /// That says nothing about what it is.
    Event(Date, String),
    /// The form for one. There is one at a time, as for meetings.
    EventForm,
    /// Which calendars are shown, and when to remind of what is in them.
    Calendars,
    /// The answer to an invitation. It is short, so nothing of it is kept.
    #[serde(skip)]
    Reply,
    // The others name repositories and files. That may not be in a file which isn't sealed.
    #[serde(skip)]
    Repository(Shown),
    #[serde(skip)]
    Thread(Subject),
    #[serde(skip)]
    Files(Subject),
    /// The changed lines of one file, by its path, and whether all of them.
    #[serde(skip)]
    File(Subject, String, bool),
    #[serde(skip)]
    Comment(Subject),
}

/// Where a text belongs that someone writes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Text {
    /// The title and the description of the meeting that someone plans or changes.
    Meeting,
    /// A comment on GitHub, by the name of its draft.
    Comment(String),
    /// The title, the place and the description of an event.
    Event,
    /// The note to an answer.
    Reply,
}

/// What a tap means. Whatever can't be undone comes from an [`Ask`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Open(Pane),
    /// Reads those that are over, or older ones than there are.
    ReadPast {
        older: bool,
    },
    /// Goes into the call of a meeting. Asks first if that ends another call.
    Join(Id),
    /// The same after a yes.
    Enter(Id),
    /// Waits until it opens, or asks the hosts to be let in.
    Wait(Id),
    StopWaiting(Id),
    /// Lets someone in who is at the door, or turns them away.
    Answer {
        meeting: Id,
        user: Id,
        welcome: bool,
    },
    AdmitEarly(Id),
    /// Whether nobody new gets in without asking.
    Lock(Id, bool),
    Cancel(Id),
    /// Puts a meeting into their own calendar, or takes it out.
    Copy(Id, bool),
    /// Makes the first note of a meeting, and opens it.
    MakeNote(Id),
    /// Opens the form for a new one, or the draft that is there.
    Plan,
    Change(Id),
    /// Offers what can be chosen for one line of the form.
    Choose(Choose),
    Set(Set),
    Save,
    Discard,
    /// Goes to the browser.
    Connect(Connected, Access),
    /// Yes, this is the right account.
    Agree,
    /// It isn't, or they don't go on with the browser.
    GiveUpVisit,
    Disconnect(Connected),
    /// Reads what is on top once more.
    Refresh,
    MoreOwners,
    /// By the ID of who has them.
    MoreRepositories(u64),
    /// Shows this instead of what is on top.
    Show(Shown),
    MoreItems(Shown),
    MoreTalk(Subject),
    MoreFiles(Subject),
    /// Shows all lines of a file.
    Whole(Pane),
    SendComment(Subject),
    /// The same with the GitHub account of this name, although it was begun with another one.
    CommentAs(Subject, String),
    /// Something that GitHub or Google refused, by its ID.
    TryAgain(Id),
    /// A refused comment, with the GitHub account of this name.
    SendAs(Id, String),
    GiveUp(Id),
    /// Puts this into the clipboard.
    CopyText(String),
    /// Shows other days in place of those on top.
    Look(Days, Option<Date>),
    /// Offers a day to go to, or all of those in a month.
    Seek(Option<Date>),
    /// Opens the form for a new event, on this day if there is one, or the draft that is there.
    NewEvent(Option<Date>),
    /// These name an event as [`Pane::Event`] does.
    ChangeEvent(Date, String),
    /// The one that was in the question, and whether Google tells the guests.
    DeleteEvent(Date, String, Asked, Reach, bool),
    /// Begins an answer to the invitation of this event.
    Answers(Date, String, Answer),
    /// Changes something in it.
    Reply(Reply),
    SendReply,
    DropReply,
    /// Goes on without this draft, which the phone can't read.
    StartWithout(String),
    /// Opens the form for a meeting at the time of this event.
    MeetAt(Date, String),
    /// Offers what can be chosen for one line of the form for an event.
    Offer(Line),
    Put(Put),
    SaveEvent,
    DiscardEvent,
    /// Whether the events of a calendar are shown.
    SelectCalendar(Id, bool),
    /// How many minutes before an event the phone says so. Nothing never does.
    Remind(Option<u16>),
    /// Opens a page in the browser.
    Browse(String),
    /// One of those in a text.
    Links(Vec<String>),
    /// Opens what a link in a message leads to, in the app if it can.
    Follow(String),
    /// They have read what others will see of a link in their message, and agree.
    ShowLink,
}

/// Where the phone is, for days and clock times.
#[derive(Clone, Debug)]
pub(crate) struct Zone {
    /// Such as `Europe/Berlin`.
    pub name: String,
    /// How many milliseconds its clocks are ahead of UTC at a moment.
    pub offset: fn(i64) -> i64,
}

impl Default for Zone {
    fn default() -> Self {
        Self {
            name: "Etc/UTC".to_owned(),
            offset: |_| 0,
        }
    }
}

pub(crate) fn action(account: u64, act: Act) -> Action {
    Action::Services(account, act)
}

/// Everybody sees who has written a comment, so nobody becomes that by itself.
fn send_as(name: &str, then: Action) -> Ask {
    Ask {
        title: format!("Send it as {name}?"),
        text: "You wrote this with another GitHub account.".into(),
        word: format!("Send as {name}"),
        is_danger: false,
        then,
    }
}

fn open(account: u64, pane: Pane) -> Action {
    action(account, Act::Open(pane))
}

/// What the row in a workspace does.
pub(crate) fn open_meetings(account: u64) -> Action {
    open(account, Pane::Meetings)
}

pub(crate) fn open_github(account: u64) -> Action {
    open(account, Pane::GitHub)
}

pub(crate) fn open_calendar(account: u64) -> Action {
    open(account, Pane::Calendar(Days::Agenda, None))
}

pub(crate) fn open_connections(account: u64) -> Action {
    open(account, Pane::Connections)
}

/// Whether this person can plan meetings here. The server decides it again.
fn may_plan(account: &Account) -> bool {
    let any = [Permission::ScheduleCalls, Permission::ManageScheduledCalls];
    may(account, &any)
}

/// The same for notes.
fn may_make_notes(account: &Account) -> bool {
    may(account, &[Permission::CreateNotes])
}

/// Whether this person has one of these rights, or all there are.
fn may(account: &Account, any: &[Permission]) -> bool {
    let me = account.lists.me();
    me.is_some_and(|me| {
        let has = |one| me.permissions.has(one);
        me.owner || has(Permission::Administrator) || any.iter().copied().any(has)
    })
}

impl Pane {
    /// Whether it is there again after a restart. What someone writes is kept apart from this.
    pub(crate) fn lasts(&self) -> bool {
        match self {
            Self::Meetings
            | Self::Past
            | Self::Meeting(_)
            | Self::Plan
            | Self::Invite
            | Self::Roles
            | Self::Connections
            | Self::GitHub
            | Self::Repositories
            | Self::Calendar(..)
            | Self::Event(..)
            | Self::EventForm
            | Self::Calendars => true,
            Self::Leave(_)
            | Self::Confirm
            | Self::Reply
            | Self::Repository(_)
            | Self::Thread(_)
            | Self::Files(_)
            | Self::File(..)
            | Self::Comment(_) => false,
        }
    }

    /// Whether it is about the person's own accounts, which they keep when they leave a
    /// workspace. They can still take back what they gave.
    fn is_own(&self) -> bool {
        matches!(self, Self::Connections | Self::Leave(_) | Self::Confirm)
    }

    fn spot(&self, account: u64) -> Option<Spot> {
        match self {
            Self::Meetings => Some(Spot::Meetings(account)),
            Self::Past => Some(Spot::Past(account)),
            Self::GitHub => Some(Spot::GitHub(account)),
            Self::Repositories => Some(Spot::Repositories(account)),
            Self::Calendar(..) => Some(Spot::Calendar(account)),
            _ => None,
        }
    }

    /// The list of people whose search stands above this screen.
    pub(crate) fn list(&self) -> Option<aulora_people::Of> {
        match self {
            Self::Invite => Some(aulora_people::Of::Choice),
            _ => None,
        }
    }
}

impl Client {
    /// Which time zone the phone is in, by its name such as `Europe/Berlin`, and how many
    /// milliseconds its clocks are ahead of UTC at a moment. Say it at the start, and whenever
    /// the app comes to the front.
    pub fn use_zone(&mut self, name: String, offset: fn(i64) -> i64) {
        self.zone = Zone { name, offset };
    }

    /// Lets the services of an account decide something, and passes on what they want.
    fn with_services(&mut self, act: impl FnOnce(&mut Desks, &mut Accounts) -> Outcome) -> Vec<Do> {
        let outcome = act(&mut self.sections.services, &mut self.accounts);
        self.take(outcome)
    }

    pub(crate) fn services_view(
        &mut self,
        account: u64,
        pane: &Pane,
        notice: Option<String>,
    ) -> Option<View> {
        let is_here = matches!(pane, Pane::Meeting(id) if self.is_in_meeting(account, id));
        let own = self.accounts.account(account)?;
        let call = match pane {
            Pane::Meeting(id) => {
                let desk = self.sections.services.of(account);
                let one = desk.and_then(|desk| desk.services.meetings().get(id));
                let calls = self.calling.calls.as_ref();
                let calls = calls.and_then(|calls| calls.of(account));
                let own = one.and_then(|one| one.call.as_ref());
                own.zip(calls).and_then(|(own, calls)| calls.find(own))
            }
            _ => None,
        };
        let seen = seen::Seen {
            account: own,
            desk: self.sections.services.of(account)?,
            people: &self.sections.people.of(account)?.people,
            offset: &self.zone.offset,
            now: time(own, self.now),
            is_here,
            call,
            allowed: self.notices_allowed(),
            is_iphone: self.is_iphone,
        };
        let numbers = &mut self.numbers;
        let mut view = match pane {
            Pane::Meetings => seen.coming(numbers),
            Pane::Past => seen.past(numbers),
            Pane::Meeting(id) => seen.meeting(numbers, id),
            Pane::Plan => seen.plan(numbers),
            Pane::Invite => seen.invite(numbers),
            Pane::Roles => seen.roles(numbers),
            Pane::Connections => seen.connections(numbers),
            Pane::Leave(service) => seen.leaving(*service),
            Pane::Confirm => seen.confirming(),
            Pane::GitHub => seen.github(numbers),
            Pane::Repositories => seen.repositories(numbers),
            Pane::Repository(shown) => seen.items(numbers, shown),
            Pane::Thread(subject) => seen.thread(numbers, subject),
            Pane::Files(subject) => seen.files(numbers, subject),
            Pane::File(subject, path, whole) => seen.file(numbers, subject, path, *whole),
            Pane::Comment(subject) => seen.comment(subject),
            Pane::Calendar(days, on) => seen.calendar(numbers, *days, *on),
            Pane::Event(day, mark) => seen.event(numbers, *day, mark),
            Pane::EventForm => seen.event_form(numbers),
            Pane::Reply => seen.reply(numbers),
            Pane::Calendars => seen.calendars(numbers),
        };
        view.status = notice.or(view.status);
        Some(view)
    }

    /// What waits behind a row at the top of a workspace, if it leads to one of these.
    pub(crate) fn waits_behind(&self, account: u64, tap: &Action) -> Option<Badge> {
        let Action::Services(_, Act::Open(pane)) = tap else {
            return None;
        };
        let own = self.accounts.account(account)?;
        let services = &self.sections.services.of(account)?.services;
        let (count, one, many) = match pane {
            Pane::Meetings => {
                let count = services.meetings().planned().knocks(time(own, self.now));
                (
                    count,
                    "person waits to be let in",
                    "people wait to be let in",
                )
            }
            Pane::GitHub => {
                let count = github::waiting(services.github());
                (count, "thing waits for you", "things wait for you")
            }
            _ => return None,
        };
        let spoken = match count {
            0 => return None,
            1 => format!("1 {one}"),
            _ => format!("{count} {many}"),
        };
        Some(Badge {
            count: Some(count.to_string()),
            spoken,
        })
    }

    pub(crate) fn services_act(&mut self, account: u64, act: &Act, now: Now) -> Vec<Do> {
        self.notice = None;
        self.now = now;
        match act {
            Act::Open(pane) => {
                // Such a list begins at the top each time that someone opens it.
                if let Some(spot) = pane.spot(account) {
                    self.spots.remove(&spot);
                }
                self.panes
                    .push(account, crate::Pane::Services(pane.clone()));
                vec![]
            }
            Act::Join(meeting) => {
                if self.is_in_call() && !self.is_in_meeting(account, meeting) {
                    let ask = Ask {
                        title: "Leave the other call?".into(),
                        text: words::SWITCH.into(),
                        word: "Join the meeting".into(),
                        is_danger: false,
                        then: action(account, Act::Enter(meeting.clone())),
                    };
                    self.panes.push(account, crate::Pane::Ask(Box::new(ask)));
                } else {
                    self.join_meeting(account, meeting);
                }
                vec![]
            }
            Act::Enter(meeting) => {
                self.join_meeting(account, meeting);
                vec![]
            }
            Act::Plan => {
                self.panes.push(account, crate::Pane::Services(Pane::Plan));
                vec![]
            }
            Act::Change(meeting) => self.change_meeting(account, meeting),
            Act::MakeNote(meeting) => self
                .with_services(|desks, accounts| desks.make_note(accounts, account, meeting, now)),
            Act::Choose(choose) => {
                self.choose_for_plan(account, choose);
                vec![]
            }
            Act::Set(set) => {
                if let Some(desk) = self.sections.services.of_mut(account) {
                    desk.set(set, now);
                }
                vec![]
            }
            Act::Save => {
                let offset = self.zone.offset;
                self.with_services(|desks, accounts| desks.save(accounts, account, &offset, now))
            }
            Act::Browse(address) => {
                self.open_address(address);
                vec![]
            }
            Act::CopyText(text) => {
                self.hints.push(Hint::Copy(text.clone()));
                vec![]
            }
            Act::Links(links) => {
                self.open_link(account, links);
                vec![]
            }
            Act::Follow(url) => {
                self.follow_link(account, url);
                vec![]
            }
            Act::ShowLink => self.answer_offer(account, true, now),
            // The one that is on top looks different, and what is below stays.
            Act::Show(shown) => {
                self.replace(account, Pane::Repository(shown.clone()));
                vec![]
            }
            Act::Whole(pane) => {
                self.replace(account, pane.clone());
                vec![]
            }
            Act::Refresh => {
                let top = match self.panes.top() {
                    Some(crate::Pane::Services(pane)) => pane.clone(),
                    _ => return vec![],
                };
                self.with_services(|desks, accounts| desks.refresh(accounts, account, &top, now))
            }
            Act::Disconnect(service) => {
                let goes =
                    |pane: &crate::Pane| matches!(pane, crate::Pane::Services(Pane::Leave(_)));
                self.panes.cut_in(&account, goes);
                let service = *service;
                self.with_services(|desks, accounts| {
                    desks.disconnect(accounts, account, service, now)
                })
            }
            Act::SendComment(subject) => {
                let desk = self.sections.services.of(account);
                let other = desk.and_then(|desk| desk.services.other_commenter(subject));
                if let Some(name) = other.map(str::to_owned) {
                    let then = action(account, Act::CommentAs(subject.clone(), name.clone()));
                    let ask = send_as(&name, then);
                    self.panes.push(account, crate::Pane::Ask(Box::new(ask)));
                    return vec![];
                }
                let of = (subject, None);
                self.with_services(|desks, accounts| desks.comment(accounts, account, of, now))
            }
            Act::CommentAs(subject, name) => {
                let of = (subject, Some(name.as_str()));
                self.with_services(|desks, accounts| desks.comment(accounts, account, of, now))
            }
            Act::Discard => {
                self.with_services(|desks, accounts| desks.discard(accounts, account, now))
            }
            Act::Look(days, on) => {
                self.spots.remove(&Spot::Calendar(account));
                self.replace(account, Pane::Calendar(*days, *on));
                vec![]
            }
            Act::Seek(month) => {
                self.seek_day(account, *month);
                vec![]
            }
            Act::NewEvent(day) => {
                if let Some(desk) = self.sections.services.of_mut(account) {
                    desk.new_event(*day);
                }
                let form = crate::Pane::Services(Pane::EventForm);
                self.panes.push(account, form);
                vec![]
            }
            Act::ChangeEvent(day, mark) => {
                self.change_event(account, *day, mark);
                vec![]
            }
            Act::MeetAt(day, mark) => {
                self.meet_at(account, *day, mark);
                vec![]
            }
            Act::Offer(line) => {
                self.choose_for_event(account, line);
                vec![]
            }
            Act::Put(put) => {
                if let Some(desk) = self.sections.services.of_mut(account) {
                    desk.put(put, now);
                }
                vec![]
            }
            Act::DeleteEvent(day, mark, asked, reach, tells) => {
                let (today, offset) = (self.today(account), self.zone.offset);
                self.with_services(|desks, accounts| {
                    let found = desks.of(account);
                    let found = found.and_then(|desk| desk.entry(*day, mark, today?, &offset));
                    let event = found.and_then(|one| one.event);
                    desks.delete_event(accounts, account, event, (asked, *reach, *tells), now)
                })
            }
            Act::Answers(day, mark, answer) => {
                self.begin_reply(account, *day, mark, *answer);
                vec![]
            }
            Act::Reply(reply) => {
                if let Some(desk) = self.sections.services.of_mut(account) {
                    desk.reply_with(*reply);
                }
                vec![]
            }
            Act::SendReply => {
                self.with_services(|desks, accounts| desks.send_reply(accounts, account, now))
            }
            Act::DropReply => {
                self.with_services(|desks, accounts| desks.drop_reply(accounts, account, now))
            }
            Act::SaveEvent => {
                let offset = self.zone.offset;
                self.with_services(|desks, accounts| {
                    desks.save_event(accounts, account, &offset, now)
                })
            }
            Act::DiscardEvent => {
                self.with_services(|desks, accounts| desks.discard_event(accounts, account, now))
            }
            Act::ReadPast { .. }
            | Act::Wait(_)
            | Act::StopWaiting(_)
            | Act::Answer { .. }
            | Act::AdmitEarly(_)
            | Act::Lock(..)
            | Act::Cancel(_)
            | Act::Copy(..)
            | Act::Connect(..)
            | Act::Agree
            | Act::GiveUpVisit
            | Act::MoreOwners
            | Act::MoreRepositories(_)
            | Act::MoreItems(_)
            | Act::MoreTalk(_)
            | Act::MoreFiles(_)
            | Act::TryAgain(_)
            | Act::SendAs(..)
            | Act::GiveUp(_)
            | Act::SelectCalendar(..)
            | Act::StartWithout(_)
            | Act::Remind(_) => {
                let act = act.clone();
                let zone = self.zone.name.clone();
                self.with_services(|desks, accounts| {
                    desks.call(
                        accounts,
                        account,
                        now,
                        |services, accounts, now| match act {
                            Act::ReadPast { older } => services.open_past(accounts, older, now),
                            Act::Wait(id) => services.wait_for(accounts, &id, now),
                            Act::StopWaiting(id) => services.stop_waiting(accounts, &id, now),
                            Act::Answer {
                                meeting,
                                user,
                                welcome,
                            } => services.answer_door(accounts, meeting, user, welcome, now),
                            Act::AdmitEarly(id) => services.admit_early(accounts, id, now),
                            Act::Lock(id, locked) => {
                                services.lock_meeting(accounts, id, locked, now)
                            }
                            Act::Cancel(id) => services.cancel_meeting(accounts, id, now),
                            Act::Copy(id, on) => {
                                services.copy_meeting(accounts, id, on.then_some(zone), now)
                            }
                            Act::Connect(service, access) => {
                                services.connect(accounts, service, access, now)
                            }
                            Act::Agree => services.agree(accounts, now),
                            Act::GiveUpVisit => services.cancel(accounts, now),
                            Act::MoreOwners => services.more_owners(accounts, now),
                            Act::MoreRepositories(owner) => {
                                services.more_repositories(accounts, owner, now)
                            }
                            Act::MoreItems(shown) => services.more_items(accounts, &shown, now),
                            Act::MoreTalk(subject) => services.more_talk(accounts, &subject, now),
                            Act::MoreFiles(subject) => services.more_files(accounts, &subject, now),
                            Act::TryAgain(op) => services.try_again(accounts, &op, now),
                            Act::SendAs(op, name) => services.send_as(accounts, &op, &name, now),
                            Act::GiveUp(op) => services.give_up(accounts, &op, now),
                            Act::SelectCalendar(id, on) => {
                                services.select_calendar(accounts, id, on, now)
                            }
                            Act::Remind(minutes) => services.set_reminder(accounts, minutes, now),
                            Act::StartWithout(draft) => {
                                services.start_without_draft(accounts, &draft, now)
                            }
                            // The others are above.
                            _ => Step::default(),
                        },
                    )
                })
            }
        }
    }

    /// Opens the form with what this meeting has now, or the draft that is there already:
    /// another one must not take its place.
    fn change_meeting(&mut self, account: u64, meeting: &Id) -> Vec<Do> {
        let offset = self.zone.offset;
        let Some(desk) = self.sections.services.of_mut(account) else {
            return vec![];
        };
        let Some(is_other) = desk.change(meeting, &offset) else {
            let words = desk.no_chance(plan::DRAFT);
            self.tell(words);
            return vec![];
        };
        self.panes.push(account, crate::Pane::Services(Pane::Plan));
        if is_other {
            self.tell(DRAFTED);
        }
        vec![]
    }

    fn choose_for_plan(&mut self, account: u64, choose: &Choose) {
        let Some(own) = self.accounts.account(account) else {
            return;
        };
        let desk = self.sections.services.of(account);
        let Some(plan) = desk.and_then(|desk| desk.plan.as_ref()) else {
            return;
        };
        let today = time(own, self.now);
        let pick = plan.offer(own, choose, today, &self.zone.offset);
        self.panes.push(account, crate::Pane::Pick(Box::new(pick)));
    }

    // The calendar.

    /// The day that it is for this account's server, where the phone is.
    fn today(&self, account: u64) -> Option<Date> {
        let own = self.accounts.account(account)?;
        Some(local(time(own, self.now), &self.zone.offset).0)
    }

    fn seek_day(&mut self, account: u64, month: Option<Date>) {
        let Some(crate::Pane::Services(Pane::Calendar(days, on))) = self.panes.top() else {
            return;
        };
        let Some(today) = self.today(account) else {
            return;
        };
        let pick = calendar::seek(account, (*days, *on), today, month);
        self.panes.push(account, crate::Pane::Pick(Box::new(pick)));
    }

    fn choose_for_event(&mut self, account: u64, line: &Line) {
        let (desk, today) = (self.sections.services.of(account), self.today(account));
        let (Some(desk), Some(today)) = (desk, today) else {
            return;
        };
        let Some(event) = &desk.event else { return };
        let calendars = calendar::calendars(&desk.services);
        let pick = event.offer(account, line, calendars, today);
        self.panes.push(account, crate::Pane::Pick(Box::new(pick)));
    }

    /// As with a meeting: a draft that is there already stays.
    fn change_event(&mut self, account: u64, day: Date, mark: &str) {
        let Some(today) = self.today(account) else {
            return;
        };
        let zone = &self.zone;
        let desk = self.sections.services.of_mut(account);
        let Some(desk) = desk else { return };
        let Some(is_other) = desk.change_event((day, mark), today, zone) else {
            let words = desk.no_chance(event::DRAFT);
            return self.tell(words);
        };
        let form = crate::Pane::Services(Pane::EventForm);
        self.panes.push(account, form);
        if is_other {
            self.tell(DRAFTED);
        }
    }

    /// Opens the answer to an invitation, with this one chosen.
    fn begin_reply(&mut self, account: u64, day: Date, mark: &str, answer: Answer) {
        let Some(today) = self.today(account) else {
            return;
        };
        let offset = self.zone.offset;
        let desk = self.sections.services.of_mut(account);
        let is_there =
            desk.is_some_and(|desk| desk.begin_reply((day, mark), answer, today, &offset));
        if !is_there {
            return self.tell(NO_CHANCE);
        }
        self.panes.push(account, crate::Pane::Services(Pane::Reply));
    }

    /// Opens the form for a meeting with the title and the time of an event.
    fn meet_at(&mut self, account: u64, day: Date, mark: &str) {
        let Some(today) = self.today(account) else {
            return;
        };
        let offset = self.zone.offset;
        let desk = self.sections.services.of_mut(account);
        let Some(desk) = desk else { return };
        let Some(is_other) = desk.meet_at((day, mark), today, &offset) else {
            let words = desk.no_chance(plan::DRAFT);
            return self.tell(words);
        };
        self.panes.push(account, crate::Pane::Services(Pane::Plan));
        if is_other {
            self.tell(DRAFTED);
        }
    }

    /// Shows this in place of the screen on top.
    fn replace(&mut self, account: u64, pane: Pane) {
        self.panes.back_in(&account);
        self.panes.push(account, crate::Pane::Services(pane));
    }

    /// Opens the only one, or asks which.
    fn open_link(&mut self, account: u64, links: &[String]) {
        if let [only] = links {
            self.open_address(only);
            return;
        }
        let options = links.iter().map(|link| {
            let open = action(account, Act::Browse(link.clone()));
            Choice::new(link.clone(), false, open)
        });
        let pick = Pick {
            title: "Open a link".into(),
            text: None,
            options: options.collect(),
        };
        self.panes.push(account, crate::Pane::Pick(Box::new(pick)));
    }

    // Accounts at other services.

    /// Opens the question whose account it is as soon as the browser has come back, and closes
    /// it with the answer. Whoever goes back from it would rather not.
    fn follow_visit(&mut self, account: u64, now: Now) -> Vec<Do> {
        let confirm = crate::Pane::Services(Pane::Confirm);
        let is_shown = self.panes.open(&account).contains(&confirm);
        let Some(desk) = self.sections.services.of_mut(account) else {
            return vec![];
        };
        let asks = matches!(desk.services.links().stage(), Stage::Asks(_));
        let had_asked = std::mem::replace(&mut desk.asks, asks);
        match (asks, had_asked, is_shown) {
            (true, false, _) => {
                self.panes.push(account, confirm);
            }
            (true, true, false) => {
                desk.asks = false;
                return self.give_up_visit(account, now);
            }
            (false, _, true) => {
                self.panes.cut_in(&account, |pane| *pane == confirm);
            }
            _ => {}
        }
        vec![]
    }

    /// Whoever goes back from the question what others may see of a link says no.
    fn follow_offer(&mut self, account: u64, now: Now) -> Vec<Do> {
        let yes = action(account, Act::ShowLink);
        let mut open = self.panes.open(&account).iter();
        let is_shown = open.any(|pane| matches!(pane, crate::Pane::Ask(ask) if ask.then == yes));
        let desk = self.sections.services.of(account);
        if is_shown || !desk.is_some_and(|desk| desk.offers) {
            return vec![];
        }
        self.answer_offer(account, false, now)
    }

    fn answer_offer(&mut self, account: u64, yes: bool, now: Now) -> Vec<Do> {
        if let Some(desk) = self.sections.services.of_mut(account) {
            desk.offers = false;
        }
        self.with_services(|desks, accounts| {
            desks.call(accounts, account, now, |services, accounts, now| {
                services.answer_offer(accounts, yes, now)
            })
        })
    }

    fn give_up_visit(&mut self, account: u64, now: Now) -> Vec<Do> {
        self.with_services(|desks, accounts| desks.call(accounts, account, now, Services::cancel))
    }

    /// Nobody waits for the browser any more: someone closed its page, or none opened.
    pub(crate) fn leave_visits(&mut self, has_none: bool, now: Now) -> Vec<Do> {
        let mut out = vec![];
        for account in self.sections.services.accounts() {
            let desk = self.sections.services.of(account);
            let is_away =
                desk.is_some_and(|desk| matches!(desk.services.links().stage(), Stage::Away(_)));
            if !is_away {
                continue;
            }
            out.extend(self.give_up_visit(account, now));
            if has_none {
                self.tell(NO_BROWSER);
            }
        }
        out
    }

    /// Goes to a pull request or an issue that a notice is about. Without a connected account,
    /// GitHub itself has it.
    pub(crate) fn open_review(&mut self, account: u64, repository: &str, number: u64) {
        let services = self.sections.services.of(account);
        let services = services.map(|desk| &desk.services);
        let is_connected = |own: &&Services| own.links().active(Connected::Github).is_some();
        let Some(services) = services.filter(is_connected) else {
            // GitHub leads from here to an issue too.
            let page = format!("https://github.com/{repository}/pull/{number}");
            self.open_address(&page);
            return;
        };
        let queue = services.github().queue().get();
        let mut waiting = queue.iter().flat_map(|queue| &queue.items);
        let found = waiting.find(|one| {
            one.item.number == number && one.item.repository.eq_ignore_ascii_case(repository)
        });
        let subject = Subject {
            repository: repository.to_owned(),
            kind: found.map_or(Sort::Pull, |one| one.item.kind),
            number,
        };
        self.panes
            .push(account, crate::Pane::Services(Pane::Thread(subject)));
    }

    // Getting in.

    /// The meeting that this call belongs to, or that someone is on their way into.
    pub(crate) fn meeting_in(&self, account: u64, view: &CallView) -> Option<&Meeting> {
        let meetings = self.sections.services.of(account)?.services.meetings();
        let joined = self.calling.meeting.as_ref();
        let joined = joined.filter(|(number, _)| *number == account);
        let joined = joined.and_then(|(_, id)| meetings.get(id));
        let Some(call) = &view.call else {
            return joined;
        };
        let mut all = meetings.planned().all().iter();
        let own = all.find(|one| {
            let known = one.call.as_ref().map(Id::as_str);
            known == Some(call.id.0.as_str())
        });
        // Whoever comes first is in its call before the server has said that it has one.
        own.or_else(|| {
            let channel = call.channel.as_ref().map(|one| one.0.as_str());
            joined.filter(|one| {
                let is_there = one.channel.as_ref().map(Id::as_str) == channel;
                is_there && one.call.is_none() && view.refusal.is_none()
            })
        })
    }

    /// Whether someone is in the call of this meeting.
    fn is_in_meeting(&self, account: u64, meeting: &Id) -> bool {
        let view = self.calling.calls.as_ref().and_then(Calls::view);
        let view = view.filter(|(number, _)| *number == account && self.is_in_call());
        view.is_some_and(|(_, view)| {
            let own = self.meeting_in(account, &view);
            own.is_some_and(|own| own.id == *meeting)
        })
    }

    fn join_meeting(&mut self, account: u64, meeting: &Id) {
        if self.is_in_meeting(account, meeting) {
            self.panes.push(account, crate::Pane::Call(account));
            return;
        }
        let desk = self.sections.services.of(account);
        let found = desk.and_then(|desk| desk.services.meetings().get(meeting));
        let Some(call) = found.map(|one| one.call.clone()) else {
            return;
        };
        match self.call_service(account) {
            None => return self.tell(NO_CALLS),
            Some(Service::Off(off)) => return self.tell(off.sentence()),
            Some(_) => {}
        }
        let target = JoinTarget::Meeting {
            meeting: meeting.as_str().into(),
            call: call.map(|call| call.as_str().into()),
            claim: None,
        };
        self.enter_call(account, target);
    }

    /// Goes in for whoever waited at a door that is open now. Only while they look at the phone:
    /// a system gives nobody the microphone behind another app, and nobody should be in a meeting
    /// without knowing it. False if nothing has happened.
    pub(crate) fn enter_opened(&mut self) -> bool {
        if !self.is_shown || self.accounts.enter().is_some() {
            return false;
        }
        let mut has_acted = false;
        for (account, meeting) in std::mem::take(&mut self.entering) {
            let Some(own) = self.accounts.account(account) else {
                continue;
            };
            let desk = self.sections.services.of(account);
            let meetings = desk.map(|desk| desk.services.meetings());
            // Whoever comes back to the app has no connection at first, and what this phone
            // knows can be old.
            if meetings.is_some_and(|meetings| !meetings.is_live()) {
                self.entering.push((account, meeting));
                continue;
            }
            has_acted = true;
            let planned = meetings.map(|meetings| meetings.planned());
            let now = time(own, self.now);
            let door = planned.and_then(|planned| planned.door(&meeting, now));
            // It can have closed again while the app was away.
            if door != Some(Door::Join) {
                continue;
            }
            if self.is_in_call() {
                let title = planned.and_then(|planned| planned.get(&meeting));
                let title = title.map(|one| one.title.clone()).unwrap_or_default();
                self.tell(&format!("“{title}” is open. You can join it now."));
            } else {
                self.join_meeting(account, &meeting);
            }
        }
        has_acted
    }

    // Behind the screens.

    /// Passes on what the outbox and the screens of every account have to say to its services.
    pub(crate) fn follow_services(&mut self, now: Now) -> Vec<Do> {
        let mut out = vec![];
        for (account, order) in std::mem::take(&mut self.orders) {
            out.extend(self.carry_order(account, order, now));
        }
        for account in self.sections.services.accounts() {
            let Some(own) = self.accounts.account(account) else {
                continue;
            };
            if own.lists.standing() == Standing::Outside {
                // Nothing of the workspace may stay in sight.
                let goes = |pane: &crate::Pane| matches!(pane, crate::Pane::Services(pane) if !pane.is_own());
                self.panes.cut_in(&account, goes);
                if let Some(desk) = self.sections.services.of_mut(account) {
                    desk.leave();
                }
            }
            out.extend(self.follow_visit(account, now));
            out.extend(self.follow_offer(account, now));
            let open = self.panes.open(&account).iter();
            let open: Vec<Pane> = open
                .filter_map(|pane| match pane {
                    crate::Pane::Services(pane) => Some(pane.clone()),
                    _ => None,
                })
                .collect();
            let is_here = self.panes.here() == Some(&account) && self.is_shown;
            let front = match self.panes.top() {
                Some(crate::Pane::Services(pane)) if is_here => Some(pane.clone()),
                _ => None,
            };
            let posted = self.rooms.talks(account).map(|talks| talks.posted());
            let (zone, desks) = (&self.zone, &mut self.sections.services);
            let accounts = &mut self.accounts;
            let mut outcome = desks.outbox(accounts, account, posted.unwrap_or_default(), now);
            outcome.join(desks.follow(accounts, account, (open, front), zone, now));
            let names = desks
                .of(account)
                .map(desks::Desk::shown)
                .unwrap_or_default();
            out.extend(self.accounts.ask_names(account, names));
            out.extend(self.take(outcome));
        }
        out
    }

    /// Gives something to the outbox of an account, which keeps it until the server has answered.
    fn carry_order(&mut self, account: u64, order: Order, now: Now) -> Vec<Do> {
        match order {
            Order::Post(posting) => {
                let post = |talks: &mut Talks| talks.post(posting, now);
                self.rooms.act(account, now, post)
            }
            Order::Again(op) => {
                let Some(new) = self.accounts.new_id() else {
                    self.tell(NO_CHANCE);
                    return vec![];
                };
                let accounts = &mut self.accounts;
                let retry = |talks: &mut Talks| talks.retry(accounts, op, new, now);
                self.rooms.act(account, now, retry)
            }
            Order::GiveUp(op) => {
                let accounts = &mut self.accounts;
                let discard = |talks: &mut Talks| talks.discard(accounts, op, now);
                self.rooms.act(account, now, discard)
            }
        }
    }

    /// The outbox says whether this phone has something now.
    pub(crate) fn posted(&mut self, account: u64, id: &Id, result: Result<(), String>) -> Vec<Do> {
        let now = self.now;
        self.with_services(|desks, accounts| {
            desks.call(accounts, account, now, |services, accounts, now| {
                services.written(accounts, id, result, now)
            })
        })
    }

    /// The account whose repositories are on top, with a search above them.
    pub(crate) fn finds_repositories(&self) -> Option<u64> {
        let is_top = self.panes.top() == Some(&crate::Pane::Services(Pane::Repositories));
        self.panes.here().copied().filter(|_| is_top)
    }

    /// The people on this screen, for their pictures and whether they are there.
    pub(crate) fn wanted_by_services(&self, account: u64, pane: &Pane, wanted: &mut Wanted) {
        wanted.lists.extend(pane.list());
        if let Some(desk) = self.sections.services.of(account) {
            wanted.people.extend(desk.people_on(pane));
        }
    }
}

/// Opens the profile of someone.
fn profile(account: u64, user: &Id) -> Action {
    people::action(
        account,
        people::Act::Open(people::Pane::Person(user.clone())),
    )
}
