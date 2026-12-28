//! The form for a meeting. Everything but its texts is chosen from lists, so that nobody has to
//! write a day or a time.

use aulora_account::Account;
use aulora_api::{
    Id,
    access::{ChannelKind, Permission},
    meetings::{CreateMeeting, UpdateMeeting},
};
use aulora_client_connections::{
    day::{DAY, Date, MINUTE, Offset, clock, local},
    meeting::Form,
    words::length,
};
use aulora_connections::Meetings;
use serde::{Deserialize, Serialize};

use super::{Act, action};
use crate::asking::{Choice, Pick};

/// Where the device keeps it.
pub(super) const DRAFT: &str = "meeting";
/// How many days stand in the first list, before the months.
const NEAR: i32 = 14;
/// How far ahead a meeting can be, in months and in days.
const MONTHS: i32 = 12;
const YEAR: i64 = 365 * DAY;
const STEP: u16 = 5;
/// In minutes.
const LENGTHS: [i64; 9] = [15, 30, 45, 60, 90, 120, 180, 240, 480];
const LEADS: [i64; 7] = [0, 5, 10, 15, 30, 60, 120];

/// What can be chosen from a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choose {
    Day,
    /// A day of the month that this one is in.
    Month(Date),
    /// The hour of the start, and then the minute.
    Start,
    Hour(u16),
    Length,
    Lead,
    Place,
}

/// Something of the form that isn't a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Set {
    Day(Date),
    /// In minutes after midnight.
    Start(u16),
    /// In minutes. Nothing leaves it open.
    Length(Option<i64>),
    Lead(i64),
    /// Nothing is a room of its own.
    Place(Option<Id>),
    InviteOnly(bool),
    /// Invites them, or takes that back.
    Person(Id),
    Role(Id),
}

/// What the store has of it.
#[derive(Serialize, Deserialize)]
struct Kept {
    form: Form,
    of: Option<Id>,
}

pub(crate) struct Plan {
    pub form: Form,
    /// The meeting that it changes.
    pub of: Option<Id>,
    /// Someone has filled something in.
    pub is_touched: bool,
    /// On its way to the server.
    pub sent: Option<Id>,
    pub problem: Option<String>,
}

pub(super) enum Command {
    New(Box<CreateMeeting>),
    Change(Box<UpdateMeeting>),
}

fn toggle(list: &mut Vec<Id>, id: &Id) {
    if list.contains(id) {
        list.retain(|own| own != id);
    } else {
        list.push(id.clone());
    }
}

/// How early people can join, in words.
pub(super) fn lead(minutes: i64) -> String {
    match minutes {
        0 => "When it starts".to_owned(),
        _ => format!("{} before", length(minutes * MINUTE)),
    }
}

pub(super) fn lasts(minutes: Option<i64>) -> String {
    minutes.map_or_else(
        || "Without a fixed end".to_owned(),
        |minutes| length(minutes * MINUTE),
    )
}

/// What this can be, with what is chosen now, also if it is none of the usual ones.
fn with_own(usual: &[i64], own: Option<i64>) -> Vec<i64> {
    let mut all = usual.to_vec();
    all.extend(own.filter(|own| !usual.contains(own)));
    all.sort_unstable();
    all
}

impl Plan {
    pub fn new(form: Form, of: Option<Id>) -> Self {
        Self {
            form,
            of,
            is_touched: false,
            sent: None,
            problem: None,
        }
    }

    /// Nothing if there is none, or if another version wrote it and this one can't read it.
    pub fn read(text: &str) -> Option<Self> {
        let Kept { form, of } = serde_json::from_str(text).ok()?;
        Some(Self {
            is_touched: true,
            ..Self::new(form, of)
        })
    }

    pub fn text(&self) -> String {
        let kept = Kept {
            form: self.form.clone(),
            of: self.of.clone(),
        };
        serde_json::to_string(&kept).unwrap_or_default()
    }

    pub fn set(&mut self, set: &Set) {
        let form = &mut self.form;
        match set {
            Set::Day(day) => form.first = *day,
            Set::Start(minutes) => form.from = *minutes,
            Set::Length(minutes) => form.minutes = *minutes,
            Set::Lead(minutes) => form.lead = *minutes,
            Set::Place(channel) => form.channel.clone_from(channel),
            Set::InviteOnly(on) => form.invite_only = *on,
            Set::Person(user) => toggle(&mut form.people, user),
            Set::Role(role) => toggle(&mut form.roles, role),
        }
    }

