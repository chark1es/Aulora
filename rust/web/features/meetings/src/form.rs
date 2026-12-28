//! Planning a meeting, and changing one.
use crate::{
    model::{Book, book, on_change},
    time::{offset, zone},
};
use aulora_api::{
    Id,
    access::{Channel, ChannelKind, EVERYONE, Permission},
    meetings::Meeting,
};
use aulora_client_connections::{
    day::{Date, MINUTE, clock, local, read_clock},
    meeting::Form,
    words::length,
};
use aulora_web_shell::Route;
use aulora_web_ui::{Choice, Dialog, For, Show, TextArea, TextField, Toggle};
use aulora_web_workspace::{PeoplePicker, workspace};
use leptos::{prelude::*, task::spawn_local};
use std::collections::BTreeSet;

const LENGTHS: [i64; 7] = [15, 30, 45, 60, 90, 120, 240];
const LEADS: [i64; 7] = [0, 5, 10, 15, 30, 60, 120];

/// What the dialog begins with.
#[derive(Clone, PartialEq)]
pub struct Draft {
    form: Form,
    /// The one that is changed.
    meeting: Option<Meeting>,
}

/// Opens the form for a new meeting, over every view. Without a start, it begins at
/// the next half hour. For the calendar too, which knows the start and the length.
pub fn plan(starts_at: Option<i64>, minutes: Option<i64>) {
    let book = book();
    let half = 30 * MINUTE;
    let at = starts_at.unwrap_or_else(|| {
        let now = book.shell.live().server_time();
        (now.div_euclid(half) + 1) * half
    });
    let (first, from) = local(at, &offset);
    let mut form = Form::new(first, from);
    if minutes.is_some() {
        form.minutes = minutes;
    }
    let meeting = None;
    book.draft.set(Some(Draft { form, meeting }));
}

pub fn change(book: Book, meeting: Meeting) {
    let form = Form::of(&meeting, &offset);
    let meeting = Some(meeting);
    book.draft.set(Some(Draft { form, meeting }));
}

pub fn dialog(book: Book) -> AnyView {
    let open = RwSignal::new(false);
    on_change(move || open.set(book.draft.with(Option::is_some)));
    on_change(move || {
        // Closed by Escape or its own button.
        if !open.get() && book.draft.with_untracked(Option::is_some) {
            book.draft.set(None);
        }
    });
    let changes = move || {
        book.draft
            .with(|draft| draft.as_ref().is_some_and(|draft| draft.meeting.is_some()))
    };
    let title = Signal::derive(move || {
        String::from(if changes() {
            "Change the meeting"
        } else {
            "Plan a meeting"
        })
    });
    view! {
        <Dialog open title>
            {book.draft.get_untracked().map(|draft| fields(book, draft))}
        </Dialog>
    }
    .into_any()
}

/// Whether a meeting can take place there, for this person.
fn takes_calls(channel: &Channel) -> bool {
    let kind = channel.kind == ChannelKind::Voice || channel.kind.is_direct();
    kind && channel.permissions.has(Permission::Connect)
}

/// A room of its own, and then every channel by name.
fn places() -> Vec<(String, String)> {
    let channels = workspace().channels();
    let mut all: Vec<(String, String)> = channels.with(|channels| {
        let some = channels.values().filter(|channel| takes_calls(channel));
        some.map(|channel| (channel.id.to_string(), workspace().title(channel)))
            .collect()
    });
    all.sort_by_key(|(_, title)| title.to_lowercase());
    all.insert(0, (String::new(), "A room of its own".into()));
    all
}

fn minutes(count: i64) -> String {
    length(count * MINUTE)
}

/// The usual ones, and what this meeting has.
fn with_own(usual: &[i64], own: Option<i64>) -> Vec<i64> {
    let mut all = usual.to_vec();
    if let Some(own) = own.filter(|own| !all.contains(own)) {
        all.push(own);
        all.sort_unstable();
    }
    all
}

