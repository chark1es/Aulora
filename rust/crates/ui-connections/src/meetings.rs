//! Planned meetings: which ones there are, one of them with its door, and the form.

use aulora_api::{
    Code, Id,
    access::{Addon, ChannelKind, Permission},
    meetings::{MAX_LEAD, Meeting, MeetingStatus},
};
use aulora_client_connections::{
    calendar::Span,
    day::{Date, Offset, clock as show_clock, local, read_clock},
    event::soon,
    meeting::{Door, ELSEWHERE, Form, NEWER, NO_BASE, NOTE_FOR_ALL, Note, invitees},
    words::{DRAFTED, length},
};
use aulora_connections::{Hosted, Loaded, Meetings, Say, Services};
use aulora_ui_gpui::{
    Field,
    features::{Host, Place},
    kit::{self, Kind},
};
use aulora_workspace::Route;
use gpui::{
    AnyElement, AnyWindowHandle, App, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent,
    SharedString, Stateful, Subscription, Window, div, prelude::*,
};
use serde::{Deserialize, Serialize};

use crate::{
    calendar::copy,
    form::take_over,
    github::{clock, page},
    guests::{GuestsView, are_on, may_invite},
    library::library,
    model::{Model, press},
    parts::{Look, OfAccount, find_account, line, paragraphs, place_of, stack},
};

const DRAFT: &str = "meeting";
const UNREAD: &str =
    "Aulora doesn’t know yet whether you have begun a meeting here. Try again in a moment.";

/// The form as the device keeps it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Rough {
    form: Form,
    /// The day, the start, the length and how early people can join, as they were typed.
    typed: [String; 4],
    /// The meeting that it changes. `aulora-connections` writes it here for a new one that was made
    /// while somebody went on typing.
    of: Option<Id>,
    /// That meeting as it was when this began from it. It comes and goes with `of`.
    was: Option<Form>,
}

struct Plan {
    title: Field,
    description: Field,
    times: [Field; 4],
    /// Finds people to invite.
    find: Field,
    rough: Rough,
    /// What the draft and this form both had last.
    known: String,
    problem: Option<SharedString>,
    /// It is on its way to the server.
    sent: Option<Id>,
    /// What that will have made of the meeting.
    going: Option<Form>,
    /// Where somebody has sent it.
    window: Option<AnyWindowHandle>,
    _follows: Vec<Subscription>,
}

pub struct MeetingsView {
    model: Option<Entity<Model>>,
    host: Host,
    /// Nothing on the list.
    meeting: Option<Id>,
    past: bool,
    plan: Option<Box<Plan>>,
    /// Someone wants to cancel it, until they have confirmed it.
    cancels: bool,
    /// Its note is being made, and is shown in this window then.
    noting: Option<(Id, AnyWindowHandle)>,
    /// Beside a meeting that isn't over.
    guests: Option<Entity<GuestsView>>,
    focus: FocusHandle,
    _follows: Option<Subscription>,
}

/// What joins a meeting of a server, by the ID that the server has in the shell.
type Joins = dyn Fn(&str, &Meeting, &mut App);

/// Joins a meeting. The app sets it, because a call belongs to it and not to a tab.
pub struct Join(pub Box<Joins>);
impl gpui::Global for Join {}

pub fn route_of(meeting: &Id) -> Option<Route> {
    Route::object("meetings", "meeting", meeting.as_str()).ok()
}

fn note_route(note: &Id) -> Option<Route> {
    Route::object("notes", "note", note.as_str()).ok()
}

fn typed(form: &Form) -> [String; 4] {
    [
        form.first.to_string(),
        show_clock(form.from),
        form.minutes.map(|it| it.to_string()).unwrap_or_default(),
        form.lead.to_string(),
    ]
}

impl Rough {
    /// Notes which moment the typed start is, as [`Form::keep_up`] says. If the draft was written in
    /// another time zone, the same moment is shown by the clocks here. A start that is only typed in
    /// part isn't one yet.
    fn keep_up(&mut self, offset: Offset) {
        let [day, from, ..] = &self.typed;
        let Some(start) = Date::parse(day.trim()).zip(read_clock(from)) else {
            return;
        };
        (self.form.first, self.form.from) = start;
        if self.form.keep_up(offset) {
            let [day, from, ..] = typed(&self.form);
            (self.typed[0], self.typed[1]) = (day, from);
        }
    }

    /// Takes over what was typed, or says what isn't right.
    fn settle(&mut self) -> Result<(), &'static str> {
        let [day, from, minutes, lead] = &self.typed;
        self.form.first = Date::parse(day.trim()).ok_or("Write the day like 2027-03-01.")?;
        self.form.from = read_clock(from).ok_or("Write the start like 14:30.")?;
        self.form.minutes = match minutes.trim() {
            "" => None,
            text => Some(
                text.parse()
                    .map_err(|_| "Write the length in minutes, or leave it open.")?,
            ),
        };
        self.form.lead = lead
            .trim()
            .parse()
            .map_err(|_| "Write in minutes how early people can join.")?;
        Ok(())
    }
}

