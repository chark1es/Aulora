//! The form for an event at Google. What someone wrote stays in this browser until Google has
//! it, also after the page was closed.
use crate::face::Face;
use aulora_api::{
    Code, Id,
    calendar::{Create, Delete, Event, GetWrite, Update as Rewrite, Write, Written},
    connections::Access,
};
use aulora_client_connections::{
    calendar::{title, writable},
    day::{Date, clock, local, read_clock},
    event::{Form, Times, soon},
};
use aulora_web_connections::offset;
use aulora_web_identity::act;
use aulora_web_shell::Draft;
use aulora_web_ui::{Choice, Dialog, Show, TextArea, TextField, Toggle, fresh_id};
use js_sys::{Array, Intl::DateTimeFormat, Object, Reflect};
use leptos::{prelude::*, task::spawn_local};
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rough {
    form: Form,
    calendar: Id,
    /// Which event it changes, and the version that the person saw.
    of: Option<(String, String)>,
    /// Others are invited.
    guests: bool,
    notify: bool,
    /// It is on its way to Google under this ID, so it must not be sent again.
    sent: Option<Id>,
}

impl Rough {
    /// Whether anything would be lost with it.
    fn is_worth(&self) -> bool {
        self.sent.is_some() || self.form.is_changed(&offset)
    }
}