    /// Nothing if it changes nothing.
    pub(super) fn command(
        &self,
        meetings: &Meetings,
        now: i64,
        offset: Offset,
    ) -> Result<Option<Command>, &'static str> {
        let Some(of) = &self.of else {
            let new = self.form.create(now, offset)?;
            return Ok(Some(Command::New(Box::new(new))));
        };
        let there = meetings
            .get(of)
            .ok_or("This meeting isn’t here any more.")?;
        let change = self.form.update(there, now, offset)?;
        Ok(change.map(|change| Command::Change(Box::new(change))))
    }

    /// The list for one line of the form. `now` is the server's time.
    pub fn offer(&self, account: &Account, choose: &Choose, now: i64, offset: Offset) -> Pick {
        let number = account.number;
        let set = |set: Set| action(number, Act::Set(set));
        let then = |next: Choose| action(number, Act::Choose(next));
        let form = &self.form;
        let (today, last) = (local(now, offset).0, local(now + YEAR, offset).0);
        let day = |day: Date| {
            let is_chosen = day == form.first;
            Choice::new(day.near(today), is_chosen, set(Set::Day(day)))
        };
        let (title, options): (&str, Vec<Choice>) = match choose {
            Choose::Day => {
                let near = (0..NEAR).map(|at| today.plus(at));
                // The first month that has more than those.
                let start = today.plus(NEAR).month_start();
                let months = (0..=MONTHS).map(|at| start.plus_months(at));
                let months = months.filter(|month| *month <= last).map(|month| {
                    let is_same = form.first.month_start() == month;
                    let is_near = (0..NEAR).contains(&today.until(form.first));
                    let name = format!("{} {}", month.month_name(), month.parts().0);
                    let mut choice =
                        Choice::new(name, is_same && !is_near, then(Choose::Month(month)));
                    choice.detail = "All of its days".to_owned();
                    choice
                });
                ("Day", near.map(day).chain(months).collect())
            }
            Choose::Month(month) => {
                let (first, next) = (month.month_start(), month.month_start().plus_months(1));
                let days = (0..first.until(next)).map(|at| first.plus(at));
                let days = days.filter(|day| (today..=last).contains(day));
                ("Day", days.map(day).collect())
            }
            Choose::Start => {
                let hours = (0..24).map(|hour| {
                    let is_chosen = form.from / 60 == hour;
                    Choice::new(clock(hour * 60), is_chosen, then(Choose::Hour(hour)))
                });
                ("Starts at", hours.collect())
            }
            Choose::Hour(hour) => {
                let steps = (0..60 / STEP).map(|at| i64::from(hour * 60 + at * STEP));
                let steps: Vec<i64> = steps.collect();
                let own = Some(form.from).filter(|from| from / 60 == *hour);
                let all = with_own(&steps, own.map(i64::from)).into_iter();
                let all = all.filter_map(|minutes| u16::try_from(minutes).ok());
                let all = all.map(|minutes| {
                    let is_chosen = form.from == minutes;
                    Choice::new(clock(minutes), is_chosen, set(Set::Start(minutes)))
                });
                ("Starts at", all.collect())
            }
            Choose::Length => {
                let all = with_own(&LENGTHS, form.minutes).into_iter().map(Some);
                // A meeting that has an end can't lose it.
                let open = (self.of.is_none() || form.minutes.is_none()).then_some(None);
                let all = all.chain(open).map(|minutes| {
                    let is_chosen = form.minutes == minutes;
                    Choice::new(lasts(minutes), is_chosen, set(Set::Length(minutes)))
                });
                ("How long", all.collect())
            }
            Choose::Lead => {
                let all = with_own(&LEADS, Some(form.lead)).into_iter();
                let all = all.map(|minutes| {
                    let is_chosen = form.lead == minutes;
                    Choice::new(lead(minutes), is_chosen, set(Set::Lead(minutes)))
                });
                ("People can join", all.collect())
            }
            Choose::Place => {
                let own = Choice::new(
                    "A room of its own",
                    form.channel.is_none(),
                    set(Set::Place(None)),
                );
                let lists = &account.lists;
                let channels = lists.channels().filter(|one| {
                    let is_voice = one.kind == ChannelKind::Voice;
                    let may = one.permissions.has(Permission::Connect);
                    one.kind.is_direct() || (is_voice && may)
                });
                let mut channels: Vec<Choice> = channels
                    .map(|one| {
                        let is_chosen = form.channel.as_ref() == Some(&one.id);
                        let set = set(Set::Place(Some(one.id.clone())));
                        Choice::new(lists.title(one), is_chosen, set)
                    })
                    .collect();
                channels.sort_by_cached_key(|one| one.label.to_lowercase());
                ("Where", std::iter::once(own).chain(channels).collect())
            }
        };
        Pick {
            title: title.to_owned(),
            text: None,
            options,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_comes_back_as_it_was() {
        let id = |text: &str| Id::new(text).unwrap();
        let day = Date::parse("2027-03-01").unwrap();
        let mut plan = Plan::new(Form::new(day, 600), None);
        assert!(!plan.is_touched);
        plan.form.title = "Roadmap".into();
        for set in [
            Set::Person(id("theo")),
            Set::Person(id("nina")),
            Set::Person(id("theo")),
            Set::Role(id("lead")),
            Set::Start(615),
            Set::Length(None),
        ] {
            plan.set(&set);
        }
        let read = Plan::read(&plan.text()).unwrap();
        assert_eq!(read.form, plan.form);
        assert_eq!(read.form.people, [id("nina")]);
        assert!(read.is_touched && read.of.is_none() && read.sent.is_none());
        assert!(Plan::read("").is_none());
        assert!(Plan::read("{}").is_none());
    }

    #[test]
    fn what_is_chosen_is_always_among_the_choices() {
        assert_eq!(with_own(&LEADS, Some(5)), LEADS);
        assert_eq!(with_own(&[5, 15], Some(7)), [5, 7, 15]);
        assert_eq!(lead(0), "When it starts");
        assert_eq!(lead(5), "5 min before");
        assert_eq!(lasts(Some(90)), "1 h 30 min");
    }
}
