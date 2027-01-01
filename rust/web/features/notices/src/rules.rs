//! What the settings, the menu of a channel and the list "For you" need of the engine.
//!
//! They are a part of their own, which few people open, and the engine is one that every page
//! loads. A direct call from one to the other would tie them together again, so they meet only
//! here: the engine leaves [`Rules`] behind when it begins.
//!
//! What someone chose for this browser is stored in it, so the settings show and change that
//! before the engine is here. Everything else is unknown until then.
//!
//! Everything that returns something tracks, so read it inside a view.
use crate::{
    device::{self, State},
    engine::{unix, zone},
    start::{CallSound, begun},
};
use aulora_api::Id;
use aulora_client_notices::{Choices, Chosen, Cue, Edit, Inbox, Scope, Settings};
use aulora_web_shell::{Shell, piece};
use leptos::prelude::*;

/// Every sound that someone can switch off.
#[derive(Clone, Copy)]
pub(crate) enum Sound {
    Notice(Cue),
    Call(CallSound),
}

pub(crate) trait Rules: Send + Sync {
    fn settings(&self) -> Settings;
    fn set(&self, settings: Settings);
    fn quiet_until(&self) -> Option<i64>;
    fn choices(&self) -> Option<Choices>;
    /// What is chosen for a scope. Nothing until the server said it.
    fn chosen(&self, scope: &Scope) -> Option<Chosen>;
    fn choose(&self, edit: Edit);
    /// Every channel and conversation, and what this person calls it.
    fn channels(&self) -> Vec<(Id, String)>;
    /// So that someone hears it before they choose.
    fn play(&self, sound: Sound);
    /// Only if it is switched on.
    fn call_sound(&self, sound: CallSound);

    // For you.
    fn inbox(&self) -> Option<Inbox>;
    /// Someone has it open, or closed it.
    fn list(&self, open: bool);
    /// Marks one entry as seen, or all of them.
    fn see(&self, entry: Option<String>);
    fn older(&self);

    // Push in this browser.
    fn state(&self) -> State;
    fn problem(&self) -> Option<String>;
    /// Ask for the list of devices again when this changes.
    fn changed(&self) -> u32;
    fn look_again(&self, shell: Shell);
    fn turn_on(&self, shell: Shell);
    fn turn_off(&self, shell: Shell);
}

/// Draws this once the engine is here, and loads the engine if nobody did yet.
pub(crate) fn once(shell: Shell, draw: impl Fn() -> AnyView + Send + 'static) -> AnyView {
    let start = begun();
    let is_here = Memo::new(move |_| start.rules.with(Option::is_some));
    (move || {
        if is_here.get() {
            untrack(&draw)
        } else {
            piece(shell, start.parts.engine, "stack")
        }
    })
    .into_any()
}

/// Nothing until the engine is here. It tracks.
fn here() -> Option<&'static dyn Rules> {
    begun().rules.get()
}

pub(crate) fn is_here() -> bool {
    here().is_some()
}

/// The same for what someone does.
fn at_once() -> Option<&'static dyn Rules> {
    begun().rules.get_untracked()
}

pub(crate) fn settings() -> Settings {
    match here() {
        Some(rules) => rules.settings(),
        None => match begun().chosen.get() {
            Some(text) => device::parsed(&text),
            None => device::load(),
        },
    }
}

/// Changes what is chosen for this device, here and in the other tabs.
pub(crate) fn set(change: impl FnOnce(&mut Settings)) {
    let mut settings = untrack(settings);
    change(&mut settings);
    match at_once() {
        Some(rules) => rules.set(settings),
        None => begun().chosen.set(device::save(&settings)),
    }
}

pub(crate) fn quiet_until() -> Option<i64> {
    match here() {
        Some(rules) => rules.quiet_until(),
        None => settings().quiet_until(unix(), zone()),
    }
}

pub(crate) fn choices() -> Option<Choices> {
    here()?.choices()
}

pub(crate) fn chosen(scope: &Scope) -> Option<Chosen> {
    here()?.chosen(scope)
}

pub(crate) fn choose(edit: Edit) {
    if let Some(rules) = at_once() {
        rules.choose(edit);
    }
}

pub(crate) fn channels() -> Vec<(Id, String)> {
    here().map(|rules| rules.channels()).unwrap_or_default()
}

pub(crate) fn play(sound: Sound) {
    if let Some(rules) = at_once() {
        rules.play(sound);
    }
}

pub(crate) fn inbox() -> Option<Inbox> {
    here()?.inbox()
}

pub(crate) fn list(open: bool) {
    if let Some(rules) = at_once() {
        rules.list(open);
    }
}

pub(crate) fn see(entry: Option<String>) {
    if let Some(rules) = at_once() {
        rules.see(entry);
    }
}

pub(crate) fn older() {
    if let Some(rules) = at_once() {
        rules.older();
    }
}

pub(crate) fn state() -> State {
    here().map_or(State::Unknown, |rules| rules.state())
}

pub(crate) fn problem() -> Option<String> {
    here()?.problem()
}

pub(crate) fn changed() -> u32 {
    here().map_or(0, |rules| rules.changed())
}

/// After [`State::Lost`].
pub(crate) fn look_again(shell: Shell) {
    if let Some(rules) = at_once() {
        rules.look_again(shell);
    }
}

pub(crate) fn turn_on(shell: Shell) {
    if let Some(rules) = at_once() {
        rules.turn_on(shell);
    }
}

pub(crate) fn turn_off(shell: Shell) {
    if let Some(rules) = at_once() {
        rules.turn_off(shell);
    }
}
