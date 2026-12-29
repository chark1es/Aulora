//! What this person has chosen for microphone, speaker and camera, and talking only
//! while something is held.
use super::Desk;
use aulora_api::Id;
use aulora_client_calls::{
    Session,
    devices::{self, Background, Change, Devices, KEY, Kind, Level, OWN, OWN_KEY, Switch},
    network::Network,
};
use js_sys::JSON;
use leptos::prelude::*;
use serde_json::Value;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, EventTarget, KeyboardEvent, Storage};

/// Where the space bar has a meaning of its own.
const TAKEN: &str = "button, a[href], input, textarea, select, summary, video, \
                     [contenteditable], [role=button], [role=textbox]";

fn storage() -> Option<Storage> {
    window().local_storage().ok().flatten()
}

/// Without storage everything is as the browser has it. The shell takes it away when somebody
/// signs out.
pub(super) fn kept() -> Devices {
    let kept = storage().and_then(|store| store.get_item(KEY).ok().flatten());
    Devices::read(kept.as_deref())
}

/// The picture that this person put behind themselves, if they have one.
pub fn own_picture() -> Option<String> {
    let kept = storage()?.get_item(OWN_KEY).ok()??;
    kept.starts_with("data:image/").then_some(kept)
}

/// The call in which this person was muted last. It is of this tab, like the tab's name:
/// whoever reloads the page and comes back is as quiet as before.
const MUTED: &str = "aulora.muted";

fn of_tab() -> Option<Storage> {
    window().session_storage().ok().flatten()
}

pub(super) fn keep_muted(call: Option<&Id>) {
    if let Some(store) = of_tab() {
        let _ = match call {
            Some(call) => store.set_item(MUTED, call.as_str()),
            None => store.remove_item(MUTED),
        };
    }
}

fn was_muted(call: &Id) -> bool {
    let kept = of_tab().and_then(|store| store.get_item(MUTED).ok().flatten());
    kept.as_deref() == Some(call.as_str())
}

/// In the form that a browser takes.
pub(crate) fn plain(wanted: &Value) -> JsValue {
    JSON::parse(&wanted.to_string()).unwrap_or(JsValue::TRUE)
}

fn is_taken(target: Option<EventTarget>) -> bool {
    let element = target.and_then(|target| target.dyn_into::<Element>().ok());
    element.is_some_and(|element| element.closest(TAKEN).ok().flatten().is_some())
}

impl Desk {
    /// Tracks it.
    pub fn has(self, switch: Switch) -> bool {
        self.devices.with(|devices| devices.is(switch))
    }

    /// Changes what is chosen. It holds at once, also in a call.
    pub fn arrange(self, change: impl FnOnce(&mut Devices)) {
        let mut after = self.devices.get_untracked();
        change(&mut after);
        self.adopt(after);
    }

    /// The same code for every change.
    fn adopt(self, after: Devices) {
        let before = self.devices.get_untracked();
        if after == before {
            return;
        }
        if let Some(store) = storage() {
            let _ = store.set_item(KEY, &after.text());
        }
        self.devices.set(after.clone());
        match devices::change(&before, &after) {
            Change::Nothing => {}
            Change::Filter(filter) => self.each(|line| line.filter(filter)),
            Change::Open => {
                self.microphone.set_value(None);
                self.fit_microphone();
                if self.microphone.get_value().is_none() {
                    // Nobody is to be heard now. The next time it isn't the old one, not even
                    // for a moment.
                    self.drop_microphone();
                }
            }
        }
        if before.device(Kind::Speaker) != after.device(Kind::Speaker) {
            let speaker = after.device(Kind::Speaker).unwrap_or_default();
            self.each(|line| line.speaker(speaker.to_owned()));
        }
        let others = after.level(Level::Others);
        if before.level(Level::Others) != others {
            self.each(|line| line.loudness(others));
        }
        // Also while it is opening: what was asked for before isn't wanted any more.
        if self.films() || self.opening.get_untracked() {
            let was = before.background();
            if before.device(Kind::Camera) != after.device(Kind::Camera) {
                self.move_camera();
            } else if was != after.background() {
                self.change_background(was == Background::Room);
            } else if before.camera() != after.camera() {
                self.open_camera();
            }
        }
        if before.is(Switch::PushToTalk) != after.is(Switch::PushToTalk) {
            self.held.set(false);
            self.follow_media();
        }
    }

