//! The calendars at Google, and what is in them.

use std::collections::BTreeSet;

use aulora_api::{
    Failure, Id,
    calendar::{Calendar, Calendars, Event, EventList, Events},
    meetings::Meeting,
};
use aulora_client_connections::{
    calendar::{Entry, REMIND, Span, ahead, entries, overdue, remind, remindable},
    day::{DAY, HOUR, Offset, start_of},
};
use serde::{Deserialize, Serialize};

use crate::{
    Ctx, Part, Say,
    cabinet::{Came, Job},
    loaded::{Loaded, Recent},
};

const CACHE: &str = "connections.calendar";
const REMINDER: &str = "connections.calendar.remind";
/// The store takes a megabyte. Without the rest it works as well.
const MOST: usize = 900 * 1024;

/// Two moments, and the second isn't part of it.
type Range = (i64, i64);

#[derive(Serialize, Deserialize)]
struct Kept {
    connection: Id,
    at: i64,
    calendars: Vec<Calendar>,
    /// Around now, and what was looked at last.
    ranges: Vec<(Range, i64, EventList)>,
}

pub struct Agenda {
    connection: Option<Id>,
    /// Whether the server or this device has said which one that is.
    known: bool,
    calendars: Loaded<Vec<Calendar>>,
    ranges: Recent<Range, Loaded<EventList>>,
    /// Around now, for the reminders. It is read whether someone looks or not.
    near: Loaded<EventList>,
    around: Range,
    /// How many minutes before an event to remind of it. Nothing never does.
    minutes: Option<u16>,
    /// Whether this device has said what somebody chose. Until then nobody is reminded.
    chosen: bool,
    /// Until when the reminders were looked at, once the events were here.
    checked: i64,
    /// The marks of the events that were looked at then. Another one can be due already when this
    /// device hears of it. Nothing after another setting, as long as no event is here: whatever
    /// comes first counts as known then.
    looked: Option<BTreeSet<String>>,
    /// What someone was reminded of, as long as a notice of it can be there.
    reminded: Vec<Entry>,
}

fn around(now: i64) -> Range {
    let start = now.div_euclid(6 * HOUR) * 6 * HOUR;
    (start - DAY, start + 2 * DAY)
}

fn covers(range: Range, wanted: Range) -> bool {
    range.0 <= wanted.0 && range.1 >= wanted.1
}

impl Agenda {
    pub(crate) fn new(now: i64) -> Self {
        Self {
            connection: None,
            known: false,
            calendars: Loaded::default(),
            ranges: Recent::default(),
            near: Loaded::default(),
            around: around(now),
            minutes: Some(REMIND),
            chosen: false,
            checked: i64::MIN,
            looked: Some(BTreeSet::new()),
            reminded: vec![],
        }
    }

    pub fn calendars(&self) -> &Loaded<Vec<Calendar>> {
        &self.calendars
    }

    /// What is in a range, after [`Services::open_calendar`](crate::Services::open_calendar).
    /// It can hold more than that. Nothing until something is known.
    pub fn events(&self, range: Range) -> Option<&Loaded<EventList>> {
        let own = self.ranges.get(&range);
        let known = own.filter(|own| own.get().is_some());
        // Without a connection, something larger may have it.
        let near = || covers(self.around, range).then_some(&self.near);
        known
            .or_else(|| near().filter(|near| near.get().is_some()))
            .or(own)
    }

    pub fn reminder(&self) -> Option<u16> {
        self.minutes
    }

    pub(crate) fn begin(&self, ctx: &mut Ctx<'_>) {
        ctx.step.jobs.push(Job::read(REMINDER));
    }

    pub(crate) fn whose(&mut self, ctx: &mut Ctx<'_>, connection: Option<&Id>) {
        if self.known && self.connection.as_ref() == connection {
            return;
        }
        for entry in std::mem::take(&mut self.reminded) {
            ctx.step.says.push(Say::Forget(Box::new(entry)));
        }
        let had = self.connection.is_some();
        *self = Self {
            connection: connection.cloned(),
            known: true,
            minutes: self.minutes,
            chosen: self.chosen,
            ..Self::new(ctx.server)
        };
        let job = match connection {
            Some(_) if !had => Job::read(CACHE),
            _ => Job::write(CACHE, String::new()),
        };
        ctx.step.jobs.push(job);
        self.refresh(ctx);
        ctx.changed(Part::Calendar);
    }

    /// Reads everything again that someone may be looking at.
    pub(crate) fn refresh(&mut self, ctx: &mut Ctx<'_>) {
        if self.connection.is_none() {
            return;
        }
        let ticket = ctx.ask(&Calendars {});
        self.calendars.asks(ticket);
        self.ask_near(ctx);
        for range in self.ranges.keys() {
            self.ask(ctx, range);
        }
    }

