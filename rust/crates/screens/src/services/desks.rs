//! `aulora-connections` for every account that is signed in, and what is half done on its screens.

use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use aulora_account::{Account, Accounts, Now, Told};
use aulora_api::{
    Id,
    calendar::{Answer, Event, MAX_NOTE, Reach},
    connections::Service,
    identity::Return,
    meetings::{MAX_DESCRIPTION, MAX_DURATION, MAX_TITLE, MIN_DURATION},
};
use aulora_client_chat::outbox::Posted;
use aulora_client_connections::{
    calendar::{Asked, CHANGED, Change, Entry, Span, View as Days, title, writable},
    day::{Date, Offset, local, start_of},
    event::{self, soon},
    invite::{self, Invite},
    meeting::{ELSEWHERE, Form, NEWER, STAYS},
};
use aulora_connections::{
    Back, Part as About, Say, Services, Shown, Step, Subject, UNREADABLE, Wish, comment_draft,
    reply_draft,
};

use super::{
    Act, Pane, Put, Text, Zone, action,
    calendar::{FIRST, access, calendars},
    event::{DRAFT as EVENT, Writing},
    github::is_asked,
    linked::offering,
    plan::{Command, DRAFT, Plan, Set},
    reply::{Reply, Replying},
    seen::Drawn,
};
use crate::{
    Errand,
    asking::Ask,
    input::Held,
    notes,
    paper::{self, At, Paper, Typing},
    people::time,
    prose::{self, Line},
    sections::{Outcome, Part},
    stores::Work,
    view::{Action, Button},
};

fn is_comment(pane: &crate::Pane) -> bool {
    matches!(pane, crate::Pane::Services(Pane::Comment(_)))
}

fn fields(text: &Text) -> usize {
    match text {
        Text::Meeting => 2,
        Text::Event => 3,
        Text::Comment(_) | Text::Reply => 1,
    }
}

/// What somebody presses who doesn't want to wait for a draft that the phone can't read.
pub(super) const WITHOUT: &str = "Start without the earlier draft";
/// How long after a change it is written down. Nobody waits for it.
const SOON: u64 = 400;
const MINUTE: i64 = 60_000;
/// When a new event begins on a day other than today, in minutes after midnight.
const MORNING: u16 = 9 * 60;

fn is_plan(pane: &crate::Pane) -> bool {
    matches!(pane, crate::Pane::Services(Pane::Plan))
}

fn is_event_form(pane: &crate::Pane) -> bool {
    matches!(pane, crate::Pane::Services(Pane::EventForm))
}

fn is_reply(pane: &crate::Pane) -> bool {
    matches!(pane, crate::Pane::Services(Pane::Reply))
}

fn is_event(pane: &crate::Pane) -> bool {
    matches!(pane, crate::Pane::Services(Pane::Event(..)))
}

/// A field of a form.
struct Blank<'a> {
    label: &'static str,
    text: &'a str,
    /// In characters.
    most: usize,
    is_long: bool,
}

pub(crate) struct Desk {
    me: Id,
    pub services: Services,
    /// The form for a meeting, while someone fills it in or its draft waits.
    pub plan: Option<Plan>,
    /// The first note of a meeting, on its way: the operation, and the meeting.
    noting: Option<(Id, Id)>,
    /// The same for an event, and the day on which a new one begins.
    pub event: Option<Writing>,
    begins: Option<Date>,
    /// The answer to an invitation, while someone gives it.
    pub reply: Option<Replying>,
    /// Something in the calendar is different, so the reminders may be too.
    pub reminds: bool,
    /// The marks of events that nobody may be reminded of any more.
    pub forgotten: Vec<String>,
    /// The screens that are open now, and the one that someone looks at.
    open: Vec<Pane>,
    front: Option<Pane>,
    /// What was typed to find a repository.
    pub find: String,
    /// Comments, and notes of answers, that the services don't have yet, by the names of their
    /// drafts.
    comments: BTreeMap<String, String>,
    /// They were asked whose account came back from the browser.
    pub asks: bool,
    /// They were asked whether others may see what a link leads to.
    pub offers: bool,
    drawn: RefCell<Drawn>,
    wake: Option<u64>,
    /// When the form is written down.
    keep_at: Option<u64>,
    /// Words such as "in 5 min" are others by then. Only while someone sees them.
    minute: Option<u64>,
    posted: Vec<Posted>,
    held: BTreeMap<(Text, usize), Held>,
    /// How much of its work the store hasn't done yet.
    running: usize,
    /// The system is about to stop the app.
    rests: bool,
}

impl Desk {
    /// This person has no place in the workspace any more, so what they were writing for it goes.
    /// The services forget the drafts themselves.
    pub fn leave(&mut self) {
        (self.plan, self.event, self.reply) = (None, None, None);
        self.comments.clear();
        self.held.clear();
        self.find.clear();
        self.keep_at = None;
    }

    fn new(me: Id, services: Services) -> Self {
        Self {
            me,
            services,
            plan: None,
            noting: None,
            event: None,
            begins: None,
            reply: None,
            reminds: true,
            forgotten: vec![],
            open: vec![],
            front: None,
            find: String::new(),
            comments: BTreeMap::new(),
            asks: false,
            offers: false,
            drawn: RefCell::default(),
            wake: None,
            keep_at: None,
            minute: None,
            posted: vec![],
            held: BTreeMap::new(),
            running: 0,
            rests: false,
        }
    }

    /// Whether the form has something that the server doesn't.
    pub fn has_draft(&self) -> bool {
        let kept = self.services.draft(DRAFT);
        let is_touched = self.plan.as_ref().is_some_and(|plan| plan.is_touched);
        is_touched || kept.is_some_and(|text| !text.is_empty())
    }

    /// The same for the form of an event.
    pub fn has_event(&self) -> bool {
        let kept = self.services.draft(EVENT);
        let is_touched = self.event.as_ref().is_some_and(|own| own.is_touched);
        is_touched || kept.is_some_and(|text| !text.is_empty())
    }

    /// Passes on what a call wants.
    fn carried(&mut self, account: u64, step: Step, now: Now) -> Outcome {
        self.wake = step.wake.map(|after| now.ticks + after);
        let mut out = Outcome {
            dos: step.dos,
            ..Outcome::default()
        };
        self.running += step.jobs.len();
        out.errands.extend(step.jobs.into_iter().map(|job| {
            let me = self.me.clone();
            let work = Work::Services { me, job };
            Errand::Run { account, work }
        }));
        let orders = step.orders.into_iter();
        out.orders.extend(orders.map(|order| (account, order)));
        for say in step.says {
            match say {
                Say::Tell(words) => out.tells.push(words),
                Say::Enter(meeting) => out.enters.push((account, meeting)),
                Say::Changed(About::Calendar) => self.reminds = true,
                // Whatever is open is drawn after every call.
                Say::Changed(_) => {}
                Say::Offer { question, .. } => {
                    self.offers = true;
                    let pane = crate::Pane::Ask(Box::new(offering(account, question)));
                    out.opens.push((account, pane));
                }
                Say::NotOffered { why, .. } => out.tells.push(why),
                // The system shows it by itself, also while the app is stopped. Now it has room for
                // another one.
                Say::Remind(_) => self.reminds = true,
                Say::Forget(entry) => {
                    self.forgotten.push(entry.key.mark());
                    self.reminds = true;
                }
                // Transcripts have no screens on the phones.
                Say::Exported { .. } => {}
            }
        }
        self.settle(account, &mut out);
        self.settle_note(account, &mut out);
        self.adopt();
        out
    }

