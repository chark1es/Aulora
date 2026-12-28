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

use aulora_client_notices::{Badge, Cue, Notice, Settings, View};
use aulora_ui_gpui::features;
use aulora_workspace::Route;
use gpui::{App, Entity};

pub use self::model::Model;

/// What the app does for the model. Everything is called on the interface's thread, and none
/// of it may wait.
pub trait System: 'static {
    /// Shows a notice. One with the same ID takes its place. A click on it goes to
    /// [`Model::clicked`].
    fn show(&self, notice: &Notice, cx: &mut App);
    fn hide(&self, id: &str, cx: &mut App);
    /// `volume` is in percent.
    fn play(&self, cue: Cue, volume: u8, cx: &mut App);
    /// The number on the app's icon.
    fn badge(&self, badge: Badge, cx: &mut App);
    /// The numbers of one account have changed: see [`Model::waiting`].
    fn count(&self, account: u64, cx: &mut App);
    /// What someone sees now, over all windows.
    fn front(&self, cx: &App) -> Vec<View>;
    /// Keeps the settings for the next start.
    fn keep(&self, settings: &Settings, cx: &mut App);
    /// Says why something didn't work, once.
    fn tell(&self, words: &str, cx: &mut App);
}

/// Call it once, after `aulora_feature::install` and before the first window opens.
pub fn start(settings: Settings, system: impl System, cx: &mut App) -> Entity<Model> {
    let model = Model::start(settings, Rc::new(system), cx);
    features::register(page::ForYou(model.clone()));
    features::register(settings::Notifications(model.clone()));
    model
}

/// The page of a server that has everything.
pub fn route() -> Option<Route> {
    Route::home(page::ID).ok()
}
