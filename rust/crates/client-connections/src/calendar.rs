//! What a calendar shows: which days a view has, what is on them, and where it goes.

use aulora_api::{
    Id,
    calendar::{Answer, Calendar, Event, EventList, Role, When},
    connections::Access,
    meetings::{Meeting, MeetingStatus},
};
use serde::{Deserialize, Serialize};

use crate::day::{DAY, Date, FULL, MINUTE, Offset, clock, local, start_of};

/// Shorter entries are drawn this long, so two of them must not cover each other either.
pub const SHORTEST: u16 = 30;
/// How many days the list shows at once.
const AGENDA: u16 = 30;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum View {
    Day,
    #[default]
    Week,
    Month,
    /// A list of what is next.
    Agenda,
}

impl View {
    pub const ALL: [Self; 4] = [Self::Day, Self::Week, Self::Month, Self::Agenda];

    pub fn name(self) -> &'static str {
        match self {
            Self::Day => "Day",
            Self::Week => "Week",
            Self::Month => "Month",
            Self::Agenda => "Agenda",
        }
    }

    /// The first day it shows, and how many. `first` is the weekday with which weeks begin,
    /// as in [`Date::weekday`]. A month comes with the days that fill its weeks.
    pub fn days(self, on: Date, first: u8) -> (Date, u16) {
        match self {
            Self::Day => (on, 1),
            Self::Week => (on.week_start(first), 7),
            Self::Month => {
                let start = on.month_start();
                let from = start.week_start(first);
                let days = from.until(start.plus_months(1));
                (from, (days.unsigned_abs().div_ceil(7) * 7) as u16)
            }
            Self::Agenda => (on, AGENDA),
        }
    }

    /// The same as moments, for the server. The end isn't part of it.
    pub fn range(self, on: Date, first: u8, offset: Offset) -> (i64, i64) {
        let (from, days) = self.days(on, first);
        (
            start_of(from, offset),
            start_of(from.plus(i32::from(days)), offset),
        )
    }

    /// Where "Next" leads, or "Previous" with -1.
    pub fn step(self, on: Date, by: i32) -> Date {
        match self {
            Self::Day => on.plus(by),
            Self::Week => on.plus(7 * by),
            Self::Month => on.plus_months(by),
            Self::Agenda => on.plus(i32::from(AGENDA) * by),
        }
    }

    /// Over the view, such as "June 2027" or "21 to 27 June 2027".
    pub fn title(self, on: Date, first: u8) -> String {
        let (year, ..) = on.parts();
        let (from, days) = self.days(on, first);
        match self {
            Self::Day => format!("{}, {} {year}", on.weekday_name(), on.short(on)),
            Self::Month => format!("{} {year}", on.month_name()),
            Self::Week | Self::Agenda => {
                let last = from.plus(i32::from(days) - 1);
                let ((a, b, day), (c, d, _)) = (from.parts(), last.parts());
                let from = match (a == c, b == d) {
                    (true, true) => day.to_string(),
                    (true, false) => from.short(from),
                    (false, _) => format!("{} {a}", from.short(from)),
                };
                format!("{from} to {} {c}", last.short(last))
            }
        }
    }
}

/// When an entry is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Span {
    /// Whole days, with the last one.
    Days(Date, Date),
    /// The end isn't part of it.
    Time(i64, i64),
}

impl Span {
    /// Nothing if the server sent something that is no time.
    pub fn of(start: &When, end: &When) -> Option<Self> {
        match (start, end) {
            (When::Day { date: first }, When::Day { date: end }) => {
                let first = Date::parse(first)?;
                Some(Self::Days(first, Date::parse(end)?.plus(-1).max(first)))
            }
            (When::Time { at: from, .. }, When::Time { at: to, .. }) => {
                Some(Self::Time(*from, *to.max(from)))
            }
            _ => None,
        }
    }

    /// For the order. Whole days come before everything on their first day.
    fn start(self, offset: Offset) -> (i64, bool) {
        match self {
            Self::Days(first, _) => (start_of(first, offset), false),
            Self::Time(from, _) => (from, true),
        }
    }

