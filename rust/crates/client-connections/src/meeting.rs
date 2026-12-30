//! Planned meetings: which ones there are, how someone gets in, and the form for them.

use aulora_api::{
    Id,
    meetings::{
        CreateMeeting, DEFAULT_LEAD, ListMeetings, MAX_AHEAD_MS, MAX_DESCRIPTION, MAX_DURATION,
        MAX_LEAD, MAX_PEOPLE, MAX_ROLES, MAX_TITLE, MIN_DURATION, Meeting, MeetingChange,
        MeetingStatus, Meetings, UpdateMeeting, Waiting, WaitingChange, WaitingKind, WaitingState,
    },
    read,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    day::{Date, MINUTE, Moment, Offset, clock, local, moment, whole_minute},
    words::ahead,
};

/// How many people to invite are offered at once.
const OFFERED: usize = 40;

/// Whom someone can press in the form for a meeting.
#[derive(Debug, PartialEq, Eq)]
pub struct Invitees<'a> {
    /// All who are invited, also if the search doesn't name them.
    pub chosen: Vec<(&'a Id, &'a str)>,
    /// Others whose names have the words, by name.
    pub found: Vec<(&'a Id, &'a str)>,
    /// More have them than are here.
    pub more: bool,
}

/// `words` is what somebody writes to find people.
pub fn invitees<'a>(
    people: impl Iterator<Item = (&'a Id, &'a str)>,
    chosen: &[Id],
    words: &str,
) -> Invitees<'a> {
    let words = words.trim().to_lowercase();
    let (mut own, others): (Vec<_>, Vec<_>) = people.partition(|(id, _)| chosen.contains(id));
    let fits = |name: &str| !words.is_empty() && name.to_lowercase().contains(&words);
    let mut found: Vec<_> = others.into_iter().filter(|(_, name)| fits(name)).collect();
    for all in [&mut own, &mut found] {
        all.sort_by_key(|(_, name)| name.to_lowercase());
    }
    let more = found.len() > OFFERED;
    found.truncate(OFFERED);
    Invitees {
        chosen: own,
        found,
        more,
    }
}

/// The stream that has them.
pub const STREAM: &str = "meetings";
/// What a form says that somebody went on with while it was sent.
pub const NEWER: &str = "The meeting is saved. What you changed since then isn’t yet.";
/// The same if they have chosen another place meanwhile, so that the form is for another meeting.
pub const ELSEWHERE: &str = "The meeting is planned as you sent it first. This one is for another \
    place, so it will be a second one.";
/// No change moves a meeting. In another place, others could read what is written for this one.
pub const STAYS: &str = "A meeting can’t move to another place. Plan a new one there.";
/// A draft that doesn't say what it began from.
pub const NO_BASE: &str = "This draft is from another version of Aulora. Copy what you need, discard \
    it, and change the meeting again.";
/// The server lets a start be so much in the past.
const TOLERANCE: i64 = MINUTE;

/// The meetings that are still to come or running, and who is at their doors.
///
/// A device can keep it, to show it without a connection.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Planned {
    meetings: Vec<Meeting>,
    own: Vec<Waiting>,
    waiting: Vec<Waiting>,
}

impl Planned {
    /// Takes the snapshot of [`STREAM`]. False if this app is too old to read it.
    pub fn begin(&mut self, data: &Value) -> bool {
        let Some(all) = read::<Meetings>(data) else {
            return false;
        };
        self.meetings = all.meetings;
        self.own = all.own;
        self.waiting = all.waiting;
        self.sort();
        true
    }

    /// Takes one event of [`STREAM`]. False if it was about something else.
    pub fn hear(&mut self, kind: &str, data: &Value) -> bool {
        match kind {
            "meetings" => return self.begin(data),
            "meeting" => {
                let Some(MeetingChange { id, meeting }) = read(data) else {
                    return false;
                };
                self.meetings.retain(|one| one.id != id);
                if meeting.is_none() {
                    self.own.retain(|one| one.meeting != id);
                    self.waiting.retain(|one| one.meeting != id);
                }
                self.meetings.extend(meeting);
                self.sort();
            }
            "waiting" => {
                let Some(change) = read::<WaitingChange>(data) else {
                    return false;
                };
                self.own.retain(|one| one.meeting != change.meeting);
                self.own.extend(change.own);
                self.waiting.retain(|one| one.meeting != change.meeting);
                self.waiting.extend(change.waiting);
            }
            _ => return false,
        }
        true
    }

    fn sort(&mut self) {
        let order = |one: &Meeting| (one.starts_at, one.id.to_string());
        self.meetings.sort_by_cached_key(order);
    }

    /// Everything that the server sent, by start.
    pub fn all(&self) -> &[Meeting] {
        &self.meetings
    }

    /// Those that aren't over, by start.
    pub fn next(&self, now: i64) -> impl Iterator<Item = &Meeting> {
        self.meetings.iter().filter(move |one| !is_over(one, now))
    }

    pub fn get(&self, meeting: &Id) -> Option<&Meeting> {
        self.meetings.iter().find(|one| one.id == *meeting)
    }

    /// How the reader stands at its door.
    pub fn own(&self, meeting: &Id) -> Option<&Waiting> {
        self.own.iter().find(|one| one.meeting == *meeting)
    }

    pub fn door(&self, meeting: &Id, now: i64) -> Option<Door> {
        Some(door(self.get(meeting)?, self.own(meeting), now))
    }

    /// Who waits for an answer or for the start, first come first. Only hosts see anyone.
    pub fn waiting<'a>(&'a self, meeting: &'a Id, now: i64) -> impl Iterator<Item = &'a Waiting> {
        self.waiting.iter().filter(move |one| {
            one.meeting == *meeting && one.state == WaitingState::Waiting && one.expires_at > now
        })
    }