    /// The meeting can be on its way without this form, such as after a start. Then nobody may send
    /// it a second time, and the form learns what came of it.
    fn adopt(&mut self) {
        if let Some(plan) = self.plan.as_mut().filter(|plan| plan.sent.is_none()) {
            plan.sent = self.services.sending(DRAFT).cloned();
        }
        if let Some(plan) = self.plan.as_mut().filter(|plan| plan.sent.is_some())
            && plan.going.is_none()
        {
            let going = self.services.sent_text(DRAFT).and_then(Plan::read);
            plan.going = going.map(|going| going.form.planned());
        }
    }

    /// Whether the server has answered the form.
    fn settle(&mut self, account: u64, out: &mut Outcome) {
        let sent = self.plan.as_ref().and_then(|plan| plan.sent.clone());
        let Some(ended) = sent.and_then(|op| self.services.ended(&op)) else {
            return;
        };
        match ended {
            Ok(answer) => {
                let draft = self.services.draft(DRAFT);
                let is_newer = self.keep_at.is_some() || draft.is_some_and(|text| !text.is_empty());
                if let Some(plan) = self.plan.as_mut().filter(|_| is_newer) {
                    // Somebody went on writing before it was sent again. That is a change of the
                    // meeting that is there now, if it is for the same place.
                    let is_change = plan.goes_on(serde_json::from_value(answer).ok());
                    let words = if is_change { NEWER } else { ELSEWHERE };
                    plan.problem = Some(words.to_owned());
                    return;
                }
                let is_new = self.plan.take().is_some_and(|plan| plan.of.is_none());
                self.leave_fields(&Text::Meeting);
                let words = if is_new {
                    "The meeting is planned."
                } else {
                    "The meeting is changed."
                };
                out.tells.push(words.to_owned());
                if self.open.contains(&Pane::Plan) {
                    out.closes.push((account, is_plan));
                    let made = serde_json::from_value::<Id>(answer).ok();
                    let made = made.filter(|_| is_new).map(Pane::Meeting);
                    let made = made.map(|pane| (account, crate::Pane::Services(pane)));
                    out.opens.extend(made);
                }
            }
            Err(failure) => {
                if let Some(plan) = &mut self.plan {
                    (plan.sent, plan.going) = (None, None);
                    plan.problem = Some(failure.message);
                }
            }
        }
    }

    pub fn makes_note(&self) -> bool {
        self.noting.is_some()
    }

    /// Whether the note of a meeting is there. It opens if the person still looks at that meeting,
    /// and otherwise its page has the way there.
    fn settle_note(&mut self, account: u64, out: &mut Outcome) {
        let op = self.noting.as_ref().map(|(op, _)| op.clone());
        let Some(ended) = op.and_then(|op| self.services.ended(&op)) else {
            return;
        };
        let meeting = self.noting.take().map(|(_, meeting)| meeting);
        match ended {
            Ok(answer) => {
                let is_front = self.front == meeting.map(Pane::Meeting);
                let note = serde_json::from_value::<Id>(answer).ok();
                let note = note.filter(|_| is_front).map(notes::Pane::Note);
                let note = note.map(|pane| (account, crate::Pane::Notes(pane)));
                out.opens.extend(note);
            }
            Err(failure) => out.tells.push(failure.message),
        }
    }

    /// A text with Markdown as it is drawn. It is only worked out once.
    pub fn prose(&self, text: &str) -> Rc<Vec<Line>> {
        let mut drawn = self.drawn.borrow_mut();
        if let Some(lines) = drawn.get(text) {
            return lines.clone();
        }
        let lines = Rc::new(prose::lines(text));
        drawn.insert(text.to_owned(), lines.clone());
        lines
    }

    /// The issue or pull request that a comment with this draft is about.
    fn commented(&self, draft: &str) -> Option<&Subject> {
        self.open.iter().find_map(|pane| match pane {
            Pane::Comment(subject) if comment_draft(subject) == draft => Some(subject),
            _ => None,
        })
    }

    /// What is written for it now.
    fn written(&self, draft: &str) -> &str {
        let newer = self.comments.get(draft).map(String::as_str);
        newer.or(self.services.draft(draft)).unwrap_or_default()
    }

    /// Instead of the one field of a page, if the phone can't read what was written there.
    fn unknown_page(&self, account: u64, label: &'static str, draft: &str) -> Option<paper::Page> {
        if !self.services.is_draft_unknown(draft) {
            return None;
        }
        let start = action(account, Act::StartWithout(draft.to_owned()));
        let field = paper::Field {
            label,
            is_locked: true,
            state: Some((UNREADABLE.to_owned(), true)),
            ..paper::Field::default()
        };
        Some(paper::Page {
            fields: vec![field],
            buttons: vec![Button::other(start, WITHOUT)],
            ..paper::Page::default()
        })
    }

    /// The field for a comment on GitHub.
    fn comment_page(&self, account: u64, draft: &str) -> Option<paper::Page> {
        let subject = self.commented(draft)?;
        let unknown = self.unknown_page(account, "Your comment", draft);
        if unknown.is_some() {
            return unknown;
        }
        let words = self.written(draft);
        // Until then nobody can write, or the first letters would take the place of what is there.
        let is_known = self.services.draft(draft).is_some();
        let over = super::github::over(words);
        let held = self.held.get(&(Text::Comment(draft.to_owned()), 0));
        let mut buttons = vec![];
        if is_known && over == 0 && !words.trim().is_empty() {
            let send = action(account, Act::SendComment(subject.clone()));
            buttons.push(Button::main(send, "Comment"));
        }
        let field = paper::Field {
            label: "Your comment",
            fill: match held {
                Some(held) => held.fill(words),
                None => Held::default().fill(words),
            },
            is_long: true,
            is_locked: !is_known,
            state: (over > 0).then(|| (format!("This is {over} characters too long."), true)),
            ..paper::Field::default()
        };
        Some(paper::Page {
            fields: vec![field],
            buttons,
            has_marks: true,
            // Not before the phone has said what was written there.
            starts_in: is_known.then_some(0),
        })
    }

    fn touched(&mut self, now: Now) {
        if let Some(plan) = &mut self.plan {
            plan.is_touched = true;
            plan.problem = None;
            self.keep_at.get_or_insert(now.ticks + SOON);
        }
    }

