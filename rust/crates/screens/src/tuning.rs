//! What someone chose for calls on this phone, for every account: the page "Voice and video",
//! and what the app keeps of it.
//!
//! The page has only what does something on a phone in this version. The system itself takes
//! care of noise, echo and levels. What 1.x said about the camera is kept all the same, above all
//! that someone hides what is behind them.

use aulora_media::settings::{CameraResolution, Settings};
use serde_json::{Value, json};

use crate::{
    Client,
    calling::{Act, Calling},
    chat::Hint,
    rows::List,
    view::{Action, Shape, Sign, View},
};

/// What the app keeps, and how it got there.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Tuning {
    pub settings: Settings,
    /// Their camera goes on when they join. Nobody's does that on a phone without having chosen it
    /// here, so this isn't the one of `settings`, which is on for everybody.
    pub joins_seen: bool,
    /// Someone chose something in this version, or 1.x's choices are in it. Without that, the
    /// settings are only the defaults.
    is_own: bool,
    /// It is known what 1.x has left, also if that is nothing. Until then someone may have hidden
    /// what is behind them.
    pub is_known: bool,
    /// The choices of 1.x were looked at. That happens once.
    has_1x: bool,
    /// The same when the app started, so it is on the disk.
    had_1x: bool,
}

impl Tuning {
    fn read(kept: Option<&str>) -> Self {
        let Some(kept) = kept else {
            return Self::default();
        };
        let file: Value = serde_json::from_str(kept).unwrap_or_default();
        let has_1x = file["hasChoicesOf1x"] == true;
        Self {
            settings: match &file["settings"] {
                // It can have said that someone hides what is behind them.
                Value::Null => Settings::unreadable(),
                settings => Settings::from_json(&settings.to_string()),
            },
            joins_seen: file["joinsSeen"] == true,
            is_own: file["isOwn"] != false,
            is_known: has_1x,
            has_1x,
            had_1x: has_1x,
        }
    }

    fn text(&self) -> String {
        json!({
            "settings": self.settings,
            "joinsSeen": self.joins_seen,
            "isOwn": self.is_own,
            "hasChoicesOf1x": self.has_1x,
        })
        .to_string()
    }

    /// What someone chose here stays. Only what hides the room comes from 1.x in any case, because
    /// nobody can choose that here. If they were asked already, their answer stays too.
    fn take_1x(&mut self, text: &str) {
        let old = Settings {
            background_shown: self.settings.background_shown,
            ..Settings::from_1x(text)
        };
        self.settings = if self.is_own {
            Settings {
                background_effect: old.background_effect,
                background_blur: old.background_blur,
                background_image: old.background_image,
                ..self.settings.clone()
            }
        } else {
            old
        };
        self.is_own = true;
        self.has_1x = true;
        self.is_known = true;
    }
}

/// The sizes of a camera's picture, with the names of the desktop.
const QUALITY: [(CameraResolution, &str, &str); 3] = [
    (CameraResolution::P360, "360p", "Uses the least data"),
    (CameraResolution::P720, "720p", ""),
    (CameraResolution::P1080, "1080p", "Uses the most data"),
];

impl Calling {
    /// What can also be changed in the middle of a call. It counts at once.
    pub(crate) fn choices(&self, account: u64, list: &mut List<'_>) {
        let settings = &self.tuning.settings;
        list.heading("Your voice");
        let turn = Action::Call(account, Act::PushToTalk(!settings.push_to_talk));
        let detail = "You’re only heard while you hold the button in the call. Your phone shows \
            that the microphone is on all the same";
        let row = list.tap("push to talk", "Push to talk", detail, turn, "Change");
        row.check = Some(settings.push_to_talk);
        row.sign = Sign::Switch;
        if !self.camera.is_there() {
            return;
        }
        list.heading("Camera quality");
        for (size, name, detail) in QUALITY {
            let choose = Action::Call(account, Act::Quality(size));
            let row = list.tap(name, name, detail, choose, "Choose");
            row.check = Some(settings.video_resolution == size);
            row.sign = Sign::One;
        }
        list.heading("How you see yourself");
        let turn = Action::Call(account, Act::Mirror(!settings.mirror_camera));
        let detail = "Only you see yourself like that";
        let row = list.tap("mirror", "Mirror my camera", detail, turn, "Change");
        row.check = Some(settings.mirror_camera);
        row.sign = Sign::Switch;
    }

    pub(crate) fn joining(&self) -> Joining {
        let is_there = self.camera.is_there();
        Joining {
            muted: self.tuning.settings.join_muted,
            seen: is_there.then_some(self.tuning.joins_seen),
            microphone: self.microphone,
        }
    }
}

