//! GitHub, the calendar, meetings and connected accounts in the desktop app. See the README.

mod calendar;
mod connect;
mod form;
mod github;
mod guests;
mod library;
mod linked;
mod make;
mod meetings;
mod model;
mod parts;
mod pick;
mod reply;
mod thread;
mod transcript;
mod written;

use std::rc::Rc;

use aulora_api::Id;
use aulora_ui_gpui::features::{Feature, Host, Manifest, Screen, register};
use aulora_workspace::{Restore, Route};
use gpui::{
    AnyView, App, AppContext as _, Entity, FocusHandle, Focusable, Global, Render, SharedString,
};

use self::{
    calendar::{CalendarView, place, remind},
    connect::ConnectView,
    github::{HubView, Page},
    library::LibraryView,
    meetings::{MeetingsView, enter},
    model::Model,
    thread::ThreadView,
    transcript::TranscriptView,
};
pub use self::{
    guests::{GuestsView, Waiting},
    linked::Linked,
    meetings::Join,
    pick::{Pick, choose_from_github},
};
pub use aulora_connections::{Hosted, OWN_SLOTS, has_unsaved};

/// Adds the four sections. Call it before the first window opens. Without [`Join`] nobody can
/// join a meeting, and the pages don't offer it.
pub fn install() {
    register(Connections);
    register(GitHub);
    register(Calendar);
    register(Meetings);
}

/// Everything here keeps its drafts in the account, so a screen has none of its own.
struct Tab<V>(Entity<V>);

impl<V: Render + Focusable> Screen for Tab<V> {
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).focus_handle(cx)
    }
    fn revision(&self, _: &App) -> u64 {
        0
    }
}

/// The accounts whose reminders and doors go on without a tab.
#[derive(Default)]
struct Kept(Vec<Entity<Model>>);
impl Global for Kept {}

/// Follows the account of a server for as long as somebody is signed in to it, also without a
/// tab. Otherwise nobody would be reminded of an event, or let in at a door. Calling it again
/// changes nothing.
pub fn keep(server: &str, cx: &mut App) {
    let Some(access) = aulora_feature::account(server, cx) else {
        return;
    };
    let kept = &mut cx.default_global::<Kept>().0;
    let kept = std::mem::take(kept);
    let mut kept: Vec<_> = kept
        .into_iter()
        .filter(|model| model.read(cx).services(cx).is_some())
        .collect();
    if !kept
        .iter()
        .any(|model| model.read(cx).access().number() == access.number())
    {
        let (server, model) = (server.to_owned(), Model::open(&access, cx));
        cx.subscribe(&model, move |model, say, cx| {
            enter(&server, &model, say, cx);
            remind(&model, say, cx);
        })
        .detach();
        kept.push(model);
    }
    cx.set_global(Kept(kept));
}

/// The meeting whose call this is, for an account that [`keep`] follows: its ID and its title.
pub fn meeting_of(account: u64, call: &Id, cx: &App) -> Option<(Id, SharedString)> {
    let kept = &cx.try_global::<Kept>()?.0;
    let mut models = kept.iter().map(|model| model.read(cx));
    let model = models.find(|model| model.access().number() == account)?;
    let mut all = model.services(cx)?.meetings().planned().all().iter();
    let meeting = all.find(|meeting| meeting.call.as_ref() == Some(call))?;
    Some((meeting.id.clone(), meeting.title.clone().into()))
}

/// Stands for the forms and comments of this account that aren't sent, and those that GitHub or
/// Google has refused, also without a tab.
/// Another number after each change. Nothing right after a start, and for an account that
/// [`keep`] doesn't follow: ask [`has_unsaved`] about those.
pub fn unsaved_mark(account: u64, cx: &App) -> Option<u64> {
    let kept = &cx.try_global::<Kept>()?.0;
    let mut models = kept.iter().map(|model| model.read(cx));
    models
        .find(|model| model.access().number() == account)?
        .unsaved_mark()
}

/// The same for what only the memory has. Ask once the store is done with all that it was given.
pub fn unwritten_mark(account: u64, cx: &App) -> Option<u64> {
    let kept = &cx.try_global::<Kept>()?.0;
    let mut models = kept.iter().map(|model| model.read(cx));
    models
        .find(|model| model.access().number() == account)?
        .unwritten_mark()
}

/// The words themselves, for copying. Also if the session has just ended.
pub fn unwritten_words(account: u64, cx: &App) -> Vec<String> {
    let kept = cx.try_global::<Kept>().into_iter().flat_map(|kept| &kept.0);
    let mut models = kept.map(|model| model.read(cx));
    let model = models.find(|model| model.access().number() == account);
    model.map(Model::unwritten_words).unwrap_or_default()
}

struct Connections;
impl Feature for Connections {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "connections",
            name: "Connected accounts",
            glyph: "lock",
        }
    }
    fn title(&self, route: &Route) -> Option<SharedString> {
        route.kind().is_none().then(|| "Connected accounts".into())
    }
    fn open(&self, _: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        Rc::new(Tab(cx.new(|cx| ConnectView::new(host, cx))))
    }
}

struct GitHub;
impl Feature for GitHub {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "github",
            name: "GitHub",
            glyph: "github",
        }
    }
    fn title(&self, route: &Route) -> Option<SharedString> {
        Page::of(route).map(|page| page.title())
    }
    fn open(&self, route: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        let repository = match Page::of(route) {
            Some(Page::Thread(subject)) => {
                return Rc::new(Tab(cx.new(|cx| ThreadView::new(host, subject, cx))));
            }
            Some(Page::Repository(name)) => Some(name),
            Some(Page::Home) | None => None,
        };
        Rc::new(Tab(cx.new(|cx| HubView::new(host, repository, cx))))
    }
}

struct Calendar;
impl Feature for Calendar {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "calendar",
            name: "Calendar",
            glyph: "calendar",
        }
    }
    fn title(&self, route: &Route) -> Option<SharedString> {
        match route.kind() {
            None => Some("Calendar".into()),
            Some(_) => place(route).map(|(day, _)| day.short(day).into()),
        }
    }
    /// A day, and a mark for the event. They tell nothing by themselves.
    fn restore(&self, _: &Route) -> Restore {
        Restore::Reopen
    }
    fn open(&self, route: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        let place = place(route);
        Rc::new(Tab(cx.new(|cx| CalendarView::new(host, place, cx))))
    }
}

struct Meetings;
impl Feature for Meetings {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "meetings",
            name: "Meetings",
            glyph: "video",
        }
    }
    fn title(&self, route: &Route) -> Option<SharedString> {
        match route.kind() {
            None => Some("Meetings".into()),
            Some("meeting") => Some("Meeting".into()),
            Some("library") => Some("Transcripts".into()),
            Some("transcript") => Some("Transcript".into()),
            Some(_) => None,
        }
    }
    /// The IDs are the server's. They tell nothing by themselves.
    fn restore(&self, _: &Route) -> Restore {
        Restore::Reopen
    }
    fn open(&self, route: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        let id = route.id().and_then(Id::new);
        let meeting = match (route.kind(), id) {
            (Some("library"), _) => {
                return Rc::new(Tab(cx.new(|cx| LibraryView::new(host, cx))));
            }
            (Some("transcript"), Some(id)) => {
                return Rc::new(Tab(cx.new(|cx| TranscriptView::new(host, id, cx))));
            }
            (_, id) => id,
        };
        Rc::new(Tab(cx.new(|cx| MeetingsView::new(host, meeting, cx))))
    }
}