    fn touched_event(&mut self, now: Now) {
        if let Some(event) = &mut self.event {
            event.is_touched = true;
            event.problem = None;
            self.keep_at.get_or_insert(now.ticks + SOON);
        }
    }

    /// Something other than a field of the form.
    pub fn set(&mut self, set: &Set, now: Now) {
        if let Some(plan) = self.plan.as_mut().filter(|plan| plan.sent.is_none()) {
            // The list of places can still be open from before the meeting was there.
            if matches!(set, Set::Place(_)) && plan.of.is_some() {
                plan.problem = Some(STAYS.to_owned());
                return;
            }
            plan.set(set);
            self.touched(now);
        }
    }

    /// Why a form can't be filled in now.
    pub fn no_chance(&self, draft: &str) -> &'static str {
        if self.services.is_draft_unknown(draft) {
            UNREADABLE
        } else {
            super::NO_CHANCE
        }
    }

    /// Whether the phone has said what is in the form for a meeting. Nobody writes over that before.
    fn knows_plan(&self) -> bool {
        self.plan.is_some() || self.services.draft(DRAFT).is_some()
    }

    /// Fills the form with what this meeting has. True if there is another draft, which stays.
    /// Nothing if nobody knows yet whether there is one.
    pub fn change(&mut self, meeting: &Id, offset: Offset) -> Option<bool> {
        if !self.knows_plan() {
            return None;
        }
        if self.has_draft() {
            let of = match &self.plan {
                Some(plan) => plan.of.clone(),
                None => self.kept().and_then(|plan| plan.of),
            };
            return Some(of.as_ref() != Some(meeting));
        }
        if let Some(one) = self.services.meetings().get(meeting) {
            let plan = Plan::of(one, offset);
            self.leave_fields(&Text::Meeting);
            self.plan = Some(plan);
        }
        Some(false)
    }

    // The calendar.

    /// What a screen of it asks for, as two moments. Nothing for any other screen.
    pub fn range(&self, pane: &Pane, today: Date, offset: Offset) -> Option<(i64, i64)> {
        let of = |days: Days, on: Option<Date>| days.range(on.unwrap_or(today), FIRST, offset);
        match pane {
            Pane::Calendar(days, on) => Some(of(*days, *on)),
            Pane::Event(day, _) => {
                // What it was opened from has the event already.
                let at = start_of(*day, offset);
                let mut below = self.open.iter().filter_map(|pane| match pane {
                    Pane::Calendar(days, on) => Some(of(*days, *on)),
                    _ => None,
                });
                let below = below.find(|(from, to)| (*from..*to).contains(&at));
                Some(below.unwrap_or_else(|| of(Days::Day, Some(*day))))
            }
            _ => None,
        }
    }

    /// An event by one of its days and its mark. It can be gone by now.
    pub fn entry(&self, day: Date, mark: &str, today: Date, offset: Offset) -> Option<Entry> {
        let range = self.range(&Pane::Event(day, mark.to_owned()), today, offset)?;
        let all = self.services.calendar().entries(range, &[], offset);
        all.into_iter().find(|one| one.key.mark() == mark)
    }

    /// The next form for a new event begins on this day. A draft that is there stays.
    pub fn new_event(&mut self, day: Option<Date>) {
        self.begins = day;
    }

    /// Something other than a field of the form for an event.
    pub fn put(&mut self, put: &Put, now: Now) {
        if let Some(event) = &mut self.event {
            event.put(put);
            self.touched_event(now);
        }
    }

    /// Fills the form with what this event has. True if there is another draft, which stays.
    /// Nothing if it can't be changed.
    pub fn change_event(
        &mut self,
        (day, mark): (Date, &str),
        today: Date,
        zone: &Zone,
    ) -> Option<bool> {
        let event = self.entry(day, mark, today, &zone.offset)?.event?;
        if self.event.is_none() {
            // Nobody writes over a draft that the phone hasn't read yet.
            self.services.draft(EVENT)?;
        }
        if self.has_event() {
            let kept = || Writing::read(self.services.draft(EVENT)?);
            let is_this = match &self.event {
                Some(own) => own.is_about(&event),
                None => kept().is_some_and(|own| own.is_about(&event)),
            };
            return Some(!is_this);
        }
        if Change::of(&event, access(&self.services)) != Change::Yes {
            return None;
        }
        let form = event::Form::of(&event, &zone.name, &zone.offset)?;
        self.leave_fields(&Text::Event);
        self.event = Some(Writing::of(form, &event));
        Some(false)
    }

    /// False if there is nothing to answer here.
    pub fn begin_reply(
        &mut self,
        (day, mark): (Date, &str),
        answer: Answer,
        today: Date,
        offset: Offset,
    ) -> bool {
        let Some(entry) = self.entry(day, mark, today, offset) else {
            return false;
        };
        let draft = reply_draft(&entry.key);
        let event = entry.event;
        let can = |event: &Event| Invite::of(event, access(&self.services)) == Invite::Yes;
        let Some(event) = event.filter(can) else {
            return false;
        };
        self.leave_fields(&Text::Reply);
        let kept = self.written(&draft).to_owned();
        self.reply = Some(Replying::new(event, answer, draft, &kept));
        true
    }

    pub fn reply_with(&mut self, reply: Reply) {
        if let Some(own) = &mut self.reply {
            own.put(reply);
        }
    }

    /// Fills the form for a meeting with the title and the time of an event. True if there is a
    /// draft of another one, which stays.
    pub fn meet_at(
        &mut self,
        (day, mark): (Date, &str),
        today: Date,
        offset: Offset,
    ) -> Option<bool> {
        let entry = self.entry(day, mark, today, offset)?;
        let Span::Time(from, to) = entry.span else {
            return None;
        };
        if !self.knows_plan() {
            return None;
        }
        if self.has_draft() {
            return Some(true);
        }
        let mut form = Form::at(from, offset);
        form.title = entry.title;
        if to > from {
            let minutes = (to - from) / MINUTE;
            form.minutes = Some(minutes.clamp(MIN_DURATION, MAX_DURATION));
        }
        self.leave_fields(&Text::Meeting);
        self.plan = Some(Plan::new(form));
        Some(false)
    }

    /// What the fields of a form had before belongs to another one.
    fn leave_fields(&mut self, text: &Text) {
        self.held.retain(|(own, _), _| own != text);
    }

    /// What the store had of the form.
    fn kept(&self) -> Option<Plan> {
        Plan::read(self.services.draft(DRAFT)?)
    }

    /// Everyone whose name is on the open screens.
    pub fn shown(&self) -> Vec<Id> {
        let people = self.open.iter().flat_map(|pane| self.people_on(pane));
        people.collect()
    }

    pub fn people_on(&self, pane: &Pane) -> Vec<Id> {
        let form = self.plan.iter().flat_map(|plan| &plan.form.people);
        match pane {
            Pane::Meeting(id) => {
                let meetings = self.services.meetings();
                let Some(one) = meetings.get(id) else {
                    return vec![];
                };
                let waits = meetings.planned().waiting(id, i64::MIN);
                let people = one.people.iter().chain([&one.created_by]);
                people.chain(waits.map(|one| &one.user)).cloned().collect()
            }
            Pane::Plan | Pane::Invite => form.cloned().collect(),
            _ => vec![],
        }
    }

    /// The fields of a form, and whether one of them has too much.
    fn fields(&self, text: &Text, all: &[Blank<'_>], is_locked: bool) -> (Vec<paper::Field>, bool) {
        let mut is_over = false;
        let fields = all.iter().enumerate().map(|(at, one)| {
            let over = one.text.trim().chars().count().saturating_sub(one.most);
            is_over |= over > 0;
            let held = self.held.get(&(text.clone(), at));
            paper::Field {
                label: one.label,
                fill: match held {
                    Some(held) => held.fill(one.text),
                    None => Held::default().fill(one.text),
                },
                is_long: one.is_long,
                is_locked,
                state: (over > 0).then(|| (format!("This is {over} characters too long."), true)),
                ..paper::Field::default()
            }
        });
        let fields = fields.collect();
        (fields, is_over)
    }

    fn page(&self, account: u64) -> Option<paper::Page> {
        let plan = self.plan.as_ref()?;
        let is_sent = plan.sent.is_some();
        let parts = [
            Blank {
                label: "Title",
                text: &plan.form.title,
                most: MAX_TITLE,
                is_long: false,
            },
            Blank {
                label: "Description, optional",
                text: &plan.form.description,
                most: MAX_DESCRIPTION,
                is_long: true,
            },
        ];
        let (fields, is_over) = self.fields(&Text::Meeting, &parts, is_sent);
        let mut buttons = vec![];
        if !is_sent {
            if !is_over && !plan.form.title.trim().is_empty() {
                let words = if plan.of.is_none() { "Plan it" } else { "Save" };
                buttons.push(Button::main(action(account, Act::Save), words));
            }
            buttons.push(match plan.is_touched {
                true => discarding(account, Act::Discard),
                false => Button::other(Action::Back, "Cancel"),
            });
        }
        Some(paper::Page {
            fields,
            buttons,
            has_marks: false,
            starts_in: (!is_sent && plan.form.title.is_empty()).then_some(0),
        })
    }

    fn event_page(&self, account: u64) -> Option<paper::Page> {
        let own = self.event.as_ref()?;
        let form = &own.rough.form;
        let parts = [
            Blank {
                label: "Title",
                text: &form.title,
                most: event::MAX_TITLE,
                is_long: false,
            },
            Blank {
                label: "Place, optional",
                text: &form.place,
                most: event::MAX_PLACE,
                is_long: false,
            },
            Blank {
                label: "Description, optional",
                text: &form.description,
                most: event::MAX_DESCRIPTION,
                is_long: true,
            },
        ];
        let (fields, is_over) = self.fields(&Text::Event, &parts, false);
        let mut buttons = vec![];
        if !is_over {
            buttons.push(Button::main(action(account, Act::SaveEvent), "Save"));
        }
        buttons.push(match own.is_touched {
            true => discarding(account, Act::DiscardEvent),
            false => Button::other(Action::Back, "Cancel"),
        });
        Some(paper::Page {
            fields,
            buttons,
            has_marks: false,
            starts_in: form.title.is_empty().then_some(0),
        })
    }

    fn reply_page(&self, account: u64) -> Option<paper::Page> {
        let own = self.reply.as_ref()?;
        let label = "Note for everyone, optional";
        let unknown = self.unknown_page(account, label, &own.draft);
        if unknown.is_some() {
            return unknown;
        }
        let parts = [Blank {
            label,
            text: &own.note,
            most: MAX_NOTE,
            is_long: false,
        }];
        // Until the phone has said what somebody wrote here before, nobody can send an answer
        // without it, or give it up.
        let is_read = self.services.draft(&own.draft).is_some();
        let (fields, is_over) = self.fields(&Text::Reply, &parts, !is_read);
        let mut buttons = vec![];
        if is_read && !is_over {
            let send = action(account, Act::SendReply);
            buttons.push(Button::main(send, "Send the answer"));
        }
        buttons.push(match own.is_touched() {
            true => discarding(account, Act::DropReply),
            false => Button::other(Action::Back, "Cancel"),
        });
        Some(paper::Page {
            fields,
            buttons,
            has_marks: false,
            starts_in: None,
        })
    }

    /// What the form for an event begins with: the draft that is there, or a new one. Nothing
    /// until the phone has said whether there is a draft, or if there is no calendar for it.
    fn writing(&self, now: i64, zone: &Zone) -> Option<Writing> {
        let kept = self.services.draft(EVENT)?;
        Writing::read(kept).or_else(|| {
            let calendar = writable(calendars(&self.services)).first()?.id.clone();
            let today = local(now, &zone.offset).0;
            // The next half hour says nothing on another day.
            let chosen = self.begins.filter(|day| *day != today);
            let form = match chosen {
                Some(day) => event::Form::new(day, MORNING, &zone.name),
                None => event::Form::at(soon(now, &zone.offset), &zone.name, &zone.offset),
            };
            Some(Writing::new(form, calendar))
        })
    }
}