    /// In words, for a list and for screen readers.
    pub fn words(self, today: Date, offset: Offset) -> String {
        match self {
            Self::Days(first, last) if first == last => format!("{}, all day", first.near(today)),
            Self::Days(first, last) => format!("{} to {}", first.long(today), last.long(today)),
            Self::Time(from, to) => {
                let ((day, start), (last, end)) = (local(from, offset), local(to, offset));
                let start = format!("{}, {}", day.near(today), clock(start));
                if from == to {
                    start
                } else if day == last {
                    format!("{start} to {}", clock(end))
                } else {
                    format!("{start} to {}, {}", last.near(today), clock(end))
                }
            }
        }
    }
}

/// Finds an entry again after its list was read anew.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    /// All times of a series share the ID of their event.
    Event {
        calendar: Id,
        event: String,
        start: When,
    },
    Meeting(Id),
}

impl Key {
    /// Of something in Google Calendar.
    pub fn of(event: &Event) -> Self {
        Self::Event {
            calendar: event.calendar.clone(),
            event: event.event.clone(),
            start: event.start.clone(),
        }
    }

    /// Names it in an address, in letters and digits. The IDs of others can be too long for
    /// that, or have signs that an address can't.
    pub fn mark(&self) -> String {
        let text = match self {
            Self::Event {
                calendar,
                event,
                start,
            } => {
                let start = match start {
                    When::Day { date } => date.clone(),
                    When::Time { at, .. } => at.to_string(),
                };
                format!("{calendar} {event} {start}")
            }
            Self::Meeting(id) => id.to_string(),
        };
        // FNV-1a, which gives the same after an update of the app.
        let mark = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |mark, byte| {
            (mark ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
        format!("{mark:016x}")
    }
}

/// One thing in the calendar. A meeting and its copy at Google are one, and the meeting says
/// how it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub key: Key,
    pub title: String,
    pub span: Span,
    /// `#rrggbb` of its calendar at Google.
    pub color: Option<String>,
    /// Not certain yet, or the reader hasn't agreed to come.
    pub open: bool,
    /// The reader said that they don't come.
    pub declined: bool,
    pub event: Option<Event>,
    pub meeting: Option<Meeting>,
}

impl Entry {
    /// Such as "Standup, Today, 09:00 to 09:15, not confirmed".
    pub fn words(&self, today: Date, offset: Offset) -> String {
        let mut words = format!("{}, {}", self.title, self.span.words(today, offset));
        if self.declined {
            words.push_str(", declined");
        } else if self.open {
            words.push_str(", not confirmed");
        }
        words
    }
}

/// Everything in a range, in order. `range` is that of [`View::range`].
pub fn entries(
    events: &[Event],
    meetings: &[Meeting],
    calendars: &[Calendar],
    range: (i64, i64),
    offset: Offset,
) -> Vec<Entry> {
    let within = |from: i64, to: i64| from < range.1 && (to > range.0 || from >= range.0);
    let mut out: Vec<Entry> = meetings
        .iter()
        .filter(|meeting| meeting.status != MeetingStatus::Cancelled)
        .filter(|meeting| within(meeting.starts_at, meeting.ends_at))
        .map(|meeting| Entry {
            key: Key::Meeting(meeting.id.clone()),
            title: meeting.title.clone(),
            span: Span::Time(meeting.starts_at, meeting.ends_at.max(meeting.starts_at)),
            color: None,
            open: false,
            declined: false,
            event: None,
            meeting: Some(meeting.clone()),
        })
        .collect();
    for event in events {
        if let Some(copied) = &event.meeting
            && let Some(meeting) = meetings.iter().find(|meeting| meeting.id == *copied)
        {
            // It can be somewhere else at Google, if someone moved the copy there.
            let there = |entry: &&mut Entry| entry.key == Key::Meeting(meeting.id.clone());
            if let Some(entry) = out.iter_mut().find(there) {
                entry.event = Some(event.clone());
            }
            continue;
        }
        let Some(span) = Span::of(&event.start, &event.end) else {
            continue;
        };
        let calendar = calendars.iter().find(|one| one.id == event.calendar);
        let own = event.guests.iter().find(|guest| guest.own);
        let answer = own.map(|guest| guest.answer);
        let title = match calendar.filter(|_| event.busy) {
            Some(calendar) => format!("{}: busy", calendar.name),
            None => title(event).into(),
        };
        out.push(Entry {
            key: Key::of(event),
            title,
            span,
            color: calendar.and_then(|calendar| calendar.color.clone()),
            open: event.tentative
                || matches!(answer, Some(Answer::NeedsAction | Answer::Tentative)),
            declined: answer == Some(Answer::Declined),
            event: Some(event.clone()),
            meeting: None,
        });
    }
    out.sort_by_cached_key(|entry| (entry.span.start(offset), entry.title.clone()));
    out
}

/// What to say over days for which something is missing. `range` is that of [`View::range`].
pub fn missing(list: &EventList, range: (i64, i64), today: Date, offset: Offset) -> Option<String> {
    if list.more {
        let words = "There is more than fits here. Look at fewer days to see all of it.";
        return Some(words.to_owned());
    }
    // Fewer days don't help with these.
    if list.limited {
        let words = "One of your calendars has very much in it. Only its events nearest to today \
                     are kept, so some of these days can be incomplete.";
        return Some(words.to_owned());
    }
    if let Some(since) = list.since.filter(|since| *since > range.0) {
        let day = local(since, offset).0.short(today);
        return Some(format!("Events before {day} aren’t read from Google."));
    }
    let until = list.busy_until.filter(|until| *until < range.1)?;
    let day = local(until, offset).0.short(today);
    Some(format!("When others are busy is only known until {day}."))
}

/// What to call an event without a title.
pub fn title(event: &Event) -> &str {
    let title = event.title.as_deref().map(str::trim).unwrap_or_default();
    match title {
        _ if event.busy => "Busy",
        "" => "No title",
        title => title,
    }
}

/// Which state of an event somebody had before them when they were asked something about it. What
/// they answer is about that one. Nobody may compare its parts with anything but themselves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    version: String,
    series: Option<String>,
}