#[derive(Clone, Copy)]
struct Fields {
    title: RwSignal<String>,
    description: RwSignal<String>,
    /// As the browser writes them.
    date: RwSignal<String>,
    time: RwSignal<String>,
    /// Empty for no end.
    minutes: RwSignal<String>,
    lead: RwSignal<String>,
    /// Empty for a room of its own.
    place: RwSignal<String>,
    invite_only: RwSignal<bool>,
    people: RwSignal<BTreeSet<Id>>,
    roles: RwSignal<BTreeSet<Id>>,
}

impl Fields {
    fn new(form: &Form) -> Self {
        let minutes = form.minutes.map(|minutes| minutes.to_string());
        let place = form.channel.as_ref().map(ToString::to_string);
        Self {
            title: RwSignal::new(form.title.clone()),
            description: RwSignal::new(form.description.clone()),
            date: RwSignal::new(form.first.to_string()),
            time: RwSignal::new(clock(form.from)),
            minutes: RwSignal::new(minutes.unwrap_or_default()),
            lead: RwSignal::new(form.lead.to_string()),
            place: RwSignal::new(place.unwrap_or_default()),
            invite_only: RwSignal::new(form.invite_only),
            people: RwSignal::new(form.people.iter().cloned().collect()),
            roles: RwSignal::new(form.roles.iter().cloned().collect()),
        }
    }

    /// Tracks all of them.
    fn read(self) -> Result<Form, &'static str> {
        let first = Date::parse(&self.date.get()).ok_or("Choose a day.")?;
        // A browser without a clock of its own takes any text.
        let from = read_clock(&self.time.get()).ok_or("Enter a time, such as 14:30.")?;
        Ok(Form {
            title: self.title.get(),
            description: self.description.get(),
            first,
            from,
            minutes: self.minutes.get().parse().ok(),
            lead: self.lead.get().parse().unwrap_or_default(),
            channel: Id::new(self.place.get()),
            invite_only: self.invite_only.get(),
            people: self.people.get().into_iter().collect(),
            roles: self.roles.get().into_iter().collect(),
        })
    }
}

fn fields(book: Book, draft: Draft) -> AnyView {
    let Draft { form, meeting } = draft;
    let fields = Fields::new(&form);
    let changes = meeting.is_some();
    let open_end = !changes || form.minutes.is_none();
    let lengths = with_own(&LENGTHS, form.minutes);
    let lengths = Signal::derive(move || {
        let all = lengths
            .iter()
            .map(|count| (count.to_string(), minutes(*count)));
        let none = open_end.then(|| (String::new(), "Open end".to_owned()));
        all.chain(none).collect::<Vec<_>>()
    });
    let leads = with_own(&LEADS, Some(form.lead));
    let leads = Signal::derive(move || {
        let words = |count: i64| match count {
            0 => "At the start".to_owned(),
            _ => format!("{} before", minutes(count)),
        };
        let all = leads.iter().map(|count| (count.to_string(), words(*count)));
        all.collect::<Vec<_>>()
    });
    let own_room = move || fields.place.with(String::is_empty);
    let names = move || own_room() || fields.invite_only.get();
    let shifted = move || fields.read().is_ok_and(|form| form.is_shifted(&offset));
    let (busy, problem) = (RwSignal::new(false), RwSignal::new(None::<String>));
    let place = form.channel.clone();
    let meeting = StoredValue::new(meeting);
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if !busy.get_untracked() {
            save(book, fields, meeting.get_value(), busy, problem);
        }
    };
    view! {
        <form on:submit=submit>
            <TextField label="Title" value=fields.title />
            <TextArea label="Description (optional)" value=fields.description />
            <div class="side-by-side">
                <TextField label="Day" kind="date" value=fields.date />
                <TextField label="Start" kind="time" value=fields.time />
            </div>
            <p class="hint">
                {zone().map(|zone| format!("In your time zone: {}.", zone.replace('_', " ")))}
            </p>
            <Show when=shifted>
                <p class="hint" role="status">
                    "The clocks skip this time that night, so the meeting starts later."
                </p>
            </Show>
            <div class="side-by-side">
                <Choice
                    label="Length"
                    options=lengths
                    value=fields.minutes
                    on_change=Callback::new(move |now| fields.minutes.set(now))
                />
                <Choice
                    label="People can join"
                    options=leads
                    value=fields.lead
                    on_change=Callback::new(move |now| fields.lead.set(now))
                />
            </div>
            {if changes {
                // A meeting stays where it is.
                let title = move || {
                    let channel = place.as_ref().and_then(|id| workspace().channel(id));
                    channel
                        .map_or("A room of its own".to_owned(), |channel| workspace().title(&channel))
                };
                view! { <p>"Where: " {title}</p> }.into_any()
            } else {
                view! {
                    <Choice
                        label="Where"
                        options=Signal::derive(places)
                        value=fields.place
                        on_change=Callback::new(move |now| fields.place.set(now))
                    />
                }
                    .into_any()
            }}
            <Show when=move || !own_room()>
                <Toggle
                    label="Only people that I invite. Others can ask to join"
                    checked=fields.invite_only
                    on_change=Callback::new(move |on| fields.invite_only.set(on))
                />
            </Show>
            <Show when=names>{invitations(fields)}</Show>
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
            <button class="button primary" type="submit" disabled=move || busy.get()>
                {if changes { "Save" } else { "Plan the meeting" }}
            </button>
        </form>
    }
    .into_any()
}

