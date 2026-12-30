//! Planning a meeting, and changing one. It is a part of its own, for whoever opens it.
use crate::{
    has,
    model::{Book, Draft, on_change},
    plan::NewMeeting,
    time::{offset, zone},
};
use aulora_api::{
    Id,
    access::{Addon, Channel, ChannelKind, EVERYONE, Permission},
    meetings::Meeting,
};
use aulora_client_connections::{
    day::{Date, MINUTE, clock, local, read_clock},
    meeting::{Form, Noted},
    words::length,
};
use aulora_web_ui::{Choice, For, Show, TextArea, TextField, Toggle};
use aulora_web_workspace::{choose_people, workspace};
use leptos::{prelude::*, task::spawn_local};
use std::collections::BTreeSet;

const LENGTHS: [i64; 7] = [15, 30, 45, 60, 90, 120, 240];
const LEADS: [i64; 7] = [0, 5, 10, 15, 30, 60, 120];

/// Without a start, a new one begins at the next half hour.
fn new(book: Book, starts_at: Option<i64>, minutes: Option<i64>) -> Form {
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
    form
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
    /// The links for guests are shown once it is planned.
    guests: RwSignal<bool>,
    /// Which moment the start is, see [`Form::keep_up`].
    noted: StoredValue<Option<Noted>>,
}

/// What the fields with a text have for this form, in the order of [`Fields::texts`].
fn written(form: &Form) -> [String; 6] {
    let minutes = form.minutes.map(|minutes| minutes.to_string());
    [
        form.title.clone(),
        form.description.clone(),
        form.first.to_string(),
        clock(form.from),
        minutes.unwrap_or_default(),
        form.lead.to_string(),
    ]
}

fn set(ids: &[Id]) -> BTreeSet<Id> {
    ids.iter().cloned().collect()
}

impl Fields {
    fn new(form: &Form, guests: bool) -> Self {
        let place = form.channel.as_ref().map(ToString::to_string);
        let [title, description, date, time, minutes, lead] = written(form).map(RwSignal::new);
        Self {
            title,
            description,
            date,
            time,
            minutes,
            lead,
            place: RwSignal::new(place.unwrap_or_default()),
            invite_only: RwSignal::new(form.invite_only),
            people: RwSignal::new(set(&form.people)),
            roles: RwSignal::new(set(&form.roles)),
            guests: RwSignal::new(guests),
            noted: StoredValue::new(form.noted),
        }
    }

    fn texts(self) -> [RwSignal<String>; 6] {
        [
            self.title,
            self.description,
            self.date,
            self.time,
            self.minutes,
            self.lead,
        ]
    }

    /// Shows what became of the form when it followed the changes of others, or the clocks.
    fn show(self, form: &Form) {
        self.noted.set_value(form.noted);
        for (field, text) in self.texts().into_iter().zip(written(form)) {
            if field.with_untracked(|own| *own != text) {
                field.set(text);
            }
        }
        self.invite_only.set(form.invite_only);
        self.people.set(set(&form.people));
        self.roles.set(set(&form.roles));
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
            noted: self.noted.get_value(),
        })
    }

    /// Notes which moment the start is after each change of it. This page can be open while somebody
    /// travels.
    fn keep_up(self) {
        if let Ok(mut form) = self.read() {
            if form.keep_up(&offset) {
                self.show(&form);
            }
            self.noted.set_value(form.noted);
        }
    }
}

