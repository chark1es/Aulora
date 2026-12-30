//! The form for a meeting. Everything but its texts is chosen from lists, so that nobody has to
//! write a day or a time.

use aulora_account::Account;
use aulora_api::{
    Id,
    access::{ChannelKind, Permission},
    meetings::{CreateMeeting, Meeting, UpdateMeeting},
};
use aulora_client_connections::{
    day::{DAY, Date, MINUTE, Offset, local},
    meeting::{Form, NO_BASE},
    words::length,
};
use aulora_connections::Meetings;
use serde::{Deserialize, Serialize};

use super::{
    Act, action,
    times::{DayList, hours, minutes},
};
use crate::asking::{Choice, Pick};

/// Where the device keeps it.
pub(super) const DRAFT: &str = "meeting";
/// How far ahead a meeting can be.
const YEAR: i64 = 365 * DAY;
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
    was: Option<Form>,
}

pub(crate) struct Plan {
    pub form: Form,
    /// The meeting that it changes.
    pub of: Option<Id>,
    /// That meeting as it was when this began from it.
    pub was: Option<Form>,
    /// Someone has filled something in.
    pub is_touched: bool,
    /// On its way to the server.
    pub sent: Option<Id>,
    /// What that will have made of the meeting.
    pub going: Option<Form>,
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
    pub fn new(form: Form) -> Self {
        Self {
            form,
            of: None,
            was: None,
            is_touched: false,
            sent: None,
            going: None,
            problem: None,
        }
    }

    /// The form that changes this meeting.
    pub fn of(meeting: &Meeting, offset: Offset) -> Self {
        let form = Form::of(meeting, offset);
        Self {
            of: Some(meeting.id.clone()),
            was: Some(form.clone()),
            ..Self::new(form)
        }
    }

    /// Nothing if there is none, or if another version wrote it and this one can't read it.
    pub fn read(text: &str) -> Option<Self> {
        let Kept { form, of, was } = serde_json::from_str(text).ok()?;
        Some(Self {
            of,
            was,
            is_touched: true,
            ..Self::new(form)
        })
    }

    pub fn text(&self) -> String {
        let kept = Kept {
            form: self.form.clone(),
            of: self.of.clone(),
            was: self.was.clone(),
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

    /// The server has done what was sent, and somebody has gone on with the form meanwhile. `made` is
    /// the ID of a new meeting. False if this is for another place than that one: then it stays the
    /// form of a new meeting.
    pub fn goes_on(&mut self, made: Option<Id>) -> bool {
        self.sent = None;
        let going = self.going.take();
        if self.of.is_some() {
            self.was = going.or(self.was.take());
            return true;
        }
        let was = going.and_then(|going| self.form.since(&going));
        if let Some((of, was)) = made.zip(was) {
            (self.of, self.was) = (Some(of), Some(was));
        }
        self.of.is_some()
    }

    /// Nothing if it changes nothing. What others have changed since this began is in the form then,
    /// so write that down.
    pub(super) fn command(
        &mut self,
        meetings: &Meetings,
        now: i64,
        offset: Offset,
    ) -> Result<Option<Command>, String> {
        self.form.keep_up(offset);
        let Some(of) = &self.of else {
            let new = self.form.create(now, offset)?;
            return Ok(Some(Command::New(Box::new(new))));
        };
        let there = meetings
            .get(of)
            .ok_or("This meeting isn’t here any more.")?;
        let newest = Form::of(there, offset);
        let was = self.was.as_ref().ok_or(NO_BASE)?;
        let both = self.form.follow(was, &newest);
        self.was = Some(newest);
        if let Some(both) = both {
            return Err(both);
        }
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
        let days = DayList {
            today,
            chosen: Some(form.first),
            from: today,
            last,
            near: today,
            set: &|day| set(Set::Day(day)),
            month: &|month| then(Choose::Month(month)),
        };
        let (title, options): (&str, Vec<Choice>) = match choose {
            Choose::Day => ("Day", days.offer(None)),
            Choose::Month(month) => ("Day", days.offer(Some(*month))),
            Choose::Start => {
                let all = hours(form.from, |hour| then(Choose::Hour(hour)));
                ("Starts at", all)
            }
            Choose::Hour(hour) => {
                let all = minutes(*hour, form.from, |at| set(Set::Start(at)));
                ("Starts at", all)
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
        let mut plan = Plan::new(Form::new(day, 600));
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
        // The services write this into it, once a new one is there that somebody went on with.
        let mut text: serde_json::Value = serde_json::from_str(&plan.text()).unwrap();
        text["of"] = "m1".into();
        assert_eq!(Plan::read(&text.to_string()).unwrap().of, Some(id("m1")));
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
