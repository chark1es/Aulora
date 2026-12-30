//! The form for an event at Google. What someone wrote stays in this browser until Google has
//! it, also after the page was closed.
use crate::face::Face;
use aulora_api::{
    Code, Command, Id,
    calendar::{
        Answer, Create, Delete, Event, GetWrite, MAIL_NOTICE, Reach, Respond, Update as Rewrite,
        When, Write, Written,
    },
};
use aulora_client_connections::{
    calendar::{Key, title, writable},
    day::{Date, clock, local, read_clock},
    event::{Form, Times, soon},
    invite,
    words::DRAFTED,
};
use aulora_web_connections::offset;
use aulora_web_identity::{End, Once, act};
use aulora_web_shell::{UNSETTLED, UNSTORED};
use aulora_web_ui::{Choice, Dialog, Show, TextArea, TextField, Toggle, fresh_id};
use js_sys::{Array, Intl::DateTimeFormat, Object, Reflect};
use leptos::{prelude::*, task::spawn_local};
use serde::{Deserialize, Serialize};
use std::{cell::RefCell, collections::BTreeMap, time::Duration};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rough {
    form: Form,
    calendar: Id,
    /// Which event it changes, and the version that the person saw.
    of: Option<(String, String)>,
    /// The version of its series, if it was changed on its own.
    #[serde(default)]
    series_version: Option<String>,
    /// Others are invited.
    guests: bool,
    notify: bool,
    /// It is on its way to the server, which can have it already.
    #[serde(default)]
    once: Option<Once>,
    /// It is on its way to Google under this ID, so it must not be sent again.
    sent: Option<Id>,
    /// What the change can be for, if it is one of a series, and what it is for.
    #[serde(default)]
    reaches: Vec<Reach>,
    #[serde(default)]
    reach: Reach,
    /// Names the time that it was then.
    #[serde(default)]
    at: Option<When>,
}

/// Something without a form of its own that is on its way to Google.
#[derive(Clone)]
enum Leaving {
    /// A deletion, with the title.
    Deleted(String),
    /// An answer to an invitation.
    Answered {
        title: String,
        /// Names what this browser keeps of its note.
        name: String,
        /// The note as it was sent, and what was kept of it then.
        note: String,
        kept: Option<String>,
    },
}

impl Rough {
    /// Whether anything would be lost with it.
    fn is_worth(&self) -> bool {
        self.is_leaving() || self.form.is_changed(&offset)
    }

    /// Whether it changes this very event, and not another time of its series.
    fn is_about(&self, event: &Event) -> bool {
        self.of
            .as_ref()
            .is_some_and(|(id, _)| invite::is_one(event, (&self.calendar, id), self.at.as_ref()))
    }

    /// Nobody may change it now, or send it a second time.
    fn is_leaving(&self) -> bool {
        self.once.is_some() || self.sent.is_some()
    }
}

/// The one event that someone writes, and what else is on its way to Google.
#[derive(Clone, Copy)]
pub struct Desk {
    face: Face,
    rough: RwSignal<Option<Rough>>,
    /// What somebody began before that and nobody has finished, the newest first. This browser can
    /// say late that it has one. Each comes back once the one before it is done.
    behind: RwSignal<Vec<Rough>>,
    open: RwSignal<bool>,
    problem: RwSignal<Option<String>>,
    /// The server doesn't have it yet.
    sending: RwSignal<bool>,
    leaving: StoredValue<Vec<(Id, Leaving)>>,
    /// Somebody looks again in a moment, and how often that was so.
    waits: StoredValue<bool>,
    tries: StoredValue<u32>,
}

const BEHIND: &str = "You began another event here earlier, and it isn’t saved either. It’s here again once you \
                      have saved or discarded this one.";
const UNSURE: &str =
    "Aulora doesn’t know whether this arrived. Look in the calendar before you save it again.";

thread_local! {
    /// An operation that didn't leave yet, because this browser has to have it first. It outlives
    /// the view, so that the next one doesn't take it for one that was stored.
    static FRESH: RefCell<Option<Id>> = const { RefCell::new(None) };
}

/// The name of this browser's time zone, such as `Europe/Berlin`.
fn zone() -> String {
    let format = DateTimeFormat::new(&Array::new(), &Object::new());
    let zone = Reflect::get(&format.resolved_options(), &"timeZone".into());
    let zone = zone.ok().and_then(|zone| zone.as_string());
    zone.unwrap_or_else(|| "Etc/UTC".into())
}

