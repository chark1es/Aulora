//! Planned meetings: the list, the page of each with its door, planning, guests with
//! the links that bring them, and the transcripts of calls. The rules and most words are in
//! `aulora-client-connections` for meetings and in `aulora-client-calls` for guests.
//!
//! All of it is a part of the client that comes after the first screen. Only what is
//! in this file belongs to the first screen, so nothing here may reach the rest.
#![cfg(target_family = "wasm")]
mod dialogs;
mod door;
mod form;
mod guests;
mod library;
mod links;
mod list;
mod model;
mod page;
mod plan;
mod settings;
mod summary;
mod time;
mod transcript;

use aulora_api::{
    Id,
    access::{Addon, Permission, Section, SectionState},
    transcripts::Service,
};
use aulora_web_shell::{
    Badge, Feature, Part, Place, Route, Shell, View, later, overhead_when, piece,
};
use aulora_web_workspace::{for_members, workspace};
use leptos::prelude::*;
use std::cell::Cell;

/// Which call or meeting the guests are for.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Hosted {
    Meeting(Id),
    Channel { channel: Id, call: Id },
}

/// The call of a meeting, for whoever is in it.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Running {
    pub call: Id,
    pub meeting: Id,
    pub title: String,
    pub hosts: bool,
}

/// What the first screen shows of meetings. The part fills it in.
#[derive(Clone, Copy)]
pub(crate) struct Known {
    /// How many people want an answer from this person.
    pub knocks: RwSignal<u32>,
    pub running: RwSignal<Vec<Running>>,
    /// Whose guests are shown.
    pub guests: RwSignal<Option<Hosted>>,
    /// A new meeting that somebody wants to plan, with its start and its length.
    pub plan: RwSignal<Option<(Option<i64>, Option<i64>)>>,
}

type Root = (Shell, Owner, Known);

thread_local! {
    static ROOT: Cell<Option<Root>> = const { Cell::new(None) };
}

/// Once, before anything is drawn, and after the workspace's `begin`. The rest begins
/// with the part.
pub fn begin(shell: Shell) {
    let known = Known {
        knocks: RwSignal::new(0),
        running: RwSignal::new(vec![]),
        guests: RwSignal::new(None),
        plan: RwSignal::new(None),
    };
    let owner = Owner::current().expect("a page that is being built");
    ROOT.set(Some((shell, owner, known)));
}

pub(crate) fn root() -> Root {
    let root = ROOT.take().expect("begin ran first");
    ROOT.set(Some(root.clone()));
    root
}

fn known() -> Known {
    root().2
}

/// Whether the workspace has this switched on. Tracks it.
pub(crate) fn has(addon: Addon) -> bool {
    let about = workspace().about();
    about.with(|about| about.as_ref().is_some_and(|w| w.addons.contains(&addon)))
}

/// What a call that has a meeting is called.
pub fn title(call: &Id) -> Option<String> {
    known().running.with(|running| {
        let found = running.iter().find(|one| one.call == *call)?;
        Some(found.title.clone())
    })
}

/// Whether this person hosts the meeting that has this call. Tracks it.
pub fn hosts(call: &Id) -> bool {
    let running = known().running;
    running.with(|running| running.iter().any(|one| one.call == *call && one.hosts))
}

/// The meeting comes first: only its own guests may stay in a call that it takes over.
fn hosted(call: &Id, channel: Option<&Id>) -> Option<Hosted> {
    let meeting = known().running.with(|running| {
        let found = running.iter().find(|one| one.call == *call)?;
        Some(Hosted::Meeting(found.meeting.clone()))
    });
    meeting.or_else(|| {
        Some(Hosted::Channel {
            channel: channel?.clone(),
            call: call.clone(),
        })
    })
}

/// Whether this person may invite guests to a call. Tracks it.
pub fn invites(call: &Id, channel: Option<&Id>) -> bool {
    has(Addon::GuestCalls)
        && workspace().can(Permission::CreateGuestLinks)
        && hosted(call, channel).is_some()
}

/// Shows the guests of a call, and the links for them.
pub fn invite(call: Id, channel: Option<Id>) {
    known().guests.set(hosted(&call, channel.as_ref()));
}

/// Whether this person may start and stop transcripts. Tracks it.
pub fn transcribes() -> bool {
    has(Addon::Transcription) && workspace().can(Permission::StartTranscription)
}

/// Whether this person may read transcripts. Tracks it.
pub fn reads() -> bool {
    has(Addon::Transcription) && workspace().can(Permission::ViewTranscripts)
}