    /// Keeps a picture and puts it behind this person, or forgets it. False if there is no
    /// room for it here.
    pub fn keep_picture(self, picture: Option<&str>) -> bool {
        let Some(store) = storage() else { return false };
        let done = match picture {
            Some(picture) => store.set_item(OWN_KEY, picture),
            None => store.remove_item(OWN_KEY),
        };
        if done.is_err() {
            return false;
        }
        let own = Background::Picture(OWN.into());
        let is_own = self.devices.with_untracked(|devices| devices.background()) == own;
        if picture.is_some() && !is_own {
            self.arrange(|devices| devices.set_background(&own));
        } else if picture.is_none() && is_own {
            // Not back to the room by itself.
            self.arrange(|devices| devices.set_background(&Background::Blur { strong: true }));
        } else if is_own && (self.films() || self.opening.get_untracked()) {
            // Its name is the same, and the picture isn't.
            self.open_camera();
        }
        true
    }

    fn films(self) -> bool {
        self.session
            .with_value(|session| session.as_ref().is_some_and(|s| s.media().camera))
    }

    /// Where a new line plays, and how loud.
    pub(super) fn tune(self, line: &dyn crate::line::Line) {
        self.devices.with_untracked(|devices| {
            if let Some(speaker) = devices.device(Kind::Speaker) {
                line.speaker(speaker.to_owned());
            }
            let others = devices.level(Level::Others);
            if others < 1.0 {
                line.loudness(others);
            }
        });
        if self.network.with_value(Network::is_lowered) {
            line.lower(true);
        }
    }

    /// Somebody comes into a call, and doesn't only get a new line in the same one.
    pub(super) fn arrive(self, call: &Id) {
        if self.arrived.get_value().as_ref() == Some(call) {
            return;
        }
        self.arrived.set_value(Some(call.clone()));
        // Whatever was held was for the people in the call before.
        self.talk(false);
        let unseen = self.unseen.try_update_value(std::mem::take) == Some(true);
        self.network.set_value(Network::default());
        self.saving.set(None);
        let (muted, camera) = self.devices.with_untracked(|devices| {
            (
                devices.is(Switch::JoinMuted),
                devices.is(Switch::JoinWithCamera),
            )
        });
        if muted || was_muted(call) {
            self.mute(true);
        }
        let can = self.session.with_value(|session| {
            session
                .as_ref()
                .is_some_and(|session| session.rights().camera && !session.media().camera)
        });
        // Only for whoever wants that. Nobody else is seen before they turn it on.
        if camera && can && !unseen {
            self.open_camera();
        }
    }

    /// Whoever comes back later comes anew.
    pub(super) fn forget_arrival(self) {
        let is_out = self
            .session
            .with_value(|session| session.as_ref().and_then(Session::call).is_none());
        if is_out && self.arrived.with_value(Option::is_some) {
            self.arrived.set_value(None);
            self.saving.set(None);
            self.forget_pictures();
        }
    }

    /// Whether nothing is sent, because nothing is held.
    pub(super) fn waits_to_talk(self) -> bool {
        let holds = self
            .devices
            .with_untracked(|devices| devices.is(Switch::PushToTalk));
        holds && !self.held.get_untracked()
    }

    /// Whether this person talks only while something is held, and could now. Tracks it.
    pub fn can_hold(self) -> bool {
        let may = self.read(|session| {
            session.call().is_some()
                && session.rights().speak
                && !session.is_silenced()
                && !session.is_quiet()
        });
        may == Some(true) && self.has(Switch::PushToTalk)
    }

    /// Nothing is held any longer than it can be: not after the call, and not once this person
    /// is muted, hears nothing or may not speak. Otherwise they would be heard later without
    /// holding anything.
    pub(super) fn let_go(self) {
        if self.held.get_untracked() && !untrack(|| self.can_hold()) {
            self.talk(false);
        }
    }

    pub fn talk(self, on: bool) {
        if self.held.get_untracked() != on {
            self.held.set(on);
            self.follow_media();
        }
    }

    /// The space bar, wherever it means nothing else.
    pub(super) fn follow_keys(self) {
        let _ = window_event_listener(leptos::ev::keydown, move |event: KeyboardEvent| {
            if event.code() != "Space" || !untrack(|| self.can_hold()) || is_taken(event.target()) {
                return;
            }
            // It would scroll the page.
            event.prevent_default();
            self.talk(true);
        });
        let _ = window_event_listener(leptos::ev::keyup, move |event: KeyboardEvent| {
            if event.code() == "Space" {
                self.talk(false);
            }
        });
        // Nobody is told that a key was let go in another window.
        let _ = window_event_listener(leptos::ev::blur, move |_| self.talk(false));
    }
}