impl Asked {
    pub fn of(event: &Event) -> Self {
        Self {
            version: event.version.clone(),
            series: event.series_version.clone(),
        }
    }
}

/// Instead of deleting an event that is another one than in the question.
pub const CHANGED: &str = "Somebody has changed this event meanwhile. Look at it before you delete \
    it.";

/// The part of an entry that is on one day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece {
    /// Its place in what [`entries`] gave.
    pub entry: usize,
    /// Minutes after midnight. Both are 0 for one that takes the whole day.
    pub from: u16,
    pub to: u16,
    /// It began on an earlier day.
    pub before: bool,
    /// It goes on after this day.
    pub after: bool,
    /// Where it is among those beside each other, from 0.
    pub column: u16,
    pub columns: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub date: Date,
    /// Entries that take the whole day.
    pub whole: Vec<Piece>,
    /// By start. Those that overlap stand beside each other.
    pub timed: Vec<Piece>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.whole.is_empty() && self.timed.is_empty()
    }

    /// In reading order.
    pub fn pieces(&self) -> impl Iterator<Item = &Piece> {
        self.whole.iter().chain(&self.timed)
    }
}

/// What is on each of these days.
pub fn plan(entries: &[Entry], (first, count): (Date, u16), offset: Offset) -> Vec<Plan> {
    (0..i32::from(count))
        .map(|day| {
            let date = first.plus(day);
            let (begins, ends) = (start_of(date, offset), start_of(date.plus(1), offset));
            let mut plan = Plan {
                date,
                whole: vec![],
                timed: vec![],
            };
            for (at, entry) in entries.iter().enumerate() {
                let mut piece = Piece {
                    entry: at,
                    from: 0,
                    to: 0,
                    before: false,
                    after: false,
                    column: 0,
                    columns: 1,
                };
                match entry.span {
                    Span::Days(first, last) => {
                        if (first..=last).contains(&date) {
                            piece.before = first < date;
                            piece.after = last > date;
                            plan.whole.push(piece);
                        }
                    }
                    Span::Time(from, to) => {
                        if from >= ends || (to <= begins && from < begins) {
                            continue;
                        }
                        piece.before = from < begins;
                        piece.after = to > ends;
                        // As in Google Calendar, a long one is above the hours.
                        if to - from >= DAY {
                            plan.whole.push(piece);
                            continue;
                        }
                        if !piece.before {
                            piece.from = local(from, offset).1;
                        }
                        piece.to = if to >= ends {
                            FULL
                        } else {
                            local(to, offset).1
                        };
                        // The clocks can go back in the middle of it.
                        let least = ((to - from) / MINUTE).clamp(1, i64::from(FULL)) as u16;
                        if piece.to <= piece.from {
                            piece.to = (piece.from + least).min(FULL);
                        }
                        plan.timed.push(piece);
                    }
                }
            }
            beside(&mut plan.timed);
            plan
        })
        .collect()
}

