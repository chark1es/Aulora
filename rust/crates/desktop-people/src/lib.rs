//! The people of a workspace on the desktop. `aulora-people` decides everything, and this draws
//! it. See the README.

mod begin;
mod channels;
mod faces;
mod jump;
mod members;
mod model;
mod parts;
mod person;
#[cfg(test)]
mod tests;

use std::rc::Rc;

use aulora_api::Id;
use aulora_ui_gpui::features::{Feature, Host, Manifest, Screen, register as add};
use aulora_workspace::{Restore, Route};
use gpui::{
    AnyView, App, AppContext as _, Entity, FocusHandle, Focusable, Global, Render, SharedString,
};

pub use self::model::{Model, has_unsaved};
use self::{begin::BeginView, channels::ChannelsView, members::MembersView, person::PersonView};

const ID: &str = "people";
const PEOPLE: &str = "People";

type Rescues = Rc<dyn Fn(Vec<String>, &mut App)>;

/// Offers words for copying whose place is gone.
struct Rescue(Rescues);
impl Global for Rescue {}

pub(crate) fn rescue(words: Vec<String>, cx: &mut App) {
    let rescue = cx.try_global::<Rescue>().map(|rescue| rescue.0.clone());
    if let Some(rescue) = rescue.filter(|_| !words.is_empty()) {
        rescue(words, cx);
    }
}

/// Adds the feature. Call it once, before the first window opens.
pub fn register(rescue: impl Fn(Vec<String>, &mut App) + 'static, cx: &mut App) {
    cx.set_global(Rescue(Rc::new(rescue)));
    add(People(jump::Jump::default()));
}

/// Stands for the notes about people that this account hasn't saved, also without a tab. Another
/// number after each change.
pub fn unsaved_mark(account: u64, cx: &App) -> Option<u64> {
    let access = aulora_feature::numbered(account, cx)?;
    let model = access.shared::<Model>(model::SHARED, cx)?;
    model.read(cx).unsaved_mark()
}

/// What of a server is lost if the app ends now: a note that this computer couldn't keep. The
/// others are there again after a restart.
pub(crate) fn unkept(server: &str, cx: &App) -> Option<SharedString> {
    let access = aulora_feature::account(server, cx)?;
    let model = access.shared::<Model>(model::SHARED, cx)?;
    let is_lost = model.read(cx).is_refused();
    is_lost
        .then(|| "This computer couldn’t keep a note about someone, and it isn’t saved yet.".into())
}

/// Everybody.
pub fn home() -> Option<Route> {
    Route::home(ID).ok()
}

/// The people beside a conversation, and where the keyboard goes in there: everybody in the
/// workspace, or only those who can read this channel.
pub fn beside(host: &Host, channel: Option<Id>, cx: &mut App) -> (AnyView, FocusHandle) {
    let host = host.clone();
    let view = cx.new(|cx| MembersView::beside(host, channel, cx));
    let focus = view.focus_handle(cx);
    (view.into(), focus)
}

/// The page about someone.
pub fn person(user: &Id) -> Option<Route> {
    Route::object(ID, "person", user.as_str()).ok()
}

/// The page for a new conversation.
pub fn begin() -> Option<Route> {
    Route::object(ID, "new", "conversation").ok()
}

/// The channels that somebody could join.
pub fn channels() -> Option<Route> {
    Route::object(ID, "channels", "all").ok()
}

/// A channel or a conversation, in the chat.
pub(crate) fn chat(channel: &Id) -> Option<Route> {
    Route::object("chat", "channel", channel.as_str()).ok()
}

struct People(jump::Jump);

impl Feature for People {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: ID,
            name: PEOPLE,
            glyph: "at",
        }
    }

    fn title(&self, route: &Route) -> Option<SharedString> {
        Some(match route.kind() {
            None => PEOPLE.into(),
            Some("person") => "Profile".into(),
            Some("new") => begin::TITLE.into(),
            Some("channels") => channels::TITLE.into(),
            Some(_) => return None,
        })
    }

    /// The IDs are the server's, or words that everybody has.
    fn restore(&self, _: &Route) -> Restore {
        Restore::Reopen
    }

    fn destinations(&self, server: &str, _: &App) -> Vec<(SharedString, Route)> {
        let begin = begin().map(|route| (begin::TITLE.into(), route));
        let channels = channels().map(|route| (channels::TITLE.into(), route));
        let pages = begin.into_iter().chain(channels);
        pages.chain(self.0.rows(server)).collect()
    }

    fn look_up(&self, server: &str, phrase: &str, cx: &mut App) {
        self.0.look(server, phrase, cx);
    }

    fn busy(&self, server: &str, cx: &App) -> Option<SharedString> {
        unkept(server, cx)
    }

    fn open(&self, route: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        let user = route.id().and_then(Id::new);
        match (route.kind(), user) {
            (Some("person"), Some(user)) => {
                Rc::new(Tab(cx.new(|cx| PersonView::new(host, user, cx))))
            }
            (Some("new"), _) => Rc::new(Tab(cx.new(|cx| BeginView::new(host, cx)))),
            (Some("channels"), _) => Rc::new(Tab(cx.new(|cx| ChannelsView::new(host, cx)))),
            _ => Rc::new(Tab(cx.new(|cx| MembersView::new(host, cx)))),
        }
    }
}

/// Notes are in the store as they are written, so no tab has work of its own.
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
