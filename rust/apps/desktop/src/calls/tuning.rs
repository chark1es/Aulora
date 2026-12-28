//! How someone sounds and looks in calls, with the names, limits and defaults of 1.x. Every
//! change counts at once, also in the present call.
use super::page::CallsView;
use aulora_media::settings::{CameraResolution, Settings, Suppression};
use aulora_ui_gpui::kit;
use gpui::{AnyElement, Context, Div, div, prelude::*};

/// A switch: its key, its name, what it does, and where it is in the settings.
type Switch = (
    &'static str,
    &'static str,
    &'static str,
    fn(&mut Settings) -> &mut bool,
);

const SOUND: [Switch; 3] = [
    (
        "echo",
        "Echo cancellation",
        "Removes echo from speakers near your microphone.",
        |all| &mut all.echo_cancellation,
    ),
    (
        "gain",
        "Automatic gain control",
        "Keeps your level steady as you move around.",
        |all| &mut all.auto_gain_control,
    ),
    (
        "talk",
        "Push to talk",
        "You’re only heard while you hold Space.",
        |all| &mut all.push_to_talk,
    ),
];
const JOINING: [Switch; 3] = [
    (
        "mirror",
        "Mirror my camera",
        "Only you see yourself like that.",
        |all| &mut all.mirror_camera,
    ),
    (
        "join_muted",
        "Join muted",
        "Start every call with your microphone off.",
        |all| &mut all.join_muted,
    ),
    (
        "join_camera",
        "Join with camera on",
        "Turn your camera on when you join a video call.",
        |all| &mut all.join_with_camera,
    ),
];

/// A level: its key, its name, the most, one step, and where it is in the settings.
type Level = (
    &'static str,
    &'static str,
    f32,
    f32,
    fn(&mut Settings) -> &mut f32,
);

const LEVELS: [Level; 3] = [
    ("input", "Input volume", 2., 0.1, |all| {
        &mut all.input_volume
    }),
    ("output", "Output volume", 2., 0.1, |all| {
        &mut all.output_volume
    }),
    ("gate", "Noise gate", 0.5, 0.02, |all| {
        &mut all.noise_gate_threshold
    }),
];

const NOISE: [(&str, &str, Suppression); 3] = [
    ("off", "Off", Suppression::Off),
    ("standard", "Standard", Suppression::Standard),
    ("enhanced", "Enhanced", Suppression::Enhanced),
];
const QUALITY: [(&str, &str, CameraResolution); 3] = [
    ("360", "360p", CameraResolution::P360),
    ("720", "720p", CameraResolution::P720),
    ("1080", "1080p", CameraResolution::P1080),
];

impl CallsView {
    fn tune(&self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        self.calling
            .update(cx, |calling, cx| calling.set(change, cx));
    }

    /// Everything but the devices themselves.
    pub(super) fn tuning(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        // The switches only borrow it to read.
        let mut now = self.calling.read(cx).settings(cx).clone();
        let noise = match now.suppression() {
            // 1.x's own model, which isn't here. The engine uses this instead.
            Suppression::Isolation => Suppression::Enhanced,
            level => level,
        };
        let quality = now.video_resolution;
        let mut all = vec![self.heading("sound", "Sound", cx)];
        let choices = NOISE.map(|(key, words, level)| {
            let id = format!("tuning.noise.{key}");
            self.toggle(&id, words, level == noise, cx, move |this, _, cx| {
                this.tune(|all| all.set_suppression(level), cx);
            })
        });
        all.push(self.pick("noise", "Noise suppression", choices, cx));
        all.extend(LEVELS.map(|level| {
            let value = *(level.4)(&mut now);
            self.stepper(level, value, cx)
        }));
        let note = "The gate silences your microphone below this level. At zero it stays open.";
        let id = self.id("tuning.gate.note");
        all.push(kit::note(self.host.colors(cx), id, note).into_any_element());
        all.extend(SOUND.map(|switch| {
            let on = *(switch.3)(&mut now);
            self.switch(switch, on, cx)
        }));
        all.push(self.heading("video", "Camera and joining", cx));
        let choices = QUALITY.map(|(key, words, size)| {
            let id = format!("tuning.quality.{key}");
            self.toggle(&id, words, size == quality, cx, move |this, _, cx| {
                this.tune(|all| all.video_resolution = size, cx);
            })
        });
        all.push(self.pick("quality", "Camera quality", choices, cx));
        all.extend(JOINING.map(|switch| {
            let on = *(switch.3)(&mut now);
            self.switch(switch, on, cx)
        }));
        all
    }

    fn heading(&self, key: &str, words: &'static str, _: &Context<Self>) -> AnyElement {
        kit::section(self.id(&format!("tuning.{key}")), words).into_any_element()
    }

    /// One of a few.
    fn pick<E: IntoElement>(
        &self,
        key: &str,
        name: &'static str,
        choices: [E; 3],
        cx: &Context<Self>,
    ) -> AnyElement {
        self.group(&format!("tuning.{key}.group"), name)
            .w_full()
            .child(kit::muted(self.host.colors(cx), name))
            .child(div().flex().flex_wrap().gap_2().children(choices))
            .into_any_element()
    }

    fn switch(&self, switch: Switch, on: bool, cx: &Context<Self>) -> AnyElement {
        let (key, name, about, place) = switch;
        let id = format!("tuning.{key}");
        let button = self.toggle(&id, name, on, cx, move |this, _, cx| {
            this.tune(|all| *place(all) = !on, cx);
        });
        let about = kit::note(self.host.colors(cx), self.id(&format!("{id}.about")), about);
        let column: Div = div().flex().flex_col().items_start().w_full().gap_1();
        column.child(button).child(about).into_any_element()
    }

    fn stepper(&self, level: Level, value: f32, cx: &Context<Self>) -> AnyElement {
        let (key, name, most, step, place) = level;
        let percent = (value * 100.).round();
        let button = |way: &str, words: &'static str, by: f32| {
            let id = format!("tuning.{key}.{way}");
            self.act(&id, words, kit::Kind::Other, cx, move |this, _, cx| {
                this.tune(
                    |all| {
                        let value = place(all);
                        // To the hundredth, so that zero is zero again.
                        *value = ((*value + by) * 100.).round() / 100.;
                        *value = value.clamp(0., most);
                    },
                    cx,
                );
            })
            .aria_label(format!("{words}: {name}, now {percent} percent"))
        };
        self.group(&format!("tuning.{key}.group"), name)
            .flex()
            .items_center()
            .w_full()
            .gap_2()
            .child(div().flex_1().min_w_0().truncate().child(name))
            .child(kit::muted(self.host.colors(cx), format!("{percent}%")).w_auto())
            .child(button("less", "Less", -step))
            .child(button("more", "More", step))
            .into_any_element()
    }
}