/// Gives pieces that overlap a column each.
fn beside(pieces: &mut [Piece]) {
    let bottom = |piece: &Piece| piece.to.max(piece.from.saturating_add(SHORTEST));
    pieces.sort_by_key(|piece| (piece.from, std::cmp::Reverse(piece.to), piece.entry));
    let mut from = 0;
    while from < pieces.len() {
        // Where each column of this group is free again.
        let mut free: Vec<u16> = vec![];
        let mut to = from;
        while to < pieces.len() {
            let piece = pieces[to];
            if !free.is_empty() && free.iter().all(|free| *free <= piece.from) {
                break;
            }
            let column = free.iter().position(|free| *free <= piece.from);
            let column = column.unwrap_or(free.len());
            if column == free.len() {
                free.push(0);
            }
            free[column] = bottom(&piece);
            pieces[to].column = column as u16;
            to += 1;
        }
        for piece in &mut pieces[from..to] {
            piece.columns = free.len() as u16;
        }
        from = to;
    }
}

/// How early to remind someone, in minutes. The choices for the settings.
pub const REMINDERS: [u16; 6] = [0, 5, 10, 15, 30, 60];
/// As in Google Calendar.
pub const REMIND: u16 = 10;

/// The events that someone is reminded of, with when each of them begins and when to say so.
/// The server itself tells people about meetings, and what is declined needs nobody.
fn reminders(entries: &[Entry], minutes: u16) -> impl Iterator<Item = (&Entry, i64, i64)> {
    let early = i64::from(minutes) * MINUTE;
    let starts = entries.iter().filter_map(|entry| match entry.span {
        Span::Time(from, _) if entry.meeting.is_none() && !entry.declined => Some((entry, from)),
        _ => None,
    });
    let starts = starts.filter(|(entry, _)| {
        let event = entry.event.as_ref();
        // When others are busy is no reason to go anywhere.
        event.is_some_and(|event| event.meeting.is_none() && !event.busy)
    });
    starts.map(move |(entry, from)| (entry, from, from - early))
}

/// Those that someone can be reminded of at all, whenever they begin.
pub fn remindable(entries: &[Entry]) -> impl Iterator<Item = &Entry> {
    reminders(entries, 0).map(|(entry, ..)| entry)
}

/// The reminders that are still to come, with their moment and the next one first. For a system
/// that takes them before the app is stopped.
pub fn ahead(entries: &[Entry], minutes: u16, now: i64) -> Vec<(i64, &Entry)> {
    let all = reminders(entries, minutes).filter(|(_, _, at)| *at > now);
    let mut all: Vec<_> = all.map(|(entry, _, at)| (at, entry)).collect();
    all.sort_by_key(|(at, _)| *at);
    all
}

/// Which events to remind of now, and when to ask again. `since` is when this was asked last,
/// so nothing comes twice, and what began while the app was away doesn't come at all.
pub fn remind(entries: &[Entry], minutes: u16, since: i64, now: i64) -> (Vec<&Entry>, Option<i64>) {
    let (mut due, mut next) = (vec![], None::<i64>);
    for (entry, from, at) in reminders(entries, minutes) {
        if at > now {
            next = Some(next.map_or(at, |next| next.min(at)));
        } else if at > since && from + MINUTE > now {
            due.push(entry);
        }
    }
    (due, next)
}