/// Gives up what someone has filled in, and asks first.
///
/// A form in which nobody has done anything gets [`Action::Back`] instead. A button stays as it is
/// under a finger, and meanwhile the phone can read a draft that nobody has seen. Only a yes to this
/// question may throw one away.
fn discarding(account: u64, then: Act) -> Button {
    let ask = Ask {
        title: "Discard this draft?".into(),
        text: "What you filled in is gone then.".into(),
        word: "Discard".into(),
        is_danger: true,
        then: action(account, then),
    };
    Button::other(Action::Ask(account, Box::new(ask)), "Discard")
}

#[derive(Default)]
pub(crate) struct Desks(BTreeMap<u64, Desk>);

impl Desks {
    pub fn of(&self, account: u64) -> Option<&Desk> {
        self.0.get(&account)
    }

    pub fn of_mut(&mut self, account: u64) -> Option<&mut Desk> {
        self.0.get_mut(&account)
    }

    /// Whether something about the reminders may have changed since the last time, and the marks
    /// of events that nobody may be reminded of any more.
    pub fn reminds(&mut self) -> (bool, Vec<String>) {
        let (mut is_other, mut gone) = (false, vec![]);
        for desk in self.0.values_mut() {
            is_other |= std::mem::take(&mut desk.reminds);
            gone.append(&mut desk.forgotten);
        }
        (is_other, gone)
    }

    pub fn accounts(&self) -> Vec<u64> {
        self.0.keys().copied().collect()
    }

    /// Whether something is written here and not sent, also before this start. It goes with the
    /// account. Nothing as long as nobody knows.
    pub fn has_words(&self, account: u64) -> Option<bool> {
        let desk = self.of(account)?;
        if desk.has_draft() || desk.has_event() || !desk.comments.is_empty() {
            return Some(true);
        }
        desk.services.has_drafts()
    }