/// The form for what [`Book::draft`] asks for, inside the dialog.
pub fn form(book: Book) -> AnyView {
    // It can be closed again before this part is here.
    let Some(draft) = book.draft.get_untracked() else {
        return ().into_any();
    };
    let mut guests = false;
    let (mut form, meeting) = match draft {
        Draft::New(starts_at, minutes) => {
            // One that is still on its way, or that came back, comes first.
            let sent = book.new.get_untracked();
            let sent = sent.and_then(|new| new.rough.get_untracked());
            guests = sent.as_ref().is_some_and(|sent| sent.guests);
            let form = sent.map(|sent| sent.form);
            (form.unwrap_or_else(|| new(book, starts_at, minutes)), None)
        }
        Draft::Change(meeting) => (Form::of(&meeting, &offset), Some(*meeting)),
    };
    form.keep_up(&offset);
    let fields = Fields::new(&form, guests);
    on_change(move || fields.keep_up());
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
    // What becomes of a new one goes on without this form.
    let leaves = book.new.get_untracked().filter(|_| !changes);
    if let Some(new) = leaves {
        on_cleanup(move || new.closed());
    }
    let locked = move || busy.get() || leaves.is_some_and(NewMeeting::is_leaving);
    let said = move || {
        let theirs = || leaves?.problem.try_get().flatten();
        problem.get().or_else(theirs)
    };
    let place = form.channel.clone();
    let meeting = StoredValue::new(meeting);
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if !untrack(locked) {
            save(book, fields, meeting, busy, problem);
        }
    };
    view! {
        <form on:submit=submit>
            // What is typed now wouldn't be saved any more.
            <fieldset class="whole" disabled=locked>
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
                <Show when=move || {
                    !changes && has(Addon::GuestCalls) && workspace().can(Permission::CreateGuestLinks)
                }>
                    <Toggle
                        label="Then make a link for guests"
                        checked=fields.guests
                        on_change=Callback::new(move |on| fields.guests.set(on))
                    />
                </Show>
            </fieldset>
            <p class="problem" role="alert">
                {said}
            </p>
            <button class="button primary" type="submit" disabled=locked>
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
    // Other clients can invite everyone with one role. It isn't offered here, but whoever changes
    // such a meeting has to see it, and can take it back.
    let has_all = move || roles.with(|roles| roles.iter().any(|role| role.as_str() == EVERYONE));
    let had_all = untrack(has_all);
    let all = move || {
        let mut all = workspace().roles().get();
        all.retain_mut(|role| {
            let is_all = role.id.as_str() == EVERYONE;
            if is_all {
                role.name = "Everyone in the workspace".into();
            }
            !is_all || had_all || has_all()
        });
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
        {choose_people(people, false)}
    }
    .into_any()
}

/// Says what is wrong in the dialog, because the rest of the page is behind it.
fn save(
    book: Book,
    fields: Fields,
    meeting: StoredValue<Option<Meeting>>,
    busy: RwSignal<bool>,
    problem: RwSignal<Option<String>>,
) {
    let live = book.shell.live();
    let now = live.server_time();
    problem.set(None);
    let refuse = move |message: String| {
        busy.try_set(false);
        problem.try_set(Some(message));
    };
    untrack(|| fields.keep_up());
    let read = move || untrack(|| fields.read());
    let mut form = match read() {
        Ok(form) => form,
        Err(message) => return refuse(message.into()),
    };
    // Another host can have changed it since the form was opened.
    let newest = meeting
        .with_value(|own| own.as_ref().map(|own| own.id.clone()))
        .and_then(|id| untrack(|| book.meeting(&id)));
    if let (Some(was), Some(newest)) = (meeting.get_value(), newest) {
        let both = form.follow(&Form::of(&was, &offset), &Form::of(&newest, &offset));
        fields.show(&form);
        meeting.set_value(Some(newest));
        if let Some(both) = both {
            return refuse(both);
        }
        // As the fields have it, because that is compared when it is saved.
        form = read().unwrap_or(form);
    }
    if let Some(meeting) = meeting.get_value() {
        let update = match form.update(&meeting, now, &offset) {
            Ok(Some(update)) => update,
            Ok(None) => return book.draft.set(None),
            Err(message) => return refuse(message.into()),
        };
        busy.set(true);
        spawn_local(async move {
            match live.run(&update).await {
                Ok(()) => {
                    // They can have gone on writing meanwhile, or have closed this and opened
                    // another one.
                    busy.try_set(false);
                    let is_open = !fields.title.is_disposed();
                    if is_open && read() == Ok(form) {
                        book.draft.set(None);
                    }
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
    match book.new.get_untracked() {
        Some(new) => new.send(form, fields.guests.get_untracked(), &create),
        None => refuse("Meetings are switched off in this workspace.".into()),
    }
}