impl Plan {
    fn new(look: &Look, rough: Rough, cx: &mut Context<MeetingsView>) -> Self {
        let line = |name: &str, label: &'static str, value: &str, cx: &mut App| {
            let field = Field::line(look.id(&format!("plan.{name}")), label, cx);
            field.set_value(value.to_owned(), cx);
            field
        };
        let title = line("title", "Title", &rough.form.title, cx);
        let description = Field::text(look.id("plan.description"), "Description", 4, cx);
        description.set_value(rough.form.description.clone(), cx);
        let [day, from, minutes, lead] = &rough.typed;
        let times = [
            line("day", "Day", day, cx),
            line("from", "Starts at", from, cx),
            line(
                "minutes",
                "Minutes, or nothing to leave it open",
                minutes,
                cx,
            ),
            line("lead", "People can join so many minutes before", lead, cx),
        ];
        let find = line("find", "Invite people", "", cx).placeholder("A name", cx);
        let fields = [&title, &description, &find].into_iter().chain(&times);
        let follows = fields
            .map(|field| field.observe(cx, MeetingsView::changed))
            .collect();
        Self {
            title,
            description,
            times,
            find,
            rough,
            known: String::new(),
            problem: None,
            sent: None,
            going: None,
            window: None,
            _follows: follows,
        }
    }

    /// Takes over what somebody changed in another window.
    fn follow(&mut self, text: &str, cx: &mut App) {
        text.clone_into(&mut self.known);
        let Ok(new) = serde_json::from_str::<Rough>(text) else {
            return;
        };
        let (before, now) = (&self.rough.form, &new.form);
        let texts = [
            (&self.title, &before.title, &now.title),
            (&self.description, &before.description, &now.description),
        ];
        let times = self.times.iter().zip(&self.rough.typed).zip(&new.typed);
        let times = times.map(|((field, before), now)| (field, before, now));
        take_over(texts.into_iter().chain(times), cx);
        self.rough = new;
    }

    /// Takes over what others have made of the meeting since this began, or says what was changed
    /// on both sides.
    fn catch_up(&mut self, newest: Form, cx: &mut App) -> Result<(), String> {
        let was = self.rough.was.as_ref().ok_or(NO_BASE)?;
        let mut new = self.rough.clone();
        let both = new.form.follow(was, &newest);
        new.typed = typed(&new.form);
        new.was = Some(newest);
        let text = serde_json::to_string(&new).unwrap_or_default();
        self.follow(&text, cx);
        both.map_or(Ok(()), Err)
    }

    fn read(&mut self, cx: &App) {
        self.rough.form.title = self.title.value(cx).to_string();
        self.rough.form.description = self.description.value(cx).to_string();
        self.rough.typed = self
            .times
            .each_ref()
            .map(|field| field.value(cx).to_string());
    }
}

impl MeetingsView {
    pub fn new(host: Host, meeting: Option<Id>, cx: &mut Context<Self>) -> Self {
        Self {
            model: None,
            host,
            past: false,
            plan: None,
            cancels: false,
            noting: None,
            guests: None,
            focus: cx.focus_handle().tab_stop(true),
            _follows: None,
            meeting,
        }
    }

    fn open_past(&mut self, cx: &mut Context<Self>) {
        let Some(model) = &self.model else { return };
        model.update(cx, |model, cx| {
            let known = model.services(cx).is_some_and(|services| {
                let meetings = services.meetings();
                !meetings.past().is_empty() || meetings.is_loading_past()
            });
            if !known {
                model.drive(cx, |services, accounts, now| {
                    services.open_past(accounts, false, now)
                });
            }
        });
    }

    /// A link can lead to one that is over, or that nobody may see any more.
    fn find_meeting(&mut self, again: bool, cx: &mut Context<Self>) {
        let (Some(model), Some(id)) = (&self.model, &self.meeting) else {
            return;
        };
        let services = model.read(cx).services(cx);
        let asks = services.is_some_and(|services| {
            let meetings = services.meetings();
            // Without a list, it can still come with the first one.
            let listed = meetings.at().is_some() && meetings.get(id).is_none();
            listed && services.is_online() && (again || meetings.search(id).is_none())
        });
        if !asks {
            return;
        }
        let (model, id) = (model.clone(), id.clone());
        // The model can be what is speaking.
        cx.defer(move |cx| {
            model.update(cx, |model, cx| {
                model.drive(cx, |services, accounts, now| {
                    services.open_meeting(accounts, &id, again, now)
                });
            });
        });
    }

    /// Whoever hosts a meeting, or may invite to it, sees its guests.
    fn find_guests(&mut self, cx: &mut Context<Self>) {
        let (Some(model), Some(id)) = (&self.model, &self.meeting) else {
            return;
        };
        let read = model.read(cx);
        let services = read.services(cx).filter(|_| are_on(read, cx));
        let live = services.is_some_and(|services| services.meetings().planned().get(id).is_some());
        if !live {
            self.guests = None;
        } else if self.guests.is_none() {
            let (host, hosted) = (self.host.clone(), Hosted::Meeting(id.clone()));
            let this = cx.weak_entity();
            // The model is what is speaking.
            cx.defer(move |cx| {
                let guests = GuestsView::open(&host, hosted, cx);
                let _ = this.update(cx, |this, cx| {
                    if this.guests.is_none() {
                        this.guests = guests;
                        cx.notify();
                    }
                });
            });
        }
    }

    fn turn(&mut self, past: bool, cx: &mut Context<Self>) {
        self.past = past;
        if past {
            self.open_past(cx);
        }
        cx.notify();
    }

    // The form.

    fn draft(&self, cx: &App) -> Option<String> {
        let services = self.model.as_ref()?.read(cx).services(cx)?;
        let text = services.draft(DRAFT)?;
        (!text.is_empty()).then(|| text.to_owned())
    }

    /// Nobody knows yet whether somebody has begun something. Says so.
    fn is_unread(&self, cx: &mut Context<Self>) -> bool {
        let Some(model) = &self.model else {
            return true;
        };
        let services = model.read(cx).services(cx);
        let is_unread = services.is_some_and(|services| services.draft(DRAFT).is_none());
        if is_unread {
            model.update(cx, |model, cx| model.tell(UNREAD.to_owned(), cx));
        }
        is_unread
    }