    /// Lets the services of an account decide something.
    pub fn call(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        now: Now,
        act: impl FnOnce(&mut Services, &mut Accounts, Now) -> Step,
    ) -> Outcome {
        let Some(desk) = self.0.get_mut(&account) else {
            return Outcome::default();
        };
        let step = act(&mut desk.services, accounts, now);
        desk.carried(account, step, now)
    }

    /// The store of an account has done something.
    pub fn back(&mut self, accounts: &mut Accounts, account: u64, back: Back, now: Now) -> Outcome {
        if let Some(desk) = self.0.get_mut(&account) {
            desk.running = desk.running.saturating_sub(1);
        }
        self.call(accounts, account, now, |services, accounts, now| {
            services.back(accounts, vec![back], now)
        })
    }

    /// The outbox of an account has these now.
    pub fn outbox(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        posted: &[Posted],
        now: Now,
    ) -> Outcome {
        let Some(desk) = self.0.get_mut(&account).filter(|own| own.posted != posted) else {
            return Outcome::default();
        };
        desk.posted = posted.to_vec();
        self.call(accounts, account, now, |services, accounts, now| {
            services.outbox(accounts, posted, now)
        })
    }

    /// Reads what these screens need. The second is the one on top, if someone looks at it.
    pub fn follow(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        (open, front): (Vec<Pane>, Option<Pane>),
        zone: &Zone,
        now: Now,
    ) -> Outcome {
        let offset: Offset = &zone.offset;
        let own = accounts.account(account).map(|own| time(own, now));
        let (Some(desk), Some(server)) = (self.0.get_mut(&account), own) else {
            return Outcome::default();
        };
        let left = (MINUTE - server.rem_euclid(MINUTE)).unsigned_abs();
        desk.minute = front.as_ref().map(|_| now.ticks + left + 50);

        // One from another version of the app isn't nothing, so nothing takes its place.
        let kept = |draft: &str| desk.services.draft(draft).filter(|text| !text.is_empty());
        let odd = [
            (
                Pane::Plan,
                desk.plan.is_none(),
                DRAFT,
                kept(DRAFT).is_some_and(|text| Plan::read(text).is_none()),
            ),
            (
                Pane::EventForm,
                desk.event.is_none(),
                EVENT,
                kept(EVENT).is_some_and(|text| Writing::read(text).is_none()),
            ),
        ];
        let odd = odd
            .into_iter()
            .find(|(pane, is_free, _, is_odd)| *is_free && *is_odd && open.contains(pane));
        if let Some((_, _, draft, _)) = odd {
            return self.call(accounts, account, now, |services, accounts, now| {
                services.odd_draft(accounts, draft, now)
            });
        }

        // The form is only there while someone needs it, or while it has something.
        let has_plan = open.contains(&Pane::Plan);
        if !has_plan {
            desk.plan
                .take_if(|plan| !plan.is_touched && plan.sent.is_none());
        } else if desk.plan.is_none() && desk.services.draft(DRAFT).is_some() {
            desk.leave_fields(&Text::Meeting);
            let new = || Plan::new(Form::at(soon(server, offset), offset));
            desk.plan = Some(desk.kept().unwrap_or_else(new));
            desk.adopt();
        }
        // After each change, and also when the phone is in another time zone by now.
        if let Some(plan) = desk.plan.as_mut().filter(|plan| plan.sent.is_none()) {
            plan.form.keep_up(offset);
        }
        if !open.contains(&Pane::EventForm) {
            desk.event.take_if(|own| !own.is_touched);
        } else if desk.event.is_none()
            && let Some(event) = desk.writing(server, zone)
        {
            desk.leave_fields(&Text::Event);
            desk.event = Some(event);
        }
        // After every call, so also after each change of its times and once the phone is somewhere
        // else.
        if let Some(event) = &mut desk.event {
            event.rough.form.keep_up(offset);
        }
        if !open.contains(&Pane::Reply) {
            desk.reply = None;
        }
        // The phone can say later what was written there.
        if let Some(reply) = &mut desk.reply
            && !reply.is_touched()
            && !desk.comments.contains_key(&reply.draft)
            && let Some(kept) = desk.services.draft(&reply.draft)
            && let Some(kept) = invite::kept(kept)
        {
            reply.note = kept.to_owned();
        }
        let today = local(server, offset).0;
        let meetings = desk.services.meetings();
        let wants_past = open.contains(&Pane::Past) && !desk.open.contains(&Pane::Past);
        let reads = wants_past && meetings.past().is_empty() && !meetings.is_loading_past();
        // Whoever comes to a screen, also from another one on top of it, sees what is new.
        let is_new = |pane: &Pane| desk.front.as_ref() != Some(pane) || !desk.open.contains(pane);
        let mut wants = match &front {
            Some(pane) if is_new(pane) => desk.news(pane, desk.range(pane, today, offset)),
            _ => vec![],
        };
        for pane in &open {
            wants.extend(desk.misses(pane, desk.range(pane, today, offset)));
        }
        if desk.open != open {
            desk.drawn.borrow_mut().clear();
        }
        (desk.open, desk.front) = (open, front);
        let gone: Vec<Text> = desk
            .held
            .keys()
            .map(|(text, _)| text)
            .filter(|text| matches!(text, Text::Comment(draft) if desk.commented(draft).is_none()))
            .cloned()
            .collect();
        desk.held.retain(|(text, _), _| !gone.contains(text));
        let mut out = Outcome::default();
        if reads {
            out.join(
                self.call(accounts, account, now, |services, accounts, now| {
                    services.open_past(accounts, false, now)
                }),
            );
        }
        out.join(self.read(accounts, account, wants, false, now));
        out
    }

    fn read(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        reads: Vec<Read>,
        again: bool,
        now: Now,
    ) -> Outcome {
        let mut out = Outcome::default();
        for read in reads {
            out.join(
                self.call(accounts, account, now, |services, accounts, now| {
                    read.run(services, accounts, again, now)
                }),
            );
        }
        out
    }

    /// Reads what this screen shows once more, however new it is.
    pub fn refresh(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        pane: &Pane,
        now: Now,
    ) -> Outcome {
        let reads = match pane {
            Pane::GitHub => vec![Read::Queue],
            Pane::Calendar(..) | Pane::Event(..) => vec![Read::Google],
            _ => {
                let desk = self.of(account);
                desk.map(|desk| desk.news(pane, None)).unwrap_or_default()
            }
        };
        self.read(accounts, account, reads, true, now)
    }

    /// Gives a connection back, with the files that the person has seen.
    pub fn disconnect(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        service: Service,
        now: Now,
    ) -> Outcome {
        self.call(accounts, account, now, |services, accounts, now| {
            let is_drive = service == Service::GoogleDrive;
            let links = services.links().affected().get().filter(|_| is_drive);
            let links = links.into_iter().flatten();
            let reviewed: Vec<String> = links.map(|one| one.link.to_string()).collect();
            services.disconnect(accounts, service, reviewed, now)
        })
    }

