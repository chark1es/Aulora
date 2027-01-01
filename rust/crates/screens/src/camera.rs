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
    engine::{CallView, Command, Phase, Problem},
    settings::{BackgroundEffect, Settings},
    video::{I420Frame, Rotation},
};

use crate::{
    Client, Pane,
    calling::{Act, Place},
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
    /// They want to be seen in this call, and the system has to be asked first.
    wants: Option<Place>,
    /// The engine was told to turn it on, and hasn't said yet what came of that.
    starts: bool,
}

impl Own {
    pub fn is_there(&self) -> bool {
        self.is_there
    }

    pub fn describe(&self, view: &CallView) -> Option<Camera> {
        self.is_there.then_some(Camera {
            is_on: view.media.camera,
            is_back: self.is_back,
        })
    }

    /// The next call begins with the front camera, and without a wish from the last one.
    pub fn forget(&mut self) {
        self.is_back = false;
        self.forget_wish();
    }

    /// Nobody waits for an answer any more. The camera stays on the side where it is, because a
    /// call can go on with it.
    pub fn forget_wish(&mut self) {
        (self.wants, self.starts) = (None, false);
    }

    /// They are in this call now. `leaves` says whether they come from another one.
    pub fn moved(&mut self, leaves: bool, now: &Place) {
        self.is_back = false;
        self.starts &= !leaves;
        self.wants.take_if(|asked| !asked.is_still(now));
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

/// How a picture of an iPhone's camera has to be turned. `quarters` says how many quarters the
/// phone is turned to the left, from standing upright. Its cameras lie on their side, and the two
/// look in opposite directions.
pub fn upright(quarters: u8, is_back: bool) -> Rotation {
    let turned = i32::from(quarters) * 90;
    Rotation::from_degrees(if is_back { 90 - turned } else { 90 + turned })
}

/// Copies a picture whose two colors take turns, as phones have it, out of memory that is only
/// there for a moment. Each plane comes with its bytes from one row to the next. False if there
/// is too little of it, and then the frame isn't a picture any more.
pub fn read_nv12(
    frame: &mut I420Frame,
    (width, height): (u32, u32),
    (luma, luma_stride): (&[u8], usize),
    (chroma, chroma_stride): (&[u8], usize),
) -> bool {
    let (wide, high) = (width as usize, height as usize);
    let (half, rows) = (wide.div_ceil(2), high.div_ceil(2));
    // The last row may be shorter than a whole stride.
    let holds = |plane: &[u8], stride: usize, row: usize, rows: usize| {
        stride >= row && plane.len() >= stride * (rows - 1) + row
    };
    if wide == 0
        || high == 0
        || !holds(luma, luma_stride, wide, high)
        || !holds(chroma, chroma_stride, half * 2, rows)
    {
        return false;
    }
    frame.reset(width, height);
    for (to, from) in frame.y.chunks_mut(wide).zip(luma.chunks(luma_stride)) {
        to.copy_from_slice(&from[..wide]);
    }
    let (us, vs) = (frame.u.chunks_mut(half), frame.v.chunks_mut(half));
    for ((u, v), from) in us.zip(vs).zip(chroma.chunks(chroma_stride)) {
        let pairs = from.as_chunks::<2>().0;
        for ((u, v), pair) in u.iter_mut().zip(v).zip(pairs) {
            [*u, *v] = *pair;
        }
    }
    true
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
            // Whoever wants that is asked by the system first: see `follow_coming`.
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
        self.calling.camera.wants = None;
        // In the call that they come into, this says it anew.
        if let Some(coming) = &mut self.calling.coming
            && (!on || coming.left.is_none())
        {
            coming.seen = false;
        }
        if !on {
            self.calling.camera.starts = false;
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
        self.calling.camera.wants = self.calling.place();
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
        self.follow_place();
        // The call can have ended while the question stood there, or the app can be gone.
        let can = self.is_in_call() && self.is_shown;
        let asked = self.calling.camera.wants.take();
        if let Some(asked) = asked.filter(|_| can) {
            if allowed {
                self.calling.camera.starts = self.order_in(&asked, Command::Camera(true));
            } else {
                self.tell(NOT_ALLOWED);
            }
        }
        self.calls_work(now)
    }

    /// Nobody looks at the app any more, so nobody would know what others see.
    pub(crate) fn close_camera(&mut self) {
        // Nor does it go on when they come back, perhaps much later.
        self.calling.camera.wants = None;
        if let Some(coming) = &mut self.calling.coming {
            coming.seen = false;
        }
        let starts = std::mem::take(&mut self.calling.camera.starts);
        let view = self.calling.calls.as_ref().and_then(|calls| calls.view());
        let Some((account, view)) = view.filter(|(_, view)| view.phase != Phase::Idle) else {
            return;
        };
        // Always: the engine can be about to turn it on, and what it said last is older.
        self.order(account, Command::Camera(false));
        if view.media.camera || starts {
            self.tell(LEFT);
        }
    }

    /// The engine has answered to the camera that was asked for.
    pub(crate) fn follow_camera(&mut self) {
        let view = self.calling.calls.as_ref().and_then(|calls| calls.view());
        let is_answered =
            view.is_none_or(|(_, view)| view.media.camera || !view.problems.is_empty());
        self.calling.camera.starts &= !is_answered;
    }

    pub(crate) fn reveal_view(&self, account: u64) -> View {
        let tuning = &self.calling.tuning;
        // What 1.x has left can become known while this is open, also that nothing was hidden.
        let hid = tuning.settings.background_effect != BackgroundEffect::None;
        let words = if tuning.is_known && hid {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_stands_upright_however_the_phone_is_held() {
        use Rotation::{Half, None, Quarter, ThreeQuarters};
        // Upright, on its left side, upside down, on its right side.
        let all = |is_back| [0, 1, 2, 3].map(|quarters| upright(quarters, is_back));
        assert_eq!(all(true), [Quarter, None, ThreeQuarters, Half]);
        assert_eq!(all(false), [Quarter, Half, ThreeQuarters, None]);
    }

    #[test]
    fn a_picture_is_copied_without_what_lies_between_its_rows() {
        let mut frame = I420Frame::default();
        // Three wide and three high, with a byte of nothing after each row but the last.
        let luma = [1, 2, 3, 0, 4, 5, 6, 0, 7, 8, 9];
        let chroma = [10, 20, 11, 21, 0, 12, 22, 13, 23];
        assert!(read_nv12(&mut frame, (3, 3), (&luma, 4), (&chroma, 5)));
        assert_eq!(frame.y, [1, 2, 3, 4, 5, 6, 7, 8, 9]);
        assert_eq!(
            (&*frame.u, &*frame.v),
            (&[10, 11, 12, 13][..], &[20, 21, 22, 23][..])
        );
        // Too short, or nothing at all.
        assert!(!read_nv12(
            &mut frame,
            (3, 3),
            (&luma[..10], 4),
            (&chroma, 5)
        ));
        assert!(!read_nv12(&mut frame, (3, 3), (&luma, 4), (&chroma, 3)));
        assert!(!read_nv12(&mut frame, (0, 3), (&luma, 4), (&chroma, 5)));
    }
}
