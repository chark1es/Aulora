//! Google Calendar through someone's own connected account. Only they see it.
//!
//! `user:<id>` announces `calendar` when calendars or events changed, and
//! `calendar.write` with the ID of a change that was made or refused.
use crate::{Command, Id, Query};
use serde::{Deserialize, Serialize};

/// The longest range that [`Events`] answers.
pub const MAX_RANGE_MS: i64 = 62 * 24 * 60 * 60 * 1000;

/// Say this to someone who puts a meeting into their calendar.
pub const COPY_NOTICE: &str = "Aulora keeps this copy up to date. Changes that you make to it in \
     Google Calendar can be overwritten. If you delete it there, the meeting stays.";

/// How many calendars one person may show. Whoever had more selected before keeps them.
pub const MAX_SELECTED: usize = 50;

/// Say this beside a calendar that is [`limited`](Calendar::limited).
pub const LIMITED_NOTICE: &str =
    "There is very much in this calendar. Only the events nearest to today are kept.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    /// Only shows when someone is busy. Aulora can't show it yet.
    FreeBusy,
    Reader,
    Writer,
    Owner,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Calendar {
    pub id: Id,
    pub name: String,
    /// `#rrggbb`, as in Google Calendar.
    pub color: Option<String>,
    /// An IANA name.
    pub time_zone: String,
    pub primary: bool,
    pub role: Role,
    /// Its events are read and shown.
    pub selected: bool,
    /// `None` before the first complete read.
    pub synced_at: Option<i64>,
    /// It has more than Aulora stores of one calendar. Show [`LIMITED_NOTICE`].
    #[serde(default)]
    pub limited: bool,
}
#[derive(Serialize, Deserialize)]
pub struct Calendars {}
impl Query for Calendars {
    const NAME: &'static str = "calendar.list";
    type Output = Vec<Calendar>;
}

#[derive(Serialize, Deserialize)]
pub struct Select {
    pub calendar: Id,
    pub selected: bool,
}
impl Command for Select {
    const NAME: &'static str = "calendar.select";
    type Output = ();
}

/// Asks Google again now.
#[derive(Serialize, Deserialize)]
pub struct Refresh {}
impl Command for Refresh {
    const NAME: &'static str = "calendar.refresh";
    type Output = ();
}

/// A day, or a moment in a time zone. The end of an event is exclusive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum When {
    /// `2027-03-01`. All-day events have two of these.
    Day { date: String },
    /// Milliseconds since 1970, and the IANA zone that it was planned in.
    Time { at: i64, zone: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Answer {
    NeedsAction,
    Declined,
    Tentative,
    Accepted,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Guest {
    pub email: String,
    pub name: Option<String>,
    pub answer: Answer,
    /// This is the person themselves.
    pub own: bool,
    pub organizer: bool,
}

/// One time that something happens. A series has one of these for each time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub calendar: Id,
    /// Google's ID. All times of a series share it, except changed ones.
    pub event: String,
    /// The series that this belongs to.
    pub series: Option<String>,
    /// `None` if it has none, or if it's a private event of someone else.
    pub title: Option<String>,
    pub description: Option<String>,
    pub location: Option<String>,
    pub start: When,
    pub end: When,
    pub tentative: bool,
    /// Opens it in Google Calendar.
    pub url: Option<String>,
    pub guests: Vec<Guest>,
    /// Whether this person may change it in Google Calendar. [`Update`] and
    /// [`Delete`] don't accept a series yet. They also need write access.
    pub editable: bool,
    /// Send it back with a change.
    pub version: String,
    /// This is the copy of an Aulora meeting. Show only one of the two.
    pub meeting: Option<Id>,
    /// Its rule of repetition isn't understood, so other times are missing here.
    pub incomplete: bool,
}

#[derive(Serialize, Deserialize)]
pub struct Events {
    pub from: i64,
    /// Exclusive, and at most [`MAX_RANGE_MS`] later.
    pub to: i64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventList {
    /// By start. The earliest ones, if there are more.
    pub events: Vec<Event>,
    /// Some are missing, because there are too many or because they say too much. Tell the
    /// person, and ask for a shorter range.
    pub more: bool,
    /// Some are missing that no shorter range has: a [`limited`](Calendar::limited) calendar
    /// doesn't reach all of these days.
    #[serde(default)]
    pub limited: bool,
    /// Nothing before this was read from Google.
    pub since: Option<i64>,
}
impl Query for Events {
    const NAME: &'static str = "calendar.events";
    type Output = EventList;
}

/// The parts of an event that Aulora writes. Everything else stays as it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub title: String,
    pub description: String,
    pub location: String,
    pub start: When,
    pub end: When,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Write {
    /// Ask for it with [`GetWrite`].
    pub id: Id,
    pub event: String,
}

/// These need [`Access::Write`](crate::connections::Access::Write).
#[derive(Serialize, Deserialize)]
pub struct Create {
    pub calendar: Id,
    pub draft: Draft,
}
impl Command for Create {
    const NAME: &'static str = "calendar.create";
    type Output = Write;
}
#[derive(Serialize, Deserialize)]
pub struct Update {
    pub calendar: Id,
    pub event: String,
    /// From the [`Event`] that the person changed.
    pub version: String,
    pub draft: Draft,
    /// Let Google mail the guests about it.
    pub notify: bool,
}
impl Command for Update {
    const NAME: &'static str = "calendar.update";
    type Output = Write;
}
#[derive(Serialize, Deserialize)]
pub struct Delete {
    pub calendar: Id,
    pub event: String,
    pub version: String,
    pub notify: bool,
}
impl Command for Delete {
    const NAME: &'static str = "calendar.delete";
    type Output = Write;
}

#[derive(Serialize, Deserialize)]
pub struct GetWrite {
    pub id: Id,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Written {
    Sending,
    Done,
    /// Nothing was changed, or nobody knows, as the message says.
    Failed {
        message: String,
    },
}
impl Query for GetWrite {
    const NAME: &'static str = "calendar.write";
    type Output = Written;
}
