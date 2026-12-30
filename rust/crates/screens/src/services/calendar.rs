//! The calendar: the events in the person's own calendar at Google, and the meetings of the
//! workspace between them. A phone shows every view as a list below its days. This also has the
//! page of one event, the form for one, and which calendars there are.

use aulora_api::{
    calendar::{Calendar, Event, Guest, LIMITED_NOTICE, MAIL_NOTICE, Reach, Role},
    connections::{Access, Service, State},
};
use aulora_client_connections::{
    calendar::{
        Asked, Change, Entry, REMINDERS, Span, View as Days, answer, missing as lacks, plan,
        writable,
    },
    connect::name,
    day::{Date, Offset, clock, local},
    invite::{self, Invite},
    words::length,
};
use aulora_connections::{Letter, Services, Standing, Wish};

use super::{
    Act, Line, Pane, Put, Reply, Text, action,
    event::DRAFT as EVENT,
    may_plan, open,
    seen::{Seen, listed, unread},
    times::DayList,
};
use crate::{
    Numbers,
    alerts::Allowed,
    asking::{Ask, Choice, Pick},
    paper::Paper,
    rows::List,
    view::{Action, Button, Shape, Sign, Spot, View},
};

/// Weeks begin on Monday.
pub(super) const FIRST: u8 = 1;
/// How far someone can jump, in days.
const FAR: i32 = 2 * 365;
const ABOUT: &str = "Connect Google Calendar to see your events here, next to the meetings in \
    Aulora. Nobody else sees them.";
const GONE: &str = "This event isn’t here. It may be gone, or its calendar isn’t shown.";
const SHIFTED: &str = "The clocks skip that time on this day, so it will be a bit later.";
const NOWHERE: &str = "Allow Aulora to change your Google Calendar first.";

/// When something is on one day.
fn hours(day: Date, span: Span, offset: Offset) -> String {
    let whole = || "All day".to_owned();
    let Span::Time(from, to) = span else {
        return whole();
    };
    let ((first, start), (last, end)) = (local(from, offset), local(to, offset));
    // What ends at midnight is over before the next day.
    let last = if end == 0 && last > first {
        last.plus(-1)
    } else {
        last
    };
    match (first == day, last == day) {
        (true, true) if from == to => clock(start),
        (true, true) if start == 0 && end == 0 => whole(),
        (true, true) => format!("{} to {}", clock(start), clock(end)),
        (true, false) if start > 0 => format!("From {}", clock(start)),
        (false, true) if end > 0 => format!("Until {}", clock(end)),
        _ => whole(),
    }
}

/// The addresses in a text that comes from Google, each once. It can be HTML.
fn links(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut rest = text;
    while let Some(at) = rest.find("https://") {
        let tail = &rest[at..];
        let ends = |one: char| one.is_whitespace() || "\"'<>()[]".contains(one);
        let (link, after) = tail.split_at(tail.find(ends).unwrap_or(tail.len()));
        let link = link.trim_end_matches(['.', ',', ';', ':', '!', '?']);
        let link = link.replace("&amp;", "&");
        if link.len() > "https://".len() && !out.contains(&link) {
            out.push(link);
        }
        rest = after;
    }
    out
}

/// When to remind of an event.
fn lead(minutes: Option<u16>) -> String {
    match minutes {
        None => "Never".to_owned(),
        Some(0) => "When it starts".to_owned(),
        Some(minutes) => format!("{minutes} min before"),
    }
}

fn guest(one: &Guest) -> String {
    let said = answer(one.answer);
    let organizer = if one.organizer { ", organizer" } else { "" };
    match one.note.as_deref().unwrap_or_default().trim() {
        "" => format!("{said}{organizer}"),
        note => format!("{said}{organizer}. “{note}”"),
    }
}

/// What Aulora may do there.
pub(super) fn access(services: &Services) -> Option<Access> {
    services.links().active(Service::GoogleCalendar)?.access
}

pub(super) fn calendars(services: &Services) -> &[Calendar] {
    let all = services.calendar().calendars().get();
    all.map_or(&[][..], Vec::as_slice)
}

/// Whether someone can add an event here.
fn may_write(services: &Services) -> bool {
    access(services) == Some(Access::Write) && !writable(calendars(services)).is_empty()
}

