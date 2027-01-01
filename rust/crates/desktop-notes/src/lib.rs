//! The desktop's Notes: the library of a workspace, and each note with its text, its history
//! and what isn't saved. `aulora-notebook` decides everything, and this draws it. See the
//! README.

mod compare;
mod details;
mod library;
mod list;
mod model;
mod note;
mod sent;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use aulora_api::Id;
use aulora_client_notes::Which;
use aulora_feature::account;
use aulora_notebook::Notebook;
pub(crate) use aulora_notebook::words::named;
pub use aulora_notebook::{OWN_SLOTS, has_unsaved};
use aulora_ui_gpui::features::{Feature, Host, Manifest, Screen, register as add};
use aulora_workspace::{Restore, Route};
use gpui::{App, SharedString};
use jiff::{Timestamp, tz::TimeZone};

use crate::{
    model::Model,
    view::{NotesScreen, What},
};

const ID: &str = "notes";
/// So many notes are in Jump: those that changed last. The search finds the others.
const JUMP: usize = 50;

/// Adds the feature. Call it once, before the first window opens.
pub fn register() {
    add(Notes);
}

/// Saves what an earlier start couldn't, on a server by its ID in the shell. If there is
/// nothing like that in this computer's store, no request is made: the notes themselves come
/// when somebody needs them. It can be called again at any time.
pub fn attend(server: &str, cx: &mut App) {
    if let Some(access) = account(server, cx) {
        Model::of(&access, cx);
    }
}

struct Notes;

pub(crate) fn route_to(note: &Id) -> Option<Route> {
    Route::object(ID, "note", note.as_str()).ok()
}

pub(crate) fn home() -> Option<Route> {
    Route::home(ID).ok()
}

/// Such as `28 Dec 2026, 14:05`, where the reader is.
pub(crate) fn moment(at: i64) -> String {
    let time = Timestamp::from_millisecond(at).unwrap_or_default();
    let time = time.to_zoned(TimeZone::system());
    time.strftime("%-d %b %Y, %H:%M").to_string()
}

/// Stands for the notes of this account that aren't saved, also without a tab. Another number
/// after each change. What nobody has looked at since the start is only in the store: see
/// [`has_unsaved`].
pub fn unsaved_mark(account: u64, cx: &App) -> Option<u64> {
    let access = aulora_feature::numbered(account, cx)?;
    Model::known(&access, cx)?.read(cx).book()?.unsaved_mark()
}

/// The same for what only the memory has. Ask after [`aulora_feature::rest`], and once the store is
/// done with it.
pub fn unwritten_mark(account: u64, cx: &App) -> Option<u64> {
    let access = aulora_feature::numbered(account, cx)?;
    Model::known(&access, cx)?.read(cx).book()?.unwritten_mark()
}

/// The lines themselves, for copying. Also if the session has just ended.
pub fn unwritten_words(account: u64, cx: &App) -> Vec<String> {
    let model = Model::numbered(account, cx);
    let book = model.as_ref().and_then(|model| model.read(cx).book());
    book.map(Notebook::unwritten_words).unwrap_or_default()
}

impl Feature for Notes {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: ID,
            name: "Notes",
            glyph: "notes",
        }
    }

    fn title(&self, route: &Route) -> Option<SharedString> {
        match route.kind() {
            None => Some("Notes".into()),
            Some("note") => Some("Note".into()),
            Some("search") => Some("Search notes".into()),
            Some(_) => None,
        }
    }

    /// The IDs are the server's. They tell nothing by themselves.
    fn restore(&self, _: &Route) -> Restore {
        Restore::Reopen
    }

    fn destinations(&self, server: &str, cx: &App) -> Vec<(SharedString, Route)> {
        let model = account(server, cx).and_then(|access| Model::known(&access, cx));
        if let Some(model) = &model {
            Model::need_titles(model, cx);
        }
        let book = model.as_ref().and_then(|model| model.read(cx).book());
        // Those that changed last, whatever the library goes by.
        let shelves = book.and_then(|book| book.shelves());
        let notes = shelves.map(|all| all.notes(&Which::All));
        let notes = notes.unwrap_or_default();
        let notes = notes.into_iter().take(JUMP);
        let entry = |title: &str, id| Some((named(title, "note").into(), route_to(id)?));
        notes
            .filter_map(|note| entry(&note.title, &note.id))
            .collect()
    }

    fn results(&self) -> Option<Route> {
        Route::object(ID, "search", "all").ok()
    }

    fn search(&self, server: &str, phrase: &str, cx: &mut App) {
        if let Some(model) = account(server, cx).and_then(|access| Model::of(&access, cx)) {
            model.update(cx, |model, cx| {
                model.with(cx, |book, now| book.look_for(phrase, now));
            });
        }
    }

    /// Only what this computer couldn't delete. For what it couldn't keep, see [`unwritten_mark`].
    fn busy(&self, server: &str, cx: &App) -> Option<SharedString> {
        let model = Model::known(&account(server, cx)?, cx)?;
        let book = model.read(cx).book()?;
        book.has_undeleted().then(|| {
            "This computer can’t delete the change to a note that you took back. After the next \
             start it is saved."
                .into()
        })
    }

    fn open(&self, route: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        let object = |kind: &str| route.id().filter(|_| route.kind() == Some(kind));
        let what = match object("note").and_then(Id::new) {
            Some(note) => What::Note(note),
            None => What::Library,
        };
        Rc::new(NotesScreen::new(what, host, cx))
    }
}
