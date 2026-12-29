//! The screens of planned meetings: which ones there are, one of them with its door, and the
//! form with everything below its texts.

use aulora_api::{
    Code, Id,
    access::Section,
    calendar::COPY_NOTICE,
    connections::{Access, Service},
    meetings::{Meeting, MeetingStatus, WaitingKind},
};
use aulora_client_connections::{
    day::{clock, local},
    meeting::{Door, NOTE_FOR_ALL, Note},
    words::as_of,
};

use super::{
    Act, Choose, Pane, Set, Text, may_make_notes, may_plan, open,
    plan::{DRAFT, Plan, lasts, lead},
    profile,
    seen::{Seen, listed, unread},
};
use crate::{
    Numbers,
    asking::Ask,
    before::transcribed,
    notes,
    paper::Paper,
    people::{choice, choice_state, face},
    rows::List,
    sections::is_there,
    view::{Action, Button, Kind, Shape, Sign, Spot, View},
};

const GONE: &str = "This meeting isn’t here. It may be gone, or not for you.";
const SHIFTED: &str = "The clocks skip that time on this day, so it will be a bit later.";

impl Seen<'_> {
    /// Why there are none to see, or how old they are.
    fn age(&self) -> Option<String> {
        let services = &self.desk.services;
        let meetings = services.meetings();
        if let Some(why) = meetings.closed() {
            return Some(why.message.clone());
        }
        if meetings.is_live() {
            return None;
        }
        let is_online = services.is_online();
        match meetings.at() {
            None if is_online || services.is_reading() => Some("Loading…".into()),
            None => Some("You’re offline, and the meetings aren’t here yet.".into()),
            Some(_) if is_online => None,
            at => {
                let age = as_of(at, self.now, self.offset);
                Some(format!("You’re offline. {age}."))
            }
        }
    }

    /// From when to when, without the day on which it starts.
    fn times(&self, one: &Meeting) -> String {
        let (day, from) = local(one.starts_at, self.offset);
        let start = clock(from);
        if one.duration_minutes.is_none() {
            // The server ends it at some time, which nobody has chosen.
            return start;
        }
        let (last, to) = local(one.ends_at, self.offset);
        if last == day {
            format!("{start} to {}", clock(to))
        } else {
            format!("{start} to {}, {}", last.near(self.today()), clock(to))
        }
    }

    pub(super) fn door(&self, one: &Meeting) -> Door {
        let planned = self.desk.services.meetings().planned();
        // One of the past ones isn't among them.
        let known = planned.door(&one.id, self.now);
        known.unwrap_or(match one.status {
            MeetingStatus::Cancelled => Door::Cancelled,
            _ => Door::Over,
        })
    }

    /// One row for each, below the day on which it starts.
    fn days<'m>(&self, meetings: impl Iterator<Item = &'m Meeting>, list: &mut List<'_>) {
        let planned = self.desk.services.meetings().planned();
        let mut before = None;
        for one in meetings {
            let day = local(one.starts_at, self.offset).0;
            if before.replace(day) != Some(day) {
                let title = day.near(self.today());
                list.row(&format!("day {day}"), title, "").is_heading = true;
            }
            let mut about = vec![self.times(one), self.door(one).words(one, self.now)];
            match planned.waiting(&one.id, self.now).count() {
                0 => {}
                1 => about.push("1 person waits".into()),
                many => about.push(format!("{many} people wait")),
            }
            let to = self.act(Act::Open(Pane::Meeting(one.id.clone())));
            let key = format!("meeting {}", one.id);
            list.tap(&key, one.title.clone(), about.join(" · "), to, "Open");
        }
    }

    pub fn coming(&self, numbers: &mut Numbers) -> View {
        let number = self.account.number;
        let meetings = self.desk.services.meetings();
        let mut list = self.list(numbers, "meetings");
        self.days(meetings.planned().next(self.now), &mut list);
        let is_empty = list.rows.is_empty();
        if meetings.closed().is_none() {
            let past = open(number, Pane::Past);
            list.tap("past", "Past meetings", "", past, "Open");
        }
        let mut view = listed("Meetings", Some(Spot::Meetings(number)), list);
        if meetings.closed().is_none() && may_plan(self.account) {
            let words = if self.desk.has_draft() {
                "Go on with your draft"
            } else {
                "Plan a meeting"
            };
            view.shape
                .buttons
                .push(Button::main(self.act(Act::Plan), words));
        }
        let nothing = is_empty.then(|| "No meeting is planned.".to_owned());
        view.status = self.age().or(nothing);
        view
    }

    pub fn past(&self, numbers: &mut Numbers) -> View {
        let number = self.account.number;
        let meetings = self.desk.services.meetings();
        let mut list = self.list(numbers, "past meetings");
        self.days(meetings.past().iter(), &mut list);
        let is_empty = list.rows.is_empty();
        if meetings.has_older() && !meetings.is_loading_past() {
            let more = self.act(Act::ReadPast { older: true });
            list.tap("more", "Show older ones", "", more, "Show");
        } else if meetings.past_problem().is_some() {
            let again = self.act(Act::ReadPast { older: false });
            list.tap("again", "Try again", "", again, "Load");
        }
        let mut view = listed("Past meetings", Some(Spot::Past(number)), list);
        view.status = if meetings.is_loading_past() {
            Some("Loading…".into())
        } else if let Some(problem) = meetings.past_problem() {
            Some(problem.message.clone())
        } else if !self.desk.services.is_online() {
            Some("You’re offline, so older ones can’t be loaded.".into())
        } else {
            is_empty.then(|| "No meeting is over yet.".into())
        };
        view
    }

    /// The way in, or out of the line in front of it.
    fn way_in(&self, one: &Meeting, door: Door) -> Option<Button> {
        if self.is_here {
            let back = Action::OpenCall(self.account.number);
            return Some(Button::main(back, "Back to the meeting"));
        }
        let (id, words) = (one.id.clone(), door.button()?);
        Some(match door {
            Door::Join => Button::main(self.act(Act::Join(id)), words),
            Door::Waits { .. } | Door::Asked => {
                Button::other(self.act(Act::StopWaiting(id)), words)
            }
            _ => Button::main(self.act(Act::Wait(id)), words),
        })
    }

    pub fn meeting(&self, numbers: &mut Numbers, id: &Id) -> View {
        let services = &self.desk.services;
        let meetings = services.meetings();
        let mut list = self.list(numbers, format!("meeting {id}"));
        let Some(one) = meetings.get(id) else {
            let mut view = listed("Meeting", None, list);
            let search = meetings.search(id);
            let problem = search.and_then(|search| search.problem());
            // Nobody says whether there is none, or whether this person may not see it.
            let is_refused = |code| matches!(code, Code::Denied | Code::NotFound);
            let status = match (self.age(), problem) {
                (Some(age), _) => age,
                (None, None) => "Loading…".into(),
                (None, Some(why)) if is_refused(why.code) => GONE.into(),
                (None, Some(why)) => {
                    let again = self.act(Act::Refresh);
                    view.shape.buttons.push(Button::main(again, "Try again"));
                    why.message.clone()
                }
            };
            view.status = Some(status);
            return view;
        };
        let door = self.door(one);
        let is_live = !matches!(door, Door::Over | Door::Cancelled);
        let day = local(one.starts_at, self.offset).0;
        let when = format!("{}, {}", day.near(self.today()), self.times(one));
        list.row("when", when, lasts(one.duration_minutes));
        list.row("door", door.words(one, self.now), "");
        if is_live {
            transcribed(self.call, &mut list);
        }
        self.place(one, &mut list);
        list.row("by", "Planned by", self.called(&one.created_by));
        let about = one.description.trim();
        if !about.is_empty() {
            list.heading("About");
            list.row("about", "", about);
        }
        self.note(one, &mut list);
        self.at_door(one, &mut list);
        self.invited(one, &mut list);
        if is_live {
            self.copy(one, &mut list);
        }
        if is_live && one.hosts {
            self.hosting(one, &mut list);
        }
        let mut view = listed(one.title.clone(), None, list);
        view.shape.buttons.extend(self.way_in(one, door));
        view.status = self.age();
        view
    }

    /// The way to its note, also once it is over. Whoever may see notes can read it without being
    /// invited, and that stands there before the first word.
    fn note(&self, one: &Meeting, list: &mut List<'_>) {
        let sees = is_there(self.account, Section::Notes);
        let Some(note) = Note::of(one, sees, may_make_notes(self.account)) else {
            return;
        };
        let words = note.words();
        match note {
            Note::Open(id) => {
                let to = notes::Act::Open(notes::Pane::Note(id));
                let to = Action::Notes(self.account.number, to);
                list.tap("note", words, "", to, "Open");
            }
            Note::Make if self.desk.makes_note() => {
                list.row("note", words, "It is being made…");
            }
            Note::Make => {
                let make = self.act(Act::MakeNote(one.id.clone()));
                list.tap("note", words, NOTE_FOR_ALL, make, "Make");
            }
        }
    }

    fn place(&self, one: &Meeting, list: &mut List<'_>) {
        let lists = &self.account.lists;
        let Some(id) = &one.channel else {
            list.row("where", "Where", "In a room of its own");
            return;
        };
        match lists.channel(id) {
            Some(channel) => {
                let to = Action::OpenChannel(self.account.number, id.clone());
                list.tap("where", "Where", lists.title(channel), to, "Open");
            }
            None => {
                list.row("where", "Where", "A channel that you can’t see");
            }
        }
    }

    /// Everyone who waits for an answer, with the two that there are. Only hosts see anyone.
    fn at_door(&self, one: &Meeting, list: &mut List<'_>) {
        let planned = self.desk.services.meetings().planned();
        let mut waits = planned.waiting(&one.id, self.now).peekable();
        if waits.peek().is_none() {
            return;
        }
        list.heading("At the door");
        let mut early = 0;
        for waiting in waits {
            let user = &waiting.user;
            let name = self.called(user);
            let about = match waiting.kind {
                WaitingKind::Early => "Is early",
                WaitingKind::Knock => "Asks to join",
            };
            early += usize::from(waiting.kind == WaitingKind::Early);
            list.row(&format!("waits {user}"), name, about).face =
                Some(face(self.account, self.people, user, name));
            let answer = |welcome: bool| {
                self.act(Act::Answer {
                    meeting: one.id.clone(),
                    user: user.clone(),
                    welcome,
                })
            };
            let words = format!("Let {name} in");
            list.tap(&format!("admit {user}"), words, "", answer(true), "Let in");
            let words = format!("Turn {name} away");
            let row = list.tap(
                &format!("decline {user}"),
                words,
                "",
                answer(false),
                "Turn away",
            );
            row.is_danger = true;
        }
        if early > 1 {
            let all = self.act(Act::AdmitEarly(one.id.clone()));
            list.tap("early", "Let everyone in who is early", "", all, "Let in");
        }
    }

    fn invited(&self, one: &Meeting, list: &mut List<'_>) {
        list.heading("Invited");
        if !one.invite_only {
            let words = "Everyone who can join the channel";
            list.row("everyone", words, "");
            return;
        }
        let lists = &self.account.lists;
        let roles = lists.roles().iter();
        for role in roles.filter(|role| one.roles.contains(&role.id)) {
            let title = format!("Everyone with {}", role.name);
            let row = list.row(&format!("role {}", role.id), title, "");
            row.color.clone_from(&role.color);
        }
        for user in &one.people {
            let name = self.called(user);
            let to = profile(self.account.number, user);
            let row = list.tap(&format!("person {user}"), name, "", to, "Open profile");
            row.face = Some(face(self.account, self.people, user, name));
        }
        if one.people.is_empty() && one.roles.is_empty() {
            list.row("nobody", "Nobody is invited yet", "");
        }
    }

    /// The switch that puts it into the person's own calendar, if that takes anything.
    fn copy(&self, one: &Meeting, list: &mut List<'_>) {
        let links = self.desk.services.links();
        let calendar = links.active(Service::GoogleCalendar);
        if calendar.and_then(|own| own.access) != Some(Access::Write) {
            return;
        }
        list.heading("Your calendar");
        let turn = self.act(Act::Copy(one.id.clone(), !one.copied));
        let row = list.tap("copy", "In my Google Calendar", COPY_NOTICE, turn, "Change");
        row.check = Some(one.copied);
        row.sign = Sign::Switch;
    }

    /// What only hosts can do.
    fn hosting(&self, one: &Meeting, list: &mut List<'_>) {
        let id = || one.id.clone();
        list.heading("You host this meeting");
        list.tap(
            "change",
            "Change",
            "The time, the title or who is invited",
            self.act(Act::Change(id())),
            "Change",
        );
        let row = list.tap(
            "lock",
            "Close the door",
            "Nobody new gets in without asking",
            self.act(Act::Lock(id(), !one.locked)),
            "Change",
        );
        row.check = Some(one.locked);
        row.sign = Sign::Switch;
        let text = if one.call.is_some() {
            "Its call ends for everyone."
        } else {
            "Everyone who is invited hears about it."
        };
        let ask = Ask {
            title: format!("Cancel “{}”?", one.title),
            text: text.into(),
            word: "Cancel the meeting".into(),
            is_danger: true,
            then: self.act(Act::Cancel(id())),
        };
        let ask = Action::Ask(self.account.number, Box::new(ask));
        let row = list.tap("cancel", "Cancel the meeting", "", ask, "Cancel");
        row.is_danger = true;
    }

    // The form.

    /// The names of everyone who is invited, or what to do.
    fn guests(&self, plan: &Plan) -> String {
        let mut names: Vec<&str> = plan.form.people.iter().map(|id| self.called(id)).collect();
        names.sort_by_key(|name| name.to_lowercase());
        if names.is_empty() {
            return "Nobody yet".into();
        }
        names.join(", ")
    }

    pub fn plan(&self, numbers: &mut Numbers) -> View {
        let Some(plan) = &self.desk.plan else {
            let title = "Plan a meeting";
            let unknown = self.unknown(title, DRAFT, numbers);
            return unknown.unwrap_or_else(|| unread(title));
        };
        let (form, is_new) = (&plan.form, plan.of.is_none());
        let is_sent = plan.sent.is_some();
        let mut list = self.list(numbers, "plan");
        {
            // Nothing can change while it is on its way.
            let mut line = |key: &str, title: &str, detail: String, act: Act| {
                if is_sent {
                    list.row(key, title, detail);
                } else {
                    list.tap(key, title, detail, self.act(act), "Change");
                }
            };
            let day = form.first.near(self.today());
            line("day", "Day", day, Act::Choose(Choose::Day));
            line(
                "from",
                "Starts at",
                clock(form.from),
                Act::Choose(Choose::Start),
            );
            line(
                "length",
                "How long",
                lasts(form.minutes),
                Act::Choose(Choose::Length),
            );
            line(
                "lead",
                "People can join",
                lead(form.lead),
                Act::Choose(Choose::Lead),
            );
        }
        if form.is_shifted(self.offset) {
            list.row("shifted", "", SHIFTED);
        }
        let lists = &self.account.lists;
        let place = match &form.channel {
            None => "In a room of its own".to_owned(),
            Some(id) => match lists.channel(id) {
                Some(channel) => lists.title(channel),
                None => "A channel that you can’t see".to_owned(),
            },
        };
        // Where it takes place can't be changed afterwards.
        if is_new && !is_sent {
            let choose = self.act(Act::Choose(Choose::Place));
            list.tap("place", "Where", place, choose, "Change");
        } else {
            list.row("place", "Where", place);
        }
        if form.channel.is_some() {
            let turn = self.act(Act::Set(Set::InviteOnly(!form.invite_only)));
            let detail = "Everyone else in the channel stays out";
            let row = list.tap("only", "Only invited people", detail, turn, "Change");
            row.check = Some(form.invite_only);
            row.sign = Sign::Switch;
            if is_sent {
                row.tap = None;
            }
        }
        if form.names_people() {
            let number = self.account.number;
            list.heading("Invited");
            let to = open(number, Pane::Invite);
            let row = list.tap("people", "People", self.guests(plan), to, "Choose");
            if is_sent {
                row.tap = None;
            }
            let roles = lists.roles().iter();
            let roles = roles.filter(|role| form.roles.contains(&role.id));
            let roles: Vec<&str> = roles.map(|role| role.name.as_str()).collect();
            let roles = if roles.is_empty() {
                "Everyone who has one of them".to_owned()
            } else {
                roles.join(", ")
            };
            let to = open(number, Pane::Roles);
            let row = list.tap("roles", "Roles", roles, to, "Choose");
            if is_sent {
                row.tap = None;
            }
        }
        let status = if !is_sent {
            plan.problem.clone()
        } else if self.desk.services.is_online() {
            Some("Saving…".into())
        } else {
            let words =
                "You’re offline. It isn’t saved yet. Leave Aulora open until you’re connected.";
            Some(words.into())
        };
        let title = if is_new {
            "Plan a meeting"
        } else {
            "Change the meeting"
        };
        View {
            shape: Shape {
                title: title.into(),
                goes_back: true,
                paper: Some((self.account.number, Paper::Services(Text::Meeting))),
                ..Shape::default()
            },
            status,
            busy: is_sent,
            rows: list.rows,
        }
    }

    pub fn invite(&self, numbers: &mut Numbers) -> View {
        let Some(plan) = &self.desk.plan else {
            return unread("Invite people");
        };
        let mut list = self.list(numbers, "invite");
        let act = |user: &Id| self.act(Act::Set(Set::Person(user.clone())));
        choice(self.account, self.people, &plan.form.people, act, &mut list);
        let mut view = listed("Invite people", None, list);
        view.shape.fields = vec![Kind::Find];
        view.status = choice_state(self.people);
        view
    }

    pub fn roles(&self, numbers: &mut Numbers) -> View {
        let Some(plan) = &self.desk.plan else {
            return unread("Invite roles");
        };
        let mut list = self.list(numbers, "invite roles");
        for role in self.account.lists.roles() {
            let set = self.act(Act::Set(Set::Role(role.id.clone())));
            let key = format!("role {}", role.id);
            let row = list.tap(&key, role.name.clone(), "", set, "Choose");
            row.check = Some(plan.form.roles.contains(&role.id));
            row.color.clone_from(&role.color);
        }
        let mut view = listed("Invite roles", None, list);
        view.status = view.rows.is_empty().then(|| "There are no roles.".into());
        view
    }
}