    /// How many people want an answer from the reader, for the badge.
    pub fn knocks(&self, now: i64) -> usize {
        let knocks = self.waiting.iter().filter(|one| {
            one.kind == WaitingKind::Knock
                && one.state == WaitingState::Waiting
                && one.expires_at > now
        });
        knocks.count()
    }

    /// When something here looks different without any news.
    pub fn wake(&self, now: i64) -> Option<i64> {
        let meetings = self.meetings.iter().filter(|one| !is_over(one, now));
        let times = meetings.flat_map(|one| [one.opens_at, one.starts_at, one.ends_at]);
        let doors = self.own.iter().chain(&self.waiting);
        let times = times.chain(doors.map(|one| one.expires_at));
        times.filter(|at| *at > now).min()
    }
}

/// How many of those that are over to read at once.
pub const PAGE: i64 = 50;

/// The meetings that are over, the latest first, read page by page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Past {
    meetings: Vec<Meeting>,
    /// The last one of the last page, whether it is over or not.
    last: Option<(i64, Id)>,
    more: bool,
}

impl Past {
    pub fn all(&self) -> &[Meeting] {
        &self.meetings
    }

    pub fn get(&self, meeting: &Id) -> Option<&Meeting> {
        self.meetings.iter().find(|one| one.id == *meeting)
    }

    /// Whether there are older ones, after the first page.
    pub fn has_more(&self) -> bool {
        self.more
    }

    /// Asks for the next page, or for the first one.
    pub fn question(&self, now: i64) -> ListMeetings {
        let (until, after) = match &self.last {
            Some((at, id)) => (*at, Some(id.clone())),
            None => (now, None),
        };
        ListMeetings {
            from: Some(0),
            until: Some(until),
            after,
            limit: Some(PAGE),
        }
    }

    /// Takes the answer. True if nothing on that page was over, and the next one has to be
    /// asked for at once: otherwise the person would press a button that does nothing.
    pub fn take(&mut self, page: Vec<Meeting>, now: i64) -> bool {
        self.more = page.len() as i64 >= PAGE;
        if let Some(last) = page.last() {
            self.last = Some((last.starts_at, last.id.clone()));
        }
        let before = self.meetings.len();
        for one in page {
            if is_over(&one, now) && self.get(&one.id).is_none() {
                self.meetings.push(one);
            }
        }
        self.more && self.meetings.len() == before
    }

    /// Takes over a change of one that is here. False if it isn't.
    pub fn replace(&mut self, meeting: &Meeting) -> bool {
        let known = self.meetings.iter_mut().find(|one| one.id == meeting.id);
        known.map(|one| one.clone_from(meeting)).is_some()
    }

    /// Keeps only these.
    pub fn retain(&mut self, keep: impl Fn(&Meeting) -> bool) {
        self.meetings.retain(keep);
    }
}

/// The way to the note of a meeting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    Open(Id),
    /// There is none yet. Show [`NOTE_FOR_ALL`] beside the button.
    Make,
}

/// Whoever reads notes doesn't have to be invited, so this comes before the first word.
pub const NOTE_FOR_ALL: &str =
    "Everyone who may see notes can read it, with the title of this meeting.";

impl Note {
    /// Nothing for people who see no notes, or who may not make the first one. The server
    /// checks both again.
    pub fn of(meeting: &Meeting, sees: bool, makes: bool) -> Option<Self> {
        match &meeting.note {
            _ if !sees => None,
            Some(note) => Some(Self::Open(note.clone())),
            None => makes.then_some(Self::Make),
        }
    }

    pub fn words(&self) -> &'static str {
        match self {
            Self::Open(_) => "Open the note",
            Self::Make => "Make a note",
        }
    }
}

pub fn is_over(meeting: &Meeting, now: i64) -> bool {
    let live = matches!(
        meeting.status,
        MeetingStatus::Scheduled | MeetingStatus::Open
    );
    !live || now >= meeting.ends_at
}

/// What someone can do about a meeting now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Door {
    Join,
    /// They may come, and it isn't open yet. They can wait, and get in by themselves.
    Early {
        opens_at: i64,
    },
    /// Someone waits for the start.
    Waits {
        opens_at: i64,
    },
    /// A host has to let them in.
    Ask,
    /// They asked, and nobody has answered yet.
    Asked,
    /// They can ask again after that.
    Declined {
        until: i64,
    },
    Over,
    Cancelled,
}

/// As the server decides it.
pub fn door(meeting: &Meeting, own: Option<&Waiting>, now: i64) -> Door {
    if meeting.status == MeetingStatus::Cancelled {
        return Door::Cancelled;
    }
    if is_over(meeting, now) {
        return Door::Over;
    }
    let own = own.filter(|own| own.expires_at > now);
    let state = own.map(|own| own.state);
    let admitted = state == Some(WaitingState::Admitted);
    let open = meeting.status == MeetingStatus::Open || now >= meeting.opens_at;
    if meeting.invited || admitted {
        let opens_at = meeting.opens_at;
        return if open || meeting.early || admitted {
            Door::Join
        } else if state == Some(WaitingState::Waiting) {
            Door::Waits { opens_at }
        } else {
            Door::Early { opens_at }
        };
    }
    match own {
        Some(own) if own.state == WaitingState::Declined => Door::Declined {
            until: own.expires_at,
        },
        Some(_) => Door::Asked,
        None => Door::Ask,
    }
}

impl Door {
    /// Someone waited here, and can go in now. The app joins for them.
    pub fn opened(self, to: Self) -> bool {
        matches!(self, Self::Waits { .. } | Self::Asked) && to == Self::Join
    }

