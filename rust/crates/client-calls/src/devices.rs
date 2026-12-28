//! What a person has chosen for microphone, speaker and camera. It is kept in the browser,
//! under the name and with the fields of 1.x, so that a choice made there still holds.
//! Fields that nothing here knows stay as they are.
use serde_json::{Map, Value, json};

/// Where a browser keeps it.
pub const KEY: &str = "aulora.voiceSettings.v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Microphone,
    Speaker,
    Camera,
}

impl Kind {
    fn field(self) -> &'static str {
        match self {
            Self::Microphone => "inputDeviceId",
            Self::Speaker => "outputDeviceId",
            Self::Camera => "cameraDeviceId",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    NoEcho,
    EvenLevel,
    Mirror,
    PushToTalk,
    JoinMuted,
    JoinWithCamera,
    /// The sound of a shared screen, where the browser gives it.
    ShareSound,
}

impl Switch {
    /// Its field, and how it stands for whoever never changed it.
    fn field(self) -> (&'static str, bool) {
        match self {
            Self::NoEcho => ("echoCancellation", true),
            Self::EvenLevel => ("autoGainControl", true),
            Self::Mirror => ("mirrorCamera", true),
            Self::PushToTalk => ("pushToTalk", false),
            Self::JoinMuted => ("joinMuted", false),
            Self::JoinWithCamera => ("joinWithCamera", true),
            Self::ShareSound => ("streamAudio", true),
        }
    }
}

/// How noise is taken out of the microphone. 1.x kept it in three fields, of which the more
/// special one counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Noise {
    Kept,
    /// By the browser.
    Usual,
    /// By RNNoise, a small network that comes with the client. 1.x also had voice isolation,
    /// and fell back to this one where it couldn't run.
    Network,
}

const NOISE: [&str; 3] = [
    "noiseSuppression",
    "enhancedNoiseSuppression",
    "voiceIsolation",
];

/// For whoever had voice isolation in 1.x, and gets [`Noise::Network`] here.
pub const NO_ISOLATION: &str = "You used voice isolation before. This version doesn’t have it yet, so people beside you can be heard.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// Of the microphone, where 1 leaves it alone.
    Own,
    /// Of everybody else. A browser's own player ends at 1, so what 1.x kept above it
    /// counts as 1.
    Others,
    /// How loud something has to be to be sent. 0 sends everything.
    Gate,
}

impl Level {
    /// Its field, the most that it can be, and what it is for whoever never changed it.
    fn field(self) -> (&'static str, f64, f64) {
        match self {
            Self::Own => ("inputVolume", 2.0, 1.0),
            Self::Others => ("outputVolume", 1.0, 1.0),
            // 1.x began with 0.08, which is far below any voice, and so ran a filter for
            // everybody. Here nobody has one who didn't ask for it.
            Self::Gate => ("noiseGateThreshold", 1.0, 0.0),
        }
    }
}

/// The sizes of a camera's picture, with what they are called.
pub const SIZES: [(&str, (u32, u32, u32)); 3] = [
    ("360p", (640, 360, 24)),
    ("720p", (1280, 720, 30)),
    ("1080p", (1920, 1080, 30)),
];
const SIZE: &str = "videoResolution";
const USUAL: usize = 1;

/// The largest pictures of a shared screen. A smaller screen stays as it is.
pub const SHARES: [(&str, (u32, u32)); 4] = [
    ("720p", (1280, 720)),
    ("1080p", (1920, 1080)),
    ("1440p", (2560, 1440)),
    ("2160p", (3840, 2160)),
];
const SHARE: &str = "streamResolution";
/// Its pictures in a second. 1.x began with 60. Text is worth more than movement, so it
/// begins with the fewest here.
pub const RATES: [u32; 3] = [15, 30, 60];
const RATE: &str = "streamFrameRate";
/// Both in one, from before 1.x had two choices.
const PRESET: &str = "streamQuality";

/// What stands behind the person in front of the camera.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Background {
    /// Their room, for everybody to see.
    Room,
    Blur {
        strong: bool,
    },
    /// One of [`BACKGROUNDS`], or [`OWN`].
    Picture(String),
}

const EFFECT: &str = "backgroundEffect";
const BLUR: &str = "backgroundBlur";
const PICTURE: &str = "backgroundImage";