impl Desk {
    pub fn new(face: Face) -> Self {
        let desk = Self {
            face,
            rough: RwSignal::new(None),
            behind: RwSignal::new(vec![]),
            open: RwSignal::new(false),
            problem: RwSignal::new(None),
            sending: RwSignal::new(false),
            leaving: StoredValue::new(vec![]),
            waits: StoredValue::new(false),
            tries: StoredValue::new(0),
        };
        face.draft
            .keeps(move || desk.words(), move |left| desk.found(left));
        // Also at the start: the page can have been closed while something was on its way.
        Effect::new(move |_| {
            face.answers();
            desk.tries.set_value(0);
            desk.look();
        });
        Effect::new(move |_| {
            if !desk.open.get() && !desk.is_worth_untracked() {
                desk.next();
            }
        });
        desk
    }

    /// What there is to keep, the oldest first, as [`Draft::keeps`] gives it back. Tracks it.
    ///
    /// [`Draft::keeps`]: aulora_web_shell::Draft::keeps
    fn words(self) -> String {
        let text = |rough: &Rough| serde_json::to_string(rough).ok();
        let mut all: Vec<String> = self
            .behind
            .with(|behind| behind.iter().rev().filter_map(text).collect());
        all.extend(self.rough.with(|rough| {
            let worth = rough.as_ref().filter(|rough| rough.is_worth());
            worth.and_then(text)
        }));
        all.join("\n\n")
    }

    /// An earlier page left this, or this one before a long time without the server.
    fn found(self, left: &str) {
        // One from another version can't be read, and is of no use.
        let Some(left) = aulora_api::decode::<Rough>(left.as_bytes()) else {
            return;
        };
        let is_open = self.open.get_untracked();
        if !is_open && !self.is_worth_untracked() {
            self.rough.set(Some(left));
            return self.look();
        }
        self.behind.update(|behind| behind.push(left));
        if is_open {
            self.problem.set(Some(BEHIND.into()));
        }
    }

    /// This one is done. What somebody began before that comes in its place.
    fn next(self) {
        let next = self
            .behind
            .try_update(|behind| (!behind.is_empty()).then(|| behind.remove(0)))
            .flatten();
        let is_there = next.is_some();
        self.rough.set(next);
        if is_there {
            self.look();
        }
    }

    fn is_worth_untracked(self) -> bool {
        self.rough
            .with_untracked(|rough| rough.as_ref().is_some_and(Rough::is_worth))
    }

    /// Shows what someone began. Another one must not take its place.
    fn go_on(self) -> bool {
        let there = self.is_worth_untracked();
        if there {
            // It can be from another time zone.
            self.edit(|_| {});
            self.look();
            self.open.set(true);
        }
        there
    }

    /// A new event, at this time or at the next good one.
    pub fn write(self, at: Option<(Date, u16)>) {
        if !self.face.can_write_untracked() || self.go_on() {
            return;
        }
        let calendar = self.face.calendars.with_untracked(|all| {
            let all = all.as_deref().unwrap_or_default();
            writable(all).first().map(|one| one.id.clone())
        });
        let Some(calendar) = calendar else { return };
        let (now, on) = (self.face.now.get_untracked(), self.face.on.get_untracked());
        // The chosen day, unless nobody chose one.
        let other = (on != local(now, &offset).0).then_some((on, 9 * 60));
        let mut form = match at.or(other) {
            Some((day, from)) => Form::new(day, from, &zone()),
            None => Form::at(soon(now, &offset), &zone(), &offset),
        };
        form.keep_up(&offset);
        self.begin(Rough {
            form,
            calendar,
            of: None,
            series_version: None,
            guests: false,
            notify: false,
            once: None,
            sent: None,
            reaches: vec![],
            reach: Reach::One,
            at: None,
        });
    }