    /// On the button. Nothing if there is nothing to press.
    pub fn button(self) -> Option<&'static str> {
        match self {
            Self::Join => Some("Join"),
            Self::Early { .. } => Some("Wait for it to open"),
            Self::Waits { .. } | Self::Asked => Some("Stop waiting"),
            Self::Ask => Some("Ask to join"),
            Self::Declined { .. } | Self::Over | Self::Cancelled => None,
        }
    }

    /// Beside it, in words.
    pub fn words(self, meeting: &Meeting, now: i64) -> String {
        match self {
            Self::Join if meeting.call.is_some() => "Running now".into(),
            Self::Join => match meeting.starts_at > now {
                true => format!("Open, starts {}", ahead(meeting.starts_at, now)),
                false => "Open, nobody is there yet".into(),
            },
            Self::Early { opens_at } => format!("Opens {}", ahead(opens_at, now)),
            Self::Waits { opens_at } => {
                format!("You’ll join when it opens, {}", ahead(opens_at, now))
            }
            Self::Ask if meeting.locked => "The door is closed. A host can let you in.".into(),
            Self::Ask => "You aren’t invited. A host can let you in.".into(),
            Self::Asked => "You asked to join. A host has to let you in.".into(),
            Self::Declined { until } => {
                let left = ahead(until, now);
                format!("A host turned you away. You can ask again {left}.")
            }
            Self::Over => "This meeting is over".into(),
            Self::Cancelled => "This meeting was cancelled".into(),
        }
    }
}

/// The question before others are put out of a channel's call.
pub fn put_out(count: i64) -> String {
    match count {
        1 => "One person who isn’t invited is in this channel’s call. They’ll be removed if you \
              start the meeting."
            .into(),
        _ => format!(
            "{count} people who aren’t invited are in this channel’s call. They’ll be removed if \
             you start the meeting."
        ),
    }
}

/// A day and a time that somebody chose, and which moment that was where they were then.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Noted {
    first: Date,
    from: u16,
    at: i64,
    /// How far the clocks were ahead of UTC.
    ahead: i64,
    /// Which moment the form began with. The clocks can show it twice, so whoever goes back to that
    /// time means this one.
    #[serde(default)]
    began: Option<i64>,
}

/// The form for a meeting. Days and times are the reader's.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Form {
    pub title: String,
    pub description: String,
    pub first: Date,
    /// Minutes after midnight.
    pub from: u16,
    /// How long it lasts. Nothing leaves it open.
    pub minutes: Option<i64>,
    /// How many minutes before the start people can join.
    pub lead: i64,
    /// A voice channel or a conversation. Nothing is a room of its own.
    pub channel: Option<Id>,
    /// Only for a channel. A room of its own is always like that.
    pub invite_only: bool,
    pub people: Vec<Id>,
    pub roles: Vec<Id>,
    /// Which moment the start was when it was chosen. Whoever begins a form and sends it in another
    /// time zone still means that one. Only [`Form::keep_up`] changes it.
    #[serde(default)]
    pub noted: Option<Noted>,
}

/// Takes over what others have made of a value, unless it was changed here too. True if it was
/// changed on both sides.
fn follow<T: PartialEq + Clone>(own: &mut T, was: &T, now: &T) -> bool {
    if own == was {
        own.clone_from(now);
    }
    was != now && own != now
}

/// What others have made of a list, with what was added and taken out here.
fn merged(own: &[Id], was: &[Id], now: &[Id]) -> Vec<Id> {
    let stays = now.iter();
    let stays = stays.filter(|id| own.contains(id) || !was.contains(id));
    let new = own.iter();
    let new = new.filter(|id| !was.contains(id) && !now.contains(id));
    stays.chain(new).cloned().collect()
}

impl Form {
    pub fn new(first: Date, from: u16) -> Self {
        Self {
            title: String::new(),
            description: String::new(),
            first,
            from,
            minutes: Some(30),
            lead: DEFAULT_LEAD,
            channel: None,
            invite_only: false,
            people: vec![],
            roles: vec![],
            noted: None,
        }
    }

    /// A new one that starts at this very moment. When the clocks go back, a day and a time are two
    /// of them.
    pub fn at(at: i64, offset: Offset) -> Self {
        let at = whole_minute(at, offset);
        let (first, from) = local(at, offset);
        Self {
            noted: Some(Noted {
                first,
                from,
                at,
                ahead: offset(at),
                began: Some(at),
            }),
            ..Self::new(first, from)
        }
    }

    pub fn of(meeting: &Meeting, offset: Offset) -> Self {
        let (first, from) = local(meeting.starts_at, offset);
        Self {
            title: meeting.title.clone(),
            description: meeting.description.clone(),
            first,
            from,
            minutes: meeting.duration_minutes,
            lead: meeting.lead_minutes,
            channel: meeting.channel.clone(),
            invite_only: meeting.invite_only,
            people: meeting.people.clone(),
            roles: meeting.roles.clone(),
            noted: Some(Noted {
                first,
                from,
                at: meeting.starts_at,
                ahead: offset(meeting.starts_at),
                began: Some(meeting.starts_at),
            }),
        }
    }

    /// The moment that was noted, unless somebody has chosen another day or time since.
    fn chosen(&self) -> Option<Noted> {
        let start = (self.first, self.from);
        self.noted.filter(|it| (it.first, it.from) == start)
    }