/// Roles and people. Whoever plans a meeting comes anyway.
fn invitations(fields: Fields) -> AnyView {
    let (people, roles) = (fields.people, fields.roles);
    let named = move || {
        let names: Vec<String> =
            people.with(|people| people.iter().map(|id| workspace().name(id)).collect());
        names.join(", ")
    };
    let all = move || {
        let mut all = workspace().roles().get();
        all.retain(|role| role.id.as_str() != EVERYONE);
        all
    };
    let there = move || !all().is_empty();
    view! {
        <Show when=there>
            <fieldset class="rights">
                <legend>"Roles"</legend>
                <For each=all key=|role| (role.id.clone(), role.name.clone()) let(role)>
                    {
                        let (own, id) = (role.id.clone(), role.id);
                        let checked = Signal::derive(move || {
                            roles.with(|roles| roles.contains(&own))
                        });
                        let change = Callback::new(move |on: bool| {
                            roles
                                .update(|roles| {
                                    if on {
                                        roles.insert(id.clone());
                                    } else {
                                        roles.remove(&id);
                                    }
                                });
                        });
                        view! { <Toggle label=role.name checked on_change=change /> }
                    }
                </For>
            </fieldset>
        </Show>
        <Show when=move || people.with(|people| !people.is_empty())>
            <p>"Invited: " {named}</p>
        </Show>
        <PeoplePicker chosen=people />
    }
    .into_any()
}

/// Says what is wrong in the dialog, because the rest of the page is behind it.
fn save(
    book: Book,
    fields: Fields,
    meeting: Option<Meeting>,
    busy: RwSignal<bool>,
    problem: RwSignal<Option<String>>,
) {
    let live = book.shell.live();
    let now = live.server_time();
    let form = untrack(|| fields.read());
    let from = book.shell.route().get_untracked();
    problem.set(None);
    let refuse = move |message: String| {
        busy.try_set(false);
        problem.try_set(Some(message));
    };
    let form = match form {
        Ok(form) => form,
        Err(message) => return refuse(message.into()),
    };
    if let Some(meeting) = meeting {
        let update = match form.update(&meeting, now, &offset) {
            Ok(Some(update)) => update,
            Ok(None) => return book.draft.set(None),
            Err(message) => return refuse(message.into()),
        };
        busy.set(true);
        spawn_local(async move {
            match live.run(&update).await {
                Ok(()) => {
                    book.draft.set(None);
                    book.shell.say("Saved");
                }
                Err(failure) => refuse(failure.message),
            }
        });
        return;
    }
    let create = match form.create(now, &offset) {
        Ok(create) => create,
        Err(message) => return refuse(message.into()),
    };
    busy.set(true);
    spawn_local(async move {
        match live.run(&create).await {
            Ok(meeting) => {
                book.draft.set(None);
                book.shell.follow(from.as_ref(), &Route::Meeting(meeting));
            }
            Err(failure) => refuse(failure.message),
        }
    });
}