/// The pictures that are always there, drawn from three colours. Each has its name in the
/// browser, and the one for people.
pub const BACKGROUNDS: [(&str, &str, [&str; 3]); 4] = [
    ("dusk", "Dusk", ["#1e1b4b", "#7c3aed", "#f472b6"]),
    ("aurora", "Aurora", ["#022c22", "#0f766e", "#38bdf8"]),
    ("slate", "Slate", ["#0f172a", "#334155", "#64748b"]),
    ("sand", "Sand", ["#fef3c7", "#fdba74", "#fb7185"]),
];
/// A person's own picture.
pub const OWN: &str = "custom";
/// Where a browser keeps that, as a `data:` address.
pub const OWN_KEY: &str = "aulora.voiceBackdrop.v1";

/// Why the background isn't covered. The camera is off then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Uncovered {
    Slow,
    Failed,
}

impl Uncovered {
    #[must_use]
    pub fn sentence(self) -> &'static str {
        match self {
            Self::Slow => {
                "This computer isn’t fast enough to cover your background. The camera is off, so nobody sees your room."
            }
            Self::Failed => {
                "Your background can’t be covered right now. The camera is off, so nobody sees your room."
            }
        }
    }
}

/// The quietest that a gate can listen for, in decibels below the loudest sound there is,
/// and how far it goes from there.
const GATE: (f64, f64) = (-75.0, 45.0);

/// What is done to the sound of a microphone before it is sent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Filter {
    pub gain: f64,
    /// The height of a wave that opens the gate, from 0 to 1. At 0 there is none.
    pub open: f64,
    /// Whether the network takes noise away before that.
    pub network: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Devices(Map<String, Value>);

impl Devices {
    /// Whatever can't be read is as if it had never been changed.
    #[must_use]
    pub fn read(kept: Option<&str>) -> Self {
        let kept = kept.and_then(|text| serde_json::from_str(text).ok());
        Self(kept.unwrap_or_default())
    }

    #[must_use]
    pub fn text(&self) -> String {
        Value::Object(self.0.clone()).to_string()
    }

    /// `None` is the choice of the system.
    #[must_use]
    pub fn device(&self, kind: Kind) -> Option<&str> {
        let id = self.0.get(kind.field())?.as_str()?;
        (!id.is_empty()).then_some(id)
    }

    pub fn choose(&mut self, kind: Kind, id: Option<&str>) {
        let id = id.filter(|id| !id.is_empty());
        self.0.insert(kind.field().into(), json!(id));
    }

    #[must_use]
    pub fn is(&self, switch: Switch) -> bool {
        let (field, usual) = switch.field();
        self.0.get(field).and_then(Value::as_bool).unwrap_or(usual)
    }

    pub fn switch(&mut self, switch: Switch, on: bool) {
        self.0.insert(switch.field().0.into(), json!(on));
    }

    #[must_use]
    pub fn noise(&self) -> Noise {
        let is = |field: &str, usual| self.0.get(field).and_then(Value::as_bool).unwrap_or(usual);
        if !is(NOISE[0], true) {
            Noise::Kept
        } else if is(NOISE[1], false) || is(NOISE[2], false) {
            Noise::Network
        } else {
            Noise::Usual
        }
    }

    /// Whether 1.x took other people's voices away too. Any choice made here forgets it.
    #[must_use]
    pub fn wanted_isolation(&self) -> bool {
        self.noise() == Noise::Network
            && self.0.get(NOISE[2]).and_then(Value::as_bool) == Some(true)
    }

    pub fn set_noise(&mut self, noise: Noise) {
        let wanted = [noise != Noise::Kept, noise == Noise::Network, false];
        for (field, on) in NOISE.into_iter().zip(wanted) {
            self.0.insert(field.into(), json!(on));
        }
    }

    #[must_use]
    pub fn level(&self, level: Level) -> f64 {
        let (field, most, usual) = level.field();
        let kept = self.0.get(field).and_then(Value::as_f64);
        kept.map_or(usual, |kept| kept.clamp(0.0, most))
    }

    pub fn set_level(&mut self, level: Level, value: f64) {
        let (field, most, _) = level.field();
        if value.is_finite() {
            let value = value.clamp(0.0, most);
            self.0.insert(field.into(), json!(value));
        }
    }

    /// The name of the camera's size, and width, height and pictures in a second.
    #[must_use]
    pub fn size(&self) -> (&'static str, (u32, u32, u32)) {
        let kept = self.0.get(SIZE).and_then(Value::as_str);
        let known = SIZES.into_iter().find(|(name, _)| Some(*name) == kept);
        known.unwrap_or(SIZES[USUAL])
    }

    pub fn set_size(&mut self, name: &str) {
        if SIZES.iter().any(|(known, _)| *known == name) {
            self.0.insert(SIZE.into(), json!(name));
        }
    }

