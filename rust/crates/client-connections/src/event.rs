//! The form for a new event, and for changing one.

use aulora_api::calendar::{Draft, Event, When};
use serde::{Deserialize, Serialize};

use crate::{
    calendar::Span,
    day::{Date, FULL, MINUTE, Moment, Offset, local, moment, whole_minute},
};

/// What the server takes, in characters.
pub const MAX_TITLE: usize = 1024;
pub const MAX_PLACE: usize = 1024;
pub const MAX_DESCRIPTION: usize = 8192;
/// How long a new event lasts, in minutes.
const LENGTH: i32 = 60;

/// Days and clock times, as someone picks them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Times {
    pub whole: bool,
    pub first: Date,
    /// Minutes after midnight, which are kept while the event takes whole days.
    pub from: u16,
    /// The last day, which is part of the event.
    pub last: Date,
    pub to: u16,
}

impl Times {
    /// An hour from this time on.
    pub fn new(first: Date, from: u16) -> Self {
        let mut times = Self {
            whole: false,
            first,
            from: from.min(FULL - 1),
            last: first,
            to: 0,
        };
        times.lasts(LENGTH);
        times
    }

    fn of(start: &When, end: &When, offset: Offset) -> Option<Self> {
        match (start, end) {
            (When::Day { date: first }, When::Day { date: end }) => {
                let first = Date::parse(first)?;
                Some(Self {
                    whole: true,
                    last: Date::parse(end)?.plus(-1).max(first),
                    ..Self::new(first, 9 * 60)
                })
            }
            (When::Time { at: from, .. }, When::Time { at: to, .. }) => {
                let ((first, from), (last, to)) = (local(*from, offset), local(*to, offset));
                Some(Self {
                    whole: false,
                    first,
                    from,
                    last,
                    to,
                })
            }
            _ => None,
        }
    }

    /// Whether both show the same start.
    fn begins_as(&self, other: &Self) -> bool {
        let is_same = self.whole == other.whole && self.first == other.first;
        is_same && (self.whole || self.from == other.from)
    }

    /// The same for the end.
    fn ends_as(&self, other: &Self) -> bool {
        let is_same = self.whole == other.whole && self.last == other.last;
        is_same && (self.whole || self.to == other.to)
    }

    /// In minutes on the clock.
    fn length(&self) -> i32 {
        self.first.until(self.last) * i32::from(FULL) + i32::from(self.to) - i32::from(self.from)
    }

    fn lasts(&mut self, minutes: i32) {
        let end = i32::from(self.from) + minutes;
        self.last = self.first.plus(end.div_euclid(i32::from(FULL)));
        self.to = end.rem_euclid(i32::from(FULL)) as u16;
    }

    /// Another start. The event stays as long as it was.
    pub fn begin(&mut self, first: Date, from: u16) {
        if self.whole {
            self.last = first.plus(self.first.until(self.last).max(0));
            self.first = first;
            return;
        }
        let length = self.length();
        (self.first, self.from) = (first, from.min(FULL - 1));
        self.lasts(if length > 0 { length } else { LENGTH });
    }

    /// Whole days or not. An event on several days keeps them.
    pub fn take_whole(&mut self, whole: bool) {
        self.whole = whole;
        if self.length() <= 0 {
            self.lasts(LENGTH);
        }
    }
}

/// The moments that days and clock times stood for when somebody wrote them. A form can be open for
/// long, and the clocks of whoever travels meanwhile say something else then.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meant {
    times: Times,
    start: When,
    end: When,
    /// How far the clocks were ahead at both.
    ahead: (i64, i64),
}

/// Nothing for a day, which isn't one moment.
fn moment_of(when: &When) -> i64 {
    match when {
        When::Time { at, .. } => *at,
        When::Day { .. } => 0,
    }
}

fn ahead(start: &When, end: &When, offset: Offset) -> (i64, i64) {
    let of = |when: &When| match when {
        When::Time { at, .. } => offset(*at),
        // A day is the same one everywhere.
        When::Day { .. } => 0,
    };
    (of(start), of(end))
}