    /// The draft may be another one, because somebody has changed, sent or discarded it in another
    /// window.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let (Some(plan), Some(model)) = (&mut self.plan, &self.model) else {
            return;
        };
        let services = model.read(cx).services(cx);
        let draft = services.and_then(|services| services.draft(DRAFT));
        let Some(draft) = draft.map(str::to_owned) else {
            return;
        };
        if draft == plan.known {
            return;
        }
        if draft.is_empty() {
            self.plan = None;
        } else {
            plan.follow(&draft, cx);
        }
    }

    fn begin(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.is_unread(cx) {
            return;
        }
        let Some(model) = &self.model else { return };
        let (offset, now) = clock(model, cx);
        let kept = self.draft(cx);
        let is_there = kept.is_some();
        let kept = kept.and_then(|text| serde_json::from_str::<Rough>(&text).ok());
        if is_there && kept.is_none() {
            // It is from another version of the app. The page says so then.
            model.update(cx, |model, cx| {
                model.drive(cx, |services, accounts, now| {
                    services.odd_draft(accounts, DRAFT, now)
                });
            });
            return cx.notify();
        }
        let rough = kept.unwrap_or_else(|| {
            let (first, from) = soon(now, &offset);
            let form = Form::new(first, from);
            Rough {
                typed: typed(&form),
                form,
                of: None,
                was: None,
            }
        });
        self.show(rough, w, cx);
    }

    fn change(&mut self, meeting: &Meeting, w: &mut Window, cx: &mut Context<Self>) {
        if self.is_unread(cx) {
            return;
        }
        if self.draft(cx).is_some() {
            // Another one must not take its place.
            self.begin(w, cx);
            if let Some(plan) = &mut self.plan
                && plan.rough.of.as_ref() != Some(&meeting.id)
            {
                plan.problem = Some(DRAFTED.into());
            }
            return;
        }
        let Some(model) = &self.model else { return };
        let (offset, _) = clock(model, cx);
        let form = Form::of(meeting, &offset);
        let rough = Rough {
            typed: typed(&form),
            was: Some(form.clone()),
            form,
            of: Some(meeting.id.clone()),
        };
        self.show(rough, w, cx);
    }

    fn show(&mut self, mut rough: Rough, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(model) = &self.model {
            rough.keep_up(&clock(model, cx).0);
        }
        let look = Look::new(&self.host, "meetings", cx);
        let mut plan = Plan::new(&look, rough, cx);
        plan.known = self.draft(cx).unwrap_or_default();
        w.focus(&plan.title.focus_handle(cx), cx);
        self.plan = Some(Box::new(plan));
        cx.notify();
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        let (Some(plan), Some(model)) = (&mut self.plan, &self.model) else {
            return;
        };
        let before = plan.rough.clone();
        plan.read(cx);
        if plan.rough != before {
            plan.problem = None;
            plan.rough.keep_up(&clock(model, cx).0);
            keep(model, plan, cx);
        }
        cx.notify();
    }

    /// Changes the form with something other than a field.
    fn set(&mut self, set: impl FnOnce(&mut Form), cx: &mut Context<Self>) {
        let (Some(plan), Some(model)) = (&mut self.plan, &self.model) else {
            return;
        };
        plan.read(cx);
        set(&mut plan.rough.form);
        plan.problem = None;
        keep(model, plan, cx);
        cx.notify();
    }

    fn forget(&mut self, cx: &mut Context<Self>) {
        self.plan = None;
        if let Some(model) = &self.model {
            model.update(cx, |model, cx| {
                model.drive(cx, |services, accounts, now| {
                    services.typed(accounts, DRAFT, String::new(), now)
                });
            });
        }
        cx.notify();
    }

    fn save(&mut self, w: &Window, cx: &mut Context<Self>) {
        let (Some(plan), Some(model)) = (&mut self.plan, &self.model) else {
            return;
        };
        if plan.sent.is_some() || is_sending(model, cx) {
            return;
        }
        plan.read(cx);
        let (offset, now) = clock(model, cx);
        let result = send(plan, model, &offset, now, cx);
        match result {
            Ok(Some(op)) => (plan.sent, plan.window) = (Some(op), Some(w.window_handle())),
            // Nothing is different, so there is nothing to do.
            Ok(None) => self.forget(cx),
            Err(problem) => plan.problem = Some(problem.into()),
        }
        cx.notify();
    }

    fn make_note(&mut self, meeting: Id, w: &mut Window, cx: &mut Context<Self>) {
        let Some(model) = self.model.clone().filter(|_| self.noting.is_none()) else {
            return;
        };
        let mut sent = None;
        model.update(cx, |model, cx| {
            model.drive(cx, |services, accounts, now| {
                let (op, step) = services.note_of_meeting(accounts, meeting, now);
                sent = op;
                step
            });
        });
        self.noting = sent.map(|op| (op, w.window_handle()));
        cx.notify();
    }

    /// Shows the note once the server has made it.
    fn show_note(&mut self, cx: &mut Context<Self>) {
        let (Some((op, window)), Some(model)) = (self.noting.clone(), &self.model) else {
            return;
        };
        let Some(ended) = model.update(cx, |model, _| model.ended(&op)) else {
            return;
        };
        self.noting = None;
        let model = model.downgrade();
        let host = self.host.clone();
        cx.defer(move |cx| match ended {
            Ok(id) => {
                let id = id.as_str().and_then(Id::new);
                if let Some(route) = id.as_ref().and_then(note_route) {
                    let _ = window.update(cx, |_, w, cx| host.open(&route, Place::Here, w, cx));
                }
            }
            Err(failure) => {
                let _ = model.update(cx, |model, cx| model.tell(failure.message, cx));
            }
        });
    }

    /// Whether the server has answered the form.
    fn settle(&mut self, cx: &mut Context<Self>) {
        let (Some(plan), Some(model)) = (&mut self.plan, &self.model) else {
            return;
        };
        let Some(op) = plan.sent.clone() else { return };
        let ended = model.update(cx, |model, _| model.ended(&op));
        match ended {
            None => {}
            Some(Ok(made)) => {
                // The page of a new one has the links for guests, among other things.
                let new = made.as_str().and_then(Id::new);
                let services = model.read(cx).services(cx);
                let draft = services.and_then(|services| services.draft(DRAFT));
                if let Some(draft) = draft.filter(|draft| !draft.is_empty()) {
                    // Somebody went on writing. That is a change of the meeting that is there now,
                    // if it is for the same place. The services have written into the draft whether
                    // it is.
                    let draft = draft.to_owned();
                    let (is_old, going) = (plan.rough.of.is_some(), plan.going.take());
                    plan.sent = None;
                    plan.follow(&draft, cx);
                    if is_old && going.is_some() {
                        plan.rough.was = going;
                        keep(model, plan, cx);
                    }
                    let is_change = plan.rough.of.is_some();
                    let words = if is_change { NEWER } else { ELSEWHERE };
                    plan.problem = Some(words.into());
                    return;
                }
                let route = new.filter(|_| plan.rough.of.is_none());
                let route = route.as_ref().and_then(route_of).zip(plan.window);
                let (this, host) = (cx.weak_entity(), self.host.clone());
                // The model is what is speaking.
                cx.defer(move |cx| {
                    let _ = this.update(cx, |this, cx| this.forget(cx));
                    if let Some((route, window)) = route {
                        let _ = window.update(cx, |_, w, cx| host.open(&route, Place::Here, w, cx));
                    }
                });
            }
            Some(Err(failure)) => {
                (plan.sent, plan.going) = (None, None);
                plan.problem = Some(failure.message.into());
            }
        }
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if self.plan.is_none() || event.is_held {
            return;
        }
        if stroke.key == "enter" && stroke.modifiers.secondary(cx) {
            self.save(w, cx);
        } else if stroke.key == "escape" {
            // It stays as a draft.
            self.plan = None;
            w.focus(&self.focus, cx);
            cx.notify();
        } else {
            return;
        }
        cx.stop_propagation();
    }

    // Drawing.

    fn list(
        &self,
        look: &Look,
        model: &Entity<Model>,
        services: &Services,
        cx: &Context<Self>,
    ) -> Div {
        let (offset, now) = clock(model, cx);
        let meetings = services.meetings();
        let row = |one: &Meeting| self.row(look, services, one, now, &offset);
        let rows: Vec<_> = if self.past {
            meetings.past().iter().map(row).collect()
        } else {
            meetings.planned().next(now).map(row).collect()
        };
        let empty = rows.is_empty();
        let more = (self.past && meetings.has_older()).then(|| {
            if meetings.is_loading_past() {
                return look.waiting("more", "Loading…");
            }
            let press = press(model, |services, accounts, now| {
                services.open_past(accounts, true, now)
            });
            look.button("more", "Show older ones", Kind::Other, press)
        });
        let problem = meetings.past_problem().filter(|_| self.past);
        let nothing = match (self.past, meetings.at().is_some()) {
            (true, _) if meetings.is_loading_past() => "Loading…",
            (true, _) => "No meeting is over yet.",
            (false, true) => "No meeting is planned.",
            (false, false) => "Loading…",
        };
        let plans = may_plan(model, cx).then(|| {
            let begin = cx.listener(|this: &mut Self, _, w, cx| this.begin(w, cx));
            let words = match self.draft(cx) {
                Some(_) => "Go on with your draft",
                None => "Plan a meeting",
            };
            look.button("plan", words, Kind::Main, begin)
        });
        let next = cx.listener(|this: &mut Self, _, _, cx| this.turn(false, cx));
        let past = cx.listener(|this: &mut Self, _, _, cx| this.turn(true, cx));
        let transcripts = reads_transcripts(model, cx).then(|| {
            let host = self.host.clone();
            look.button(
                "transcripts",
                "Transcripts",
                Kind::Other,
                move |event, w, cx| {
                    if let Some(route) = library() {
                        host.open(&route, place_of(event, cx), w, cx);
                    }
                },
            )
        });
        page(
            look,
            look.head()
                .child(kit::title(look.id("title"), "Meetings"))
                .child(
                    line()
                        .child(look.choice("next", "Next", !self.past, next))
                        .child(look.choice("past", "Past", self.past, past))
                        .children(transcripts)
                        .children(plans),
                )
                .children(age(look, meetings, now, &offset))
                .children(look.unknown(model, services, DRAFT))
                .children(look.notice(model, cx)),
            look.body("list")
                .gap_1()
                .when(empty, |x| x.child(look.text("nothing", nothing)))
                .children(rows)
                .children(
                    problem.map(|failure| look.problem("past.problem", failure.message.clone())),
                )
                .children(more),
        )
    }

    fn row(
        &self,
        look: &Look,
        services: &Services,
        one: &Meeting,
        now: i64,
        offset: Offset,
    ) -> Stateful<Div> {
        let today = local(now, offset).0;
        let when = Span::Time(one.starts_at, one.ends_at).words(today, offset);
        let door = services.meetings().planned().door(&one.id, now);
        let stands = match (door, one.status) {
            (_, MeetingStatus::Cancelled) => "Cancelled".to_owned(),
            (Some(door), _) => door.words(one, now),
            (None, _) => "Over".to_owned(),
        };
        let knocks = services.meetings().planned().waiting(&one.id, now).count();
        let knocks = (knocks > 0).then(|| match knocks {
            1 => "1 person waits".to_owned(),
            many => format!("{many} people wait"),
        });
        let mut about = vec![when, stands];
        about.extend(knocks);
        let about = about.join(" · ");
        let (host, route) = (look.host.clone(), route_of(&one.id));
        let words = format!("{}. {about}", one.title);
        kit::entry(look.colors, look.id(&format!("meeting.{}", one.id)), words)
            .child(kit::text(one.title.clone()))
            .child(look.muted(about))
            .on_click(move |event, w, cx| {
                if let Some(route) = &route {
                    host.open(route, place_of(event, cx), w, cx);
                }
            })
    }

    fn details(
        &self,
        look: &Look,
        model: &Entity<Model>,
        services: &Services,
        one: &Meeting,
        cx: &Context<Self>,
    ) -> Div {
        let (offset, now) = clock(model, cx);
        let today = local(now, &offset).0;
        let account = model.read(cx).access().workspace(cx);
        let lists = account.map(|account| &account.lists);
        let called = |id: &Id| lists.map_or("…", |lists| lists.called(id)).to_owned();
        let place = one.channel.as_ref().map(|channel| {
            let title = lists.and_then(|lists| Some(lists.title(lists.channel(channel)?)));
            title.unwrap_or_else(|| "A channel that you can’t see".into())
        });
        let mut about = vec![Span::Time(one.starts_at, one.ends_at).words(today, &offset)];
        about.push(match one.duration_minutes {
            Some(minutes) => length(minutes * 60_000),
            None => "Without a fixed end".into(),
        });
        about.push(place.unwrap_or_else(|| "In a room of its own".into()));
        about.push(format!("Planned by {}", called(&one.created_by)));
        let mut invited: Vec<_> = one.people.iter().map(called).collect();
        let roles = lists.map(|lists| lists.roles()).unwrap_or_default();
        let roles = roles.iter().filter(|role| one.roles.contains(&role.id));
        invited.extend(roles.map(|role| format!("everyone with {}", role.name)));
        let invited = match (one.invite_only, invited.is_empty()) {
            (false, _) => "Everyone who can join the channel".to_owned(),
            (true, true) => "Nobody is invited yet".to_owned(),
            (true, false) => invited.join(", "),
        };
        let planned = services.meetings().planned();
        let door = planned.door(&one.id, now);
        let waits = planned.waiting(&one.id, now).map(|waiting| {
            let name = called(&waiting.user);
            let what = match waiting.kind {
                aulora_api::meetings::WaitingKind::Early => "is early",
                aulora_api::meetings::WaitingKind::Knock => "asks to join",
            };
            let answer = |welcome: bool| {
                let (meeting, user) = (one.id.clone(), waiting.user.clone());
                press(model, move |services, accounts, now| {
                    services.answer_door(accounts, meeting.clone(), user.clone(), welcome, now)
                })
            };
            let id = format!("door.{}", waiting.user);
            line()
                .child(look.status(&id, format!("{name} {what}")).flex_1())
                .child(look.button(
                    &format!("{id}.admit"),
                    format!("Let {name} in"),
                    Kind::Other,
                    answer(true),
                ))
                .child(look.button(
                    &format!("{id}.decline"),
                    "Turn away",
                    Kind::Quiet,
                    answer(false),
                ))
        });
        let waits: Vec<_> = waits.collect();
        let live = door.is_some_and(|door| !matches!(door, Door::Over | Door::Cancelled));
        page(
            look,
            look.head()
                .child(kit::title(look.id("title"), one.title.clone()))
                .children(age(look, services.meetings(), now, &offset))
                .children(door.map(|door| self.door(look, model, one, door, now, cx)))
                .children(look.notice(model, cx)),
            look.body("meeting")
                .children(paragraphs(look, "about", about))
                .children(
                    (!one.description.is_empty())
                        .then(|| look.text("description", one.description.clone())),
                )
                .child(kit::section(look.id("invited"), "Invited"))
                .child(look.text("invited.who", invited))
                .when(!waits.is_empty(), |x| {
                    x.child(kit::section(look.id("waits"), "At the door"))
                        .children(waits)
                })
                .children(self.note(look, model, one, cx))
                .when(live, |x| x.children(copy(look, model, services, one)))
                .children(self.guests.clone().filter(|_| live))
                .when(live && one.hosts, |x| {
                    x.child(self.hosting(look, model, one, cx))
                }),
        )
    }

    /// What people write about it together. It is a note like any other.
    fn note(
        &self,
        look: &Look,
        model: &Entity<Model>,
        one: &Meeting,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let lists = &model.read(cx).access().workspace(cx)?.lists;
        let on = lists.workspace()?.addons.contains(&Addon::Notes);
        let me = lists.me()?;
        let may = |what| me.owner || me.permissions.has(what);
        let sees = on && may(Permission::ViewNotes);
        let note = Note::of(one, sees, may(Permission::CreateNotes))?;
        let words = note.words();
        Some(match note {
            Note::Open(id) => {
                let (host, route) = (self.host.clone(), note_route(&id)?);
                line().child(
                    look.button("note", words, Kind::Other, move |event, w, cx| {
                        host.open(&route, place_of(event, cx), w, cx);
                    }),
                )
            }
            Note::Make if self.noting.is_some() => line().child(look.waiting("note", words)),
            Note::Make => {
                let id = one.id.clone();
                let make = cx.listener(move |this: &mut Self, _, w, cx| {
                    this.make_note(id.clone(), w, cx);
                });
                stack()
                    .child(line().child(look.button("note", words, Kind::Other, make)))
                    .child(look.note("note.about", NOTE_FOR_ALL))
            }
        })
    }

    /// What the reader can do about getting in.
    fn door(
        &self,
        look: &Look,
        model: &Entity<Model>,
        one: &Meeting,
        door: Door,
        now: i64,
        cx: &Context<Self>,
    ) -> Div {
        let id = one.id.clone();
        // Without anything that runs calls, nobody may believe that they can join.
        let joins = cx.has_global::<Join>();
        let words = door.button().filter(|_| door != Door::Join || joins);
        let button = words.map(|words| match door {
            Door::Join => {
                let (host, one) = (self.host.clone(), one.clone());
                look.button("join", words, Kind::Main, move |_, _, cx| {
                    if let Some(server) = host.server(cx) {
                        join(&server, &one, cx);
                    }
                })
            }
            Door::Waits { .. } | Door::Asked => {
                let press = press(model, move |services, accounts, now| {
                    services.stop_waiting(accounts, &id, now)
                });
                look.button("stop", words, Kind::Other, press)
            }
            _ => {
                let press = press(model, move |services, accounts, now| {
                    services.wait_for(accounts, &id, now)
                });
                look.button("wait", words, Kind::Main, press)
            }
        });
        line()
            .child(look.status("door", door.words(one, now)).flex_1())
            .children(button)
    }

    /// What only hosts can do.
    fn hosting(
        &self,
        look: &Look,
        model: &Entity<Model>,
        one: &Meeting,
        cx: &Context<Self>,
    ) -> Div {
        let (own, id) = (one.clone(), one.id.clone());
        let change = cx.listener(move |this: &mut Self, _, w, cx| this.change(&own, w, cx));
        let locked = one.locked;
        let lock = press(model, move |services, accounts, now| {
            services.lock_meeting(accounts, id.clone(), !locked, now)
        });
        let lock_words = if locked {
            "Open the door"
        } else {
            "Close the door"
        };
        let early = {
            let id = one.id.clone();
            press(model, move |services, accounts, now| {
                services.admit_early(accounts, id.clone(), now)
            })
        };
        let ask = |cancels: bool| {
            cx.listener(move |this: &mut Self, _, _, cx| {
                this.cancels = cancels;
                cx.notify();
            })
        };
        let cancel = self.cancels.then(|| {
            let id = one.id.clone();
            let press = press(model, move |services, accounts, now| {
                services.cancel_meeting(accounts, id.clone(), now)
            });
            let words = if one.call.is_some() {
                "Cancel this meeting? Its call ends for everyone."
            } else {
                "Cancel this meeting? Everyone who is invited hears about it."
            };
            stack().child(look.problem("cancel.question", words)).child(
                line()
                    .child(look.button("cancel.yes", "Cancel the meeting", Kind::Main, press))
                    .child(look.button("cancel.no", "Keep it", Kind::Other, ask(false))),
            )
        });
        stack()
            .child(kit::section(look.id("hosting"), "You host this meeting"))
            .child(
                line()
                    .child(look.button("change", "Change", Kind::Other, change))
                    .child(look.button("lock", lock_words, Kind::Other, lock))
                    .child(look.button("early", "Let everyone in who is early", Kind::Other, early))
                    .when(!self.cancels, |x| {
                        x.child(look.button("cancel", "Cancel the meeting", Kind::Quiet, ask(true)))
                    }),
            )
            .children(cancel)
    }

    fn form(
        &self,
        look: &Look,
        model: &Entity<Model>,
        services: &Services,
        plan: &Plan,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let form = &plan.rough.form;
        let account = model.read(cx).access().workspace(cx);
        let lists = account.map(|account| &account.lists);
        let is_new = plan.rough.of.is_none();
        // Where it takes place can't be changed afterwards.
        let places = lists.filter(|_| is_new).map(|lists| {
            let voice = lists
                .channels()
                .filter(|one| one.kind == ChannelKind::Voice || one.kind.is_direct());
            let voice = voice.map(|one| (Some(one.id.clone()), lists.title(one)));
            let all = [(None, "A room of its own".to_owned())]
                .into_iter()
                .chain(voice);
            let all = all.map(|(id, title)| {
                let on = id == form.channel;
                let name = id.as_ref().map_or("room", Id::as_str);
                let name = format!("plan.place.{name}");
                let kind = if on { Kind::Main } else { Kind::Other };
                let set = cx.listener(move |this: &mut Self, _, _, cx| {
                    this.set(|form| form.channel.clone_from(&id), cx);
                });
                look.button(&name, title, kind, set).aria_toggled(on.into())
            });
            line().children(all.collect::<Vec<_>>())
        });
        let only = form.channel.is_some().then(|| {
            let on = form.invite_only;
            let set = cx.listener(move |this: &mut Self, _, _, cx| {
                this.set(|form| form.invite_only = !on, cx);
            });
            look.choice("plan.only", "Only invited people", on, set)
        });
        let invited = form.names_people().then(|| {
            let people = lists.into_iter().flat_map(|lists| lists.people());
            let all = invitees(people, &form.people, &plan.find.value(cx));
            let person = |on: bool, id: &Id, name: &str| {
                let own = id.clone();
                let set = cx.listener(move |this: &mut Self, _, _, cx| {
                    this.set(|form| toggle(&mut form.people, &own), cx);
                });
                let kind = if on { Kind::Main } else { Kind::Other };
                look.button(&format!("plan.person.{id}"), name.to_owned(), kind, set)
                    .aria_toggled(on.into())
            };
            let chosen = all.chosen.iter().map(|(id, name)| person(true, id, name));
            let chosen: Vec<_> = chosen.collect();
            let found = all.found.iter().map(|(id, name)| person(false, id, name));
            let found: Vec<_> = found.collect();
            let roles = lists.map(|lists| lists.roles()).unwrap_or_default();
            let roles = roles.iter().map(|role| {
                let on = form.roles.contains(&role.id);
                let own = role.id.clone();
                let set = cx.listener(move |this: &mut Self, _, _, cx| {
                    this.set(|form| toggle(&mut form.roles, &own), cx);
                });
                let kind = if on { Kind::Main } else { Kind::Other };
                look.button(
                    &format!("plan.role.{}", role.id),
                    role.name.clone(),
                    kind,
                    set,
                )
                .aria_toggled(on.into())
            });
            let roles: Vec<_> = roles.collect();
            stack()
                .when(!chosen.is_empty(), |x| x.child(line().children(chosen)))
                .child(plan.find.show(colors, w, cx))
                .child(line().children(found))
                .when(all.more, |x| {
                    x.child(look.note("plan.more", "There are more. Write more of the name."))
                })
                .child(look.note("plan.roles", "Or everyone with one of these roles"))
                .child(line().children(roles))
        });
        let offset = model.read(cx).offset();
        let zone = model.read(cx).zone().replace('_', " ");
        let zone = format!("In your time zone: {zone}.");
        let guests =
            (is_new && are_on(model.read(cx), cx) && may_invite(model.read(cx), cx)).then(|| {
                look.note(
                    "plan.guests",
                    "Once it is planned, you can make links for guests on its page.",
                )
            });
        let shifted = form.is_shifted(&offset).then(|| {
            look.note(
                "plan.shifted",
                "The clocks skip that time on this day, so it will be a bit later.",
            )
        });
        let sent = plan.sent.is_some() || services.is_sending(DRAFT);
        let save = cx.listener(|this: &mut Self, _, w, cx| this.save(w, cx));
        let words = if is_new { "Plan it" } else { "Save" };
        let save = if sent {
            look.waiting("plan.save", words)
        } else {
            look.button("plan.save", words, Kind::Main, save)
        };
        let gone = cx.listener(|this: &mut Self, _, _, cx| this.forget(cx));
        let waits = sent.then(|| {
            look.status(
                "plan.sent",
                if services.is_online() {
                    "Saving…"
                } else if is_new {
                    "You’re offline. The meeting is planned once you’re connected."
                } else {
                    "You’re offline. It isn’t saved yet. Leave Aulora open until you’re connected."
                },
            )
        });
        let title = if is_new {
            "Plan a meeting"
        } else {
            "Change the meeting"
        };
        let times = plan.times.iter().map(|field| {
            div()
                .flex_1()
                .min_w(kit::space(40))
                .child(field.show(colors, w, cx))
        });
        page(
            look,
            look.head().child(kit::title(look.id("title"), title)),
            look.body("plan.form")
                .child(plan.title.show(colors, w, cx))
                .child(line().children(times.collect::<Vec<_>>()))
                .child(look.note("plan.zone", zone))
                .children(shifted)
                .children(places)
                .children(only)
                .children(invited)
                .child(plan.description.show(colors, w, cx))
                .children(
                    plan.problem
                        .clone()
                        .map(|words| look.problem("plan.problem", words)),
                )
                .children(guests)
                .children(waits)
                // What is on its way can't be taken back here.
                .child(line().child(save).when(!sent, |x| {
                    x.child(look.button("plan.discard", "Discard", Kind::Other, gone))
                })),
        )
    }
}

