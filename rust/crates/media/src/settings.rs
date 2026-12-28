//! Device and call preferences, with the names, defaults and limits of 1.x
//! (`aulora.voiceSettings.v1`), so a profile moved from 1.x keeps them.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

macro_rules! choice {
    ($(#[$meta:meta])* $name:ident { $($variant:ident = $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        pub enum $name { $(#[serde(rename = $text)] $variant),+ }
    };
}

choice!(CameraResolution { P360 = "360p", P720 = "720p", P1080 = "1080p" });
choice!(ShareResolution { P720 = "720p", P1080 = "1080p", P1440 = "1440p", P2160 = "2160p" });
choice!(ShareCodec { Auto = "auto", Av1 = "av1", Vp9 = "vp9", H264 = "h264" });
choice!(BackgroundEffect { None = "none", Blur = "blur", Image = "image" });
choice!(BlurStrength { Light = "light", Strong = "strong" });

/// How strongly the microphone is cleaned up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Suppression {
    Off,
    /// libwebrtc's spectral suppressor.
    Standard,
    /// RNNoise.
    Enhanced,
    /// 1.x's Hush model (V12). Disabled: see [`crate::audio::isolation`].
    Isolation,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// `None` is the system default, here and for the two below.
    pub input_device_id: Option<String>,
    pub output_device_id: Option<String>,
    pub camera_device_id: Option<String>,
    pub echo_cancellation: bool,
    pub noise_suppression: bool,
    pub enhanced_noise_suppression: bool,
    pub voice_isolation: bool,
    pub auto_gain_control: bool,
    /// 0 to 2, where 1 leaves the signal alone.
    pub input_volume: f32,
    pub output_volume: f32,
    pub mirror_camera: bool,
    pub video_resolution: CameraResolution,
    pub push_to_talk: bool,
    /// 0 to 1. Zero turns the gate off.
    pub noise_gate_threshold: f32,
    pub screen_codec: ShareCodec,
    pub stream_resolution: ShareResolution,
    pub stream_frame_rate: u32,
    pub stream_audio: bool,
    pub background_effect: BackgroundEffect,
    pub background_blur: BlurStrength,
    pub background_image: String,
    /// The person has been told that this version can't hide their background, and wants the
    /// camera on all the same. Without that it stays off. It means nothing once effects run.
    pub background_shown: bool,
    /// They have read that something can be put behind them, so nobody says it again.
    pub background_offered: bool,
    pub join_muted: bool,
    /// Their camera goes on when they join any call. Its name is another one than in 1.x, where
    /// it was on for everybody: a room is only seen once somebody has chosen that here.
    #[serde(rename = "cameraWhenJoining")]
    pub join_with_camera: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            input_device_id: None,
            output_device_id: None,
            camera_device_id: None,
            echo_cancellation: true,
            noise_suppression: true,
            enhanced_noise_suppression: false,
            voice_isolation: false,
            auto_gain_control: true,
            input_volume: 1.0,
            output_volume: 1.0,
            mirror_camera: true,
            video_resolution: CameraResolution::P720,
            push_to_talk: false,
            noise_gate_threshold: 0.08,
            screen_codec: ShareCodec::Auto,
            stream_resolution: ShareResolution::P1080,
            stream_frame_rate: 60,
            stream_audio: true,
            background_effect: BackgroundEffect::None,
            background_blur: BlurStrength::Strong,
            background_image: "dusk".into(),
            background_shown: false,
            background_offered: false,
            join_muted: false,
            join_with_camera: false,
        }
    }
}

struct Stored<'a>(&'a Map<String, Value>);

impl Stored<'_> {
    fn take<T: for<'de> Deserialize<'de>>(&self, key: &str, fallback: T) -> T {
        self.0
            .get(key)
            .and_then(|value| T::deserialize(value).ok())
            .unwrap_or(fallback)
    }

    fn device(&self, key: &str) -> Option<String> {
        self.take::<Option<String>>(key, None)
            .filter(|id| !id.is_empty())
    }

    /// One that this version doesn't know still hid the room, so it counts as a blur. Only
    /// without any effect may the camera go on without a question.
    fn effect(&self, key: &str) -> BackgroundEffect {
        match self.0.get(key) {
            None | Some(Value::Null) => BackgroundEffect::None,
            Some(value) => BackgroundEffect::deserialize(value).unwrap_or(BackgroundEffect::Blur),
        }
    }

    fn level(&self, key: &str, max: f32, fallback: f32) -> f32 {
        let value = self.take(key, fallback);
        if value.is_finite() {
            value.clamp(0.0, max)
        } else {
            fallback
        }
    }
}

impl Settings {
    /// For a file that is there and can't be read. It can have said that the person hides
    /// their room, so the camera asks first. One question too many is fine.
    #[must_use]
    pub fn unreadable() -> Self {
        Self {
            background_effect: BackgroundEffect::Blur,
            ..Self::default()
        }
    }