    fn ask_near(&mut self, ctx: &mut Ctx<'_>) {
        let (from, to) = self.around;
        let ticket = ctx.ask(&Events { from, to });
        self.near.asks(ticket);
    }

    fn ask(&mut self, ctx: &mut Ctx<'_>, range: Range) {
        let (from, to) = range;
        let ticket = ctx.ask(&Events { from, to });
        if let Some(there) = self.ranges.get_mut(&range) {
            there.asks(ticket);
        }
    }

    /// Someone looks at this range.
    pub(crate) fn open(&mut self, ctx: &mut Ctx<'_>, range: Range) {
        if self.connection.is_some() && self.ranges.open(&range).is_old(ctx.server) {
            self.ask(ctx, range);
            ctx.changed(Part::Calendar);
        }
    }

    pub(crate) fn set_reminder(&mut self, ctx: &mut Ctx<'_>, minutes: Option<u16>) {
        self.minutes = minutes;
        // Also if the store hasn't said yet what it was before.
        self.chosen = true;
        // Nothing comes at once because of another setting.
        self.checked = ctx.server;
        self.looked = self.near.get().map(|_| self.marks());
        let text = minutes.map_or("never".into(), |minutes| minutes.to_string());
        ctx.step.jobs.push(Job::write(REMINDER, text));
        ctx.changed(Part::Calendar);
    }

    pub(crate) fn answered(
        &mut self,
        ctx: &mut Ctx<'_>,
        ticket: u64,
        answer: &Result<String, Failure>,
    ) -> bool {
        let now = ctx.server;
        let mine = self.calendars.answered(ticket, answer, now)
            || self.near.answered(ticket, answer, now)
            || {
                let mut ranges = self.ranges.all_mut();
                ranges.any(|range| range.answered(ticket, answer, now))
            };
        if mine {
            self.take_back(ctx);
            self.remind(ctx);
            self.keep(ctx);
            ctx.changed(Part::Calendar);
        }
        mine
    }

    /// Nobody may be reminded any more of an event that is gone, or that they can't see now.
    /// One that was over long ago isn't in the list either, and its notice goes too.
    fn take_back(&mut self, ctx: &mut Ctx<'_>) {
        let there = self.near_entries();
        let is_there = |one: &Entry| {
            let mut there = there.iter();
            there.any(|other| other.key == one.key && !other.declined)
        };
        for entry in std::mem::take(&mut self.reminded) {
            if is_there(&entry) {
                self.reminded.push(entry);
            } else {
                ctx.step.says.push(Say::Forget(Box::new(entry)));
            }
        }
    }

    fn keep(&self, ctx: &mut Ctx<'_>) {
        let (Some(connection), Some(calendars), Some(at)) =
            (&self.connection, self.calendars.get(), self.calendars.at())
        else {
            return;
        };
        let part =
            |range: Range, one: &Loaded<EventList>| Some((range, one.at()?, one.get()?.clone()));
        let mut ranges: Vec<_> = part(self.around, &self.near).into_iter().collect();
        // The last one is what someone looks at.
        let last = self.ranges.keys().into_iter().rev().take(2);
        ranges.extend(last.filter_map(|range| part(range, self.ranges.get(&range)?)));
        let mut kept = Kept {
            connection: connection.clone(),
            at,
            calendars: calendars.clone(),
            ranges,
        };
        let mut text = serde_json::to_string(&kept).unwrap_or_default();
        while text.len() > MOST && kept.ranges.pop().is_some() {
            text = serde_json::to_string(&kept).unwrap_or_default();
        }
        ctx.step.jobs.push(Job::write(CACHE, text));
    }

    pub(crate) fn came(&mut self, ctx: &mut Ctx<'_>, slot: &str, came: &Came) {
        let Came::Found(text) = came else { return };
        match slot {
            REMINDER if !self.chosen => {
                match text.as_str() {
                    "" => {}
                    "never" => self.minutes = None,
                    text => self.minutes = text.parse().ok().or(self.minutes),
                }
                self.chosen = true;
            }
            CACHE => {
                let Ok(kept) = serde_json::from_str::<Kept>(text) else {
                    return;
                };
                if Some(&kept.connection) != self.connection.as_ref() {
                    return;
                }
                self.calendars.recall(kept.calendars, kept.at);
                for (range, at, list) in kept.ranges {
                    // Those around another day are still good for looking.
                    if range == self.around {
                        self.near.recall(list, at);
                    } else {
                        self.ranges.open(&range).recall(list, at);
                    }
                }
            }
            _ => return,
        }
        self.remind(ctx);
        ctx.changed(Part::Calendar);
    }

