//! One's own camera in a call, as far as both phones do the same: the questions before it goes on,
//! which side of the phone it is on, and when it goes off. The engine opens it, through what the
//! app has built, and closes it when the call ends, whichever way that happens.
//!
//! Whoever hid what is behind them in 1.x never shows it without being asked. That also counts as
//! long as nobody knows what 1.x has left. The engine gets the same answer, so it would leave the
//! camera off even if something here were wrong.

use aulora_account::{Do, Now};
use aulora_calls::words;
use aulora_media::{
    engine::{CallView, Command, Problem},
    settings::{BackgroundEffect, Settings},
};

use crate::{
    Client, Pane,
    calling::Act,
    chat::Hint,
    view::{Action, Button, Shape, View},
};

/// The names of the two cameras for the engine. What an app builds has these.
pub const FRONT: &str = "front";
pub const BACK: &str = "back";

const NOT_ALLOWED: &str =
    "Your camera is off. To be seen, allow the camera in this phone’s settings.";
const LEFT: &str = "Your camera went off because you left the app. Turn it on again to be seen.";
/// What stands before a camera that would show what somebody has hidden.
const HIDDEN: &str = "You hid your background in calls. This version can’t do that yet, so everyone \
    in the call would see what is behind you.";
/// The same while nobody knows whether they had.
const UNKNOWN: &str = "This version can’t hide your background yet. If you had hidden it before, \
    everyone in the call would now see what is behind you.";

/// How it is, for the buttons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Camera {
    pub is_on: bool,
    /// It looks away from the person.
    pub is_back: bool,
}

impl Camera {
    pub(crate) fn buttons(self) -> Vec<(Act, &'static str)> {
        if !self.is_on {
            return vec![(Act::Camera(true), "Turn camera on")];
        }
        let other = if self.is_back {
            "Use the front camera"
        } else {
            "Use the back camera"
        };
        vec![
            (Act::Camera(false), "Turn camera off"),
            (Act::TurnAround, other),
        ]
    }
}

#[derive(Default)]
pub(crate) struct Own {
    /// This app can open one.
    is_there: bool,
    is_back: bool,
    /// They want to be seen, and the system has to be asked first.
    wants: bool,
}

impl Own {
    pub fn describe(&self, view: &CallView) -> Option<Camera> {
        self.is_there.then_some(Camera {
            is_on: view.media.camera,
            is_back: self.is_back,
        })
    }

    /// The next call begins with the front camera, and without a wish from the last one.
    pub fn forget(&mut self) {
        (self.is_back, self.wants) = (false, false);
    }
}

/// What doesn't work in this call, in words.
pub(crate) fn trouble(view: &CallView) -> Option<&'static str> {
    let mut problems = view.problems.iter();
    // The app asks about that itself, before the engine can say it.
    let found = problems.find(|problem| **problem != Problem::BackgroundUnavailable);
    found.map(words::problem)
}

/// Whether a camera with these settings would show a room that was hidden. `is_known` says whether
/// it is known what 1.x has left.
fn would_show(settings: &Settings, is_known: bool) -> bool {
    let is_hidden = !is_known || settings.background_effect != BackgroundEffect::None;
    is_hidden && !settings.background_shown
}

impl Client {
    /// This app has a camera for calls, with the names [`FRONT`] and [`BACK`]. Without this there
    /// is no button for it.
    pub fn with_camera(&mut self) {
        self.calling.camera.is_there = true;
    }

    /// Whether to ask before the camera goes on.
    fn hides_room(&self) -> bool {
        let tuning = &self.calling.tuning;
        would_show(&tuning.settings, tuning.is_known)
    }

    /// The settings as the engine gets them.
    pub(crate) fn engine_settings(&self) -> Settings {
        let (tuning, camera) = (&self.calling.tuning, &self.calling.camera);
        let own = &tuning.settings;
        Settings {
            // Everybody comes in muted. Whoever wants to be heard has to be asked first.
            join_muted: true,
            // Nobody's camera turns on by itself on a phone.
            join_with_camera: false,
            camera_device_id: Some(if camera.is_back { BACK } else { FRONT }.into()),
            // Only like a mirror where someone looks at themselves.
            mirror_camera: own.mirror_camera && !camera.is_back,
            background_effect: if tuning.is_known {
                own.background_effect
            } else {
                BackgroundEffect::Blur
            },
            ..own.clone()
        }
    }

    /// Lets a call that goes on follow what has changed.
    pub(crate) fn follow_tuning(&mut self) {
        let settings = self.engine_settings();
        if let Some(calls) = &mut self.calling.calls {
            calls.set_settings(settings);
        }
    }

    pub(crate) fn turn_camera(&mut self, account: u64, on: bool) {
        self.calling.camera.wants = false;
        if !on {
            self.order(account, Command::Camera(false));
            return;
        }
        if !self.is_in_call() || !self.is_shown {
            return;
        }
        if self.hides_room() {
            self.panes.push(account, Pane::Reveal);
            return;
        }
        // The system knows best whether it still may, because that can have changed.
        self.calling.camera.wants = true;
        self.hints.push(Hint::Camera);
    }

    /// Someone has read that their room will be seen, and wants the camera on all the same.
    pub(crate) fn reveal(&mut self, account: u64) {
        self.panes.cut_in(&account, |pane| *pane == Pane::Reveal);
        self.reveal_room();
        self.follow_tuning();
        // It may have said the same, and would go on saying it.
        self.order(account, Command::Dismiss);
        self.turn_camera(account, true);
    }

    pub(crate) fn turn_around(&mut self) {
        let camera = &mut self.calling.camera;
        camera.is_back = !camera.is_back;
        self.follow_tuning();
    }

    /// The system's answer to [`Hint::Camera`], or what it already knows.
    pub fn camera(&mut self, allowed: bool, now: Now) -> Vec<Do> {
        let view = self.calling.calls.as_ref().and_then(|calls| calls.view());
        // The call can have ended while the question stood there, or the app can be gone.
        let can = self.is_in_call() && self.is_shown;
        if std::mem::take(&mut self.calling.camera.wants)
            && let Some((account, _)) = view.filter(|_| can)
        {
            if allowed {
                self.order(account, Command::Camera(true));
            } else {
                self.tell(NOT_ALLOWED);
            }
        }
        self.calls_work(now)
    }

    /// Nobody looks at the app any more, so nobody would know what others see.
    pub(crate) fn close_camera(&mut self) {
        self.calling.camera.wants = false;
        let view = self.calling.calls.as_ref().and_then(|calls| calls.view());
        if let Some((account, view)) = view
            && view.media.camera
        {
            self.order(account, Command::Camera(false));
            self.tell(LEFT);
        }
    }

    pub(crate) fn reveal_view(&self, account: u64) -> View {
        let words = if self.calling.tuning.is_known {
            HIDDEN
        } else {
            UNKNOWN
        };
        let yes = Action::Call(account, Act::Reveal);
        View {
            shape: Shape {
                title: "Turn on the camera?".into(),
                text: Some(words.into()),
                buttons: vec![
                    Button::main(Action::Back, "Leave it off"),
                    Button::danger(yes, "Turn on the camera anyway"),
                ],
                goes_back: true,
                ..Shape::default()
            },
            status: None,
            busy: false,
            rows: vec![],
        }
    }
}