/// Those whose reminder was due by `since` without anybody here knowing of them: somebody has moved
/// the event to soon, or what this device had kept of it was old. Only what hasn't begun yet.
/// `is_known` says of the others that [`remind`] has had its chance with them.
pub fn overdue<'a>(
    entries: &'a [Entry],
    minutes: u16,
    since: i64,
    now: i64,
    is_known: impl Fn(&Entry) -> bool,
) -> Vec<&'a Entry> {
    reminders(entries, minutes)
        .filter(|(entry, from, at)| *at <= since.min(now) && *from > now && !is_known(entry))
        .map(|(entry, ..)| entry)
        .collect()
}

/// Whether someone can change an event here, and otherwise why not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Yes,
    /// First the person allows Aulora to make changes.
    Allow,
    /// Change the meeting that it is a copy of.
    Meeting,
    /// The server is older, and can't change a series.
    Series,
    /// Nobody here knows more than that somebody is busy.
    Busy,
    No,
}

impl Change {
    pub fn of(event: &Event, access: Option<Access>) -> Self {
        if event.meeting.is_some() {
            Self::Meeting
        } else if event.busy {
            Self::Busy
        } else if !event.editable {
            Self::No
        } else if event.series.is_some() && event.reaches.is_empty() {
            Self::Series
        } else if access == Some(Access::Write) {
            Self::Yes
        } else {
            Self::Allow
        }
    }

    /// Why it can't be changed here now. Nothing if it can.
    pub fn why_not(self) -> Option<&'static str> {
        match self {
            Self::Yes => None,
            Self::Allow => Some("Allow Aulora to change your calendar first."),
            Self::Meeting => Some("This is a copy of an Aulora meeting. Change the meeting."),
            Self::Series => {
                Some("This server can’t change repeating events yet. Open it in Google Calendar.")
            }
            Self::Busy => Some("This calendar only shares when somebody is busy."),
            Self::No => Some("Only the organizer can change this event."),
        }
    }
}

/// Where new events can go, the main calendar first.
pub fn writable(calendars: &[Calendar]) -> Vec<&Calendar> {
    let can = |one: &&Calendar| matches!(one.role, Role::Owner | Role::Writer);
    let mut found: Vec<_> = calendars.iter().filter(can).collect();
    found.sort_by_key(|one| (!one.primary, !one.selected));
    found
}