/// Sends the form. Nothing if it changes nothing.
fn send(
    plan: &mut Plan,
    model: &Entity<Model>,
    offset: Offset,
    now: i64,
    cx: &mut App,
) -> Result<Option<Id>, String> {
    plan.rough.keep_up(offset);
    plan.rough.settle()?;
    if plan.rough.form.lead > MAX_LEAD {
        return Err("People can join at most two hours before the start.".into());
    }
    let mut sent = None;
    if let Some(of) = &plan.rough.of {
        let services = model.read(cx).services(cx);
        let there = services.and_then(|services| services.meetings().get(of));
        let there = there.ok_or("This meeting isn’t here any more.")?.clone();
        let is_free = plan.catch_up(Form::of(&there, offset), cx);
        // Before it leaves, and with what others have changed meanwhile.
        keep(model, plan, cx);
        is_free?;
        let Some(update) = plan.rough.form.update(&there, now, offset)? else {
            return Ok(None);
        };
        model.update(cx, |model, cx| {
            model.drive(cx, |services, accounts, now| {
                let (op, step) = services.replan(accounts, &update, now);
                sent = op;
                step
            });
        });
    } else {
        let create = plan.rough.form.create(now, offset)?;
        // The services compare what is written later with this, and the times are settled only now.
        keep(model, plan, cx);
        model.update(cx, |model, cx| {
            model.drive(cx, |services, accounts, now| {
                let (op, step) = services.plan(accounts, &create, now);
                sent = op;
                step
            });
        });
    }
    plan.going = sent.is_some().then(|| plan.rough.form.planned());
    let sent = sent.ok_or("This device can’t do that right now. Try again.")?;
    Ok(Some(sent))
}