    /// The name of a shared screen's size, with its width and height.
    #[must_use]
    pub fn share_size(&self) -> (&'static str, (u32, u32)) {
        let text = |field| self.0.get(field).and_then(Value::as_str);
        let preset = (text(PRESET) == Some("saver")).then_some("720p");
        let known = SHARES
            .into_iter()
            .find(|(name, _)| Some(*name) == text(SHARE).or(preset));
        known.unwrap_or(SHARES[USUAL])
    }

    pub fn set_share_size(&mut self, name: &str) {
        if SHARES.iter().any(|(known, _)| *known == name) {
            self.0.insert(SHARE.into(), json!(name));
        }
    }

    #[must_use]
    pub fn share_rate(&self) -> u32 {
        let kept = self.0.get(RATE).and_then(Value::as_u64);
        let known = RATES
            .into_iter()
            .find(|rate| Some(u64::from(*rate)) == kept);
        known.unwrap_or(RATES[0])
    }

    pub fn set_share_rate(&mut self, rate: u32) {
        if RATES.contains(&rate) {
            self.0.insert(RATE.into(), json!(rate));
        }
    }

    /// What a browser takes for a shared screen.
    #[must_use]
    pub fn share(&self) -> Value {
        let (_, (width, height)) = self.share_size();
        json!({
            "video": {
                "width": { "max": width },
                "height": { "max": height },
                "frameRate": { "max": self.share_rate() },
            },
            "audio": self.is(Switch::ShareSound),
        })
    }

    /// What can't be read is a blur: whoever chose something didn't choose their room.
    #[must_use]
    pub fn background(&self) -> Background {
        let text = |field: &str| self.0.get(field).and_then(Value::as_str);
        match text(EFFECT) {
            None | Some("none") => Background::Room,
            Some("image") => Background::Picture(text(PICTURE).unwrap_or(BACKGROUNDS[0].0).into()),
            Some(_) => Background::Blur {
                strong: text(BLUR) != Some("light"),
            },
        }
    }

    pub fn set_background(&mut self, background: &Background) {
        let effect = match background {
            Background::Room => "none",
            Background::Blur { strong } => {
                let blur = if *strong { "strong" } else { "light" };
                self.0.insert(BLUR.into(), json!(blur));
                "blur"
            }
            Background::Picture(id) => {
                self.0.insert(PICTURE.into(), json!(id));
                "image"
            }
        };
        self.0.insert(EFFECT.into(), json!(effect));
    }

    /// What a browser takes as `audio`. A device that isn't connected now gives way to
    /// the system's own.
    #[must_use]
    pub fn microphone(&self) -> Value {
        let mut wanted = json!({
            "echoCancellation": self.is(Switch::NoEcho),
            "noiseSuppression": self.noise() != Noise::Kept,
            "autoGainControl": self.is(Switch::EvenLevel),
        });
        if let Some(id) = self.device(Kind::Microphone) {
            wanted["deviceId"] = json!({ "ideal": id });
        }
        wanted
    }

    /// The same as `video`.
    #[must_use]
    pub fn camera(&self) -> Value {
        let (_, (width, height, rate)) = self.size();
        let mut wanted = json!({
            "width": { "ideal": width },
            "height": { "ideal": height },
            "frameRate": { "ideal": rate },
        });
        if let Some(id) = self.device(Kind::Camera) {
            wanted["deviceId"] = json!({ "ideal": id });
        }
        wanted
    }

    /// `None` sends the microphone as the browser gives it.
    #[must_use]
    pub fn filter(&self) -> Option<Filter> {
        let gain = self.level(Level::Own);
        let gate = self.level(Level::Gate);
        let network = self.noise() == Noise::Network;
        let changes = network || (gain - 1.0).abs() > 0.001 || gate > 0.0;
        changes.then(|| Filter {
            gain,
            open: if gate > 0.0 { height(gate) } else { 0.0 },
            network,
        })
    }
}

/// The height of the wave that opens a gate which stands at `gate`.
fn height(gate: f64) -> f64 {
    10_f64.powf((GATE.0 + gate * GATE.1) / 20.0)
}

/// Where a wave of this height stands between silence and the loudest sound, from 0 to 1.
#[must_use]
pub fn loudness(height: f64) -> f64 {
    if height <= 0.0 {
        return 0.0;
    }
    (1.0 - 20.0 * height.log10() / GATE.0).clamp(0.0, 1.0)
}

/// How a microphone has to change after the settings did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Nothing,
    /// The filter that is there does something else.
    Filter(Filter),
    /// It has to be opened again.
    Open,
}

