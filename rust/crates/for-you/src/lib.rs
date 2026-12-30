//! What waits for someone, on the desktop: the page For you, the settings for notices, and the
//! model that runs `aulora-client-notices` for all windows. What only a system can do is a
//! [`System`], which the app brings.

mod model;
mod page;
mod settings;
#[cfg(test)]
mod tests;
mod time;

use std::rc::Rc;

use aulora_api::Id;
use aulora_client_notices::{Badge, Cue, Notice, Place, Settings, View};
use aulora_ui_gpui::features::{self, Seen};
use aulora_workspace::{Link, Route};
use gpui::{App, Entity, Global, Task, WeakEntity};

pub use self::model::{Model, Opened};

/// What the app does for the model. Everything is called on the interface's thread, and none
/// of it may wait.
pub trait System: 'static {
    /// Shows a notice. One with the same ID takes its place. A click on it goes to
    /// [`Model::clicked`].
    fn show(&self, notice: &Notice, cx: &mut App);
    fn hide(&self, id: &str, cx: &mut App);
    /// Ends once the system has taken away all that it was told to, or after a moment in any case.
    /// The app waits for it before it ends. Nothing if nobody has to wait.
    fn hidden(&self, _: &mut App) -> Option<Task<()>> {
        None
    }
    /// `volume` is in percent. A call that rings comes again and again, unless the app does that
    /// by itself: see [`Model::rings_itself`].
    fn play(&self, cue: Cue, volume: u8, cx: &mut App);
    /// The number on the app's icon.
    fn badge(&self, badge: Badge, cx: &mut App);
    /// The numbers of one account have changed: see [`Model::waiting`].
    fn count(&self, account: u64, cx: &mut App);
    /// What someone sees now, over all windows: see [`views`]. Nothing if that can't be known
    /// at the moment.
    fn front(&self, cx: &mut App) -> Option<Vec<View>>;
    /// Keeps the settings for the next start.
    fn keep(&self, settings: &Settings, cx: &mut App);
    /// Says why something didn't work, once.
    fn tell(&self, words: &str, cx: &mut App);
}

/// Call it once, after `aulora_feature::install` and before the first window opens.
pub fn start(settings: Settings, system: impl System, cx: &mut App) -> Entity<Model> {
    let model = Model::start(settings, Rc::new(system), cx);
    cx.set_global(Started(model.downgrade()));
    features::register(page::ForYou(model.clone()));
    features::register(settings::Notifications(model.clone()));
    model
}

struct Started(WeakEntity<Model>);
impl Global for Started {}

/// The one from [`start`], for the parts of the app that show what is muted.
pub fn model(cx: &App) -> Option<Entity<Model>> {
    cx.try_global::<Started>()?.0.upgrade()
}

/// The page of a server that has everything.
pub fn route() -> Option<Route> {
    Route::home(page::ID).ok()
}

/// What the windows show, as places. Take it from `Shell::in_front`.
pub fn views(seen: &[Seen], cx: &App) -> Vec<View> {
    let views = seen.iter().filter_map(|one| {
        let account = aulora_feature::account(&one.server, cx)?.number();
        Some(
            places(one)
                .into_iter()
                .map(move |place| View { account, place }),
        )
    });
    views.flatten().collect()
}

fn places(seen: &Seen) -> Vec<Place> {
    let route = &seen.route;
    let id = route.id().and_then(Id::new);
    // A feature can have told of any page by its route.
    let mut all = vec![Place::Own {
        route: route.to_string(),
    }];
    match (route.feature(), route.kind(), id) {
        ("chat", Some("channel"), Some(channel)) => {
            let threads = seen.within.iter().filter_map(|thread| {
                Some(Place::Thread {
                    channel: channel.clone(),
                    thread: Id::new(thread)?,
                    message: None,
                })
            });
            all.extend(threads);
            all.push(Place::Channel {
                channel,
                message: None,
            });
        }
        ("board", Some("card"), Some(card)) => all.push(Place::Card { board: None, card }),
        ("meetings", Some("meeting"), Some(meeting)) => all.push(Place::Meeting { meeting }),
        ("drive", Some("file"), Some(file)) => all.push(Place::File { file }),
        (page::ID, None, _) => all.push(Place::ForYou),
        _ => {}
    }
    all
}

/// Where a click on a notice leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Way {
    Here(Link),
    /// In the browser.
    Web(String),
}

/// Nothing if nobody is signed in to that account any more.
pub fn way(account: u64, place: &Place, cx: &App) -> Option<Way> {
    let server = aulora_feature::numbered(account, cx)?.server(cx)?;
    match page::way(place)? {
        page::Way::Tab(route, at) => {
            let link = Link::new(&server, route, at.as_deref()).ok()?;
            Some(Way::Here(link))
        }
        page::Way::Web(page) => Some(Way::Web(page)),
    }
}