const ROUTE: &str = "calendar/event/";

/// Names an event in a notice, as the desktop does.
pub(crate) fn route(entry: &Entry, offset: Offset) -> String {
    let day = match entry.span {
        Span::Days(first, _) => first,
        Span::Time(from, _) => local(from, offset).0,
    };
    format!("{ROUTE}{day}~{}", entry.key.mark())
}

/// The page that such a name leads to.
pub(crate) fn leads_to(route: &str) -> Option<Pane> {
    let (day, mark) = route.strip_prefix(ROUTE)?.split_once('~')?;
    Some(Pane::Event(Date::parse(day)?, mark.to_owned()))
}

/// Whether the notice with this ID is about the event with this mark.
pub(crate) fn is_about(notice: &str, mark: &str) -> bool {
    let end = notice.rsplit_once('~');
    end.is_some_and(|(_, own)| own == mark)
}

/// The days that someone can go to from there.
pub(super) fn seek(
    account: u64,
    (days, on): (Days, Option<Date>),
    today: Date,
    month: Option<Date>,
) -> Pick {
    let all = DayList {
        today,
        chosen: Some(on.unwrap_or(today)),
        from: today.plus(-FAR),
        last: today.plus(FAR),
        near: today,
        set: &|day| {
            let on = Some(day).filter(|day| *day != today);
            action(account, Act::Look(days, on))
        },
        month: &|month| action(account, Act::Seek(Some(month))),
    };
    Pick {
        title: "Go to a day".into(),
        text: None,
        options: all.offer(month),
    }
}

