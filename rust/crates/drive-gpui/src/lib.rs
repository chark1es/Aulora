//! The files of an account in the desktop app: a first page to find them, and a screen for an
//! open one. `aulora-drive` decides what is there and what may be done. See the README.

mod adding;
mod browser;
mod doc;
mod model;
mod open;
mod paper;
mod section;
#[cfg(test)]
mod tests;

use std::rc::Rc;

use aulora_api::Id;
use aulora_feature::HostAccount as _;
use aulora_ui_gpui::{
    features::{Feature, Host, Manifest, Screen},
    kit,
};
use aulora_workspace::{Restore, Route};
use gpui::{
    AnyView, App, AppContext as _, Context, Entity, FocusHandle, Focusable, SharedString, Window,
    div, prelude::*,
};

use crate::{
    browser::Browser, doc::DocView, model::files, open::FileView, paper::Works, section::Section,
};

/// The first part of every route here.
const ID: &str = "drive";
/// What people see. Nothing in a route or in the code depends on it.
const NAME: &str = "Drive";

/// Register it once, before the first window opens.
pub struct DriveFeature;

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
            Some(_) => None,
        }
    }

    /// The IDs are the server's. They tell nothing by themselves.
    fn restore(&self, _: &Route) -> Restore {
        Restore::Reopen
    }

    fn open(&self, route: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        let object = |kind: &str| route.id().filter(|_| route.kind() == Some(kind));
        // Nothing on a server that nobody is signed in to any more.
        let Some(access) = host.account(cx) else {
            return Rc::new(Shown(cx.new(|cx| Nobody {
                host,
                focus: cx.focus_handle().tab_stop(true),
            })));
        };
        let files = files(&access, cx);
        if let Some(file) = object("file").and_then(Id::new) {
            return Rc::new(Shown(cx.new(|cx| FileView::new(files, host, file, cx))));
        }
        if let Some(google) = object("google").and_then(Id::new) {
            return Rc::new(Shown(cx.new(|cx| DocView::new(files, host, google, cx))));
        }
        let section = object("channel").and_then(Id::new);
        let section = section.map_or(Section::Recent, Section::Channel);
        Rc::new(Shown(cx.new(|cx| Browser::new(files, host, section, cx))))
    }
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

/// What a tab shows whose account is gone.
struct Nobody {
    host: Host,
    focus: FocusHandle,
}

impl Works for Nobody {
    fn revision(&self, _: &App) -> u64 {
        0
    }
}

impl Focusable for Nobody {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Nobody {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.host.colors(cx);
        let id = self.host.control_id("drive.nobody");
        let words = "You aren’t signed in here any more.";
        div()
            .track_focus(&self.focus)
            .size_full()
            .p_6()
            .child(kit::status(colors, id, words, false))
    }
}