    /// Sends what is written for this issue or pull request, and closes the field. The page
    /// below shows the comment until GitHub has it.
    pub fn comment(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        (subject, name): (&Subject, Option<&str>),
        now: Now,
    ) -> Outcome {
        let mut out = self.write_down(accounts, account, now);
        out.join(self.call(
            accounts,
            account,
            now,
            |services, accounts, now| match name {
                Some(name) => services.comment_as(accounts, subject, name, now),
                None => services.comment(accounts, subject, now),
            },
        ));
        out.closes.push((account, is_comment));
        out
    }

    /// Sends the form. It stays until the server has answered.
    pub fn save(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        offset: Offset,
        now: Now,
    ) -> Outcome {
        let Some(server) = accounts.account(account).map(|own| time(own, now)) else {
            return self.write_down(accounts, account, now);
        };
        let Some(desk) = self.0.get_mut(&account) else {
            return Outcome::default();
        };
        let plan = desk.plan.as_mut().filter(|plan| plan.sent.is_none());
        let command = plan.map(|plan| plan.command(desk.services.meetings(), server, offset));
        // Before it leaves, and with what others have changed meanwhile.
        desk.keep_at.get_or_insert(now.ticks);
        let mut out = self.write_down(accounts, account, now);
        let Some((desk, command)) = self.0.get_mut(&account).zip(command) else {
            return out;
        };
        let Some(plan) = desk.plan.as_mut().filter(|plan| plan.sent.is_none()) else {
            return out;
        };
        let (sent, step) = match command {
            Err(why) => {
                plan.problem = Some(why);
                return out;
            }
            // It has nothing new, so there is nothing to do.
            Ok(None) => {
                out.join(self.discard(accounts, account, now));
                return out;
            }
            Ok(Some(Command::New(new))) => desk.services.plan(accounts, &new, now),
            Ok(Some(Command::Change(change))) => desk.services.replan(accounts, &change, now),
        };
        plan.problem = sent.is_none().then(|| super::NO_CHANCE.to_owned());
        plan.sent = sent;
        out.join(desk.carried(account, step, now));
        out
    }

    /// Makes the first note of a meeting. If somebody else was faster, the server says which one
    /// that is.
    pub fn make_note(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        meeting: &Id,
        now: Now,
    ) -> Outcome {
        let desk = self.0.get_mut(&account);
        let Some(desk) = desk.filter(|desk| desk.noting.is_none()) else {
            return Outcome::default();
        };
        let (sent, step) = desk
            .services
            .note_of_meeting(accounts, meeting.clone(), now);
        desk.noting = sent.map(|op| (op, meeting.clone()));
        let is_sent = desk.makes_note();
        let mut out = desk.carried(account, step, now);
        if !is_sent {
            out.tells.push(super::NO_CHANCE.to_owned());
        }
        out
    }

    /// Gives the form up, and closes it.
    pub fn discard(&mut self, accounts: &mut Accounts, account: u64, now: Now) -> Outcome {
        if let Some(desk) = self.0.get_mut(&account) {
            desk.plan = None;
            desk.leave_fields(&Text::Meeting);
        }
        let mut out = self.call(accounts, account, now, |services, accounts, now| {
            services.typed(accounts, DRAFT, String::new(), now)
        });
        out.closes.push((account, is_plan));
        out
    }

    /// Sends the event, and closes its form. The calendar shows it until Google has it, also
    /// without a connection.
    pub fn save_event(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        offset: Offset,
        now: Now,
    ) -> Outcome {
        let mut out = self.write_down(accounts, account, now);
        let Some(desk) = self.0.get_mut(&account) else {
            return out;
        };
        let Some(event) = &mut desk.event else {
            return out;
        };
        let is_old = event.rough.of.is_some() && !event.rough.form.is_changed(offset);
        if is_old {
            // It has nothing new, so there is nothing to do.
            out.join(self.discard_event(accounts, account, now));
            return out;
        }
        let wish = match event.wish(offset) {
            Ok(wish) => wish,
            Err(problem) => {
                event.problem = Some(problem.words().to_owned());
                return out;
            }
        };
        desk.event = None;
        desk.leave_fields(&Text::Event);
        out.join(
            self.call(accounts, account, now, |services, accounts, now| {
                services.change_event(accounts, wish, EVENT, now)
            }),
        );
        out.closes.push((account, is_event_form));
        out
    }

    /// Gives the form for an event up, and closes it.
    pub fn discard_event(&mut self, accounts: &mut Accounts, account: u64, now: Now) -> Outcome {
        if let Some(desk) = self.0.get_mut(&account) {
            desk.event = None;
            desk.leave_fields(&Text::Event);
        }
        let mut out = self.call(accounts, account, now, |services, accounts, now| {
            services.typed(accounts, EVENT, String::new(), now)
        });
        out.closes.push((account, is_event_form));
        out
    }

    /// Deletes an event after a yes, and closes its page. It can have become somebody else's
    /// meanwhile, or be gone.
    pub fn delete_event(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        event: Option<Event>,
        (asked, reach, notify): (&Asked, Reach, bool),
        now: Now,
    ) -> Outcome {
        let mut out = Outcome::default();
        let services = self.of(account).map(|desk| &desk.services);
        let may = |event: &Event| {
            let access = services.and_then(access);
            Change::of(event, access) == Change::Yes
        };
        let Some(event) = event.filter(may) else {
            out.tells.push(super::NO_CHANCE.to_owned());
            return out;
        };
        // They said yes to another one. The page below the question has what it is now.
        if Asked::of(&event) != *asked {
            out.tells.push(CHANGED.to_owned());
            return out;
        }
        let wish = Wish::Delete {
            title: title(&event).to_owned(),
            at: invite::at(&event),
            calendar: event.calendar,
            event: event.event,
            version: event.version,
            series_version: event.series_version,
            notify,
            reach,
        };
        // It was written in no form, so it must not take somebody's draft with it.
        out.join(
            self.call(accounts, account, now, |services, accounts, now| {
                services.change_event(accounts, wish, "", now)
            }),
        );
        out.closes.push((account, is_event));
        out
    }

    /// Sends the answer to an invitation, and closes it. The event shows it until Google has it.
    pub fn send_reply(&mut self, accounts: &mut Accounts, account: u64, now: Now) -> Outcome {
        let reply = self.of(account).and_then(|desk| desk.reply.as_ref());
        // The button isn't there with a note that is too long.
        let wish = reply.and_then(|reply| Some((reply.wish()?, reply.draft.clone())));
        let Some((wish, draft)) = wish else {
            return Outcome::default();
        };
        let mut out = self.write_down(accounts, account, now);
        out.join(self.close_reply(account));
        out.join(
            self.call(accounts, account, now, |services, accounts, now| {
                services.change_event(accounts, wish, &draft, now)
            }),
        );
        out
    }