impl Seen<'_> {
    fn has_calendar(&self) -> bool {
        self.is_connected(Service::GoogleCalendar)
    }

    /// Which calendar at Google this is in. Nothing if that isn't known.
    fn calendar_of(&self, event: &Event) -> Option<&Calendar> {
        let mut all = calendars(&self.desk.services).iter();
        all.find(|one| one.id == event.calendar)
    }

    /// Goes to Google for the right to change the calendar.
    fn allowing(&self) -> Button {
        let ask = self.connecting(Service::GoogleCalendar, Access::Write, "Allow changes");
        Button::main(ask, "Allow changes")
    }

    // The days.

    fn sights(&self, days: Days, on: Option<Date>) -> Action {
        let options = Days::ALL.map(|one| {
            let mut choice = Choice::new(one.name(), one == days, self.act(Act::Look(one, on)));
            choice.detail = match one {
                Days::Day => "One day",
                Days::Week => "Monday to Sunday",
                Days::Month => "With the days that fill its weeks",
                Days::Agenda => "The next 30 days",
            }
            .to_owned();
            choice
        });
        let pick = Pick {
            title: "Show".into(),
            text: None,
            options: options.into(),
        };
        Action::Pick(self.account.number, Box::new(pick))
    }

    /// One row on one of its days.
    fn entry(&self, day: Date, one: &Entry, list: &mut List<'_>) {
        let mark = one.key.mark();
        let key = format!("{day} {mark}");
        let mut about = vec![hours(day, one.span, self.offset)];
        let to = if let Some(meeting) = &one.meeting {
            let door = self.door(meeting).words(meeting, self.now);
            about.extend(["Meeting".to_owned(), door]);
            Pane::Meeting(meeting.id.clone())
        } else {
            Pane::Event(day, mark)
        };
        if let Some(event) = one.event.as_ref().filter(|_| one.meeting.is_none()) {
            let place = event.location.as_deref().and_then(|text| {
                let mut lines = text.lines().map(str::trim);
                lines.find(|line| !line.is_empty())
            });
            about.extend(place.map(str::to_owned));
            about.extend(self.calendar_of(event).map(|own| own.name.clone()));
        }
        if one.declined {
            about.push("Declined".into());
        } else if one.open {
            about.push("Not confirmed".into());
        }
        let to = self.act(Act::Open(to));
        let row = list.tap(&key, one.title.clone(), about.join(" · "), to, "Open");
        row.color.clone_from(&one.color);
    }

    /// Changes that Google doesn't have yet, or that were refused. Nobody may think that they
    /// are done.
    fn on_the_way<'l>(&self, all: impl Iterator<Item = &'l Letter>, list: &mut List<'_>) {
        for (at, letter) in all.enumerate() {
            if at == 0 {
                list.heading("On the way to Google Calendar");
            }
            let op = &letter.op;
            let words = letter.standing.words();
            list.row(&format!("letter {op}"), letter.wish.words(), words);
            if matches!(letter.standing, Standing::Refused(_)) {
                self.refused(letter, list);
            }
        }
    }

    /// What isn't in the list although it may be in the calendar.
    fn missing(&self, range: (i64, i64), list: &mut List<'_>) {
        let there = self.desk.services.calendar().events(range);
        let Some(there) = there.and_then(|there| there.get()) else {
            return;
        };
        if let Some(words) = lacks(there, range, self.today(), self.offset) {
            list.row("missing", "", words);
        }
        if there.events.iter().any(|event| event.incomplete) {
            let words = "Some repeating events have rules that Aulora doesn’t know, so other \
                times are missing here.";
            list.row("odd", "", words);
        }
    }

    pub fn calendar(&self, numbers: &mut Numbers, days: Days, on: Option<Date>) -> View {
        let number = self.account.number;
        let services = &self.desk.services;
        let (today, offset) = (self.today(), self.offset);
        let day = on.unwrap_or(today);
        let range = days.range(day, FIRST, offset);
        let mut list = self.list(numbers, "calendar");
        let step = |by: i32| {
            let to = days.step(day, by);
            (
                days.title(to, FIRST),
                self.act(Act::Look(days, Some(to).filter(|to| *to != today))),
            )
        };
        list.tap("show", "Show", days.name(), self.sights(days, on), "Choose");
        if on.is_some_and(|on| on != today) {
            let back = self.act(Act::Look(days, None));
            list.tap("today", "Back to today", "", back, "Show");
        }
        let (words, to) = step(-1);
        list.tap("earlier", "Earlier", words, to, "Show");
        if !self.has_calendar() && services.links().all().get().is_some() {
            list.row("about", "", ABOUT);
        }
        let letters = services.letters().iter();
        self.on_the_way(letters.filter(|one| !one.wish.is_comment()), &mut list);
        self.missing(range, &mut list);

        let entries =
            services
                .calendar()
                .entries(range, services.meetings().planned().all(), offset);
        let mut is_empty = true;
        for plan in plan(&entries, days.days(day, FIRST), offset) {
            if plan.is_empty() {
                continue;
            }
            is_empty = false;
            let date = plan.date;
            let title = date.near(today);
            list.row(&format!("day {date}"), title, "").is_heading = true;
            for piece in plan.pieces() {
                self.entry(date, &entries[piece.entry], &mut list);
            }
        }
        list.heading("More");
        let (words, to) = step(1);
        list.tap("later", "Later", words, to, "Show");
        let seek = self.act(Act::Seek(None));
        list.tap("seek", "Go to a day", "", seek, "Choose");
        if self.has_calendar() {
            let to = open(number, Pane::Calendars);
            list.tap("calendars", "Calendars and reminders", "", to, "Open");
        }

        let title = days.title(day, FIRST);
        let mut view = listed(title, Some(Spot::Calendar(number)), list);
        let buttons = &mut view.shape.buttons;
        if self.desk.has_event() {
            let on = self.act(Act::NewEvent(None));
            buttons.push(Button::main(on, "Go on with your event"));
        } else if may_write(services) {
            let new = self.act(Act::NewEvent(on));
            buttons.push(Button::main(new, "New event"));
        }
        if self.has_calendar() {
            buttons.push(Button::other(self.act(Act::Refresh), "Refresh"));
        } else {
            buttons.extend(self.connect_button(Service::GoogleCalendar));
        }
        let nothing = is_empty.then(|| "Nothing is planned in these days.".to_owned());
        view.status = self.calendar_age(range).or(nothing);
        view
    }

    /// How old the events are, or why there are none to see. Nothing if they are as new as they
    /// can be.
    fn calendar_age(&self, range: (i64, i64)) -> Option<String> {
        let services = &self.desk.services;
        let links = services.links();
        if !self.has_calendar() {
            let all = links.all();
            if all.get().is_none() {
                return self.old(all.at(), all.is_loading(), all.problem());
            }
            let own = links.get(Service::GoogleCalendar);
            let is_lost = own.is_some_and(|own| own.state == State::Lost);
            let lost = is_lost.then(|| {
                let service = name(Service::GoogleCalendar);
                format!("{service} has ended the connection.")
            });
            return self.stage().map(str::to_owned).or(lost);
        }
        let there = services.calendar().events(range);
        let Some(there) = there else {
            return self.old(None, true, None);
        };
        let age = self.old(there.at(), there.is_loading(), there.problem());
        let is_missing = there.get().is_none();
        age.or_else(|| is_missing.then(|| "Loading…".into()))
    }

    // One event.

    /// A text from Google. What it links to can be opened, such as a call somewhere else.
    fn plain(&self, key: &str, title: &str, text: &str, list: &mut List<'_>) {
        let links = links(text);
        let row = list.row(key, title, text.trim());
        if !links.is_empty() {
            row.tap = Some((self.act(Act::Links(links)), "Open the link"));
        }
    }

    pub fn event(&self, numbers: &mut Numbers, day: Date, mark: &str) -> View {
        let services = &self.desk.services;
        let (today, offset) = (self.today(), self.offset);
        let mut list = self.list(numbers, format!("event {day} {mark}"));
        let range = self
            .desk
            .range(&Pane::Event(day, mark.into()), today, offset);
        let age = range.and_then(|range| self.calendar_age(range));
        let Some(one) = self.desk.entry(day, mark, today, offset) else {
            let mut view = listed("Event", None, list);
            view.status = Some(age.unwrap_or_else(|| GONE.into()));
            if self.has_calendar() {
                let again = self.act(Act::Refresh);
                view.shape.buttons.push(Button::other(again, "Refresh"));
            }
            return view;
        };
        let lasts = match one.span {
            Span::Time(from, to) if to > from => length(to - from),
            _ => String::new(),
        };
        list.row("when", one.span.words(today, offset), lasts);
        if one.declined {
            list.row("answer", "You declined", "");
        } else if one.open {
            list.row("answer", "Not confirmed yet", "");
        }
        let Some(event) = &one.event else {
            // A meeting has a page of its own.
            return listed(one.title.clone(), None, list);
        };
        let filled = |text: &Option<String>| {
            let text = text.clone().unwrap_or_default();
            Some(text).filter(|text| !text.trim().is_empty())
        };
        if let Some(place) = filled(&event.location) {
            self.plain("place", "Where", &place, &mut list);
        }
        if let Some(own) = self.calendar_of(event) {
            let row = list.row("calendar", "Calendar", own.name.clone());
            row.color.clone_from(&own.color);
        }
        if let Some(text) = filled(&event.description) {
            list.heading("About");
            self.plain("text", "", &text, &mut list);
        }
        if !event.guests.is_empty() {
            list.heading("Guests");
        }
        for (at, one) in event.guests.iter().enumerate() {
            let title = one.name.clone().unwrap_or_else(|| one.email.clone());
            list.row(&format!("guest {at}"), title, guest(one));
        }
        let own = services
            .letters()
            .iter()
            .filter(|letter| match &letter.wish {
                Wish::Update {
                    calendar,
                    event: id,
                    at,
                    reach,
                    ..
                }
                | Wish::Delete {
                    calendar,
                    event: id,
                    at,
                    reach,
                    ..
                }
                | Wish::Respond {
                    calendar,
                    event: id,
                    at,
                    reach,
                    ..
                } => invite::concerns(event, (calendar, id), at.as_ref(), *reach),
                Wish::Create { .. } | Wish::Comment { .. } => false,
            });
        self.on_the_way(own, &mut list);
        self.inviting(event, (day, mark), &mut list);
        self.changing(&one, event, (day, mark), &mut list);
        let mut view = listed(one.title.clone(), None, list);
        let allows = Change::of(event, access(services)) == Change::Allow;
        if allows || Invite::of(event, access(services)) == Invite::Allow {
            view.shape.buttons.push(self.allowing());
        }
        view.status = self.stage().map(str::to_owned).or(age);
        view
    }

    /// The three answers to an invitation, and which of them it is.
    fn inviting(&self, event: &Event, (day, mark): (Date, &str), list: &mut List<'_>) {
        let can = match Invite::of(event, access(&self.desk.services)) {
            Invite::No => return,
            Invite::Allow => false,
            Invite::Yes => true,
        };
        list.heading("Do you come?");
        if !can {
            list.row("answer allow", "", "Allow changes first to answer here.");
            return;
        }
        let now = invite::own(event).map(|own| own.answer);
        for (answer, words) in invite::ANSWERS {
            let to = self.act(Act::Answers(day, mark.into(), answer));
            let row = list.tap(&format!("answer {words}"), words, "", to, "Answer");
            row.check = Some(now == Some(answer));
        }
    }

    /// The answer that someone gives. Its note is written above.
    pub fn reply(&self, numbers: &mut Numbers) -> View {
        let services = &self.desk.services;
        let Some(own) = &self.desk.reply else {
            return unread("Your answer");
        };
        let mut list = self.list(numbers, "reply");
        let put = |reply: Reply| self.act(Act::Reply(reply));
        for (answer, words) in invite::ANSWERS {
            let to = put(Reply::Answer(answer));
            let row = list.tap(&format!("reply {words}"), words, "", to, "Choose");
            row.check = Some(own.answer == answer);
        }
        let reaches = invite::answerable(&own.event);
        if !reaches.is_empty() {
            list.heading("For");
        }
        for reach in reaches {
            let words = invite::reach(*reach);
            let to = put(Reply::Reach(*reach));
            let row = list.tap(&format!("reach {words}"), words, "", to, "Choose");
            row.check = Some(own.reach == *reach);
        }
        list.heading("Mail");
        let turn = put(Reply::Notify(!own.notify));
        let words = invite::TELL_ORGANIZER;
        let row = list.tap("reply notify", words, MAIL_NOTICE, turn, "Change");
        row.check = Some(own.notify);
        row.sign = Sign::Switch;
        let offline = (!services.is_online()).then(|| {
            let words = "You’re offline. It is sent to Google once you’re connected.";
            words.to_owned()
        });
        View {
            shape: Shape {
                title: "Do you come?".into(),
                goes_back: true,
                paper: Some((self.account.number, Paper::Services(Text::Reply))),
                ..Shape::default()
            },
            status: offline,
            busy: false,
            rows: list.rows,
        }
    }

    /// Asks before something is deleted. Google writes to the guests only if someone wants that.
    fn deleting(
        &self,
        one: &Entry,
        event: &Event,
        (day, mark): (Date, &str),
        reach: Option<Reach>,
    ) -> Action {
        let account = self.account.number;
        let delete = |tells| {
            let reach = reach.unwrap_or_default();
            self.act(Act::DeleteEvent(
                day,
                mark.into(),
                Asked::of(event),
                reach,
                tells,
            ))
        };
        let title = format!("Delete “{}”?", one.title);
        let text = match reach {
            None => "It goes from Google Calendar too.",
            Some(_) => invite::delete(reach),
        };
        if invite::has_guests(event) {
            let pick = Pick {
                title,
                text: Some(format!("{text} {MAIL_NOTICE}")),
                options: vec![
                    Choice::new("Delete and tell the guests", false, delete(true)),
                    Choice::new("Delete without a mail", false, delete(false)),
                ],
            };
            Action::Pick(account, Box::new(pick))
        } else {
            let ask = Ask {
                title,
                text: text.into(),
                word: "Delete".into(),
                is_danger: true,
                then: delete(false),
            };
            Action::Ask(account, Box::new(ask))
        }
    }

    /// What someone can do with an event, and why not more.
    fn changing(&self, one: &Entry, event: &Event, (day, mark): (Date, &str), list: &mut List<'_>) {
        list.heading("What you can do");
        let change = Change::of(event, access(&self.desk.services));
        if let Some(why) = change.why_not() {
            list.row("why", "", why);
        }
        if change == Change::Yes {
            let to = self.act(Act::ChangeEvent(day, mark.into()));
            list.tap("change", "Change", "", to, "Change");
            let ask = if event.reaches.is_empty() {
                self.deleting(one, event, (day, mark), None)
            } else {
                let options = event.reaches.iter().map(|reach| {
                    let then = self.deleting(one, event, (day, mark), Some(*reach));
                    Choice::new(invite::reach(*reach), false, then)
                });
                let pick = Pick {
                    title: format!("Delete “{}”?", one.title),
                    text: None,
                    options: options.collect(),
                };
                Action::Pick(self.account.number, Box::new(pick))
            };
            list.tap("delete", "Delete", "", ask, "Delete").is_danger = true;
        }
        let is_ahead = matches!(one.span, Span::Time(from, _) if from > self.now);
        if is_ahead && may_plan(self.account) {
            let to = self.act(Act::MeetAt(day, mark.into()));
            let words = "Plan a meeting at this time";
            list.tap("meet", words, "In Aulora", to, "Plan");
        }
        if let Some(url) = &event.url {
            let to = self.act(Act::Browse(url.clone()));
            list.tap("there", "Open in Google Calendar", "", to, "Open");
        }
    }

    // The form.

    pub fn event_form(&self, numbers: &mut Numbers) -> View {
        let services = &self.desk.services;
        let Some(writing) = &self.desk.event else {
            if let Some(view) = self.unknown("New event", EVENT, numbers) {
                return view;
            }
            let mut view = unread("New event");
            if access(services).is_some() && !may_write(services) {
                view.status = Some(NOWHERE.into());
            }
            return view;
        };
        let rough = &writing.rough;
        let (times, is_new) = (&rough.form.times, rough.of.is_none());
        let today = self.today();
        let mut list = self.list(numbers, "event form");
        if let Some(words) = rough.form.before(today, self.offset) {
            list.row("before", "What you change", words);
        }
        if !rough.reaches.is_empty() {
            list.heading("What changes");
        }
        for reach in &rough.reaches {
            let words = invite::reach(*reach);
            let to = self.act(Act::Put(Put::Reach(*reach)));
            let row = list.tap(&format!("reach {words}"), words, "", to, "Choose");
            row.check = Some(rough.reach == *reach);
        }
        let moves = rough.form.moves(self.offset);
        if let Some(words) = invite::besides(rough.reach, moves, rough.guests) {
            list.row("besides", "", words);
        }
        if !rough.reaches.is_empty() {
            list.heading("When");
        }
        let whole = self.act(Act::Put(Put::Whole(!times.whole)));
        let row = list.tap("whole", "Whole days", "", whole, "Change");
        row.check = Some(times.whole);
        row.sign = Sign::Switch;
        let mut line = |key: &str, title: &str, detail: String, line: Line| {
            list.tap(key, title, detail, self.act(Act::Offer(line)), "Change");
        };
        line(
            "first",
            "First day",
            times.first.near(today),
            Line::First(None),
        );
        if !times.whole {
            line("from", "Starts at", clock(times.from), Line::Start(None));
        }
        line("last", "Last day", times.last.near(today), Line::Last(None));
        if !times.whole {
            line("to", "Ends at", clock(times.to), Line::End(None));
        }
        if rough.form.is_shifted(self.offset) {
            list.row("shifted", "", SHIFTED);
        }
        let all = calendars(services);
        let own = all.iter().find(|one| one.id == rough.calendar);
        let own = own.map(|one| (one.name.clone(), one.color.clone()));
        let (title, color) = own.unwrap_or_else(|| ("Unknown".into(), None));
        let row = list.row("calendar", "Calendar", title);
        row.color = color;
        // It can't go to another one afterwards.
        if is_new && writable(all).len() > 1 {
            row.tap = Some((self.act(Act::Offer(Line::Calendar)), "Change"));
        }
        if rough.guests {
            let turn = self.act(Act::Put(Put::Notify(!rough.notify)));
            let words = invite::TELL_GUESTS;
            let row = list.tap("notify", words, MAIL_NOTICE, turn, "Change");
            row.check = Some(rough.notify);
            row.sign = Sign::Switch;
        }
        let offline = (!services.is_online()).then(|| {
            let words = "You’re offline. It is saved in Google Calendar once you’re connected.";
            words.to_owned()
        });
        let title = if is_new {
            "New event"
        } else {
            "Change the event"
        };
        View {
            shape: Shape {
                title: title.into(),
                goes_back: true,
                paper: Some((self.account.number, Paper::Services(Text::Event))),
                ..Shape::default()
            },
            status: writing.problem.clone().or(offline),
            busy: false,
            rows: list.rows,
        }
    }

    // Which calendars are shown, and when to remind.

    pub fn calendars(&self, numbers: &mut Numbers) -> View {
        let number = self.account.number;
        let agenda = self.desk.services.calendar();
        let mut list = self.list(numbers, "calendars");
        let known = agenda.calendars();
        if self.has_calendar() {
            list.heading("Shown in Aulora");
            for one in known.get().into_iter().flatten() {
                let note = if one.needs_access {
                    "Connect Google Calendar again to see when others are busy."
                } else if one.selected && one.synced_at.is_none() {
                    "It is being read from Google for the first time."
                } else if one.selected && one.limited {
                    LIMITED_NOTICE
                } else if one.role == Role::FreeBusy {
                    "It only says when somebody is busy."
                } else {
                    ""
                };
                let turn = self.act(Act::SelectCalendar(one.id.clone(), !one.selected));
                let key = format!("calendar {}", one.id);
                let row = list.tap(&key, one.name.clone(), note, turn, "Change");
                row.check = Some(one.selected);
                row.sign = Sign::Switch;
                row.color.clone_from(&one.color);
            }
            list.heading("Remind me of events");
            let words = "This phone reminds you of the events of the next two days, also while \
                Aulora is closed. Open Aulora now and then, so that it knows of new ones. Its own \
                meetings are announced on all of your devices.";
            list.row("where", "", words);
            if !self.is_iphone {
                let words = "A reminder can come up to ten minutes early, or late if nobody has \
                    touched the phone for long.";
                list.row("early", "", words);
            }
            let is_off = matches!(self.allowed, Allowed::No | Allowed::NotAsked);
            if is_off && agenda.reminder().is_some() {
                let words = "Without them, nothing can remind you";
                let to = Action::AllowNotices;
                list.tap("allow", "Turn on notifications", words, to, "Choose");
            }
            for minutes in REMINDERS.into_iter().map(Some).chain([None]) {
                let words = lead(minutes);
                let set = self.act(Act::Remind(minutes));
                let row = list.tap(&format!("remind {words}"), words, "", set, "Choose");
                row.check = Some(agenda.reminder() == minutes);
                row.sign = Sign::One;
            }
        }
        list.heading("Google Calendar");
        let to = open(number, Pane::Connections);
        list.tap("accounts", "Connected accounts", "", to, "Open");
        let mut view = listed("Calendars and reminders", None, list);
        if access(&self.desk.services) == Some(Access::Read) {
            view.shape.buttons.push(self.allowing());
        }
        let age = || self.old(known.at(), known.is_loading(), known.problem());
        let age = self.has_calendar().then(age).flatten();
        view.status = self.stage().map(str::to_owned).or(age);
        view
    }
}

