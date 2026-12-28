//! The camera of this person while their own connection is poor. The rule is in
//! `aulora_client_calls::network`, and LiveKit says how the connection is.
use super::Desk;
use aulora_client_calls::{
    Link,
    network::{Network, Step},
};
use aulora_web_call::Source;
use leptos::prelude::*;

impl Desk {
    /// About once a second.
    pub(super) fn watch_network_now(self, now: u64) {
        let state = self
            .session
            .with_value(|session| session.as_ref().map(|s| (s.link(), s.media().camera)));
        let Some((Some(Link::Up), films)) = state else {
            return;
        };
        if !untrack(|| (self.facts.lowers)()) {
            // A camera that is off by this waits for its owner, who still reads why.
            let is_lowered = self.network.with_value(Network::is_lowered);
            if is_lowered && self.saving.get_untracked() != Some(Step::Off) {
                self.network.set_value(Network::default());
                self.each(|line| line.lower(false));
                self.saving.set(None);
            }
            return;
        }
        let is_poor = untrack(|| {
            self.weak
                .with(|weak| weak.keys().any(|who| self.is_me(who)))
        });
        let looked = self.network.try_update_value(|network| {
            let was_lowered = network.is_lowered();
            let step = network.look(is_poor, films, now);
            (step, was_lowered && !network.is_lowered())
        });
        let Some((step, is_free)) = looked else {
            return;
        };
        if is_free {
            // They turned it on again themselves, and want it as it was.
            self.each(|line| line.lower(false));
            self.saving.set(None);
        }
        let Some(step) = step else { return };
        match step {
            Step::Lower => self.each(|line| line.lower(true)),
            Step::Off => {
                self.each(|line| line.stop(Source::Camera));
                self.change_media(|media| media.camera = false);
            }
        }
        self.saving.set(Some(step));
    }

    pub fn undo_saving(self) {
        self.inside(|inside| (inside.undo_saving)(self));
    }

    /// Puts the camera back as it was, for the rest of this call.
    pub(super) fn undo_saving_now(self) {
        self.saving.set(None);
        let undone = self.network.try_update_value(Network::undo);
        let Some(step) = undone.flatten() else { return };
        self.each(|line| line.lower(false));
        let films = self
            .session
            .with_value(|session| session.as_ref().is_some_and(|s| s.media().camera));
        if step == Step::Off && !films {
            self.turn_camera(true);
        }
    }
}