    /// What 1.9.2 leaves for this version in `migration/v1/choices.json`. Devices aren't in
    /// it, because their names meant something only there. Don't call it without that file.
    #[must_use]
    pub fn from_1x(choices: &str) -> Self {
        let file: Value = serde_json::from_str(choices).unwrap_or_default();
        let is_known = file["format"] == "aulora-choices-handoff" && file["version"] == 1;
        match file.get("voice").filter(|_| is_known) {
            // Nobody has changed anything about calls.
            Some(Value::Null) => Self::default(),
            Some(voice) => Self::from_1x_voice(&voice.to_string()),
            None => Self::unreadable(),
        }
    }

    /// Only the part `voice` of that file, for whoever has read the rest. Give it an empty text
    /// if the file is there and can't be read.
    #[must_use]
    pub fn from_1x_voice(voice: &str) -> Self {
        let Ok(Value::Object(map)) = serde_json::from_str(voice) else {
            return Self::unreadable();
        };
        let mut settings = Self {
            input_device_id: None,
            output_device_id: None,
            camera_device_id: None,
            // Only this version can have asked.
            background_shown: false,
            ..Self::from_json(voice)
        };
        // 1.9.2 always says it.
        if !map.contains_key("backgroundEffect") {
            settings.background_effect = BackgroundEffect::Blur;
        }
        settings
    }

    /// Reads stored settings. Anything missing or damaged takes its default, one
    /// field at a time, so one bad value never resets the rest.
    pub fn from_json(text: &str) -> Self {
        let Ok(Value::Object(map)) = serde_json::from_str(text) else {
            return Self::unreadable();
        };
        let stored = Stored(&map);
        let base = Self::default();
        // Before resolution and frame rate were separate there was one preset.
        let (resolution, rate) = match map.get("streamQuality").and_then(Value::as_str) {
            Some("balanced") => (ShareResolution::P1080, 15),
            Some("saver") => (ShareResolution::P720, 15),
            _ => (base.stream_resolution, base.stream_frame_rate),
        };
        let image: String = stored.take("backgroundImage", base.background_image.clone());
        Self {
            input_device_id: stored.device("inputDeviceId"),
            output_device_id: stored.device("outputDeviceId"),
            camera_device_id: stored.device("cameraDeviceId"),
            echo_cancellation: stored.take("echoCancellation", base.echo_cancellation),
            noise_suppression: stored.take("noiseSuppression", base.noise_suppression),
            enhanced_noise_suppression: stored.take("enhancedNoiseSuppression", false),
            voice_isolation: stored.take("voiceIsolation", false),
            auto_gain_control: stored.take("autoGainControl", base.auto_gain_control),
            input_volume: stored.level("inputVolume", 2.0, base.input_volume),
            output_volume: stored.level("outputVolume", 2.0, base.output_volume),
            mirror_camera: stored.take("mirrorCamera", base.mirror_camera),
            video_resolution: stored.take("videoResolution", base.video_resolution),
            push_to_talk: stored.take("pushToTalk", base.push_to_talk),
            noise_gate_threshold: stored.level(
                "noiseGateThreshold",
                1.0,
                base.noise_gate_threshold,
            ),
            screen_codec: stored.take("screenCodec", base.screen_codec),
            stream_resolution: stored.take("streamResolution", resolution),
            stream_frame_rate: Some(stored.take("streamFrameRate", rate))
                .filter(|rate| [15, 30, 60].contains(rate))
                .unwrap_or(rate),
            stream_audio: stored.take("streamAudio", base.stream_audio),
            background_effect: stored.effect("backgroundEffect"),
            background_blur: stored.take("backgroundBlur", base.background_blur),
            background_image: if backdrop_id(&image) {
                image
            } else {
                base.background_image
            },
            background_shown: stored.take("backgroundShown", false),
            background_offered: stored.take("backgroundOffered", false),
            join_muted: stored.take("joinMuted", base.join_muted),
            join_with_camera: stored.take("cameraWhenJoining", base.join_with_camera),
        }
    }

    /// The level that was asked for. The more specific flag wins.
    pub fn suppression(&self) -> Suppression {
        match self {
            Self {
                noise_suppression: false,
                ..
            } => Suppression::Off,
            Self {
                voice_isolation: true,
                ..
            } => Suppression::Isolation,
            Self {
                enhanced_noise_suppression: true,
                ..
            } => Suppression::Enhanced,
            _ => Suppression::Standard,
        }
    }

    /// Sets the three flags together, so they never contradict each other.
    pub fn set_suppression(&mut self, level: Suppression) {
        self.noise_suppression = level != Suppression::Off;
        self.enhanced_noise_suppression = level == Suppression::Enhanced;
        self.voice_isolation = level == Suppression::Isolation;
    }
}