#[cfg(test)]
mod tests {
    use aulora_client_connections::day::{HOUR, start_of};

    use super::*;

    #[test]
    fn a_long_event_says_what_it_takes_of_each_day() {
        let day = |text: &str| Date::parse(text).unwrap();
        let utc: Offset = &|_| 0;
        let first = day("2027-03-01");
        let at = |hours: i64| start_of(first, utc) + hours * HOUR;
        let words = |day: &str, from, to| {
            let day = Date::parse(day).unwrap();
            hours(day, Span::Time(at(from), at(to)), utc)
        };
        assert_eq!(words("2027-03-01", 9, 10), "09:00 to 10:00");
        assert_eq!(words("2027-03-01", 9, 9), "09:00");
        // Midnight belongs to the day before.
        assert_eq!(words("2027-03-01", 23, 24), "23:00 to 00:00");
        assert_eq!(words("2027-03-01", 0, 24), "All day");
        assert_eq!(words("2027-03-01", 22, 50), "From 22:00");
        assert_eq!(words("2027-03-02", 22, 50), "All day");
        assert_eq!(words("2027-03-03", 22, 50), "Until 02:00");
        assert_eq!(hours(first, Span::Days(first, first), utc), "All day");
    }

    #[test]
    fn a_link_from_google_can_be_opened() {
        let text = "<a href=\"https://meet.example.org/a?b=1&amp;c=2\">Join</a>, or see \
            https://example.org/plan. Again: (https://example.org/plan) https://";
        let expected = [
            "https://meet.example.org/a?b=1&c=2",
            "https://example.org/plan",
        ];
        assert_eq!(links(text), expected);
        assert!(links("Room 4").is_empty());
    }
}