    /// Gives the answer up, and closes it. Whoever only leaves its page finds the note again.
    pub fn drop_reply(&mut self, accounts: &mut Accounts, account: u64, now: Now) -> Outcome {
        let mut out = self.write_down(accounts, account, now);
        let reply = self.of(account).and_then(|desk| desk.reply.as_ref());
        let draft = reply.map(|reply| reply.draft.clone());
        // What nobody has seen yet isn't what they give up.
        let is_read = |draft: &String| {
            let desk = self.of(account);
            desk.is_some_and(|desk| desk.services.draft(draft).is_some())
        };
        if let Some(draft) = draft.filter(is_read) {
            out.join(
                self.call(accounts, account, now, |services, accounts, now| {
                    services.typed(accounts, &draft, String::new(), now)
                }),
            );
        }
        out.join(self.close_reply(account));
        out
    }

    fn close_reply(&mut self, account: u64) -> Outcome {
        if let Some(desk) = self.of_mut(account) {
            desk.reply = None;
            desk.leave_fields(&Text::Reply);
        }
        let mut out = Outcome::default();
        out.closes.push((account, is_reply));
        out
    }

    /// Gives what someone writes to the store, if it doesn't have it yet.
    fn write_down(&mut self, accounts: &mut Accounts, account: u64, now: Now) -> Outcome {
        let mut out = Outcome::default();
        let Some(desk) = self.0.get_mut(&account) else {
            return out;
        };
        if desk.keep_at.take().is_none() {
            return out;
        }
        let comments = std::mem::take(&mut desk.comments);
        let mut drafts: Vec<(String, String)> = comments.into_iter().collect();
        let plan = desk.plan.as_ref().filter(|plan| plan.is_touched);
        drafts.extend(plan.map(|plan| (DRAFT.to_owned(), plan.text())));
        let event = desk.event.as_ref().filter(|event| event.is_touched);
        drafts.extend(event.map(|event| (EVENT.to_owned(), event.text())));
        for (draft, text) in drafts {
            out.join(
                self.call(accounts, account, now, |services, accounts, now| {
                    services.typed(accounts, &draft, text, now)
                }),
            );
        }
        out
    }
}

/// Something to read from the server for a screen.
enum Read {
    Links,
    /// The files whose link ends with the connection to Google Drive.
    Affected,
    /// Has the server ask GitHub what waits.
    Queue,
    /// One that no list here has.
    Meeting(Id),
    Owners,
    Repositories(u64),
    Items(Shown),
    Thread(Subject),
    Files(Subject),
    Draft(String),
    /// The events between two moments.
    Calendar((i64, i64)),
    /// Has the server ask Google for what is new.
    Google,
}

impl Read {
    /// What is younger than a minute isn't read again, unless `again` says so.
    fn run(self, services: &mut Services, accounts: &mut Accounts, again: bool, now: Now) -> Step {
        match self {
            Self::Links => services.refresh_links(accounts, now),
            Self::Affected => services.open_affected(accounts, now),
            Self::Queue => services.sync_queue(accounts, now),
            Self::Meeting(id) => services.open_meeting(accounts, &id, again, now),
            Self::Owners => services.open_owners(accounts, again, now),
            Self::Repositories(owner) => services.open_repositories(accounts, owner, again, now),
            Self::Items(shown) => services.open_items(accounts, &shown, again, now),
            Self::Thread(subject) => services.open_thread(accounts, &subject, again, now),
            Self::Files(subject) => services.open_files(accounts, &subject, now),
            Self::Draft(draft) => services.open_draft(accounts, &draft, now),
            Self::Calendar(range) => services.open_calendar(accounts, range, now),
            Self::Google => services.sync_calendar(accounts, now),
        }
    }
}

impl Desk {
    /// The repositories of everyone who hasn't been paused by GitHub.
    fn repositories(&self, wants: impl Fn(u64) -> bool) -> Vec<Read> {
        let owners = self.services.github().owners().items().iter();
        let owners = owners.filter(|owner| !owner.suspended && wants(owner.id));
        owners.map(|owner| Read::Repositories(owner.id)).collect()
    }

    /// What to read when someone comes to this screen, or wants to see it anew. `range` is that of
    /// [`Desk::range`].
    fn news(&self, pane: &Pane, range: Option<(i64, i64)>) -> Vec<Read> {
        match pane {
            Pane::Connections | Pane::Calendars => vec![Read::Links],
            Pane::Calendar(..) | Pane::Event(..) => range.map(Read::Calendar).into_iter().collect(),
            Pane::Meeting(id) => vec![Read::Meeting(id.clone())],
            Pane::Leave(Service::GoogleDrive) => vec![Read::Affected],
            Pane::Repositories => {
                let mut reads = vec![Read::Owners];
                reads.extend(self.repositories(|_| true));
                reads
            }
            Pane::Repository(shown) => vec![Read::Items(shown.clone())],
            Pane::Thread(subject) => vec![Read::Thread(subject.clone())],
            Pane::Comment(subject) => vec![Read::Draft(comment_draft(subject))],
            Pane::Reply => {
                let reply = self.reply.iter();
                reply.map(|own| Read::Draft(own.draft.clone())).collect()
            }
            _ => vec![],
        }
    }

    /// What this screen needs and nobody has asked for yet, such as because the connection
    /// wasn't known before.
    fn misses(&self, pane: &Pane, range: Option<(i64, i64)>) -> Vec<Read> {
        if let Some(range) = range {
            let services = &self.services;
            let there = services.calendar().events(range);
            let is_asked = there.is_some_and(|there| {
                there.get().is_some() || there.is_loading() || there.problem().is_some()
            });
            let has_calendar = services.links().active(Service::GoogleCalendar).is_some();
            let asks = has_calendar && services.is_online() && !is_asked;
            return asks.then_some(Read::Calendar(range)).into_iter().collect();
        }
        if let Pane::Meeting(id) = pane {
            // Nobody says that one is missing before all others are here.
            let meetings = self.services.meetings();
            let is_missing = meetings.is_live() && meetings.get(id).is_none();
            let asks = is_missing && meetings.search(id).is_none();
            let one = asks.then(|| Read::Meeting(id.clone()));
            return one.into_iter().collect();
        }
        if self.services.links().active(Service::Github).is_none() {
            return vec![];
        }
        let github = self.services.github();
        match pane {
            Pane::Repositories if !is_asked(github.owners()) => vec![Read::Owners],
            Pane::Repositories => {
                self.repositories(|owner| !github.repositories(owner).is_some_and(is_asked))
            }
            Pane::Repository(shown) if !github.items(shown).is_some_and(is_asked) => {
                vec![Read::Items(shown.clone())]
            }
            Pane::Thread(subject) if github.thread(subject).is_none() => {
                vec![Read::Thread(subject.clone())]
            }
            Pane::Files(subject) => {
                let thread = github.thread(subject);
                let is_there = thread.is_some_and(|thread| is_asked(&thread.files));
                let files = (!is_there).then(|| Read::Files(subject.clone()));
                files.into_iter().collect()
            }
            _ => vec![],
        }
    }
}

