//! The form for an event in the person's own calendar at Google. As with a meeting, only its texts
//! are written, and everything else is chosen.

use aulora_api::{
    Id,
    calendar::{Calendar, Event, Reach, When},
};
use aulora_client_connections::{
    calendar::writable,
    day::{Date, Offset},
    event::{Form, Problem},
    invite,
};
use aulora_connections::Wish;
use serde::{Deserialize, Serialize};

use super::{
    Act, action,
    times::{DayList, hours, minutes},
};
use crate::asking::{Choice, Pick};

/// Where the device keeps it. Someone writes one at a time.
pub(super) const DRAFT: &str = "event";
/// How far from today an event can be, in days, and how long it can last.
const PAST: i32 = 365;
const AHEAD: i32 = 2 * 365;
const LONGEST: i32 = 365;

/// What can be chosen from a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Calendar,
    /// The first day. With a month, all of the days in it.
    First(Option<Date>),
    /// The last one, in the same way.
    Last(Option<Date>),
    /// The hour, and then the minute in that hour.
    Start(Option<u16>),
    End(Option<u16>),
}

/// Something of the form that isn't a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Put {
    Calendar(Id),
    /// Whether it takes whole days.
    Whole(bool),
    First(Date),
    /// In minutes after midnight.
    Start(u16),
    Last(Date),
    End(u16),
    /// Whether Google mails the guests about the change.
    Notify(bool),
    /// Which times of a series change.
    Reach(Reach),
}

/// Everything in the form, as the store has it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Rough {
    pub form: Form,
    pub calendar: Id,
    /// Which event it changes, and the version that the person saw.
    pub of: Option<(String, String)>,
    /// The version of its series, if it was changed on its own.
    #[serde(default)]
    pub series_version: Option<String>,
    /// Others are invited.
    pub guests: bool,
    pub notify: bool,
    /// What the change can be for, if it is one of a series, and what it is for.
    #[serde(default)]
    pub reaches: Vec<Reach>,
    #[serde(default)]
    pub reach: Reach,
    /// Names the time that it was then.
    #[serde(default)]
    pub at: Option<When>,
}

pub(crate) struct Writing {
    pub rough: Rough,
    /// Someone has filled something in.
    pub is_touched: bool,
    pub problem: Option<String>,
}

impl Writing {
    fn with(rough: Rough) -> Self {
        Self {
            rough,
            is_touched: false,
            problem: None,
        }
    }

    pub fn new(form: Form, calendar: Id) -> Self {
        Self::with(Rough {
            form,
            calendar,
            of: None,
            series_version: None,
            guests: false,
            notify: false,
            reaches: vec![],
            reach: Reach::One,
            at: None,
        })
    }

    pub fn of(form: Form, event: &Event) -> Self {
        Self::with(Rough {
            form,
            calendar: event.calendar.clone(),
            of: Some((event.event.clone(), event.version.clone())),
            series_version: event.series_version.clone(),
            guests: invite::has_guests(event),
            // Nobody gets a mail before somebody says so.
            notify: false,
            reaches: event.reaches.clone(),
            reach: Reach::One,
            at: invite::at(event),
        })
    }

    /// Whether it changes this very event, and not another time of its series.
    pub fn is_about(&self, event: &Event) -> bool {
        let Rough {
            of, calendar, at, ..
        } = &self.rough;
        of.as_ref()
            .is_some_and(|(id, _)| invite::is_one(event, (calendar, id), at.as_ref()))
    }

    /// Nothing if there is none, or if another version wrote it and this one can't read it.
    pub fn read(text: &str) -> Option<Self> {
        let rough = serde_json::from_str(text).ok()?;
        Some(Self {
            is_touched: true,
            ..Self::with(rough)
        })
    }

    pub fn text(&self) -> String {
        serde_json::to_string(&self.rough).unwrap_or_default()
    }

    pub fn put(&mut self, put: &Put) {
        let times = &mut self.rough.form.times;
        match put {
            Put::Calendar(id) => self.rough.calendar = id.clone(),
            Put::Whole(on) => times.take_whole(*on),
            Put::First(day) => times.begin(*day, times.from),
            Put::Start(minutes) => times.begin(times.first, *minutes),
            Put::Last(day) => times.last = *day,
            Put::End(minutes) => times.to = *minutes,
            Put::Notify(on) => self.rough.notify = *on,
            Put::Reach(reach) => self.rough.reach = *reach,
        }
    }