    pub fn change(self, event: &Event) {
        if self.go_on() {
            let is_other = self.rough.with_untracked(|rough| {
                let rough = rough.as_ref().filter(|rough| !rough.is_leaving());
                rough.is_some_and(|rough| !rough.is_about(event))
            });
            if is_other {
                self.problem.set(Some(DRAFTED.into()));
            }
            return;
        }
        let Some(form) = Form::of(event, &zone(), &offset) else {
            return;
        };
        self.begin(Rough {
            form,
            calendar: event.calendar.clone(),
            of: Some((event.event.clone(), event.version.clone())),
            series_version: event.series_version.clone(),
            guests: invite::has_guests(event),
            // Nobody gets a mail before somebody says so.
            notify: false,
            once: None,
            sent: None,
            reaches: event.reaches.clone(),
            reach: Reach::One,
            at: invite::at(event),
        });
    }

    fn begin(self, rough: Rough) {
        self.problem.set(None);
        self.rough.set(Some(rough));
        self.open.set(true);
    }

    fn discard(self) {
        self.open.set(false);
        self.problem.set(None);
        self.next();
    }

    fn save(self) {
        let Some(rough) = self.rough.get_untracked() else {
            return;
        };
        if self.sending.get_untracked() || rough.is_leaving() {
            return;
        }
        let draft = match rough.form.draft(&offset) {
            Ok(draft) => draft,
            Err(problem) => return self.problem.set(Some(problem.words().into())),
        };
        let shell = self.face.shell;
        let calendar = rough.calendar;
        let once = match rough.of {
            None => Once::new(shell, &Create { calendar, draft }),
            Some((event, version)) => {
                let update = Rewrite {
                    calendar,
                    event,
                    version,
                    series_version: rough.series_version,
                    draft,
                    notify: rough.notify,
                    reach: rough.reach,
                    at: rough.at,
                };
                Once::new(shell, &update)
            }
        };
        FRESH.set(Some(once.op.clone()));
        self.mark(|rough| rough.once = Some(once));
        self.leave();
    }

    /// Changes what is in the form, unless it is on its way. Its times stand for the same moments
    /// before and after that, wherever this browser is by now.
    fn edit(self, change: impl FnOnce(&mut Rough)) {
        if self
            .rough
            .with_untracked(|rough| rough.as_ref().is_none_or(Rough::is_leaving))
        {
            return;
        }
        self.mark(|rough| {
            rough.form.keep_up(&offset);
            change(rough);
            rough.form.keep_up(&offset);
        });
    }

    fn mark(self, change: impl FnOnce(&mut Rough)) {
        self.rough.update(|rough| {
            if let Some(rough) = rough {
                change(rough);
            }
        });
    }

    /// Sends what is marked for it, also after the page was loaded again. The server does the same
    /// one only once. So a new one doesn't leave before this browser has it: after a crash nobody
    /// would know of it, and somebody would save the event a second time. Until that is certain, nobody
    /// takes it back either: the next start can find it, and sends it.
    fn leave(self) {
        let once = self
            .rough
            .with_untracked(|rough| rough.as_ref().and_then(|rough| rough.once.clone()));
        let Some(once) = once.filter(|_| !self.sending.get_untracked()) else {
            return;
        };
        self.problem.set(None);
        let shell = self.face.shell;
        if once.is_old(shell) {
            self.mark(|rough| rough.once = None);
            return self.problem.set(Some(UNSURE.into()));
        }
        self.sending.set(true);
        self.face.draft.keeps_now();
        let is_fresh = FRESH.with_borrow(|own| own.as_ref() == Some(&once.op));
        // One from before is there already.
        let stored = is_fresh.then(|| self.face.draft.stores());
        if matches!(stored, Some(None)) {
            FRESH.set(None);
            self.sending.set(false);
            self.mark(|rough| rough.once = None);
            return self.problem.set(Some(UNSTORED.into()));
        }
        let user = shell.user().get_untracked();
        spawn_local(async move {
            if let Some(stored) = stored.flatten() {
                if !stored.is_quick().await {
                    if self.open.try_get_untracked() == Some(false) {
                        shell.tell(format!("Your event isn’t saved yet. {UNSETTLED}"));
                    }
                    self.problem.try_set(Some(UNSETTLED.into()));
                    stored.ends().await;
                    self.problem.try_set(None);
                }
                FRESH.with_borrow_mut(|own| {
                    if own.as_ref() == Some(&once.op) {
                        *own = None;
                    }
                });
            }
            // It goes on when they are back.
            if shell.user().get_untracked() != user {
                return;
            }
            let end = once.run(shell).await;
            // Then the next view goes on with it.
            if self.sending.try_set(false).is_some() {
                return;
            }
            match end {
                End::Done(output) => {
                    let write = aulora_api::read::<Write>(&output);
                    if write.is_none() {
                        self.problem.set(Some(UNSURE.into()));
                    }
                    self.mark(|rough| {
                        rough.once = None;
                        rough.sent = write.map(|write| write.id);
                    });
                    self.look();
                }
                End::Refused(why) => {
                    self.mark(|rough| rough.once = None);
                    if !self.open.get_untracked() {
                        shell.tell(format!("Your event wasn’t saved. {why}"));
                    }
                    self.problem.set(Some(why));
                }
                End::Unclear => self.later(),
            }
        });
    }