/// Which text stands beside a call.
#[derive(Clone)]
struct Beside(Id);

/// What is being said in a call, for beside it. `part` draws [`text`](text()).
pub fn along(transcript: Id, part: Part) -> AnyView {
    provide_context(Beside(transcript));
    piece(root().0, part, "along")
}

/// Opens the form for a new meeting, over every view. Without a start, it begins at the
/// next half hour. For the calendar too, which knows the start and the length.
pub fn plan(starts_at: Option<i64>, minutes: Option<i64>) {
    // The rest of meetings weighs much, and whoever only looks at days doesn't wait for it.
    known().plan.set(Some((starts_at, minutes)));
}

/// Fewer people read transcripts, so they are a part of their own.
#[derive(Clone, Copy)]
pub struct Meetings {
    /// It draws [`library`](library()).
    pub library: Part,
    /// It draws [`transcript`](transcript()).
    pub transcript: Part,
}

impl Feature for Meetings {
    fn name(&self) -> &'static str {
        "meetings"
    }
    fn label(&self) -> Option<&'static str> {
        Some("Meetings")
    }
    fn home(&self) -> Route {
        Route::Meetings
    }
}

impl View for Meetings {
    fn badge(&self, _: Shell) -> Signal<Badge> {
        let knocks = known().knocks;
        Signal::derive(move || Badge {
            for_you: knocks.get(),
            activity: false,
        })
    }

    fn shown(&self, _: Shell) -> Signal<bool> {
        Signal::derive(|| {
            let me = workspace().me();
            let open = me.with(|me| {
                let sections = me.as_ref().map(|me| &me.sections);
                let own = (Section::Meetings, SectionState::Available);
                sections.is_some_and(|sections| sections.contains(&own))
            });
            open && (has(Addon::ScheduledCalls) || has(Addon::Transcription))
        })
    }

    fn view(&self, shell: Shell, place: Place) -> AnyView {
        let Self {
            library,
            transcript,
        } = *self;
        for_members(shell, move || match place.route.get_untracked() {
            Route::Meeting(id) => page::page(place, id),
            Route::Transcript(_) => later(shell, "Transcript", transcript, Some(place)),
            _ => list::list(shell, library),
        })
    }
}

/// The list of transcripts. Reach it only from its part. `settings` draws
/// [`transcription`].
pub fn library(shell: Shell, settings: Part) -> AnyView {
    library::library(shell, settings)
}

/// One transcript. Reach it only from its part.
pub fn transcript(shell: Shell, place: Place) -> AnyView {
    transcript::page(shell, place)
}

/// The text of the call that [`along`] names. Reach it only from its part.
pub fn text(shell: Shell) -> AnyView {
    use_context::<Beside>().map_or_else(|| ().into_any(), |Beside(id)| transcript::along(shell, id))
}

/// What the settings for transcripts get from the list, through the context.
#[derive(Clone, Copy)]
pub(crate) struct Listener {
    pub service: Memo<Option<Service>>,
    /// Their dialog.
    pub open: RwSignal<bool>,
}

/// The settings for transcripts. Reach it only from its part.
pub fn transcription(shell: Shell) -> AnyView {
    use_context::<Listener>().map_or_else(
        || ().into_any(),
        |listener| settings::settings(shell, listener),
    )
}

/// What the dialogs of [`everywhere`] load when they are opened.
#[derive(Clone, Copy)]
pub struct Dialogs {
    /// It draws [`form`](form()).
    pub form: Part,
    /// It draws [`links`](links()).
    pub links: Part,
}

/// The form for a meeting. Reach it only from its part.
pub fn form() -> AnyView {
    form::form(model::book())
}

/// The links for guests. Reach it only from its part.
pub fn links() -> AnyView {
    links::links(model::book())
}

/// Above every view: who waits to be let in, and the dialogs that other features open.
pub fn above(shell: Shell, part: Part) -> AnyView {
    let wanted = Signal::derive(|| known().plan.with(Option::is_some));
    overhead_when(shell, part, wanted, |place| {
        matches!(place, Route::Meetings | Route::Meeting(_) | Route::Call(_))
    })
}

/// What [`above`] draws. Reach it only from its part.
pub fn everywhere(parts: Dialogs) -> AnyView {
    let book = model::book();
    view! {
        {door::strip(book)}
        {guests::strip(book)}
        {dialogs::dialogs(book, parts)}
    }
    .into_any()
}