/// Whether it is on its way, also from another window.
fn is_sending(model: &Entity<Model>, cx: &App) -> bool {
    let services = model.read(cx).services(cx);
    services.is_some_and(|services| services.is_sending(DRAFT))
}

fn keep(model: &Entity<Model>, plan: &mut Plan, cx: &mut App) {
    let text = serde_json::to_string(&plan.rough).unwrap_or_default();
    plan.known.clone_from(&text);
    model.update(cx, |model, cx| {
        model.drive(cx, |services, accounts, now| {
            services.typed(accounts, DRAFT, text, now)
        });
    });
}

fn toggle(list: &mut Vec<Id>, id: &Id) {
    if list.contains(id) {
        list.retain(|own| own != id);
    } else {
        list.push(id.clone());
    }
}

/// How old the list is, unless it is up to date.
fn age(look: &Look, meetings: &Meetings, now: i64, offset: Offset) -> Option<Stateful<Div>> {
    let words = match meetings.closed() {
        Some(failure) => failure.message.clone(),
        None if meetings.is_live() => return None,
        None => {
            let old = aulora_client_connections::words::as_of(meetings.at(), now, offset);
            format!("You’re offline. {old}.")
        }
    };
    Some(look.status("age", words))
}

fn reads_transcripts(model: &Entity<Model>, cx: &App) -> bool {
    let account = model.read(cx).access().workspace(cx);
    let lists = account.map(|account| &account.lists);
    let on = lists.and_then(|lists| lists.workspace());
    let on = on.is_some_and(|about| about.addons.contains(&Addon::Transcription));
    let me = lists.and_then(|lists| lists.me());
    on && me.is_some_and(|me| me.owner || me.permissions.has(Permission::ViewTranscripts))
}

