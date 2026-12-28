//! What `aulora-connections` keeps for a workspace, as the phones show it: its planned meetings.
//! The rules and most of the words are those of `aulora-client-connections`. This says what each
//! screen shows and what a tap means.

mod desks;
mod meetings;
mod plan;

use aulora_account::{Account, Accounts, Do, Now, Standing};
use aulora_api::{Id, access::Permission, meetings::Meeting};
use aulora_calls::{Calls, Service, words};
use aulora_client_connections::meeting::Door;
use aulora_connections::{Order, Step};
use aulora_conversation::Talks;
use aulora_media::{control::JoinTarget, engine::CallView};
use serde::{Deserialize, Serialize};

pub(crate) use self::desks::Desks;
pub use self::plan::{Choose, Set};
use crate::{
    Client,
    asking::Ask,
    people::{self, Wanted, time},
    sections::Outcome,
    view::{Action, Badge, Spot, View},
};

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
}

/// Where a text belongs that someone writes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Text {
    /// The title and the description of the meeting that someone plans or changes.
    Meeting,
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
    /// Opens the form for a new one, or the draft that is there.
    Plan,
    Change(Id),
    /// Offers what can be chosen for one line of the form.
    Choose(Choose),
    Set(Set),
    Save,
    Discard,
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

fn open(account: u64, pane: Pane) -> Action {
    action(account, Act::Open(pane))
}

/// What the row in a workspace does.
pub(crate) fn open_meetings(account: u64) -> Action {
    open(account, Pane::Meetings)
}

/// Whether this person can plan meetings here. The server decides it again.
fn may_plan(account: &Account) -> bool {
    let me = account.lists.me();
    me.is_some_and(|me| {
        let any = [
            Permission::Administrator,
            Permission::ScheduleCalls,
            Permission::ManageScheduledCalls,
        ];
        me.owner || any.into_iter().any(|one| me.permissions.has(one))
    })
}

impl Pane {
    /// Whether it is there again after a restart. What someone writes is kept apart from this.
    pub(crate) fn lasts(&self) -> bool {
        true
    }

    fn spot(&self, account: u64) -> Option<Spot> {
        match self {
            Self::Meetings => Some(Spot::Meetings(account)),
            Self::Past => Some(Spot::Past(account)),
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
        let seen = meetings::Seen {
            account: own,
            desk: self.sections.services.of(account)?,
            people: &self.sections.people.of(account)?.people,
            offset: &self.zone.offset,
            now: time(own, self.now),
            is_here,
        };
        let numbers = &mut self.numbers;
        let mut view = match pane {
            Pane::Meetings => seen.coming(numbers),
            Pane::Past => seen.past(numbers),
            Pane::Meeting(id) => seen.meeting(numbers, id),
            Pane::Plan => seen.plan(numbers),
            Pane::Invite => seen.invite(numbers),
            Pane::Roles => seen.roles(numbers),
        };
        view.status = notice.or(view.status);
        Some(view)
    }

    /// How many people wait at the doors of this person's meetings, for the row that leads there.
    pub(crate) fn knocks(&self, account: u64) -> Option<Badge> {
        let own = self.accounts.account(account)?;
        let desk = self.sections.services.of(account)?;
        let planned = desk.services.meetings().planned();
        let count = planned.knocks(time(own, self.now));
        let spoken = match count {
            0 => return None,
            1 => "1 person waits to be let in".to_owned(),
            many => format!("{many} people wait to be let in"),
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
            Act::Discard => {
                self.with_services(|desks, accounts| desks.discard(accounts, account, now))
            }
            Act::ReadPast { .. }
            | Act::Wait(_)
            | Act::StopWaiting(_)
            | Act::Answer { .. }
            | Act::AdmitEarly(_)
            | Act::Lock(..)
            | Act::Cancel(_)
            | Act::Copy(..) => {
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
        let is_other = desk.change(meeting, &offset);
        self.panes.push(account, crate::Pane::Services(Pane::Plan));
        if is_other {
            self.tell("This is a draft that you began before. Save or discard it first.");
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
    /// without knowing it.
    fn enter_opened(&mut self) {
        if !self.is_shown || self.accounts.enter().is_some() {
            return;
        }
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
    }

    // Behind the screens.

    /// Passes on what the outbox and the screens of every account have to say to its services.
    pub(crate) fn follow_services(&mut self, now: Now) -> Vec<Do> {
        let mut out = vec![];
        for (account, order) in std::mem::take(&mut self.orders) {
            out.extend(self.post(account, order, now));
        }
        for account in self.sections.services.accounts() {
            let Some(own) = self.accounts.account(account) else {
                continue;
            };
            if own.lists.standing() == Standing::Outside {
                // Nothing of the workspace may stay in sight.
                let goes = |pane: &crate::Pane| matches!(pane, crate::Pane::Services(_));
                self.panes.cut_in(&account, goes);
            }
            let open = self.panes.open(&account).iter();
            let open: Vec<Pane> = open
                .filter_map(|pane| match pane {
                    crate::Pane::Services(pane) => Some(pane.clone()),
                    _ => None,
                })
                .collect();
            let is_here = self.panes.here() == Some(&account) && self.is_shown;
            let is_front = is_here && matches!(self.panes.top(), Some(crate::Pane::Services(_)));
            let posted = self.rooms.talks(account).map(|talks| talks.posted());
            let (offset, desks) = (self.zone.offset, &mut self.sections.services);
            let accounts = &mut self.accounts;
            let mut outcome = desks.outbox(accounts, account, posted.unwrap_or_default(), now);
            outcome.join(desks.follow(accounts, account, (open, is_front), &offset, now));
            let names = desks
                .of(account)
                .map(desks::Desk::shown)
                .unwrap_or_default();
            out.extend(self.accounts.ask_names(account, names));
            out.extend(self.take(outcome));
        }
        self.enter_opened();
        out
    }

    /// Gives something to the outbox of an account, which keeps it until the server has answered.
    fn post(&mut self, account: u64, order: Order, now: Now) -> Vec<Do> {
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