    /// Looks again in a moment, and each time a bit later. Not every end is heard, and a question
    /// can fail.
    fn later(self) {
        if self.waits.get_value() {
            return;
        }
        self.waits.set_value(true);
        let tries = self.tries.get_value();
        self.tries.set_value(tries + 1);
        let pause = (3_u64 << tries.min(7)).min(300);
        let again = move || {
            if !self.waits.is_disposed() {
                self.waits.set_value(false);
                self.look();
            }
        };
        set_timeout(again, Duration::from_secs(pause));
    }

    pub fn delete(self, event: &Event, reach: Reach, notify: bool) {
        let command = Delete {
            calendar: event.calendar.clone(),
            event: event.event.clone(),
            version: event.version.clone(),
            series_version: event.series_version.clone(),
            notify,
            reach,
            at: invite::at(event),
        };
        let leaving = Leaving::Deleted(title(event).to_owned());
        self.send(command, leaving);
    }

    /// What someone wrote to an invitation before.
    pub fn note(self, event: &Event) -> String {
        let all = self.notes();
        let kept = all.get(&Key::of(event).mark());
        let kept = kept.and_then(|kept| invite::kept(kept));
        kept.unwrap_or_else(|| invite::said(event)).to_owned()
    }

    /// By the marks of their events, as [`invite::keep`] has them.
    fn notes(self) -> BTreeMap<String, String> {
        // This browser can say late what it has. Then that stands before what was typed meanwhile,
        // which counts more.
        // One after the other: a map that is collected at once is sorted first, and nothing else
        // here needs the code for that.
        let mut all = BTreeMap::new();
        self.face.notes.text.with_untracked(|text| {
            for part in text.split("\n\n") {
                let part: Option<BTreeMap<String, String>> = aulora_api::decode(part.as_bytes());
                all.extend(part.unwrap_or_default());
            }
        });
        all
    }

    /// Keeps the note for an answer, also if the page is closed. Empty text forgets it.
    fn keep(self, name: &str, kept: String) {
        let mut all = self.notes();
        match kept.is_empty() {
            true => all.remove(name),
            false => all.insert(name.to_owned(), kept),
        };
        let text = match all.is_empty() {
            true => String::new(),
            false => serde_json::to_string(&all).unwrap_or_default(),
        };
        let there = self.face.notes.text;
        if there.with_untracked(|there| *there != text) {
            there.set(text);
        }
    }

    /// Someone writes this for an answer.
    pub fn noted(self, event: &Event, note: &str) {
        let kept = invite::keep(note, invite::said(event));
        self.keep(&Key::of(event).mark(), kept);
    }

    /// Sends the answer to an invitation. False if the note is too long.
    pub fn respond(
        self,
        event: &Event,
        answer: Answer,
        reach: Reach,
        note: &str,
        notify: bool,
    ) -> bool {
        self.noted(event, note);
        let Some(note) = invite::note(note) else {
            return false;
        };
        let name = Key::of(event).mark();
        // It stays until Google has it.
        let leaving = Leaving::Answered {
            title: title(event).to_owned(),
            kept: self.notes().remove(&name),
            name,
            note: note.clone(),
        };
        let command = Respond {
            calendar: event.calendar.clone(),
            event: event.event.clone(),
            version: event.version.clone(),
            series_version: event.series_version.clone(),
            reach,
            at: invite::at(event),
            answer,
            note,
            notify,
        };
        self.send(command, leaving);
        true
    }