fn may_plan(model: &Entity<Model>, cx: &App) -> bool {
    let account = model.read(cx).access().workspace(cx);
    let me = account.and_then(|account| account.lists.me());
    me.is_some_and(|me| {
        me.owner
            || me.permissions.has(Permission::Administrator)
            || me.permissions.has(Permission::ScheduleCalls)
            || me.permissions.has(Permission::ManageScheduledCalls)
    })
}

/// Joins a meeting, if this app can run calls.
fn join(server: &str, meeting: &Meeting, cx: &mut App) {
    if cx.has_global::<Join>() {
        cx.update_global::<Join, _>(|join, cx| (join.0)(server, meeting, cx));
    }
}

/// Goes in for someone who waited at a door.
pub fn enter(server: &str, model: &Entity<Model>, say: &Say, cx: &mut App) {
    let Say::Enter(id) = say else { return };
    let services = model.read(cx).services(cx);
    let meeting = services.and_then(|services| services.meetings().get(id).cloned());
    if let Some(meeting) = meeting {
        join(server, &meeting, cx);
    }
}

impl MeetingsView {
    /// Instead of a meeting that isn't here, or not yet.
    fn absent(
        &self,
        look: &Look,
        search: Option<&Loaded<Meeting>>,
        online: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let problem = search.and_then(Loaded::problem);
        let words: SharedString = match problem {
            None if !online => "You’re offline, and this device doesn’t have this meeting.".into(),
            None => "Loading…".into(),
            // The same for one that this person may not see.
            Some(why) if matches!(why.code, Code::NotFound | Code::Denied) => {
                "This meeting isn’t here. It may be gone, or not for you.".into()
            }
            Some(why) => why.message.clone().into(),
        };
        let again = problem.map(|_| {
            let again = cx.listener(|this: &mut Self, _, _, cx| this.find_meeting(true, cx));
            line().child(look.button("again", "Try again", Kind::Other, again))
        });
        let column = kit::column()
            .child(look.text("alone", words))
            .children(again);
        kit::page(look.id("page"), "Meetings")
            .track_focus(&self.focus)
            .child(column)
            .into_any_element()
    }
}