/// Saved as a draft of the reader's own, so that nothing is lost when the app ends.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Form {
    pub title: String,
    pub place: String,
    pub description: String,
    pub times: Times,
    /// The IANA name of the reader's time zone.
    zone: String,
    /// How it was before, for an event that exists.
    was: Option<Draft>,
    /// See [`Form::keep_up`].
    #[serde(default)]
    meant: Option<Meant>,
}

/// What is wrong with a form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    Title,
    Place,
    Description,
    Order,
}

impl Problem {
    pub fn words(self) -> &'static str {
        match self {
            Self::Title => "The title can have at most 1,024 characters.",
            Self::Place => "The place can have at most 1,024 characters.",
            Self::Description => "The description can have at most 8,192 characters.",
            Self::Order => "The end has to come after the start.",
        }
    }
}

impl Form {
    pub fn new(first: Date, from: u16, zone: &str) -> Self {
        Self {
            title: String::new(),
            place: String::new(),
            description: String::new(),
            times: Times::new(first, from),
            zone: zone.into(),
            was: None,
            meant: None,
        }
    }

    /// A new one that begins at this very moment. When the clocks go back, a day and a time are two
    /// of them.
    pub fn at(at: i64, zone: &str, offset: Offset) -> Self {
        let at = whole_minute(at, offset);
        let (first, from) = local(at, offset);
        let mut form = Self::new(first, from, zone);
        let time = |at| When::Time {
            at,
            zone: zone.into(),
        };
        let (start, end) = (time(at), time(form.end_after(at, offset)));
        form.meant = Some(Meant {
            times: form.times.clone(),
            ahead: ahead(&start, &end, offset),
            start,
            end,
        });
        form
    }

    /// Nothing if its times can't be read.
    pub fn of(event: &Event, zone: &str, offset: Offset) -> Option<Self> {
        let text = |text: &Option<String>| text.clone().unwrap_or_default();
        let was = Draft {
            title: text(&event.title),
            description: text(&event.description),
            location: text(&event.location),
            start: event.start.clone(),
            end: event.end.clone(),
        };
        let mut form = Self {
            title: was.title.clone(),
            place: was.location.clone(),
            description: was.description.clone(),
            times: Times::of(&event.start, &event.end, offset)?,
            zone: zone.into(),
            was: Some(was),
            meant: None,
        };
        form.keep_up(offset);
        Some(form)
    }

    /// Notes which moments the days and clock times stand for. If the clocks are others by now than
    /// when they were written, such as after a journey, it shows the same moments as these clocks do,
    /// and returns true.
    ///
    /// Call it when a form begins or is opened again, and after every change of its times.
    pub fn keep_up(&mut self, offset: Offset) -> bool {
        let (start, end) = self.stands(offset);
        let now = ahead(&start, &end, offset);
        let before = self.times.clone();
        let shown = Times::of(&start, &end, offset);
        if let Some((meant, shown)) = self.meant.as_ref().zip(shown) {
            // Not what they show: a time that the clocks skip would become another one by itself.
            let is_start = meant.start == start && before.begins_as(&meant.times);
            if is_start && meant.ahead.0 != now.0 {
                (self.times.first, self.times.from) = (shown.first, shown.from);
            }
            let is_end = meant.end == end && before.ends_as(&meant.times);
            if is_end && meant.ahead.1 != now.1 {
                (self.times.last, self.times.to) = (shown.last, shown.to);
            }
        }
        let is_other = self.times != before;
        self.meant = Some(Meant {
            times: self.times.clone(),
            start,
            end,
            ahead: now,
        });
        is_other
    }

    /// Which event it changes, as that was: its title and when. All times of a series look alike
    /// otherwise, and a draft can be from long ago. Nothing for a new one.
    pub fn before(&self, today: Date, offset: Offset) -> Option<String> {
        let was = self.was.as_ref()?;
        let title = match was.title.trim() {
            "" => "No title",
            title => title,
        };
        let span = Span::of(&was.start, &was.end)?;
        Some(format!("“{title}” · {}", span.words(today, offset)))
    }

    /// Whether anything would be lost with it.
    pub fn is_changed(&self, offset: Offset) -> bool {
        match (&self.was, self.draft(offset)) {
            (Some(was), Ok(draft)) => *was != draft,
            (Some(_), Err(_)) => true,
            (None, _) => [&self.title, &self.place, &self.description]
                .iter()
                .any(|text| !text.trim().is_empty()),
        }
    }