    pub(crate) fn tick(&mut self, ctx: &mut Ctx<'_>) {
        let now = ctx.server;
        if self.connection.is_some() && around(now) != self.around {
            self.around = around(now);
            self.ask_near(ctx);
        }
        self.remind(ctx);
    }

    /// The marks of all events that someone can be reminded of.
    fn marks(&self) -> BTreeSet<String> {
        let entries = self.near_entries();
        remindable(&entries).map(|entry| entry.key.mark()).collect()
    }

    /// Reminds of what is due since the last time. The first time that is everything that
    /// hasn't begun yet, because the notices from before a start are gone. An event that wasn't
    /// here or was at another time until now can be due since before that.
    fn remind(&mut self, ctx: &mut Ctx<'_>) {
        if !self.chosen || self.near.get().is_none() {
            return;
        }
        let (since, now) = (self.checked, ctx.server);
        self.checked = now.max(since);
        let marks = self.marks();
        let known = self.looked.replace(marks);
        let Some(minutes) = self.minutes else { return };
        let all = self.near_entries();
        let is_known = |entry: &Entry| {
            let known = known.as_ref();
            known.is_none_or(|known| known.contains(&entry.key.mark()))
                || self.reminded.iter().any(|one| one.key == entry.key)
        };
        let mut due = remind(&all, minutes, since, now).0;
        due.extend(overdue(&all, minutes, since, now, is_known));
        for entry in due {
            self.reminded.push(entry.clone());
            ctx.step.says.push(Say::Remind(Box::new(entry.clone())));
        }
    }

    /// The reminders that are still to come, each with its moment, the next one first. Only as
    /// far ahead as the device knows the calendar, which is about two days, and nothing that
    /// [`Say::Remind`] has said already. [`Entry::key`] tells them apart.
    ///
    /// Give them to a system that shows notices while the app is stopped, and look again
    /// after each [`Part::Calendar`].
    pub fn ahead(&self, now: i64) -> Vec<(i64, Entry)> {
        let Some(minutes) = self.minutes.filter(|_| self.chosen) else {
            return vec![];
        };
        let entries = self.near_entries();
        let all = ahead(&entries, minutes, now.max(self.checked));
        all.into_iter()
            .map(|(at, entry)| (at, entry.clone()))
            .collect()
    }

    /// The marks of all events that someone can be reminded of, as in [`Entry::key`], and since when
    /// the device knows all of them. An event that isn't among them is gone, moved or declined.
    /// Nothing if some are missing in what the server has sent.
    pub fn remindable(&self) -> Option<(i64, BTreeSet<String>)> {
        let list = self.near.get().filter(|list| !list.more && !list.limited)?;
        let since = list.since.map_or(self.around.0, |at| at.max(self.around.0));
        Some((since, self.marks()))
    }

    /// Only times matter for these, so any zone does.
    fn near_entries(&self) -> Vec<Entry> {
        let events = self.near.get().map(|list| list.events.as_slice());
        let calendars = self.calendars.get().map(Vec::as_slice);
        let (events, calendars) = (events.unwrap_or_default(), calendars.unwrap_or_default());
        entries(events, &[], calendars, (i64::MIN, i64::MAX), &|_| 0)
    }

    pub(crate) fn wake(&self, server: i64) -> Option<i64> {
        self.connection.as_ref()?;
        let shifts = self.around.1 - 2 * DAY + 6 * HOUR;
        let next = self
            .minutes
            .and_then(|minutes| remind(&self.near_entries(), minutes, server, server).1);
        Some(next.map_or(shifts, |next| next.min(shifts)))
    }

    /// Everything in a range, with the meetings.
    pub fn entries(&self, range: Range, meetings: &[Meeting], offset: Offset) -> Vec<Entry> {
        let events = self.events(range).and_then(Loaded::get);
        let events = events.map_or(&[][..], |list| list.events.as_slice());
        let calendars = self.calendars.get().map_or(&[][..], Vec::as_slice);
        // What was read can hold more than was asked for.
        let within = |one: &Event| match Span::of(&one.start, &one.end) {
            Some(Span::Time(from, to)) => from < range.1 && (to > range.0 || from >= range.0),
            Some(Span::Days(first, last)) => {
                start_of(first, offset) < range.1 && start_of(last.plus(1), offset) > range.0
            }
            None => false,
        };
        let events: Vec<_> = events.iter().filter(|one| within(one)).cloned().collect();
        entries(&events, meetings, calendars, range, offset)
    }
}