impl Part for Desks {
    fn told(&mut self, accounts: &mut Accounts, told: &Told, now: Now) -> Outcome {
        let mut out = Outcome::default();
        match told {
            Told::Ready { .. } | Told::SignedIn { .. } => {
                let there = accounts.signed_in();
                let there: Vec<(u64, Id)> = there
                    .map(|own: &Account| (own.number, own.kept.user.clone()))
                    .collect();
                self.0
                    .retain(|number, _| there.iter().any(|(own, _)| own == number));
                for (number, me) in there {
                    if self.0.contains_key(&number) {
                        continue;
                    }
                    let own = me.clone();
                    let (services, step) = Services::new(accounts, number, me, Return::App, now);
                    self.0.insert(number, Desk::new(own, services));
                    out.join(self.call(accounts, number, now, |_, _, _| step));
                    // So that the button and the question before signing out know of it.
                    for draft in [DRAFT, EVENT] {
                        out.join(self.call(accounts, number, now, |services, accounts, now| {
                            services.open_draft(accounts, draft, now)
                        }));
                    }
                }
            }
            Told::Left { number, .. } => {
                self.0.remove(number);
            }
            _ => {
                for number in self.accounts() {
                    if self.0[&number].services.concerns(told) {
                        out.join(self.call(accounts, number, now, |services, accounts, now| {
                            services.told(accounts, told, now)
                        }));
                    }
                }
            }
        }
        out
    }

    fn wake(&self) -> Option<u64> {
        let desks = self.0.values();
        let wakes = desks.flat_map(|desk| [desk.wake, desk.keep_at, desk.minute]);
        wakes.flatten().min()
    }

    fn tick(&mut self, accounts: &mut Accounts, now: Now) -> Outcome {
        let mut out = Outcome::default();
        for account in self.accounts() {
            let desk = &self.0[&account];
            let is_due = |at: Option<u64>| at.is_some_and(|at| at <= now.ticks);
            let (keeps, wakes) = (is_due(desk.keep_at), is_due(desk.wake));
            if keeps {
                out.join(self.write_down(accounts, account, now));
            }
            if wakes {
                out.join(self.call(accounts, account, now, Services::tick));
            }
        }
        out
    }

    fn is_busy(&self) -> bool {
        let mut desks = self.0.values();
        desks.any(|desk| desk.plan.as_ref().is_some_and(|plan| plan.sent.is_some()))
    }

    fn pause(&mut self, accounts: &mut Accounts, now: Now) -> Outcome {
        let mut out = Outcome::default();
        for account in self.accounts() {
            out.join(self.write_down(accounts, account, now));
        }
        for desk in self.0.values_mut() {
            desk.rests = true;
        }
        out
    }

    fn is_resting(&self) -> bool {
        let mut desks = self.0.values();
        desks.any(|desk| desk.rests && desk.running > 0)
    }

    fn go_on(&mut self, _: &mut Accounts, _: Now) -> Outcome {
        for desk in self.0.values_mut() {
            desk.rests = false;
        }
        Outcome::default()
    }

    fn page(&self, _: &Accounts, (account, paper): (u64, &Paper), _: Now) -> Option<paper::Page> {
        match paper {
            Paper::Services(Text::Meeting) => self.of(account)?.page(account),
            Paper::Services(Text::Event) => self.of(account)?.event_page(account),
            Paper::Services(Text::Reply) => self.of(account)?.reply_page(account),
            Paper::Services(Text::Comment(draft)) => self.of(account)?.comment_page(account, draft),
            Paper::Board(_)
            | Paper::Note(_)
            | Paper::NoteName(_)
            | Paper::Setting(..)
            | Paper::People(_)
            | Paper::Drive(_) => None,
        }
    }

    fn held(&mut self, (account, paper, field): At<'_>) -> Option<&mut Held> {
        let Paper::Services(text) = paper else {
            return None;
        };
        let desk = self.0.get_mut(&account).filter(|_| field < fields(text))?;
        Some(desk.held.entry((text.clone(), field)).or_default())
    }

    fn wrote(
        &mut self,
        accounts: &mut Accounts,
        (account, paper, field): At<'_>,
        typing: Typing,
        now: Now,
    ) -> Outcome {
        let desk = self.0.get_mut(&account);
        let (Paper::Services(text), Some(desk)) = (paper, desk) else {
            return Outcome::default();
        };
        // What a field says that is locked by now, or wasn't open yet, is about nothing.
        let is_unread = |draft: &str| desk.services.draft(draft).is_none();
        let is_early = match text {
            Text::Comment(draft) => is_unread(draft),
            Text::Reply => desk.reply.as_ref().is_some_and(|own| is_unread(&own.draft)),
            Text::Meeting | Text::Event => false,
        };
        if is_early {
            return Outcome::default();
        }
        let form = desk.plan.as_ref().map(|plan| &plan.form);
        let known = match (text, field, form) {
            (Text::Comment(draft), 0, _) => desk.written(draft).to_owned(),
            (Text::Meeting, 0, Some(form)) => form.title.clone(),
            (Text::Meeting, 1, Some(form)) => form.description.clone(),
            (Text::Event, ..) => match &mut desk.event {
                Some(event) => event.text_of(field).clone(),
                None => return Outcome::default(),
            },
            (Text::Reply, ..) => match &desk.reply {
                Some(reply) => reply.note.clone(),
                None => return Outcome::default(),
            },
            _ => return Outcome::default(),
        };
        let held = desk.held.entry((text.clone(), field)).or_default();
        let both = held.wrote(typing.text, typing.chosen, typing.is_composing, &known);
        if both == known {
            return Outcome::default();
        }
        if let Text::Comment(draft) = text {
            let begins = Services::begins_anew(&known, &both);
            desk.comments.insert(draft.clone(), both);
            desk.keep_at.get_or_insert(now.ticks + SOON);
            if begins {
                // The first letter doesn't wait: a comment belongs to the GitHub account that is
                // connected when somebody begins it. Nor does an empty field, or the next letter
                // would look like more of what was there before.
                return self.write_down(accounts, account, now);
            }
        } else if *text == Text::Reply {
            if let Some(reply) = &mut desk.reply {
                reply.note = both;
                let (draft, note) = (reply.draft.clone(), reply.kept());
                desk.comments.insert(draft, note);
                desk.keep_at.get_or_insert(now.ticks + SOON);
            }
        } else if *text == Text::Event {
            if let Some(event) = &mut desk.event {
                *event.text_of(field) = both;
            }
            desk.touched_event(now);
        } else if let Some(plan) = &mut desk.plan {
            if field == 0 {
                plan.form.title = both;
            } else {
                plan.form.description = both;
            }
            desk.touched(now);
        }
        Outcome::default()
    }
}