    fn send<C: Command<Output = Write> + 'static>(self, command: C, leaving: Leaving) {
        let shell = self.face.shell;
        spawn_local(async move {
            let write = act(shell, &command).await;
            if self.leaving.is_disposed() {
                return;
            }
            match write {
                Some(write) => {
                    self.leaving
                        .update_value(|all| all.push((write.id, leaving)));
                    self.look();
                }
                None => {
                    if let Some(words) = self.replaced(&leaving) {
                        shell.tell(words);
                    }
                }
            }
        });
    }

    /// For an answer that wasn't sent. Its note is still kept, unless somebody wrote another one
    /// since. That one stays, and this says what the first one was.
    fn replaced(self, leaving: &Leaving) -> Option<String> {
        let Leaving::Answered {
            title,
            name,
            note,
            kept,
        } = leaving
        else {
            return None;
        };
        let is_other = self.notes().get(name) != kept.as_ref();
        (is_other && !note.is_empty())
            .then(|| format!("Your answer to “{title}” wasn’t sent. It had the note “{note}”."))
    }

    /// Asks what Google said to everything that is on its way.
    fn look(self) {
        self.leave();
        let sent = self
            .rough
            .with_untracked(|rough| rough.as_ref().and_then(|rough| rough.sent.clone()));
        if let Some(id) = sent {
            self.ask(id, None);
        }
        for (id, leaving) in self.leaving.get_value() {
            self.ask(id, Some(leaving));
        }
    }

    fn ask(self, id: Id, leaving: Option<Leaving>) {
        let shell = self.face.shell;
        spawn_local(async move {
            let found = shell.http().ask(&GetWrite { id: id.clone() }).await;
            if self.rough.is_disposed() {
                return;
            }
            let problem = match found {
                Ok(Written::Sending) => return self.later(),
                Ok(Written::Done) => None,
                Ok(Written::Failed { message }) => Some(message),
                // Nobody will ever know more about it.
                Err(failure) if failure.code == Code::NotFound => Some(
                    "Aulora doesn’t know whether Google took it. Look in the calendar first."
                        .into(),
                ),
                Err(_) => return self.later(),
            };
            match leaving {
                Some(leaving) => self.left(&id, &leaving, problem),
                None => self.saved(&id, problem),
            }
        });
    }

    fn left(self, id: &Id, leaving: &Leaving, problem: Option<String>) {
        let mut own = false;
        self.leaving.update_value(|all| {
            let before = all.len();
            all.retain(|(one, _)| one != id);
            own = all.len() < before;
        });
        // Two answers can be on their way at once.
        if !own {
            return;
        }
        let shell = self.face.shell;
        match (leaving, problem) {
            (Leaving::Deleted(_), None) => shell.say("It is deleted from Google Calendar"),
            (Leaving::Deleted(title), Some(why)) => {
                shell.tell(format!("“{title}” wasn’t deleted. {why}"));
            }
            (Leaving::Answered { name, kept, .. }, None) => {
                // Somebody can have written another note since, for the next answer.
                if self.notes().get(name) == kept.as_ref() {
                    self.keep(name, String::new());
                }
                shell.say("Your answer is in Google Calendar");
            }
            (Leaving::Answered { title, .. }, Some(why)) => {
                let words = self.replaced(leaving);
                let words =
                    words.unwrap_or_else(|| format!("Your answer to “{title}” wasn’t sent."));
                shell.tell(format!("{words} {why}"));
            }
        }
        self.face.refresh();
    }

    fn saved(self, id: &Id, problem: Option<String>) {
        let own = self.rough.with_untracked(|rough| {
            let sent = rough.as_ref().and_then(|rough| rough.sent.as_ref());
            sent == Some(id)
        });
        if !own {
            return;
        }
        let shell = self.face.shell;
        self.face.refresh();
        let Some(why) = problem else {
            self.discard();
            shell.say("The event is in Google Calendar");
            return;
        };
        self.rough.update(|rough| {
            if let Some(rough) = rough {
                rough.sent = None;
            }
        });
        if !self.open.get_untracked() {
            shell.tell(format!("Your event wasn’t saved. {why}"));
        }
        self.problem.set(Some(why));
    }
}