fn backdrop_id(id: &str) -> bool {
    id.len() <= 32
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_profile_reads_back_unchanged() {
        let mut settings = Settings {
            input_device_id: Some("usb-mic".into()),
            stream_frame_rate: 30,
            join_with_camera: true,
            ..Settings::default()
        };
        settings.set_suppression(Suppression::Enhanced);
        let text = serde_json::to_string(&settings).unwrap();
        assert!(text.contains(r#""videoResolution":"720p""#), "{text}");
        assert_eq!(Settings::from_json(&text), settings);
    }

    #[test]
    fn one_damaged_value_does_not_reset_the_others() {
        let settings = Settings::from_json(
            r#"{"inputVolume":9,"outputVolume":"loud","noiseGateThreshold":-1,
                "videoResolution":"8k","streamFrameRate":24,"joinMuted":true,
                "inputDeviceId":"","backgroundImage":"../secret"}"#,
        );
        assert_eq!(settings.input_volume, 2.0);
        assert_eq!(settings.output_volume, 1.0);
        assert_eq!(settings.noise_gate_threshold, 0.0);
        assert_eq!(settings.video_resolution, CameraResolution::P720);
        assert_eq!(settings.stream_frame_rate, 60);
        assert_eq!(settings.input_device_id, None);
        assert_eq!(settings.background_image, "dusk");
        assert!(settings.join_muted);
        assert_eq!(Settings::from_json("not json"), Settings::unreadable());
    }

    #[test]
    fn the_old_single_quality_preset_still_applies() {
        let saver = Settings::from_json(r#"{"streamQuality":"saver"}"#);
        assert_eq!(saver.stream_resolution, ShareResolution::P720);
        assert_eq!(saver.stream_frame_rate, 15);
        let chosen = Settings::from_json(r#"{"streamQuality":"saver","streamResolution":"1440p"}"#);
        assert_eq!(chosen.stream_resolution, ShareResolution::P1440);
    }

    #[test]
    fn the_most_specific_suppression_flag_wins() {
        let mut settings = Settings::default();
        assert_eq!(settings.suppression(), Suppression::Standard);
        for level in [
            Suppression::Off,
            Suppression::Standard,
            Suppression::Enhanced,
            Suppression::Isolation,
        ] {
            settings.set_suppression(level);
            assert_eq!(settings.suppression(), level);
        }
    }

    #[test]
    fn an_unknown_effect_still_hides_the_room() {
        let effect = |stored: &str| {
            let text = format!(r#"{{"backgroundEffect": {stored}}}"#);
            Settings::from_json(&text).background_effect
        };
        for (stored, expected) in [
            ("null", BackgroundEffect::None),
            (r#""none""#, BackgroundEffect::None),
            (r#""image""#, BackgroundEffect::Image),
            (r#""aurora-3d""#, BackgroundEffect::Blur),
            ("7", BackgroundEffect::Blur),
        ] {
            assert_eq!(effect(stored), expected, "{stored}");
        }
        assert_eq!(
            Settings::from_json("{}").background_effect,
            BackgroundEffect::None
        );
    }

    #[test]
    fn what_1x_left_counts_and_what_nobody_chose_is_as_usual() {
        let file = r#"{"format": "aulora-choices-handoff", "version": 1, "theme": null,
            "voice": {"noiseSuppression": true, "enhancedNoiseSuppression": true,
            "autoGainControl": false, "inputVolume": 1.4, "echoCancellation": null,
            "inputDeviceId": "web", "backgroundEffect": "blur", "backgroundShown": true,
            "joinMuted": true, "joinWithCamera": true}, "sounds": null}"#;
        let settings = Settings::from_1x(file);
        assert_eq!(settings.suppression(), Suppression::Enhanced);
        assert!(!settings.auto_gain_control && settings.join_muted);
        assert!((settings.input_volume - 1.4).abs() < 1e-6);
        let usual = Settings::default();
        assert_eq!(settings.echo_cancellation, usual.echo_cancellation);
        assert!(!settings.join_with_camera, "nobody has chosen that here");
        assert_eq!(settings.input_device_id, None);
        // They hid their room, and nobody has asked them yet.
        assert_eq!(settings.background_effect, BackgroundEffect::Blur);
        assert!(!settings.background_shown);
    }

    #[test]
    fn a_file_that_cannot_be_read_may_have_hidden_the_room() {
        let known =
            |rest: &str| format!(r#"{{"format": "aulora-choices-handoff", "version": 1{rest}}}"#);
        let effect = |file: &str| Settings::from_1x(file).background_effect;
        for file in [
            String::new(),
            "{".into(),
            "{}".into(),
            r#"{"format": "aulora-choices-handoff", "version": 2, "voice": null}"#.into(),
            known(""),
            known(r#", "voice": "loud""#),
            known(r#", "voice": {"joinMuted": true}"#),
            known(r#", "voice": {"backgroundEffect": ["blur"]}"#),
        ] {
            assert_eq!(effect(&file), BackgroundEffect::Blur, "{file}");
        }
        for voice in ["", "null", r#"{"joinMuted": true}"#] {
            let settings = Settings::from_1x_voice(voice);
            assert_eq!(
                settings.background_effect,
                BackgroundEffect::Blur,
                "{voice}"
            );
        }
        // These say clearly that nothing was hidden.
        for file in [
            known(r#", "voice": null"#),
            known(r#", "voice": {"backgroundEffect": "none"}"#),
        ] {
            assert_eq!(effect(&file), BackgroundEffect::None, "{file}");
        }
    }
}