#[must_use]
pub fn change(before: &Devices, after: &Devices) -> Change {
    if before.microphone() != after.microphone() {
        return Change::Open;
    }
    match (before.filter(), after.filter()) {
        (old, new) if old == new => Change::Nothing,
        (Some(old), Some(new)) if old.network == new.network => Change::Filter(new),
        // Whoever only took it back to the middle keeps it until the next time.
        (Some(old), None) if !old.network => Change::Filter(Filter {
            gain: 1.0,
            open: 0.0,
            network: false,
        }),
        _ => Change::Open,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_made_in_1x_holds_and_the_rest_is_kept() {
        let kept = r#"{"inputDeviceId":"usb","outputDeviceId":null,"inputVolume":1.5,
            "pushToTalk":true,"videoResolution":"1080p","streamQuality":"saver"}"#;
        let mut devices = Devices::read(Some(kept));
        assert_eq!(devices.device(Kind::Microphone), Some("usb"));
        assert_eq!(devices.device(Kind::Speaker), None);
        assert!(devices.is(Switch::PushToTalk) && devices.is(Switch::NoEcho));
        assert_eq!(devices.size(), ("1080p", (1920, 1080, 30)));
        devices.switch(Switch::JoinMuted, true);
        devices.choose(Kind::Microphone, Some(""));
        let again = Devices::read(Some(&devices.text()));
        assert_eq!(again, devices);
        assert!(again.is(Switch::JoinMuted));
        assert_eq!(again.device(Kind::Microphone), None);
        assert!(again.text().contains(r#""streamQuality":"saver""#));
    }

    #[test]
    fn what_is_damaged_is_as_if_it_had_never_been_changed() {
        for kept in [None, Some("not json"), Some("[1]")] {
            assert_eq!(Devices::read(kept), Devices::default());
        }
        let kept = r#"{"inputVolume":9,"outputVolume":"loud","noiseGateThreshold":-1,
            "videoResolution":"8k","joinMuted":"yes","cameraDeviceId":""}"#;
        let mut devices = Devices::read(Some(kept));
        assert_eq!(devices.level(Level::Own), 2.0);
        assert_eq!(devices.level(Level::Others), 1.0);
        assert_eq!(devices.level(Level::Gate), 0.0);
        assert_eq!(devices.size().0, "720p");
        assert!(!devices.is(Switch::JoinMuted));
        assert_eq!(devices.device(Kind::Camera), None);
        devices.set_level(Level::Own, f64::NAN);
        devices.set_size("9000p");
        assert_eq!(devices, Devices::read(Some(kept)));
    }

    #[test]
    fn a_device_that_is_gone_is_no_reason_to_be_silent() {
        let mut devices = Devices::default();
        assert_eq!(devices.microphone().get("deviceId"), None);
        devices.choose(Kind::Microphone, Some("usb"));
        devices.choose(Kind::Camera, Some("top"));
        assert_eq!(devices.microphone()["deviceId"], json!({ "ideal": "usb" }));
        assert_eq!(devices.camera()["deviceId"], json!({ "ideal": "top" }));
    }

    #[test]
    fn a_shared_screen_is_as_large_and_quick_as_was_chosen() {
        let mut devices = Devices::default();
        assert_eq!(devices.share_size(), ("1080p", (1920, 1080)));
        assert_eq!(devices.share_rate(), 15);
        devices.set_share_size("2160p");
        devices.set_share_rate(60);
        devices.set_share_rate(24);
        devices.switch(Switch::ShareSound, false);
        let wanted = devices.share();
        assert_eq!(wanted["video"]["height"], json!({ "max": 2160 }));
        assert_eq!(wanted["video"]["frameRate"], json!({ "max": 60 }));
        assert_eq!(wanted["audio"], json!(false));
        // From before there were two choices, unless both were made since.
        let old = Devices::read(Some(r#"{"streamQuality":"saver"}"#));
        assert_eq!((old.share_size().0, old.share_rate()), ("720p", 15));
        let new = r#"{"streamQuality":"saver","streamResolution":"1440p","streamFrameRate":30}"#;
        let new = Devices::read(Some(new));
        assert_eq!((new.share_size().0, new.share_rate()), ("1440p", 30));
    }

    #[test]
    fn a_background_of_1x_still_covers_the_room() {
        let of = |kept: &str| Devices::read(Some(kept)).background();
        let strong = Background::Blur { strong: true };
        assert_eq!(of("{}"), Background::Room);
        assert_eq!(of(r#"{"backgroundEffect":"none"}"#), Background::Room);
        assert_eq!(of(r#"{"backgroundEffect":"blur"}"#), strong);
        let light = r#"{"backgroundEffect":"blur","backgroundBlur":"light"}"#;
        assert_eq!(of(light), Background::Blur { strong: false });
        let sand = r#"{"backgroundEffect":"image","backgroundImage":"sand"}"#;
        assert_eq!(of(sand), Background::Picture("sand".into()));
        assert_eq!(
            of(r#"{"backgroundEffect":"image"}"#),
            Background::Picture("dusk".into())
        );
        // Something newer, and whoever agreed to show their room while there was no other
        // way: neither shows it.
        assert_eq!(of(r#"{"backgroundEffect":"film"}"#), strong);
        let agreed = r#"{"backgroundEffect":"blur","backgroundShown":true}"#;
        assert_eq!(of(agreed), strong);
        for background in [
            Background::Room,
            Background::Blur { strong: false },
            strong,
            Background::Picture(OWN.into()),
        ] {
            let mut devices = Devices::default();
            devices.set_background(&background);
            let again = Devices::read(Some(&devices.text()));
            assert_eq!(again.background(), background);
        }
    }

    #[test]
    fn there_is_a_filter_only_for_whoever_asked_for_one() {
        let mut devices = Devices::default();
        assert_eq!(devices.filter(), None);
        devices.set_level(Level::Own, 0.5);
        assert_eq!(devices.filter().map(|one| one.open), Some(0.0));
        devices.set_level(Level::Own, 1.0);
        devices.set_level(Level::Gate, 1.0);
        let open = devices.filter().map_or(0.0, |one| one.open);
        // 30 decibels below the loudest.
        assert!((open - 0.0316).abs() < 0.001, "{open}");
        assert!((loudness(open) - 0.6).abs() < 0.001);
        assert_eq!((loudness(0.0), loudness(1.0)), (0.0, 1.0));
    }

    #[test]
    fn the_network_is_what_1x_called_enhanced() {
        let of = |kept: &str| Devices::read(Some(kept)).noise();
        assert_eq!(of("{}"), Noise::Usual);
        assert_eq!(of(r#"{"enhancedNoiseSuppression":true}"#), Noise::Network);
        assert_eq!(of(r#"{"voiceIsolation":true}"#), Noise::Network);
        // They hear that this is less, until they choose anything here.
        let mut isolated = Devices::read(Some(r#"{"voiceIsolation":true}"#));
        assert!(isolated.wanted_isolation());
        isolated.set_noise(Noise::Network);
        assert!(!isolated.wanted_isolation());
        let off = r#"{"noiseSuppression":false,"voiceIsolation":true}"#;
        assert!(!Devices::read(Some(off)).wanted_isolation());
        let none = r#"{"noiseSuppression":false,"enhancedNoiseSuppression":true}"#;
        assert_eq!(of(none), Noise::Kept);
        for noise in [Noise::Kept, Noise::Usual, Noise::Network] {
            let mut devices = Devices::default();
            devices.set_noise(noise);
            assert_eq!(devices.noise(), noise);
            let network = devices.filter().is_some_and(|filter| filter.network);
            assert_eq!(network, noise == Noise::Network);
            // Without the network it falls back to the browser, and not to nothing.
            let own = json!(noise != Noise::Kept);
            assert_eq!(devices.microphone()["noiseSuppression"], own);
        }
        // It needs another way through the page, so the microphone is opened again.
        let (mut usual, mut network) = (Devices::default(), Devices::default());
        network.set_noise(Noise::Network);
        assert_eq!(change(&usual, &network), Change::Open);
        assert_eq!(change(&network, &usual), Change::Open);
        let mut loud = network.clone();
        loud.set_level(Level::Own, 1.5);
        assert!(matches!(change(&network, &loud), Change::Filter(one) if one.network));
        usual.set_level(Level::Own, 1.5);
        assert_eq!(change(&loud, &usual), Change::Open);
    }

    #[test]
    fn a_microphone_is_opened_again_only_if_it_has_to_be() {
        let plain = Devices::default();
        let mut loud = plain.clone();
        loud.set_level(Level::Own, 1.5);
        assert_eq!(change(&plain, &loud), Change::Open);
        let mut louder = loud.clone();
        louder.set_level(Level::Own, 2.0);
        assert!(matches!(change(&loud, &louder), Change::Filter(one) if one.gain == 2.0));
        assert!(matches!(change(&loud, &plain), Change::Filter(one) if one.gain == 1.0));
        let mut other = plain.clone();
        other.choose(Kind::Camera, Some("top"));
        assert_eq!(change(&plain, &other), Change::Nothing);
        other.switch(Switch::NoEcho, false);
        assert_eq!(change(&plain, &other), Change::Open);
    }
}
