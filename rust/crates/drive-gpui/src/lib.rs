//! The files of an account in the desktop app: a first page to find them, and a screen for an
//! open one. `aulora-drive` decides what is there and what may be done. See the README.

mod adding;
mod album;
mod browser;
mod canvas;
mod cells;
mod doc;
mod find;
#[cfg(feature = "fixtures")]
pub mod fixtures;
mod grid;
mod half;
mod managing;
mod model;
mod names;
mod open;
mod paper;
mod plays;
mod section;
#[cfg(test)]
mod tests;

use std::rc::Rc;

use aulora_api::{
    Id,
    files::{File, Shelf},
};
use aulora_client_edit::region::Region;
use aulora_client_files::words::clean;
use aulora_feature::{Access, HostAccount as _, account, numbered};
use aulora_ui_gpui::{
    features::{Feature, Host, Manifest, Screen},
    kit,
};
use aulora_workspace::{Restore, Route};
use gpui::{
    AnyView, App, AppContext as _, Context, Entity, FocusHandle, Focusable, Global, SharedString,
    Window, div, prelude::*,
};

pub use names::{Name, Names};

use crate::{
    browser::Browser,
    doc::DocView,
    model::{files, is_changing, known, need_recent},
    open::FileView,
    paper::Works,
    section::Section,
};

/// How people write numbers and days where this device is.
struct Here(Region);

impl Global for Here {}

/// Tell this once as the app begins: the names that the system gives to the region, for numbers
/// and for days. Without them only what can't be misread is taken for a number or a day.
pub fn set_region(numbers: &str, days: &str, cx: &mut App) {
    cx.set_global(Here(Region::of(numbers).with_days_of(Region::of(days))));
}

fn region(cx: &App) -> Region {
    cx.try_global::<Here>()
        .map_or_else(Region::default, |own| own.0)
}

/// The first part of every route here.
const ID: &str = "drive";
/// What people see. Nothing in a route or in the code depends on it.
const NAME: &str = "Drive";
const FIND: &str = "Search files";
/// So many files are in Jump: those that were saved last. The search finds the others.
const JUMP: usize = 50;

/// Register it once, before the first window opens.
pub struct DriveFeature;

/// Stands for what this account did with files and the server doesn't have, also without a tab.
/// Another number after each change. It opens nothing: what nobody has looked at since the start is
/// only in the store, see [`aulora_drive::has_unsaved`]. A line that somebody is still typing isn't
/// in it, because its tab says so by itself, and neither is what [`Feature::busy`] names.
pub fn unsaved_mark(account: u64, cx: &App) -> Option<u64> {
    known(account, cx)?.read(cx).drive(cx)?.unsaved_mark()
}

/// The same for what only the memory has. Ask after [`aulora_feature::rest`], and once the store is
/// done with it.
pub fn unwritten_mark(account: u64, cx: &App) -> Option<u64> {
    known(account, cx)?.read(cx).drive(cx)?.unwritten_mark()
}

/// The words themselves, for copying. Also if the session has just ended.
pub fn unwritten_words(account: u64, cx: &App) -> Vec<String> {
    let files = known(account, cx);
    files.map_or(vec![], |files| files.read(cx).unwritten_words())
}

/// The account isn't in the workspace any more. Erases what this computer keeps of its files, also
/// if nobody has looked at any since the start. It can be called again and again.
pub fn left(account: u64, cx: &mut App) {
    if known(account, cx).is_some() {
        // They follow the account themselves.
        return;
    }
    if let Some(access) = numbered(account, cx) {
        files(&access, cx);
    }
}

impl Feature for DriveFeature {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: ID,
            name: NAME,
            glyph: "storage",
        }
    }

    fn title(&self, route: &Route) -> Option<SharedString> {
        match route.kind() {
            None => Some(NAME.into()),
            Some("channel") => Some("Files of a channel".into()),
            Some("file") => Some("File".into()),
            Some("google") => Some("Google document".into()),
            Some("search") => Some(FIND.into()),
            Some(_) => None,
        }
    }

    /// The IDs are the server's. They tell nothing by themselves.
    fn restore(&self, _: &Route) -> Restore {
        Restore::Reopen
    }

    fn destinations(&self, server: &str, cx: &App) -> Vec<(SharedString, Route)> {
        let search = self.results().map(|route| (FIND.into(), route));
        let access = account(server, cx);
        if let Some(access) = &access {
            need_recent(access, cx);
        }
        let known = access.and_then(|access| known(access.number(), cx));
        let drive = known.as_ref().and_then(|files| files.read(cx).drive(cx));
        let recent = drive.and_then(|drive| drive.list(&Shelf::Recent));
        let recent = recent.map(|list| list.files()).unwrap_or_default();
        let entry = |file: &File| {
            let name = clean(file.name.as_deref()?);
            Some((name.into(), route_to("file", &file.id)?))
        };
        let recent = recent.iter().filter(|file| file.deleted_at.is_none());
        let recent = recent.take(JUMP).filter_map(entry);
        search.into_iter().chain(recent).collect()
    }

    fn results(&self) -> Option<Route> {
        Route::object(ID, "search", "all").ok()
    }

    fn search(&self, server: &str, phrase: &str, cx: &mut App) {
        if let Some(access) = account(server, cx) {
            files(&access, cx).update(cx, |files, cx| files.look_for(phrase, cx));
        }
    }

    fn busy(&self, server: &str, cx: &App) -> Option<SharedString> {
        let number = account(server, cx)?.number();
        is_changing(number, cx).map(SharedString::from)
    }

    fn open(&self, route: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        let route = route.clone();
        Rc::new(Shown(cx.new(|cx| Page::new(route, host, cx))))
    }
}