    /// What is written in one of its fields: the title, the place or the description.
    pub fn text_of(&mut self, field: usize) -> &mut String {
        let form = &mut self.rough.form;
        match field {
            0 => &mut form.title,
            1 => &mut form.place,
            _ => &mut form.description,
        }
    }

    /// What to send, or what is wrong.
    pub fn wish(&self, offset: Offset) -> Result<Wish, Problem> {
        let draft = self.rough.form.draft(offset)?;
        let calendar = self.rough.calendar.clone();
        Ok(match self.rough.of.clone() {
            None => Wish::Create { calendar, draft },
            Some((event, version)) => Wish::Update {
                calendar,
                event,
                version,
                series_version: self.rough.series_version.clone(),
                draft,
                notify: self.rough.notify,
                reach: self.rough.reach,
                at: self.rough.at.clone(),
            },
        })
    }

    /// The list for one line of the form.
    pub fn offer(&self, account: u64, line: &Line, calendars: &[Calendar], today: Date) -> Pick {
        let put = |put: Put| action(account, Act::Put(put));
        let then = |line: Line| action(account, Act::Offer(line));
        let times = &self.rough.form.times;
        let (title, options): (&str, Vec<Choice>) = match line {
            Line::Calendar => {
                let all = writable(calendars).into_iter().map(|one| {
                    let is_chosen = one.id == self.rough.calendar;
                    Choice::new(
                        one.name.clone(),
                        is_chosen,
                        put(Put::Calendar(one.id.clone())),
                    )
                });
                ("Calendar", all.collect())
            }
            Line::First(month) => {
                let days = DayList {
                    today,
                    chosen: Some(times.first),
                    from: today.plus(-PAST),
                    last: today.plus(AHEAD),
                    near: today,
                    set: &|day| put(Put::First(day)),
                    month: &|month| then(Line::First(Some(month))),
                };
                ("First day", days.offer(*month))
            }
            Line::Last(month) => {
                let days = DayList {
                    today,
                    chosen: Some(times.last),
                    from: times.first,
                    last: times.first.plus(LONGEST),
                    near: times.first,
                    set: &|day| put(Put::Last(day)),
                    month: &|month| then(Line::Last(Some(month))),
                };
                ("Last day", days.offer(*month))
            }
            Line::Start(None) => {
                let all = hours(times.from, |hour| then(Line::Start(Some(hour))));
                ("Starts at", all)
            }
            Line::Start(Some(hour)) => {
                let all = minutes(*hour, times.from, |at| put(Put::Start(at)));
                ("Starts at", all)
            }
            Line::End(None) => {
                let all = hours(times.to, |hour| then(Line::End(Some(hour))));
                ("Ends at", all)
            }
            Line::End(Some(hour)) => {
                let all = minutes(*hour, times.to, |at| put(Put::End(at)));
                ("Ends at", all)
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

    fn day(text: &str) -> Date {
        Date::parse(text).unwrap()
    }

    #[test]
    fn an_event_stays_as_long_as_it_was_when_it_moves() {
        let form = Form::new(day("2027-03-01"), 23 * 60, "Etc/UTC");
        let mut own = Writing::new(form, Id::new("work").unwrap());
        assert!(!own.is_touched);
        own.put(&Put::End(30));
        own.put(&Put::First(day("2027-03-05")));
        let times = own.rough.form.times.clone();
        assert_eq!((times.last, times.to), (day("2027-03-06"), 30));
        own.put(&Put::Start(9 * 60 + 15));
        let times = own.rough.form.times.clone();
        assert_eq!((times.last, times.to), (day("2027-03-05"), 10 * 60 + 45));

        let read = Writing::read(&own.text()).unwrap();
        assert_eq!(read.rough, own.rough);
        assert!(read.is_touched);
        assert!(Writing::read("").is_none());
        // It says so before Google does.
        own.put(&Put::End(9 * 60));
        assert_eq!(own.wish(&|_| 0), Err(Problem::Order));
    }
}