/// The one event that someone writes, and what else is on its way to Google.
#[derive(Clone, Copy)]
pub struct Desk {
    face: Face,
    draft: Draft,
    rough: RwSignal<Option<Rough>>,
    open: RwSignal<bool>,
    problem: RwSignal<Option<String>>,
    /// The server doesn't have it yet.
    sending: RwSignal<bool>,
    /// What was deleted, with the title.
    leaving: StoredValue<Vec<(Id, String)>>,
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
        let user = face.shell.user().get_untracked();
        let stream = format!("user:{}", user.as_ref().map(Id::as_str).unwrap_or_default());
        let draft = Draft::new(face.shell, stream, "calendar.event".into());
        // One from another version can't be read, and is of no use.
        let kept = draft.text.with_untracked(|text| serde_json::from_str(text));
        let desk = Self {
            face,
            draft,
            rough: RwSignal::new(kept.ok()),
            open: RwSignal::new(false),
            problem: RwSignal::new(None),
            sending: RwSignal::new(false),
            leaving: StoredValue::new(vec![]),
        };
        Effect::new(move |_| {
            let text = desk.rough.with(|rough| {
                let worth = rough.as_ref().filter(|rough| rough.is_worth());
                worth.and_then(|rough| serde_json::to_string(rough).ok())
            });
            let text = text.unwrap_or_default();
            if desk.draft.text.with_untracked(|there| *there != text) {
                desk.draft.text.set(text);
            }
        });
        // Also at the start: the page can have been closed while something was on its way.
        Effect::new(move |_| {
            face.answers();
            desk.look();
        });
        Effect::new(move |_| {
            if !desk.open.get() && !desk.is_worth_untracked() {
                desk.rough.set(None);
            }
        });
        desk
    }

    fn is_worth_untracked(self) -> bool {
        self.rough
            .with_untracked(|rough| rough.as_ref().is_some_and(Rough::is_worth))
    }

    /// Whether someone can add an event. Tracks it.
    pub fn can_write(self) -> bool {
        let some = self.face.calendars.with(|all| {
            let all = all.as_deref().unwrap_or_default();
            !writable(all).is_empty()
        });
        some && self.face.access() == Some(Access::Write)
    }

    /// Shows what someone began. Another one must not take its place.
    fn go_on(self) -> bool {
        let there = self.is_worth_untracked();
        if there {
            self.look();
            self.open.set(true);
        }
        there
    }

    /// A new event, at this time or at the next good one.
    pub fn write(self, at: Option<(Date, u16)>) {
        if !untrack(|| self.can_write()) || self.go_on() {
            return;
        }
        let calendar = self.face.calendars.with_untracked(|all| {
            let all = all.as_deref().unwrap_or_default();
            writable(all).first().map(|one| one.id.clone())
        });
        let Some(calendar) = calendar else { return };
        let (now, on) = (self.face.now.get_untracked(), self.face.on.get_untracked());
        // The chosen day, unless nobody chose one.
        let (day, from) = at.unwrap_or_else(|| {
            if on == local(now, &offset).0 {
                soon(now, &offset)
            } else {
                (on, 9 * 60)
            }
        });
        self.begin(Rough {
            form: Form::new(day, from, &zone()),
            calendar,
            of: None,
            guests: false,
            notify: false,
            sent: None,
        });
    }

    pub fn change(self, event: &Event) {
        if self.go_on() {
            return;
        }
        let Some(form) = Form::of(event, &zone(), &offset) else {
            return;
        };
        let guests = event.guests.iter().any(|guest| !guest.own);
        self.begin(Rough {
            form,
            calendar: event.calendar.clone(),
            of: Some((event.event.clone(), event.version.clone())),
            guests,
            notify: guests,
            sent: None,
        });
    }

    fn begin(self, rough: Rough) {
        self.problem.set(None);
        self.rough.set(Some(rough));
        self.open.set(true);
    }

    fn discard(self) {
        self.rough.set(None);
        self.problem.set(None);
        self.open.set(false);
    }

    fn save(self) {
        let Some(rough) = self.rough.get_untracked() else {
            return;
        };
        if self.sending.get_untracked() || rough.sent.is_some() {
            return;
        }
        let draft = match rough.form.draft(&offset) {
            Ok(draft) => draft,
            Err(problem) => return self.problem.set(Some(problem.words().into())),
        };
        self.problem.set(None);
        self.sending.set(true);
        let shell = self.face.shell;
        spawn_local(async move {
            let calendar = rough.calendar.clone();
            let write = match rough.of.clone() {
                None => act(shell, &Create { calendar, draft }).await,
                Some((event, version)) => {
                    let update = Rewrite {
                        calendar,
                        event,
                        version,
                        draft,
                        notify: rough.notify,
                    };
                    act(shell, &update).await
                }
            };
            if self.sending.try_set(false).is_some() {
                return;
            }
            let Some(Write { id, .. }) = write else {
                return;
            };
            self.rough.update(|there| {
                if let Some(there) = there {
                    there.sent = Some(id);
                }
            });
            self.look();
        });
    }

    pub fn delete(self, event: &Event, notify: bool) {
        let command = Delete {
            calendar: event.calendar.clone(),
            event: event.event.clone(),
            version: event.version.clone(),
            notify,
        };
        let title = title(event).to_owned();
        let shell = self.face.shell;
        spawn_local(async move {
            let write = act(shell, &command).await;
            if let Some(write) = write
                && !self.leaving.is_disposed()
            {
                self.leaving
                    .update_value(|leaving| leaving.push((write.id, title)));
                self.look();
            }
        });
    }

    /// Asks what Google said to everything that is on its way.
    fn look(self) {
        let sent = self
            .rough
            .with_untracked(|rough| rough.as_ref().and_then(|rough| rough.sent.clone()));
        if let Some(id) = sent {
            self.ask(id, None);
        }
        for (id, title) in self.leaving.get_value() {
            self.ask(id, Some(title));
        }
    }

    fn ask(self, id: Id, deleted: Option<String>) {
        let shell = self.face.shell;
        spawn_local(async move {
            let found = shell.http().ask(&GetWrite { id: id.clone() }).await;
            if self.rough.is_disposed() {
                return;
            }
            let problem = match found {
                Ok(Written::Sending) => return,
                Ok(Written::Done) => None,
                Ok(Written::Failed { message }) => Some(message),
                // Nobody will ever know more about it.
                Err(failure) if failure.code == Code::NotFound => Some(
                    "Aulora doesn’t know whether Google took it. Look in the calendar first."
                        .into(),
                ),
                Err(_) => return,
            };
            match deleted {
                Some(title) => self.deleted(&id, &title, problem),
                None => self.saved(&id, problem),
            }
        });
    }

    fn deleted(self, id: &Id, title: &str, problem: Option<String>) {
        let mut own = false;
        self.leaving.update_value(|leaving| {
            let before = leaving.len();
            leaving.retain(|(one, _)| one != id);
            own = leaving.len() < before;
        });
        // Two answers can be on their way at once.
        if !own {
            return;
        }
        let shell = self.face.shell;
        match problem {
            None => shell.say("The event is deleted from Google Calendar"),
            Some(why) => shell.tell(format!("“{title}” wasn’t deleted. {why}")),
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
            .with(|rough| rough.as_ref().is_some_and(|rough| rough.sent.is_some()))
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
    let edit = move |change: &dyn Fn(&mut Rough)| {
        rough.update(|rough| {
            if let Some(rough) = rough {
                change(rough);
            }
        });
    };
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
    let sent = is(|rough| rough.sent.is_some());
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
    let guests = first.guests;
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        desk.save();
    };
    view! {
        <form on:submit=save>
            <fieldset disabled=busy>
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
                        label="Mail the guests about it"
                        checked=notify
                        on_change=Callback::new(move |on: bool| edit(&|rough| rough.notify = on))
                    />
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