    /// Call it when the form is opened or shown again, after each change, and before it is sent. It
    /// notes which moment the start is here. If the clocks are others than when that was noted, such
    /// as after a trip, it shows the same moment by these, and returns true.
    pub fn keep_up(&mut self, offset: Offset) -> bool {
        let chosen = self.chosen();
        let at = self.starts_at(offset);
        let ahead = offset(at);
        // The clocks are compared, and not what they show: a time that they skip stays as it is.
        let is_elsewhere = chosen.is_some_and(|it| it.ahead != ahead);
        if is_elsewhere {
            (self.first, self.from) = local(at, offset);
        }
        self.noted = Some(Noted {
            first: self.first,
            from: self.from,
            at,
            ahead,
            began: self.noted.and_then(|it| it.began),
        });
        is_elsewhere
    }

    /// Whether both start at the same moment. Without that, whether they show the same.
    fn starts_with(&self, other: &Self) -> bool {
        match (self.chosen(), other.chosen()) {
            (Some(own), Some(other)) => own.at == other.at,
            _ => (self.first, self.from) == (other.first, other.from),
        }
    }

    /// What the meeting is once the server has made it of this form.
    pub fn planned(&self) -> Self {
        let named = self.names_people();
        let list = |ids: &[Id]| if named { ids.to_vec() } else { vec![] };
        Self {
            title: self.title.trim().into(),
            description: self.description.trim().into(),
            invite_only: named,
            people: list(&self.people),
            roles: list(&self.roles),
            ..self.clone()
        }
    }

    /// A new meeting was made of `sent`, and somebody has gone on with the form. What this one
    /// changes then, see [`Form::follow`]. Nothing if it is for another place: then it is another
    /// meeting.
    pub fn since(&self, sent: &Self) -> Option<Self> {
        (self.channel == sent.channel).then(|| sent.planned())
    }

    /// Others have made `now` of the meeting that this form began from as `was`. It takes that over
    /// where nothing was changed here, so that saving it undoes nothing of theirs and invites nobody
    /// again. If the same was changed on both sides, this says what, and a person decides.
    ///
    /// Call it after [`Form::keep_up`] and before [`Form::update`], and keep `now` as what the form
    /// begins from.
    pub fn follow(&mut self, was: &Self, now: &Self) -> Option<String> {
        let mut both = vec![];
        for (what, own, was, now) in [
            ("The title", &mut self.title, &was.title, &now.title),
            (
                "The description",
                &mut self.description,
                &was.description,
                &now.description,
            ),
        ] {
            let mut text = own.trim().to_owned();
            let is_contested = follow(&mut text, was, now);
            if text != own.trim() {
                *own = text;
            }
            if is_contested {
                both.push(format!("{what} is “{now}” now."));
            }
        }
        // A day and a time are one start. One of each would be a start that nobody has chosen.
        if self.starts_with(was) {
            (self.first, self.from, self.noted) = (now.first, now.from, now.noted);
        } else {
            if !was.starts_with(now) && !self.starts_with(now) {
                let (day, time) = (now.first, clock(now.from));
                both.push(format!("It starts on {day} at {time} now."));
            }
            if let Some((own, now)) = self.noted.as_mut().zip(now.noted) {
                own.began = now.began;
            }
        }
        if follow(&mut self.minutes, &was.minutes, &now.minutes) {
            both.push(match now.minutes {
                Some(minutes) => format!("The length is {minutes} min now."),
                None => "It has no fixed end now.".to_owned(),
            });
        }
        if follow(&mut self.lead, &was.lead, &now.lead) {
            both.push(format!("People can join {} min before now.", now.lead));
        }
        // There are only two, so nobody can have made something else of it.
        follow(&mut self.invite_only, &was.invite_only, &now.invite_only);
        self.people = merged(&self.people, &was.people, &now.people);
        self.roles = merged(&self.roles, &was.roles, &now.roles);
        (!both.is_empty()).then(|| {
            let both = both.join(" ");
            format!(
                "Somebody else has changed this meanwhile. {both} Save again to put yours in its \
                 place."
            )
        })
    }

    /// Whether people are named one by one, and the others stay out.
    pub fn names_people(&self) -> bool {
        self.invite_only || self.channel.is_none()
    }

    fn starts_at(&self, offset: Offset) -> i64 {
        let start = (self.first, self.from);
        let began = self.noted.and_then(|it| it.began);
        let began = began.filter(|at| local(*at, offset) == start);
        let known = self.chosen().map(|it| it.at).or(began);
        known.unwrap_or_else(|| moment(self.first, self.from, offset).first())
    }

    /// The clocks skip that time, so the meeting starts a bit later. Say so.
    pub fn is_shifted(&self, offset: Offset) -> bool {
        matches!(moment(self.first, self.from, offset), Moment::Skipped(_))
    }