impl OfAccount for MeetingsView {
    fn host(&self) -> &Host {
        &self.host
    }
    fn model(&self) -> Option<&Entity<Model>> {
        self.model.as_ref()
    }
    fn attach(&mut self, model: Entity<Model>, cx: &mut Context<Self>) {
        self._follows = Some(cx.observe(&model, |this, _, cx| {
            this.settle(cx);
            this.follow(cx);
            this.show_note(cx);
            this.find_meeting(false, cx);
            this.find_guests(cx);
            cx.notify();
        }));
        model.update(cx, |model, cx| {
            model.drive(cx, |services, accounts, now| {
                services.open_draft(accounts, DRAFT, now)
            });
        });
        self.model = Some(model);
        // Those of an earlier sign-in belong to its account.
        self.guests = None;
        self.find_meeting(false, cx);
        self.find_guests(cx);
    }
}

impl Focusable for MeetingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for MeetingsView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let missing = find_account(self, cx);
        let look = Look::new(&self.host, "meetings", cx);
        let alone = |words: SharedString| -> AnyElement {
            kit::page(look.id("page"), "Meetings")
                .track_focus(&self.focus)
                .child(kit::column().child(look.text("alone", words)))
                .into_any_element()
        };
        let model = self.model.clone();
        let services = model.as_ref().and_then(|model| model.read(cx).services(cx));
        let (Some(model), Some(services)) = (&model, services) else {
            return alone(missing.into());
        };
        let shown = if let Some(plan) = &self.plan {
            self.form(&look, model, services, plan, w, cx)
        } else if let Some(id) = &self.meeting {
            let meetings = services.meetings();
            match meetings.get(id) {
                Some(one) => self.details(&look, model, services, one, cx),
                None => {
                    let search = meetings.search(id);
                    return self.absent(&look, search, services.is_online(), cx);
                }
            }
        } else {
            self.list(&look, model, services, cx)
        };
        shown
            .id(look.id("page"))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_client_connections::day::HOUR;

    #[test]
    fn what_was_typed_becomes_a_meeting_or_a_reason() {
        let form = Form::new(Date::parse("2027-03-01").unwrap(), 600);
        let mut rough = Rough {
            typed: typed(&form),
            form,
            of: None,
            was: None,
        };
        assert_eq!(rough.typed, ["2027-03-01", "10:00", "30", "5"]);
        // Typed in London, and opened again two hours further east.
        rough.keep_up(&|_| 0);
        rough.keep_up(&|_| 2 * HOUR);
        assert_eq!(rough.typed, ["2027-03-01", "12:00", "30", "5"]);
        rough.keep_up(&|_| 0);
        assert_eq!(rough.settle(), Ok(()));
        rough.typed[2] = " ".into();
        assert_eq!(rough.settle(), Ok(()));
        assert_eq!(rough.form.minutes, None);
        rough.typed[2] = "an hour".into();
        assert!(rough.settle().unwrap_err().contains("length"));
        rough.typed[1] = "later".into();
        assert!(rough.settle().unwrap_err().contains("14:30"));
        let text = serde_json::to_string(&rough).unwrap();
        assert_eq!(serde_json::from_str::<Rough>(&text).unwrap(), rough);
        // The services write this into it, once a new one is there that somebody went on with.
        let mut text: serde_json::Value = serde_json::from_str(&text).unwrap();
        text["of"] = "m1".into();
        text["was"] = text["form"].clone();
        let rough: Rough = serde_json::from_value(text).unwrap();
        assert_eq!(rough.of, Id::new("m1"));
        assert_eq!(rough.was, Some(rough.form));
    }

    #[test]
    fn a_person_is_invited_and_taken_off_again() {
        let mira = Id::new("mira").unwrap();
        let mut people = vec![];
        toggle(&mut people, &mira);
        assert_eq!(people, std::slice::from_ref(&mira));
        toggle(&mut people, &mira);
        assert!(people.is_empty());
    }
}