    /// What the server gets, or the first thing that it wouldn't take.
    pub fn draft(&self, offset: Offset) -> Result<Draft, Problem> {
        let was = self.was.as_ref();
        let (title, place) = (was.map(|was| &was.title), was.map(|was| &was.location));
        let description = was.map(|was| &was.description);
        let title = text(&self.title, title, MAX_TITLE, Problem::Title)?;
        let location = text(&self.place, place, MAX_PLACE, Problem::Place)?;
        let description = text(
            &self.description,
            description,
            MAX_DESCRIPTION,
            Problem::Description,
        )?;
        let (start, end) = self.moments(offset)?;
        Ok(Draft {
            title,
            description,
            location,
            start,
            end,
        })
    }

    fn moments(&self, offset: Offset) -> Result<(When, When), Problem> {
        let (start, end) = self.stands(offset);
        let is_over = if self.times.whole {
            self.times.last < self.times.first
        } else {
            moment_of(&end) <= moment_of(&start)
        };
        // One from another app can end when it begins, and stays like that.
        let was = self.was.as_ref();
        let is_as_it_was = was.is_some_and(|was| (&was.start, &was.end) == (&start, &end));
        if is_over && !is_as_it_was {
            return Err(Problem::Order);
        }
        Ok((start, end))
    }

    /// What its times stand for, in whatever order. The start and the end each stay as they were
    /// until somebody changes that one: seconds, the zone in which it was planned, and which one it
    /// is of two hours that look alike don't show, so they must not get lost.
    fn stands(&self, offset: Offset) -> (When, When) {
        let times = &self.times;
        let meant = self.meant.as_ref();
        let meant = meant.map(|it| (it.times.clone(), &it.start, &it.end));
        let was = self.was.as_ref().and_then(|was| {
            let shown = Times::of(&was.start, &was.end, offset)?;
            Some((shown, &was.start, &was.end))
        });
        let known: Vec<_> = meant.into_iter().chain(was).collect();
        let start = known.iter().find(|(shown, ..)| times.begins_as(shown));
        let start = start.map(|(_, start, _)| (*start).clone());
        if times.whole {
            let day = |date: Date| When::Day {
                date: date.to_string(),
            };
            let end = known.iter().find(|(shown, ..)| times.ends_as(shown));
            let end = end.map(|(_, _, end)| (*end).clone());
            return (
                start.unwrap_or_else(|| day(times.first)),
                end.unwrap_or_else(|| day(times.last.plus(1))),
            );
        }
        let zones = match &self.was {
            Some(Draft {
                start: When::Time { zone: start, .. },
                end: When::Time { zone: end, .. },
                ..
            }) => (start, end),
            _ => (&self.zone, &self.zone),
        };
        let time = |at, zone: &String| When::Time {
            at,
            zone: zone.clone(),
        };
        let start = start.unwrap_or_else(|| {
            let at = moment(times.first, times.from, offset).first();
            time(at, zones.0)
        });
        let from = moment_of(&start);
        let end = known.iter().find(|(shown, own, end)| {
            // Not before another start, if the clocks show that time once more after it.
            times.ends_as(shown) && (moment_of(end) > from || **own == start)
        });
        let end = end.map(|(_, _, end)| (*end).clone());
        let end = end.unwrap_or_else(|| time(self.end_after(from, offset), zones.1));
        (start, end)
    }

    /// Which moment the end is, if the start is this one.
    fn end_after(&self, from: i64, offset: Offset) -> i64 {
        let times = &self.times;
        let to = match moment(times.last, times.to, offset) {
            Moment::Twice(first, second) if first <= from => second,
            to => to.first(),
        };
        let length = i64::from(times.length()) * MINUTE;
        let is_skipped = || {
            let start = moment(times.first, times.from, offset);
            matches!(start, Moment::Skipped(_))
        };
        if to <= from && length > 0 && is_skipped() {
            // The start is later than it looks, and the end isn't.
            return from + length;
        }
        to
    }