/// How someone comes into a call.
#[derive(Clone, Copy)]
pub(crate) struct Joining {
    muted: bool,
    /// With their camera on. Nothing if this app has none.
    seen: Option<bool>,
    /// What the system said about it, if it was asked.
    microphone: Option<bool>,
}

/// The choice of that, in the settings and right before a call.
pub(crate) fn joining(account: u64, how: Joining, list: &mut List<'_>) {
    list.heading("Joining");
    let turn = Action::Call(account, Act::JoinMuted(!how.muted));
    let detail = "Start every call with your microphone off";
    let row = list.tap("join muted", "Join muted", detail, turn, "Change");
    row.check = Some(how.muted);
    row.sign = Sign::Switch;
    if let Some(seen) = how.seen {
        let turn = Action::Call(account, Act::JoinSeen(!seen));
        let detail = "Turn your camera on when you join a call";
        let row = list.tap("join seen", "Join with camera on", detail, turn, "Change");
        row.check = Some(seen);
        row.sign = Sign::Switch;
    }
    if how.microphone == Some(false) {
        let detail = "Nobody can hear you until you allow it in this phone’s settings";
        list.row("microphone", "The microphone isn’t allowed", detail);
    }
}

impl Client {
    /// What the app wrote down at the last [`Hint::KeepCalls`]. Nothing if there is no such
    /// file, and an empty text if there is one that can't be read. Call it before anything
    /// has happened.
    pub fn use_call_settings(&mut self, kept: Option<&str>) {
        self.calling.tuning = Tuning::read(kept);
    }

    /// What counts for calls on this phone.
    pub fn call_settings(&self) -> &Settings {
        &self.calling.tuning.settings
    }

    /// Takes what someone chose for calls in 1.x, from its `choices.json`, once. The text is
    /// empty if the file can't be read, and there is none if 1.x has left nothing. Call it at
    /// every start: until then the camera asks before it goes on, because nobody knows whether
    /// they hid their room. Returns whether the result was on the disk already when the app
    /// started, so that nobody needs the old file for this any more.
    // Whatever takes the sounds from the same file calls it too.
    pub fn calls_from_1x(&mut self, text: Option<&str>) -> bool {
        let tuning = &mut self.calling.tuning;
        if tuning.has_1x {
            return tuning.had_1x;
        }
        let Some(text) = text else {
            tuning.is_known = true;
            self.follow_tuning();
            return true;
        };
        tuning.take_1x(text);
        self.keep_tuning();
        // A call can be going on by now, with a camera that they didn't hide.
        self.follow_tuning();
        self.calling.tuning.had_1x
    }

    /// They were asked, and everyone may see what is behind them.
    pub(crate) fn reveal_room(&mut self) {
        self.calling.tuning.settings.background_shown = true;
        self.keep_tuning();
    }

    pub(crate) fn join_muted(&mut self, on: bool) {
        self.calling.tuning.settings.join_muted = on;
        self.calling.tuning.is_own = true;
        self.keep_tuning();
    }

    pub(crate) fn push_to_talk(&mut self, on: bool) {
        // The engine lets go of the button too.
        self.hold_to_talk(false);
        self.calling.tuning.settings.push_to_talk = on;
        self.calling.tuning.is_own = true;
        self.keep_tuning();
        self.follow_tuning();
    }

    pub(crate) fn choose_quality(&mut self, size: CameraResolution) {
        self.calling.tuning.settings.video_resolution = size;
        self.calling.tuning.is_own = true;
        self.keep_tuning();
        self.follow_tuning();
    }

    pub(crate) fn join_seen(&mut self, on: bool) {
        self.calling.tuning.joins_seen = on;
        self.calling.tuning.is_own = true;
        self.keep_tuning();
    }

    pub(crate) fn mirror(&mut self, on: bool) {
        self.calling.tuning.settings.mirror_camera = on;
        self.calling.tuning.is_own = true;
        self.keep_tuning();
        self.follow_tuning();
    }

    fn keep_tuning(&mut self) {
        let text = self.calling.tuning.text();
        // Only the last one matters.
        self.hints
            .retain(|hint| !matches!(hint, Hint::KeepCalls(_)));
        self.hints.push(Hint::KeepCalls(text));
    }

    pub(crate) fn tuning_view(&mut self, account: u64, notice: Option<String>) -> Option<View> {
        let own = self.accounts.account(account)?;
        let mut list = List::new(own, &mut self.numbers, "tuning".into());
        joining(account, self.calling.joining(), &mut list);
        self.calling.choices(account, &mut list);
        list.heading("What this phone does");
        let detail = "This phone reduces noise and echo, and keeps your level steady";
        list.row("sound", "Noise and echo", detail);
        Some(View {
            shape: Shape {
                title: "Voice and video".into(),
                goes_back: true,
                is_list: true,
                ..Shape::default()
            },
            status: notice,
            busy: false,
            rows: list.rows,
        })
    }
}