/// What a route shows, for one account.
fn screen(route: &Route, access: &Access, host: Host, cx: &mut App) -> Rc<dyn Screen> {
    let object = |kind: &str| route.id().filter(|_| route.kind() == Some(kind));
    let files = files(access, cx);
    if let Some(file) = object("file").and_then(Id::new) {
        return Rc::new(Shown(cx.new(|cx| FileView::new(files, host, file, cx))));
    }
    if let Some(google) = object("google").and_then(Id::new) {
        return Rc::new(Shown(cx.new(|cx| DocView::new(files, host, google, cx))));
    }
    let section = object("channel").and_then(Id::new);
    let section = section.map_or(Section::Recent, Section::Channel);
    let seeks = object("search").is_some();
    let page = cx.new(|cx| Browser::new(files, host, section, seeks, cx));
    Rc::new(Shown(page))
}

/// The destination of a file, or of a channel's files.
pub fn route_to(kind: &str, id: &Id) -> Option<Route> {
    Route::object(ID, kind, id.as_str()).ok()
}

struct Shown<V>(Entity<V>);

impl<V: Render + Focusable + Works> Screen for Shown<V> {
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).focus_handle(cx)
    }

    /// What someone types into a text is kept by the shared state, sealed, as soon as it is
    /// typed. A line that isn't finished is only here, and so are files that wait for an answer.
    fn revision(&self, cx: &App) -> u64 {
        self.0.read(cx).revision(cx)
    }

    fn unsaved(&self, cx: &App) -> bool {
        self.revision(cx) != 0
    }

    fn find(&self, w: &mut Window, cx: &mut App) -> bool {
        self.0.clone().update(cx, |view, cx| view.find(w, cx))
    }
}

/// What a tab holds. It can be there before anybody is signed in, and after that too.
struct Page {
    route: Route,
    host: Host,
    /// For the account with this number. Someone who signs in again has another one.
    shown: Option<(u64, Rc<dyn Screen>)>,
    focus: FocusHandle,
}

impl Page {
    fn new(route: Route, host: Host, cx: &mut Context<Self>) -> Self {
        Self::soon(cx);
        Self {
            route,
            host,
            shown: None,
            focus: cx.focus_handle().tab_stop(true),
        }
    }

    /// The shell opens the screen, or draws it. Asking it for the account before it is done
    /// would end the app.
    fn soon(cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = this.update(cx, Self::settle);
        });
    }

    /// Follows who is signed in. Nothing of one account stays for another one.
    fn settle(&mut self, cx: &mut Context<Self>) {
        let access = self.host.account(cx);
        let number = access.as_ref().map(Access::number);
        if self.number() == number {
            return;
        }
        self.shown = access.map(|access| {
            let screen = screen(&self.route, &access, self.host.clone(), cx);
            (access.number(), screen)
        });
        cx.notify();
    }

    fn number(&self) -> Option<u64> {
        self.shown.as_ref().map(|shown| shown.0)
    }

    fn screen(&self) -> Option<&Rc<dyn Screen>> {
        self.shown.as_ref().map(|shown| &shown.1)
    }
}

impl Works for Page {
    fn revision(&self, cx: &App) -> u64 {
        self.screen().map_or(0, |screen| screen.revision(cx))
    }

    fn find(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let screen = self.screen().cloned();
        screen.is_some_and(|screen| screen.find(w, cx))
    }
}

impl Focusable for Page {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        let own = self.screen().map(|screen| screen.focus_handle(cx));
        own.unwrap_or_else(|| self.focus.clone())
    }
}

impl Render for Page {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = self.host.account(cx).as_ref().map(Access::number);
        if now != self.number() {
            Self::soon(cx);
        }
        // The tab was chosen before there was anything in it.
        if self.focus.is_focused(w) && self.shown.is_some() {
            w.focus(&self.focus_handle(cx), cx);
        }
        let page = div().size_full();
        // Not for a moment what belongs to somebody else.
        if let Some(screen) = self.screen().filter(|_| now == self.number()) {
            return page.child(screen.view());
        }
        let colors = self.host.colors(cx);
        let id = self.host.control_id("drive.nobody");
        let words = "Nobody is signed in here.";
        page.track_focus(&self.focus)
            .p_6()
            .child(kit::status(colors, id, words, false))
    }
}