    /// Without the start, because one that is in the past can stay as it is.
    fn check(&self) -> Result<(), &'static str> {
        let title = self.title.trim();
        if title.is_empty() {
            return Err("Give the meeting a title.");
        }
        if title.chars().count() > MAX_TITLE {
            return Err("The title can have at most 120 characters.");
        }
        if title.chars().any(char::is_control) {
            return Err("The title has characters that can’t be shown.");
        }
        let description = self.description.trim();
        if description.chars().count() > MAX_DESCRIPTION {
            return Err("The description can have at most 2,000 characters.");
        }
        if description.chars().any(|c| c.is_control() && c != '\n') {
            return Err("The description has characters that can’t be shown.");
        }
        if !self
            .minutes
            .is_none_or(|minutes| (MIN_DURATION..=MAX_DURATION).contains(&minutes))
        {
            return Err("A meeting lasts from 5 minutes to a day.");
        }
        if !(0..=MAX_LEAD).contains(&self.lead) {
            return Err("People can join at most two hours before the start.");
        }
        if self.names_people() {
            if self.channel.is_none() && self.people.is_empty() && self.roles.is_empty() {
                return Err("Invite at least one person or role.");
            }
            if self.people.len() > MAX_PEOPLE || self.roles.len() > MAX_ROLES {
                return Err("That’s too many invitations. You can invite 200 people and 50 roles.");
            }
        }
        Ok(())
    }

    fn check_start(at: i64, now: i64) -> Result<(), &'static str> {
        if at < now - TOLERANCE {
            return Err("The start has to be in the future.");
        }
        if at > now + MAX_AHEAD_MS {
            return Err("The start has to be within a year.");
        }
        Ok(())
    }

    pub fn create(&self, now: i64, offset: Offset) -> Result<CreateMeeting, &'static str> {
        self.check()?;
        let starts_at = self.starts_at(offset);
        Self::check_start(starts_at, now)?;
        let named = self.names_people();
        let list = |ids: &[Id]| if named { ids.to_vec() } else { vec![] };
        Ok(CreateMeeting {
            title: self.title.trim().into(),
            description: self.description.trim().into(),
            starts_at,
            duration_minutes: self.minutes,
            lead_minutes: Some(self.lead),
            channel: self.channel.clone(),
            people: list(&self.people),
            roles: list(&self.roles),
            invite_only: named,
        })
    }

    /// Only what differs from the meeting as it is now. Nothing if nothing does. First let the form
    /// [follow](Form::follow) the meeting, or this undoes what others have changed.
    pub fn update(
        &self,
        meeting: &Meeting,
        now: i64,
        offset: Offset,
    ) -> Result<Option<UpdateMeeting>, &'static str> {
        self.check()?;
        if self.channel != meeting.channel {
            return Err(STAYS);
        }
        let was = Self::of(meeting, offset);
        let mut here = self.clone();
        here.keep_up(offset);
        let starts_at = here.starts_at(offset);
        let moved = match self.noted {
            // The clocks can show two moments alike.
            Some(_) => starts_at != meeting.starts_at,
            None => (here.first, here.from) != (was.first, was.from),
        };
        let starts_at = moved.then_some(starts_at);
        if let Some(at) = starts_at {
            Self::check_start(at, now)?;
        }
        if self.minutes.is_none() && was.minutes.is_some() {
            return Err("Say how long the meeting lasts.");
        }
        let text = |new: &str, old: &str| (new.trim() != old).then(|| new.trim().to_owned());
        let list = |new: &[Id], old: &[Id]| {
            let differ = new.len() != old.len() || new.iter().any(|id| !old.contains(id));
            (self.names_people() && differ).then(|| new.to_vec())
        };
        let only = self.channel.is_some() && self.invite_only != was.invite_only;
        let update = UpdateMeeting {
            meeting: meeting.id.clone(),
            title: text(&self.title, &was.title),
            description: text(&self.description, &was.description),
            starts_at,
            duration_minutes: self.minutes.filter(|_| self.minutes != was.minutes),
            lead_minutes: (self.lead != was.lead).then_some(self.lead),
            people: list(&self.people, &was.people),
            roles: list(&self.roles, &was.roles),
            invite_only: only.then_some(self.invite_only),
            before_title: None,
            before_description: None,
            before_starts_at: None,
            before_duration_minutes: None,
            before_lead_minutes: None,
            before_people: None,
            before_roles: None,
        };
        // What it goes over, so that the server can say if there is something else by now.
        let update = UpdateMeeting {
            before_title: update.title.is_some().then_some(was.title),
            before_description: update.description.is_some().then_some(was.description),
            before_starts_at: update.starts_at.is_some().then_some(meeting.starts_at),
            before_duration_minutes: update
                .duration_minutes
                .is_some()
                .then(|| was.minutes.unwrap_or_default()),
            before_lead_minutes: update.lead_minutes.is_some().then_some(was.lead),
            before_people: update.people.is_some().then_some(was.people),
            before_roles: update.roles.is_some().then_some(was.roles),
            ..update
        };
        let nothing = UpdateMeeting {
            meeting: meeting.id.clone(),
            title: None,
            description: None,
            starts_at: None,
            duration_minutes: None,
            lead_minutes: None,
            people: None,
            roles: None,
            invite_only: None,
            before_title: None,
            before_description: None,
            before_starts_at: None,
            before_duration_minutes: None,
            before_lead_minutes: None,
            before_people: None,
            before_roles: None,
        };
        Ok((update != nothing).then_some(update))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        calendar::tests::{at, id, meeting},
        day::tests::{berlin, date, utc},
    };
    use serde_json::json;

    fn waiting(of: &Meeting, kind: WaitingKind, state: WaitingState, until: i64) -> Waiting {
        Waiting {
            meeting: of.id.clone(),
            user: id("mira"),
            kind,
            state,
            requested_at: 0,
            expires_at: until,
        }
    }

    #[test]
    fn pages_go_on_when_many_begin_at_once_and_when_nothing_is_over() {
        let (now, start) = (at("2027-06-24", 600), at("2027-06-23", 600));
        let some = |from: i64, name: &str| -> Vec<Meeting> {
            let one = |n| Meeting {
                id: id(&format!("{name}{n}")),
                ..meeting(name, from, 30)
            };
            (0..PAGE).map(one).collect()
        };
        let mut past = Past::default();
        let first = past.question(now);
        assert_eq!((first.until, first.after), (Some(now), None));
        assert!(!past.take(some(start, "a"), now));
        let next = past.question(now);
        assert_eq!((next.until, next.after), (Some(start), Some(id("a49"))));
        assert!(!past.take(some(start, "b"), now));
        assert_eq!(past.all().len(), 100);
        assert!(past.has_more());

        // A page of those that go on says nothing about older ones.
        let mut past = Past::default();
        assert!(past.take(some(now - MINUTE, "live"), now));
        assert_eq!(past.question(now).after, Some(id("live49")));
        assert!(!past.take(vec![meeting("Old", start, 30)], now));
        assert_eq!((past.all().len(), past.has_more()), (1, false));
    }

    #[test]
    fn the_door_decides_as_the_server_does() {
        let start = at("2027-06-24", 600);
        let (opens_at, before) = (start - 5 * MINUTE, start - 60 * MINUTE);
        let invited = meeting("Roadmap", start, 30);
        assert_eq!(door(&invited, None, before), Door::Early { opens_at });
        assert_eq!(door(&invited, None, opens_at), Door::Join);
        assert_eq!(door(&invited, None, invited.ends_at), Door::Over);
        let own = waiting(&invited, WaitingKind::Early, WaitingState::Waiting, start);
        let waits = door(&invited, Some(&own), before);
        assert_eq!(waits, Door::Waits { opens_at });
        assert!(waits.opened(door(&invited, Some(&own), opens_at)));
        assert!(!Door::Early { opens_at }.opened(Door::Join));

        let mut early = invited.clone();
        early.early = true;
        assert_eq!(door(&early, None, before), Door::Join);

        let mut stranger = invited.clone();
        stranger.invited = false;
        let door_of = |state, until, now| {
            let own = waiting(&stranger, WaitingKind::Knock, state, until);
            door(&stranger, Some(&own), now)
        };
        assert_eq!(door(&stranger, None, before), Door::Ask);
        assert_eq!(door_of(WaitingState::Waiting, start, before), Door::Asked);
        assert_eq!(door_of(WaitingState::Admitted, start, before), Door::Join);
        let declined = door_of(WaitingState::Declined, start, before);
        assert_eq!(declined, Door::Declined { until: start });
        assert_eq!(declined.button(), None);
        // What has expired counts no more.
        assert_eq!(door_of(WaitingState::Declined, start, start), Door::Ask);

        let mut cancelled = invited;
        cancelled.status = MeetingStatus::Cancelled;
        assert_eq!(door(&cancelled, None, start), Door::Cancelled);
    }

    #[test]
    fn it_follows_the_stream() {
        let start = at("2027-06-24", 600);
        let (one, two) = (
            meeting("one", start, 30),
            meeting("two", start - 60 * MINUTE, 30),
        );
        let knock = waiting(&one, WaitingKind::Knock, WaitingState::Waiting, start);
        let mut planned = Planned::default();
        assert!(planned.begin(&json!({"meetings": [one, two], "own": [], "waiting": []})));
        let names = |planned: &Planned, now| -> Vec<String> {
            planned.next(now).map(|one| one.id.to_string()).collect()
        };
        assert_eq!(names(&planned, 0), ["two", "one"]);
        assert_eq!(names(&planned, start), ["one"]);

        let change = json!({"meeting": "one", "own": null, "waiting": [knock]});
        assert!(planned.hear("waiting", &change));
        assert_eq!(planned.knocks(start - 1), 1);
        assert_eq!(planned.waiting(&id("one"), start - 1).count(), 1);
        assert_eq!(planned.knocks(start), 0);
        assert_eq!(planned.wake(start), Some(one.ends_at));

        let mut moved = one.clone();
        moved.title = "Later".into();
        assert!(planned.hear("meeting", &json!({"id": "one", "meeting": moved})));
        assert_eq!(planned.get(&id("one")).unwrap().title, "Later");
        assert!(planned.hear("meeting", &json!({"id": "one", "meeting": null})));
        assert_eq!(planned.get(&id("one")), None);
        assert_eq!(planned.knocks(0), 0);
        assert!(!planned.hear("lobby", &json!({})));
        assert!(!planned.hear("meeting", &json!({"id": 7})));
        assert_eq!(names(&planned, 0), ["two"]);
    }

    #[test]
    fn a_note_is_made_once_and_only_with_the_rights() {
        let mut one = meeting("one", at("2027-06-24", 600), 30);
        assert_eq!(Note::of(&one, false, true), None);
        assert_eq!(Note::of(&one, true, false), None);
        assert_eq!(Note::of(&one, true, true), Some(Note::Make));
        one.note = Some(id("n"));
        assert_eq!(Note::of(&one, true, false), Some(Note::Open(id("n"))));
        assert_eq!(Note::of(&one, false, true), None);
        assert!(NOTE_FOR_ALL.contains("Everyone"));

        let mut past = Past::default();
        assert!(!past.replace(&one));
        let mut old = one.clone();
        old.note = None;
        past.take(vec![old], one.ends_at);
        assert!(past.replace(&one));
        assert_eq!(past.get(&one.id).unwrap().note, one.note);
    }

    #[test]
    fn a_new_meeting_is_checked_before_it_is_sent() {
        let now = at("2027-06-24", 540);
        let mut form = Form::new(date("2027-06-24"), 600);
        assert!(form.create(now, &utc).unwrap_err().contains("title"));
        form.title = " Roadmap ".into();
        assert!(form.create(now, &utc).unwrap_err().contains("Invite"));
        form.people = vec![id("mira")];
        let created = form.create(now, &utc).unwrap();
        assert_eq!(created.title, "Roadmap");
        assert_eq!(created.starts_at, now + 60 * MINUTE);
        assert!(created.invite_only);
        // Whoever may join the channel may come, so nobody is on a list.
        form.channel = Some(id("voice"));
        let open = form.create(now, &utc).unwrap();
        assert!(!open.invite_only && open.people.is_empty());
        assert!(form.create(now + 62 * MINUTE, &utc).is_err());
        form.minutes = Some(3);
        assert!(form.create(now, &utc).is_err());
    }

    #[test]
    fn a_change_sends_only_what_changed() {
        let start = at("2027-06-24", 600);
        let meeting = meeting("Roadmap", start, 30);
        let mut form = Form::of(&meeting, &utc);
        // It has begun, and can still get another title.
        let now = start + 10 * MINUTE;
        assert_eq!(form.update(&meeting, now, &utc), Ok(None));
        form.title = "Plan".into();
        form.people.push(id("eli"));
        let update = form.update(&meeting, now, &utc).unwrap().unwrap();
        assert_eq!(update.title.as_deref(), Some("Plan"));
        assert_eq!(update.people.map(|people| people.len()), Some(2));
        // With what was there, for what has changed.
        assert_eq!(update.before_title.as_deref(), Some("Roadmap"));
        assert_eq!(update.before_people.map(|people| people.len()), Some(1));
        assert!(update.before_description.is_none() && update.before_roles.is_none());
        assert_eq!((update.starts_at, update.duration_minutes), (None, None));
        form.from = 60;
        assert!(form.update(&meeting, now, &utc).is_err());
    }

    #[test]
    fn a_form_undoes_nothing_that_others_have_changed() {
        let start = at("2027-06-24", 600);
        let now = start - 60 * MINUTE;
        let mut meeting = meeting("Roadmap", start, 30);
        meeting.people = vec![id("eli"), id("ana")];
        let was = Form::of(&meeting, &utc);
        let mut form = was.clone();
        form.title = "Plan ".into();
        form.people.push(id("theo"));

        // On another device Ana is taken out, Nina is invited, and it takes longer.
        meeting.people = vec![id("eli"), id("nina")];
        meeting.duration_minutes = Some(60);
        let newest = Form::of(&meeting, &utc);
        assert_eq!(form.follow(&was, &newest), None);
        let update = form.update(&meeting, now, &utc).unwrap().unwrap();
        assert_eq!(update.title.as_deref(), Some("Plan"));
        assert_eq!(update.people, Some(vec![id("eli"), id("nina"), id("theo")]));
        assert_eq!(update.duration_minutes, None);

        // Whoever has only changed the title invites nobody.
        let mut form = was.clone();
        form.title = "Plan".into();
        assert_eq!(form.follow(&was, &newest), None);
        let update = form.update(&meeting, now, &utc).unwrap().unwrap();
        assert_eq!((update.people, update.roles), (None, None));

        // The same place in both: somebody decides, and the next try goes on from there.
        meeting.title = "Trail".into();
        let latest = Form::of(&meeting, &utc);
        let words = form.follow(&newest, &latest).unwrap();
        assert!(words.contains("The title is “Trail” now."), "{words}");
        assert_eq!(form.title, "Plan");
        assert_eq!(form.follow(&latest, &latest), None);
    }

    #[test]
    fn a_day_and_a_time_are_one_start() {
        let was = Form::of(&meeting("Roadmap", at("2027-06-24", 600), 30), &utc);
        let hour = Form {
            from: 660,
            ..was.clone()
        };
        let day = Form {
            first: date("2027-06-25"),
            ..was.clone()
        };
        // Whoever comes second is asked, whichever half they have changed.
        for (mine, theirs, words) in [
            (&hour, &day, "It starts on 2027-06-25 at 10:00 now."),
            (&day, &hour, "It starts on 2027-06-24 at 11:00 now."),
        ] {
            let mut form = mine.clone();
            let both = form.follow(&was, theirs).unwrap();
            assert!(both.contains(words), "{both}");
            assert_eq!((form.first, form.from), (mine.first, mine.from));
        }
        // What was changed on one side alone comes as a whole.
        let mut form = was.clone();
        assert_eq!(form.follow(&was, &day), None);
        assert_eq!((form.first, form.from), (day.first, day.from));
        let mut form = hour.clone();
        assert_eq!(form.follow(&was, &hour), None);
        assert_eq!(form.from, 660);
    }

    #[test]
    fn a_start_stays_the_same_moment_in_another_time_zone() {
        // Ten o'clock in London, and in summer that is noon in Berlin.
        let (start, now) = (at("2027-06-24", 600), at("2027-06-24", 0));
        let mut form = Form::new(date("2027-06-24"), 600);
        (form.title, form.people) = ("Roadmap".into(), vec![id("mira")]);
        assert!(!form.keep_up(&utc));
        assert_eq!(form.create(now, &berlin).unwrap().starts_at, start);
        let mut kept: Form = serde_json::from_value(json!(form)).unwrap();
        assert!(kept.keep_up(&berlin));
        assert_eq!((kept.first, kept.from), (date("2027-06-24"), 720));
        assert!(!kept.keep_up(&berlin));
        assert_eq!(kept.create(now, &berlin).unwrap().starts_at, start);
        // What is chosen there is by the clocks there.
        kept.from = 780;
        assert!(!kept.keep_up(&berlin));
        assert_eq!(
            kept.create(now, &utc).unwrap().starts_at,
            start + 60 * MINUTE
        );

        // A change that was written before the trip is only this person's.
        let meeting = meeting("Roadmap", start, 30);
        let was = Form::of(&meeting, &utc);
        let mut form = was.clone();
        form.from = 660;
        form.keep_up(&utc);
        form.keep_up(&berlin);
        let newest = Form::of(&meeting, &berlin);
        assert_eq!(form.follow(&was, &newest), None);
        let update = form.update(&meeting, now, &berlin).unwrap().unwrap();
        assert_eq!(update.starts_at, Some(start + 60 * MINUTE));
        // And whoever has changed nothing changes nothing.
        let mut form = was.clone();
        assert_eq!(form.follow(&was, &newest), None);
        assert_eq!((form.from, form.clone()), (720, newest));
        assert_eq!(form.update(&meeting, now, &berlin), Ok(None));
        assert_eq!(was.update(&meeting, now, &berlin), Ok(None));

        // Berlin skips this time that night. It is said, and nothing changes by itself.
        let mut form = Form::new(date("2027-03-28"), 150);
        assert!(!form.keep_up(&berlin) && !form.keep_up(&berlin));
        assert!(form.from == 150 && form.is_shifted(&berlin));

        // A draft of an older version says nothing about where it was written.
        let mut old = json!(form);
        old.as_object_mut().unwrap().remove("noted");
        assert_eq!(serde_json::from_value::<Form>(old).unwrap().noted, None);
    }

    #[test]
    fn a_start_can_be_in_the_second_of_two_hours() {
        // The clocks in Berlin show half past two twice that night.
        let (first, second) = (at("2027-10-31", 30), at("2027-10-31", 90));
        let now = first - 600 * MINUTE;
        let mut form = Form::at(second, &berlin);
        (form.title, form.people) = ("Roadmap".into(), vec![id("mira")]);
        assert_eq!((form.first, form.from), (date("2027-10-31"), 150));
        for _ in 0..2 {
            assert_eq!(form.create(now, &berlin).unwrap().starts_at, second);
            form.keep_up(&berlin);
        }
        // Whoever goes back to that time means that one.
        form.from = 165;
        form.keep_up(&berlin);
        assert_eq!(
            form.create(now, &berlin).unwrap().starts_at,
            first + 15 * MINUTE
        );
        form.from = 150;
        form.keep_up(&berlin);
        assert_eq!(form.create(now, &berlin).unwrap().starts_at, second);

        // An hour later looks the same after a trip, and is still another start.
        let meeting = meeting("Roadmap", first, 30);
        let was = Form::of(&meeting, &berlin);
        let mut form = Form::of(&meeting, &utc);
        form.from += 60;
        form.keep_up(&utc);
        form.keep_up(&berlin);
        assert_eq!((form.first, form.from), (was.first, was.from));
        assert_eq!(form.follow(&was, &was), None);
        let update = form.update(&meeting, now, &berlin).unwrap().unwrap();
        assert_eq!(update.starts_at, Some(second));
        // And one that nobody has moved stays where it is.
        let late = Meeting {
            starts_at: second,
            ..meeting
        };
        let mut form = Form::of(&late, &berlin);
        form.keep_up(&berlin);
        assert_eq!(form.update(&late, now, &berlin), Ok(None));
    }

    #[test]
    fn a_change_of_time_says_what_it_goes_over() {
        let start = at("2027-06-24", 600);
        let mut meeting = meeting("Roadmap", start, 30);
        let mut form = Form::of(&meeting, &utc);
        (form.from, form.minutes, form.lead) = (660, Some(45), 15);
        let update = form.update(&meeting, start - MINUTE, &utc);
        let update = update.unwrap().unwrap();
        assert_eq!(update.before_starts_at, Some(start));
        assert_eq!(update.before_duration_minutes, Some(30));
        assert_eq!(update.before_lead_minutes, Some(meeting.lead_minutes));
        meeting.duration_minutes = None;
        let update = form.update(&meeting, start - MINUTE, &utc);
        assert_eq!(update.unwrap().unwrap().before_duration_minutes, Some(0));
    }

    #[test]
    fn a_form_for_another_place_changes_no_meeting() {
        let mut sent = Form::new(date("2027-06-24"), 600);
        sent.title = " Roadmap ".into();
        sent.channel = Some(id("hall"));
        // This was chosen before the channel, and nobody is invited in an open one.
        sent.people = vec![id("eli")];
        let mut newer = sent.clone();
        newer.title = "Roof".into();
        let was = newer.since(&sent).unwrap();
        assert_eq!((was.title.as_str(), was.people.len()), ("Roadmap", 0));

        newer.channel = None;
        assert_eq!(newer.since(&sent), None);
        let mut meeting = meeting("Roadmap", at("2027-06-24", 600), 30);
        meeting.channel = Some(id("hall"));
        let now = at("2027-06-24", 540);
        assert_eq!(newer.update(&meeting, now, &utc), Err(STAYS));
    }

    #[test]
    fn it_says_how_things_stand() {
        let start = at("2027-06-24", 600);
        let mut meeting = meeting("Roadmap", start, 30);
        let words = |meeting: &Meeting, now| door(meeting, None, now).words(meeting, now);
        assert_eq!(words(&meeting, start - 65 * MINUTE), "Opens in 1 h");
        assert_eq!(words(&meeting, start - 3 * MINUTE), "Open, starts in 3 min");
        meeting.call = Some(id("call"));
        assert_eq!(words(&meeting, start), "Running now");
        assert!(put_out(1).starts_with("One person"));
        assert!(put_out(3).starts_with("3 people"));
    }

    #[test]
    fn whoever_has_invited_many_still_finds_others() {
        let ids: Vec<Id> = (0..260)
            .map(|at| Id::new(format!("p{at:03}")).unwrap())
            .collect();
        let names: Vec<String> = (0..260).map(|at| format!("Person {at:03}")).collect();
        let people = || ids.iter().zip(names.iter().map(String::as_str));
        let chosen = &ids[..200];
        let one = invitees(people(), chosen, "person 201");
        // All of them can be taken out again.
        assert_eq!(one.chosen.len(), 200);
        assert_eq!(one.found, [(&ids[201], "Person 201")]);
        assert!(!one.more);
        let many = invitees(people(), chosen, "person");
        assert_eq!((many.found.len(), many.more), (40, true));
        assert!(invitees(people(), &[], " ").found.is_empty());
    }
}