/// Over the days: what someone began and didn't finish.
pub fn kept(desk: Desk) -> AnyView {
    let some = move || {
        let worth = desk
            .rough
            .with(|rough| rough.as_ref().is_some_and(Rough::is_worth));
        worth && !desk.open.get()
    };
    let sent = move || {
        desk.rough
            .with(|rough| rough.as_ref().is_some_and(Rough::is_leaving))
    };
    view! {
        <Show when=some>
            <div class="row">
                <p role="status">
                    {move || {
                        if sent() {
                            "Your event is on its way to Google Calendar."
                        } else {
                            "You have an event that isn’t saved."
                        }
                    }}
                </p>
                <Show when=move || !sent()>
                    <div class="actions">
                        <button
                            class="button"
                            type="button"
                            aria-haspopup="dialog"
                            on:click=move |_| {
                                desk.go_on();
                            }
                        >
                            "Go on"
                        </button>
                        <button class="button" type="button" on:click=move |_| desk.discard()>
                            "Discard"
                        </button>
                    </div>
                </Show>
            </div>
        </Show>
    }
    .into_any()
}

pub fn dialog(desk: Desk) -> AnyView {
    let title = Signal::derive(move || {
        let new = desk
            .rough
            .with(|rough| rough.as_ref().is_none_or(|rough| rough.of.is_none()));
        (if new { "New event" } else { "Change event" }).to_owned()
    });
    view! {
        <Dialog open=desk.open title>
            {form(desk)}
        </Dialog>
    }
    .into_any()
}

/// Which times of a series something is for. Nothing to choose for a single event.
pub fn reaches(
    all: &[Reach],
    value: impl Fn() -> Reach + Send + Sync + 'static,
    take: impl Fn(Reach) + Send + Sync + 'static,
) -> AnyView {
    if all.is_empty() {
        return ().into_any();
    }
    let words = |reach: Reach| invite::reach(reach).to_owned();
    let options: Vec<_> = all.iter().map(|one| (words(*one), words(*one))).collect();
    let all = all.to_vec();
    let on_change = Callback::new(move |chosen: String| {
        if let Some(reach) = all.iter().find(|one| invite::reach(**one) == chosen) {
            take(*reach);
        }
    });
    view! {
        <Choice
            label="Which times"
            options
            value=Signal::derive(move || words(value()))
            on_change
        />
    }
    .into_any()
}

/// A day or a time. The browser asks for it in the reader's own way.
fn moment(
    label: &'static str,
    kind: &'static str,
    value: impl Fn() -> String + Send + Sync + 'static,
    take: impl Fn(String) + 'static,
) -> AnyView {
    let id = fresh_id("field");
    view! {
        <div class="field">
            <label for=id.clone()>{label}</label>
            <input
                id=id
                type=kind
                required=true
                autocomplete="off"
                prop:value=value
                on:change=move |event| take(event_target_value(&event))
            />
        </div>
    }
    .into_any()
}