    /// The clocks skip the start or the end on that day, so it is a bit later. Say so.
    pub fn is_shifted(&self, offset: Offset) -> bool {
        let times = &self.times;
        let skips = |date, at| matches!(moment(date, at, offset), Moment::Skipped(_));
        !times.whole && (skips(times.first, times.from) || skips(times.last, times.to))
    }

    /// Whether guests may want to hear about this change.
    pub fn moves(&self, offset: Offset) -> bool {
        let was = self.was.as_ref().map(|was| (&was.start, &was.end));
        let now = self.moments(offset).ok();
        was.is_some() && was != now.as_ref().map(|(start, end)| (start, end))
    }
}

/// What was there stays as it was, down to its spaces.
fn text(
    text: &str,
    was: Option<&String>,
    most: usize,
    problem: Problem,
) -> Result<String, Problem> {
    if was.is_some_and(|was| was == text) {
        return Ok(text.to_owned());
    }
    let text = text.trim();
    if text.chars().count() > most {
        return Err(problem);
    }
    Ok(text.to_owned())
}

/// The next full half hour, where a new event begins if nobody said when.
pub fn soon(now: i64, offset: Offset) -> i64 {
    let half = 30 * MINUTE;
    let next = now.div_euclid(half).saturating_add(1).saturating_mul(half);
    // Some places are a quarter of an hour apart from the others.
    let (_, minutes) = local(next, offset);
    next - i64::from(minutes % 15) * MINUTE
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        calendar::tests::{at, timed, whole},
        day::{
            HOUR,
            tests::{berlin, date, utc},
        },
    };

    const ZONE: &str = "Europe/Berlin";

    #[test]
    fn a_new_event_lasts_an_hour_also_over_midnight() {
        let form = Form::new(date("2027-06-24"), 23 * 60 + 30, ZONE);
        assert_eq!(form.times.last, date("2027-06-25"));
        assert_eq!(form.times.to, 30);
        assert!(!form.is_changed(&utc));
        let draft = form.draft(&utc).unwrap();
        let from = at("2027-06-24", 23 * 60 + 30);
        let time = |at| When::Time {
            at,
            zone: ZONE.into(),
        };
        assert_eq!((draft.start, draft.end), (time(from), time(from + HOUR)));
    }

    #[test]
    fn another_start_keeps_the_length() {
        let mut times = Times::new(date("2027-06-24"), 600);
        times.to = 690;
        times.begin(date("2027-06-30"), 23 * 60);
        assert_eq!((times.last, times.to), (date("2027-07-01"), 30));

        times.take_whole(true);
        times.last = date("2027-07-02");
        times.begin(date("2027-08-01"), 0);
        assert_eq!(times.last, date("2027-08-03"));
        times.last = times.first;
        times.to = 0;
        times.take_whole(false);
        assert_eq!((times.from, times.to), (23 * 60, 0));
        assert_eq!(times.last, date("2027-08-02"));
    }

    #[test]
    fn what_nobody_changed_goes_back_as_it_came() {
        // Seconds and a zone that the form doesn't show.
        let from = at("2027-06-24", 600) + 12_345;
        let mut event = timed(" Call ", from, from + HOUR);
        event.description = Some("Bring notes.\n".into());
        let mut form = Form::of(&event, ZONE, &berlin).unwrap();
        assert!(!form.is_changed(&berlin));
        let draft = form.draft(&berlin).unwrap();
        assert_eq!(draft.title, " Call ");
        assert_eq!((&draft.start, &draft.end), (&event.start, &event.end));

        form.title = "Call Liv ".into();
        assert!(form.is_changed(&berlin) && !form.moves(&berlin));
        let draft = form.draft(&berlin).unwrap();
        assert_eq!(draft.title, "Call Liv");
        assert_eq!(draft.start, event.start);

        form.times.to += 30;
        assert!(form.moves(&berlin));
        let When::Time { zone, .. } = form.draft(&berlin).unwrap().end else {
            panic!("no time");
        };
        assert_eq!(zone, "Etc/UTC");
    }

    /// Two hours ahead of [`utc`], at any time.
    fn ahead_of_utc(_: i64) -> i64 {
        2 * HOUR
    }

    #[test]
    fn whoever_travels_with_a_form_moves_nothing() {
        let from = at("2027-06-24", 600) + 12_345;
        let event = timed("Call", from, from + HOUR);
        let mut form = Form::of(&event, ZONE, &utc).unwrap();
        form.title = "Call Liv".into();
        // The app ends, and starts again somewhere else.
        let text = serde_json::to_string(&form).unwrap();
        let mut form: Form = serde_json::from_str(&text).unwrap();
        for _ in 0..2 {
            let draft = form.draft(&ahead_of_utc).unwrap();
            assert_eq!(
                (draft.start, draft.end),
                (event.start.clone(), event.end.clone())
            );
            assert!(!form.moves(&ahead_of_utc));
            // It shows them as the clocks do there.
            form.keep_up(&ahead_of_utc);
            assert_eq!((form.times.from, form.times.to), (720, 780));
        }
        assert!(!form.keep_up(&ahead_of_utc));

        // What somebody chooses there counts there.
        form.times.begin(date("2027-06-24"), 780);
        form.keep_up(&ahead_of_utc);
        let When::Time { at: moved, .. } = form.draft(&utc).unwrap().start else {
            panic!("no time");
        };
        assert_eq!(moved, at("2027-06-24", 660));

        // A new one that somebody has begun keeps its moment too, and whole days stay days.
        let mut new = Form::new(date("2027-06-24"), 600, ZONE);
        new.keep_up(&utc);
        assert!(new.keep_up(&ahead_of_utc) && new.times.from == 720);
        new.times.take_whole(true);
        new.keep_up(&ahead_of_utc);
        assert!(!new.keep_up(&utc) && new.times.first == date("2027-06-24"));
    }

    #[test]
    fn a_time_that_the_clocks_skip_stays_as_it_was_written() {
        let mut form = Form::new(date("2027-03-28"), 150, ZONE);
        form.keep_up(&berlin);
        assert!(!form.keep_up(&berlin));
        assert!(form.times.from == 150 && form.is_shifted(&berlin));
    }

    #[test]
    fn a_form_says_which_event_it_changes() {
        let from = at("2027-06-24", 600);
        let form = Form::of(&timed("Call", from, from + HOUR), ZONE, &utc).unwrap();
        let words = form.before(date("2027-06-23"), &utc).unwrap();
        assert!(words.starts_with("“Call” · Tomorrow"), "{words}");
        assert_eq!(
            Form::new(date("2027-06-24"), 600, ZONE).before(date("2027-06-23"), &utc),
            None
        );
    }

    #[test]
    fn whole_days_end_on_the_day_after_the_last() {
        let event = whole("Trip", "2027-06-24", "2027-06-26");
        let mut form = Form::of(&event, ZONE, &utc).unwrap();
        assert_eq!(form.times.last, date("2027-06-25"));
        form.times.last = date("2027-06-30");
        let end = form.draft(&utc).unwrap().end;
        let expected = When::Day {
            date: "2027-07-01".into(),
        };
        assert_eq!(end, expected);
        form.times.last = date("2027-06-23");
        assert_eq!(form.draft(&utc), Err(Problem::Order));
    }

    #[test]
    fn it_refuses_what_the_server_would() {
        let mut form = Form::new(date("2027-06-24"), 600, ZONE);
        form.times.to = 600;
        assert_eq!(form.draft(&utc), Err(Problem::Order));
        form.times.to = 601;
        assert!(form.draft(&utc).is_ok());
        form.title = "ä".repeat(MAX_TITLE);
        assert!(form.draft(&utc).is_ok());
        form.title.push('b');
        assert_eq!(form.draft(&utc), Err(Problem::Title));
        form.title.clear();
        form.description = "a".repeat(MAX_DESCRIPTION + 1);
        assert_eq!(form.draft(&utc), Err(Problem::Description));
    }

    #[test]
    fn it_works_in_the_nights_when_the_clocks_change() {
        let mut form = Form::new(date("2027-03-28"), 150, ZONE);
        assert!(form.is_shifted(&berlin));
        assert!(form.draft(&berlin).is_ok());
        form.times = Times::new(date("2027-10-31"), 150);
        // From the first half past two to the second quarter past two.
        (form.times.last, form.times.to) = (date("2027-10-31"), 135);
        assert!(!form.is_shifted(&berlin));
        let draft = form.draft(&berlin).unwrap();
        let (When::Time { at: from, .. }, When::Time { at: to, .. }) = (draft.start, draft.end)
        else {
            panic!("no times");
        };
        assert_eq!(to - from, 45 * MINUTE);
    }

    /// The clocks in Berlin show half past two twice that night. This is the second time, in UTC.
    fn second() -> i64 {
        at("2027-10-31", 90)
    }

    fn moments_of(form: &Form) -> (i64, i64) {
        let draft = form.draft(&berlin).unwrap();
        (moment_of(&draft.start), moment_of(&draft.end))
    }

    #[test]
    fn an_end_that_nobody_touched_keeps_its_moment() {
        // The second that it begins at shows as little as which of the two hours it is.
        let from = second() + 12_345;
        let event = timed("Call", from, from + HOUR);
        let mut form = Form::of(&event, ZONE, &berlin).unwrap();
        assert_eq!((form.times.from, form.times.to), (150, 210));
        // On the way to four o'clock somebody types an end that comes too early.
        for (to, end) in [(120, None), (240, Some(at("2027-10-31", 180)))] {
            form.times.to = to;
            for _ in 0..2 {
                let draft = form.draft(&berlin);
                assert_eq!(
                    draft.as_ref().err(),
                    end.is_none().then_some(&Problem::Order)
                );
                if let Ok(draft) = draft {
                    assert_eq!(draft.start, event.start);
                    assert_eq!(Some(moment_of(&draft.end)), end);
                }
                form.keep_up(&berlin);
            }
        }
        // Whoever puts the old time back has the old moment.
        form.times.from = 165;
        form.keep_up(&berlin);
        assert_eq!(moments_of(&form).0, at("2027-10-31", 45));
        form.times.from = 150;
        form.keep_up(&berlin);
        assert_eq!(moments_of(&form).0, from);

        // The same for the end, where a form lets somebody type the start alone.
        let event = timed("Night", at("2027-10-30", 23 * 60), second());
        let mut form = Form::of(&event, ZONE, &berlin).unwrap();
        form.times.from = 90;
        form.keep_up(&berlin);
        let start = at("2027-10-30", 23 * 60 + 30);
        assert_eq!(moments_of(&form), (start, second()));
    }

    #[test]
    fn a_new_event_can_begin_in_the_second_of_two_hours() {
        let now = second() - 10 * MINUTE;
        let mut form = Form::at(soon(now, &berlin), ZONE, &berlin);
        assert_eq!((form.times.from, form.times.to), (150, 210));
        for _ in 0..2 {
            assert_eq!(moments_of(&form), (second(), second() + HOUR));
            form.keep_up(&berlin);
        }
    }

    #[test]
    fn whoever_travels_and_changes_the_end_moves_no_start() {
        let from = at("2027-06-24", 600);
        let event = timed("Call", from, from + HOUR);
        let mut form = Form::of(&event, ZONE, &utc).unwrap();
        form.times.to = 14 * 60;
        // The form still shows the start as the clocks did before.
        assert!(form.keep_up(&ahead_of_utc));
        assert_eq!((form.times.from, form.times.to), (720, 14 * 60));
        let draft = form.draft(&ahead_of_utc).unwrap();
        assert_eq!(draft.start, event.start);
        assert_eq!(moment_of(&draft.end), at("2027-06-24", 720));
    }

    #[test]
    fn a_draft_survives_a_restart() {
        let event = timed("Call", at("2027-06-24", 600), at("2027-06-24", 660));
        let mut form = Form::of(&event, ZONE, &utc).unwrap();
        form.place = "Studio".into();
        let text = serde_json::to_string(&form).unwrap();
        assert_eq!(serde_json::from_str::<Form>(&text).unwrap(), form);
    }

    #[test]
    fn a_new_event_begins_at_the_next_half_hour() {
        let now = at("2027-06-24", 23 * 60 + 31);
        assert_eq!(soon(now, &utc), at("2027-06-25", 0));
        assert_eq!(soon(at("2027-06-24", 60), &utc), at("2027-06-24", 90));
    }
}