/// What a guest said, in words.
pub fn answer(answer: Answer) -> &'static str {
    match answer {
        Answer::NeedsAction => "Hasn’t answered",
        Answer::Declined => "Not coming",
        Answer::Tentative => "Maybe",
        Answer::Accepted => "Coming",
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::day::{
        HOUR,
        tests::{berlin, date, utc},
    };
    use aulora_api::calendar::{Guest, Reach};

    pub fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }

    pub fn at(day: &str, minutes: i64) -> i64 {
        start_of(date(day), &utc) + minutes * MINUTE
    }

    pub fn event(name: &str, start: When, end: When) -> Event {
        Event {
            calendar: id("work"),
            event: name.into(),
            series: None,
            title: Some(name.into()),
            description: None,
            location: None,
            start,
            end,
            tentative: false,
            url: None,
            guests: vec![],
            editable: true,
            reaches: vec![],
            invited: false,
            busy: false,
            version: "v1".into(),
            meeting: None,
            incomplete: false,
            series_version: None,
        }
    }

    pub fn timed(name: &str, from: i64, to: i64) -> Event {
        let time = |at| When::Time {
            at,
            zone: "Etc/UTC".into(),
        };
        event(name, time(from), time(to))
    }

    pub fn whole(name: &str, first: &str, end: &str) -> Event {
        let day = |date: &str| When::Day { date: date.into() };
        event(name, day(first), day(end))
    }

    pub fn meeting(name: &str, from: i64, minutes: i64) -> Meeting {
        Meeting {
            id: id(name),
            title: name.into(),
            description: String::new(),
            starts_at: from,
            duration_minutes: Some(minutes),
            lead_minutes: 5,
            opens_at: from - 5 * MINUTE,
            ends_at: from + minutes * MINUTE,
            channel: None,
            invite_only: true,
            people: vec![id("mira")],
            roles: vec![],
            created_by: id("eli"),
            status: MeetingStatus::Scheduled,
            locked: false,
            call: None,
            invited: true,
            hosts: false,
            early: false,
            copied: false,
            note: None,
        }
    }

    fn all(events: &[Event], meetings: &[Meeting]) -> Vec<Entry> {
        entries(events, meetings, &[], (i64::MIN, i64::MAX), &utc)
    }

    #[test]
    fn a_view_knows_its_days_and_its_name() {
        let on = date("2027-06-24");
        assert_eq!(View::Week.days(on, 1), (date("2027-06-21"), 7));
        assert_eq!(View::Week.title(on, 1), "21 to 27 June 2027");
        assert_eq!(View::Month.days(on, 1), (date("2027-05-31"), 35));
        // February 2027 begins on a Monday and has exactly four weeks.
        assert_eq!(View::Month.days(date("2027-02-10"), 1).1, 28);
        assert_eq!(View::Month.days(date("2027-05-10"), 1).1, 42);
        assert_eq!(View::Month.title(on, 1), "June 2027");
        assert_eq!(View::Day.title(on, 1), "Thursday, 24 June 2027");
        let end = date("2027-12-30");
        assert_eq!(
            View::Week.title(end, 1),
            "27 December 2027 to 2 January 2028"
        );
        assert_eq!(View::Agenda.title(on, 1), "24 June to 23 July 2027");
        assert_eq!(View::Month.step(date("2027-01-31"), 1), date("2027-02-28"));
        assert_eq!(View::Week.step(on, -1), date("2027-06-17"));
        // Whatever it shows, the server answers it in one go.
        for view in View::ALL {
            let (from, to) = view.range(date("2027-10-31"), 1, &berlin);
            assert!(to - from <= aulora_api::calendar::MAX_RANGE_MS);
        }
    }

    #[test]
    fn a_meeting_and_its_copy_are_one_entry() {
        let from = at("2027-06-24", 600);
        let mut copy = timed("old title", from, from + HOUR);
        copy.meeting = Some(id("Roadmap"));
        let mut other = timed("Lunch", from + HOUR, from + 2 * HOUR);
        other.meeting = Some(id("unknown"));
        let mut cancelled = meeting("Gone", from, 30);
        cancelled.status = MeetingStatus::Cancelled;
        let meetings = [meeting("Roadmap", from, 60), cancelled];
        let found = all(&[copy.clone(), other], &meetings);
        let titles: Vec<_> = found.iter().map(|entry| entry.title.as_str()).collect();
        assert_eq!(titles, ["Roadmap", "Lunch"]);
        assert_eq!(found[0].event, Some(copy));
        assert_eq!(found[0].key, Key::Meeting(id("Roadmap")));
    }

    #[test]
    fn entries_know_their_color_and_what_the_reader_said() {
        let from = at("2027-06-24", 600);
        let mut asked = timed(" ", from, from + HOUR);
        asked.guests = vec![Guest {
            email: "mira@example.org".into(),
            name: None,
            answer: Answer::NeedsAction,
            note: None,
            own: true,
            organizer: false,
        }];
        let mut declined = asked.clone();
        declined.guests[0].answer = Answer::Declined;
        let calendar = Calendar {
            id: id("work"),
            name: "Work".into(),
            color: Some("#336699".into()),
            time_zone: "Europe/Berlin".into(),
            primary: true,
            role: Role::Owner,
            selected: true,
            synced_at: None,
            limited: false,
            needs_access: false,
        };
        let events = [asked, declined];
        let found = entries(&events, &[], &[calendar], (from, from + HOUR), &utc);
        assert_eq!(found[0].color.as_deref(), Some("#336699"));
        assert!(found[0].open && !found[0].declined);
        let today = date("2027-06-24");
        let words = found[0].words(today, &utc);
        assert_eq!(words, "No title, Today, 10:00 to 11:00, not confirmed");
        assert!(found[1].words(today, &utc).ends_with(", declined"));
    }

    #[test]
    fn what_is_missing_has_its_own_words() {
        let mut list = EventList {
            events: vec![],
            more: true,
            limited: true,
            since: Some(at("2027-06-24", 0)),
            busy_until: Some(at("2027-06-26", 0)),
        };
        let range = (at("2027-06-21", 0), at("2027-06-28", 0));
        let words = |list: &EventList, range| {
            missing(list, range, date("2027-06-24"), &utc).unwrap_or_default()
        };
        assert!(words(&list, range).contains("fewer days"));
        list.more = false;
        assert!(words(&list, range).contains("nearest to today"));
        list.limited = false;
        let before = "Events before 24 June aren’t read from Google.";
        assert_eq!(words(&list, range), before);
        let later = (at("2027-06-24", 0), range.1);
        let busy = "When others are busy is only known until 26 June.";
        assert_eq!(words(&list, later), busy);
        list.busy_until = None;
        assert_eq!(words(&list, later), "");
    }

    #[test]
    fn whole_days_come_first_and_long_ones_are_on_each_day() {
        let events = [
            timed("Call", at("2027-06-24", 0), at("2027-06-24", 30)),
            whole("Trip", "2027-06-24", "2027-06-26"),
            timed("Night", at("2027-06-24", 1380), at("2027-06-25", 60)),
            timed("Release", at("2027-06-24", 720), at("2027-06-26", 720)),
        ];
        let entries = all(&events, &[]);
        let days = plan(&entries, (date("2027-06-24"), 4), &utc);
        let titles = |plan: &Plan| -> Vec<String> {
            let pieces = plan.pieces();
            pieces.map(|one| entries[one.entry].title.clone()).collect()
        };
        assert_eq!(titles(&days[0]), ["Trip", "Release", "Call", "Night"]);
        assert_eq!(titles(&days[1]), ["Trip", "Release", "Night"]);
        assert_eq!(titles(&days[2]), ["Release"]);
        assert!(days[3].is_empty());
        let night = days[0].timed[1];
        assert_eq!((night.from, night.to, night.after), (1380, FULL, true));
        let morning = days[1].timed[0];
        assert_eq!((morning.from, morning.to, morning.before), (0, 60, true));
        // The second day of a trip of two days is its last.
        let trip = days[1].whole[0];
        assert_eq!((trip.before, trip.after), (true, false));
    }

    #[test]
    fn what_overlaps_stands_side_by_side() {
        let day = |from: i64, to: i64| (at("2027-06-24", from), at("2027-06-24", to));
        let place = |times: &[(i64, i64)]| -> Vec<(u16, u16)> {
            let times = times.iter().map(|(from, to)| day(*from, *to));
            let events: Vec<_> = times.map(|(from, to)| timed("x", from, to)).collect();
            let days = plan(&all(&events, &[]), (date("2027-06-24"), 1), &utc);
            let pieces = days[0].timed.iter();
            pieces.map(|one| (one.column, one.columns)).collect()
        };
        assert_eq!(place(&[(60, 120), (120, 180)]), [(0, 1), (0, 1)]);
        assert_eq!(
            place(&[(60, 180), (60, 120), (120, 180), (200, 260)]),
            [(0, 2), (1, 2), (1, 2), (0, 1)]
        );
        // Five minutes are drawn as half an hour.
        assert_eq!(place(&[(60, 65), (70, 75)]), [(0, 2), (1, 2)]);
    }

    #[test]
    fn a_night_with_another_length_keeps_its_entries() {
        // From 02:30 to 02:15 on the clock, because they went back in between.
        let from = start_of(date("2027-10-31"), &berlin) + 150 * MINUTE;
        let events = [timed("Watch", from, from + 45 * MINUTE)];
        let range = (from, from + HOUR);
        let entries = entries(&events, &[], &[], range, &berlin);
        let days = plan(&entries, (date("2027-10-31"), 1), &berlin);
        let piece = days[0].timed[0];
        assert_eq!((piece.from, piece.to), (150, 195));
    }

    #[test]
    fn times_are_told_in_words() {
        let today = date("2027-06-24");
        let words = |event: &Event| {
            let span = Span::of(&event.start, &event.end).unwrap();
            span.words(today, &utc)
        };
        let from = at("2027-06-24", 540);
        assert_eq!(words(&timed("a", from, from)), "Today, 09:00");
        assert_eq!(
            words(&timed("a", from, from + DAY)),
            "Today, 09:00 to Tomorrow, 09:00"
        );
        let one = whole("a", "2027-06-25", "2027-06-26");
        assert_eq!(words(&one), "Tomorrow, all day");
        let two = whole("a", "2027-06-25", "2027-06-27");
        assert_eq!(words(&two), "Friday, 25 June to Saturday, 26 June");
        let odd = event("a", one.start, timed("a", 0, 0).start);
        assert_eq!(Span::of(&odd.start, &odd.end), None);
    }

    #[test]
    fn a_reminder_comes_once_and_never_too_late() {
        let from = at("2027-06-24", 600);
        let mut copy = timed("Copy", from, from + HOUR);
        copy.meeting = Some(id("elsewhere"));
        let entries = all(
            &[
                timed("Call", from, from + HOUR),
                whole("Trip", "2027-06-24", "2027-06-25"),
                copy,
            ],
            &[meeting("Roadmap", from, 30)],
        );
        let early = from - 10 * MINUTE;
        let titles = |since, now| {
            let (due, next) = remind(&entries, 10, since, now);
            let due: Vec<_> = due.iter().map(|entry| entry.title.clone()).collect();
            (due, next)
        };
        assert_eq!(titles(early - HOUR, early - 1), (vec![], Some(early)));
        assert_eq!(titles(early - 1, early).0, ["Call"]);
        assert_eq!(titles(early, early + 1), (vec![], None));
        let ahead = |now| {
            let all = ahead(&entries, 10, now).into_iter();
            all.map(|(at, entry)| (at, entry.title.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(ahead(early - 1), [(early, "Call".to_owned())]);
        assert!(ahead(early).is_empty());
        // The computer slept until the event was over.
        assert_eq!(titles(early - 1, from + HOUR), (vec![], None));
    }

    #[test]
    fn an_event_that_nobody_knew_of_reminds_until_it_begins() {
        let from = at("2027-06-24", 600);
        let entries = all(&[timed("Call", from, from + HOUR)], &[]);
        let early = from - 10 * MINUTE;
        let count =
            |since, now, is_known: bool| overdue(&entries, 10, since, now, |_| is_known).len();
        assert_eq!(count(early + MINUTE, early + MINUTE, false), 1);
        assert_eq!(count(early + MINUTE, early + MINUTE, true), 0);
        // This one isn't due yet, or `remind` has it.
        assert_eq!(count(early - MINUTE, early - MINUTE, false), 0);
        assert_eq!(count(early - MINUTE, early + MINUTE, false), 0);
        assert_eq!(count(from, from, false), 0, "it has begun");
    }

    #[test]
    fn each_time_of_each_event_has_a_mark_of_its_own() {
        let from = at("2027-06-24", 600);
        let found = all(
            &[
                timed("Call", from, from + HOUR),
                // The same series on another day, and something else at the same time.
                timed("Call", from + DAY, from + DAY + HOUR),
                timed("Lunch", from, from + HOUR),
            ],
            &[meeting("Roadmap", from, 30)],
        );
        let marks: std::collections::BTreeSet<_> =
            found.iter().map(|entry| entry.key.mark()).collect();
        assert_eq!(marks.len(), 4);
        assert!(marks.iter().all(|mark| mark.len() == 16));
        assert_eq!(found[0].key.mark(), found[0].key.clone().mark());
    }

    #[test]
    fn it_says_why_an_event_cannot_be_changed() {
        fn of(change: impl FnOnce(&mut Event), access: Option<Access>) -> Change {
            let mut event = timed("Call", 0, HOUR);
            change(&mut event);
            Change::of(&event, access)
        }
        let write = Some(Access::Write);
        assert_eq!(of(|_| {}, write), Change::Yes);
        assert_eq!(of(|_| {}, Some(Access::Read)), Change::Allow);
        assert_eq!(of(|event| event.editable = false, write), Change::No);
        let series = |event: &mut Event| event.series = Some("s".into());
        assert_eq!(of(series, write), Change::Series);
        let new = |event: &mut Event| {
            series(event);
            event.reaches = vec![Reach::One, Reach::All];
        };
        assert_eq!(of(new, write), Change::Yes);
        assert_eq!(of(|event| event.busy = true, write), Change::Busy);
        let copy = |event: &mut Event| event.meeting = Id::new("m");
        assert_eq!(of(copy, write), Change::Meeting);
        assert_eq!(Change::Yes.why_not(), None);
    }
}