fn form(desk: Desk) -> AnyView {
    let rough = desk.rough;
    let Some(first) = rough.get_untracked() else {
        return ().into_any();
    };
    let title = RwSignal::new(first.form.title.clone());
    let place = RwSignal::new(first.form.place.clone());
    let text = RwSignal::new(first.form.description.clone());
    let edit = move |change: &dyn Fn(&mut Rough)| desk.edit(|rough| change(rough));
    Effect::new(move |before: Option<()>| {
        let (title, place, text) = (title.get(), place.get(), text.get());
        if before.is_some() {
            edit(&move |rough| {
                rough.form.title.clone_from(&title);
                rough.form.place.clone_from(&place);
                rough.form.description.clone_from(&text);
            });
        }
    });
    let times = move |read: fn(&Times) -> String| {
        move || {
            rough.with(|rough| {
                rough
                    .as_ref()
                    .map(|rough| read(&rough.form.times))
                    .unwrap_or_default()
            })
        }
    };
    let day = move |text: &str, put: fn(&mut Times, Date)| {
        if let Some(day) = Date::parse(text) {
            edit(&|rough| put(&mut rough.form.times, day));
        }
    };
    let time = move |text: &str, put: fn(&mut Times, u16)| {
        if let Some(time) = read_clock(text) {
            edit(&|rough| put(&mut rough.form.times, time));
        }
    };
    let is = move |read: fn(&Rough) -> bool| {
        Memo::new(move |_| rough.with(|rough| rough.as_ref().is_some_and(read)))
    };
    let (whole, notify) = (is(|rough| rough.form.times.whole), is(|rough| rough.notify));
    let shifted = is(|rough| rough.form.is_shifted(&offset));
    let sent = is(Rough::is_leaving);
    let busy = move || desk.sending.get() || sent.get();
    let calendars = Signal::derive(move || {
        desk.face.calendars.with(|all| {
            let all = writable(all.as_deref().unwrap_or_default());
            let named =
                |one: &&aulora_api::calendar::Calendar| (one.id.to_string(), one.name.clone());
            all.iter().map(named).collect::<Vec<_>>()
        })
    });
    let own = Signal::derive(move || {
        rough.with(|rough| {
            let calendar = rough.as_ref().map(|rough| rough.calendar.to_string());
            calendar.unwrap_or_default()
        })
    });
    let new = first.of.is_none();
    let before = first
        .form
        .before(desk.face.today.get_untracked(), &offset)
        .map(|words| view! { <p class="hint">{format!("This changes {words}.")}</p> });
    let guests = first.guests;
    let reach = Memo::new(move |_| {
        rough.with(|rough| rough.as_ref().map(|rough| rough.reach).unwrap_or_default())
    });
    let besides = Memo::new(move |_| {
        rough.with(|rough| {
            let rough = rough.as_ref()?;
            invite::besides(rough.reach, rough.form.moves(&offset), rough.guests)
        })
    });
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        desk.save();
    };
    view! {
        <form on:submit=save>
            <fieldset disabled=busy>
                {before}
                {reaches(
                    &first.reaches,
                    move || reach.get(),
                    move |reach| edit(&|rough| rough.reach = reach),
                )}
                <Show when=move || besides.with(Option::is_some)>
                    <p class="hint">{move || besides.get()}</p>
                </Show>
                <TextField label="Title" value=title required=false />
                <Toggle
                    label="Whole days"
                    checked=whole
                    on_change=Callback::new(move |on: bool| {
                        edit(&|rough| rough.form.times.take_whole(on));
                    })
                />
                <div class="facts">
                    {moment(
                        "First day",
                        "date",
                        times(|times| times.first.to_string()),
                        move |text| day(&text, |times, day| times.begin(day, times.from)),
                    )}
                    <Show when=move || !whole.get()>
                        {moment(
                            "Starts at",
                            "time",
                            times(|times| clock(times.from)),
                            move |text| time(&text, |times, time| times.begin(times.first, time)),
                        )}
                    </Show>
                </div>
                <div class="facts">
                    {moment(
                        "Last day",
                        "date",
                        times(|times| times.last.to_string()),
                        move |text| day(&text, |times, day| times.last = day),
                    )}
                    <Show when=move || !whole.get()>
                        {moment(
                            "Ends at",
                            "time",
                            times(|times| clock(times.to)),
                            move |text| time(&text, |times, time| times.to = time),
                        )}
                    </Show>
                </div>
                <Show when=move || shifted.get()>
                    <p class="hint">
                        "The clocks skip that time on this day, so it will be a bit later."
                    </p>
                </Show>
                <TextField label="Place" value=place required=false />
                <TextArea label="Description" value=text />
                <Show when=move || new && calendars.with(|all| all.len() > 1)>
                    <Choice
                        label="Calendar"
                        options=calendars
                        value=own
                        on_change=Callback::new(move |id: String| {
                            if let Some(id) = Id::new(id) {
                                edit(&|rough| rough.calendar = id.clone());
                            }
                        })
                    />
                </Show>
                <Show when=move || guests>
                    <Toggle
                        label=invite::TELL_GUESTS
                        checked=notify
                        on_change=Callback::new(move |on: bool| edit(&|rough| rough.notify = on))
                    />
                    <Show when=move || !notify.get()>
                        <p class="hint">{MAIL_NOTICE}</p>
                    </Show>
                </Show>
            </fieldset>
            <p role="status">
                {move || busy().then_some("Your event is on its way to Google Calendar.")}
            </p>
            <p class="problem" role="alert">
                {move || desk.problem.get()}
            </p>
            <div class="actions">
                <button class="button primary" type="submit" disabled=busy>
                    "Save"
                </button>
                <button
                    class="button"
                    type="button"
                    disabled=busy
                    on:click=move |_| desk.discard()
                >
                    "Discard"
                </button>
            </div>
        </form>
    }
    .into_any()
}
