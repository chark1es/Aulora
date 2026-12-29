//! How someone sounds and looks in calls, with the names, limits and defaults of 1.x. Every
//! change counts at once, also in the present call.
use super::page::CallsView;
use aulora_from_1x::Past;
use aulora_media::{
    settings::{BackgroundEffect, BlurStrength, CameraResolution, Settings, Suppression},
    video::covers::{COVERS, OWN},
};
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
        "Turn your camera on when you join a call. Otherwise nobody sees you before you turn it on.",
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

/// What others see behind someone.
#[derive(Clone, Copy, PartialEq)]
enum Behind {
    Room,
    Blur(BlurStrength),
    /// By its place in [`COVERS`].
    Cover(usize),
    Own,
}

const BEHIND: [(&str, &str, Behind); 7] = [
    ("room", "My room, as it is", Behind::Room),
    (
        "light",
        "My room, a little blurred",
        Behind::Blur(BlurStrength::Light),
    ),
    (
        "strong",
        "My room, blurred",
        Behind::Blur(BlurStrength::Strong),
    ),
    (COVERS[0].id, COVERS[0].name, Behind::Cover(0)),
    (COVERS[1].id, COVERS[1].name, Behind::Cover(1)),
    (COVERS[2].id, COVERS[2].name, Behind::Cover(2)),
    (COVERS[3].id, COVERS[3].name, Behind::Cover(3)),
];

impl Behind {
    /// `has_own` says whether the person's own picture is there.
    fn of(settings: &Settings, has_own: bool) -> Self {
        let blur = Self::Blur(settings.background_blur);
        match settings.background_effect {
            BackgroundEffect::None => Self::Room,
            BackgroundEffect::Blur => blur,
            BackgroundEffect::Image if settings.background_image == OWN && has_own => Self::Own,
            BackgroundEffect::Image => COVERS
                .iter()
                .position(|cover| cover.id == settings.background_image)
                // The engine blurs the room if it doesn't have the picture.
                .map_or(blur, Self::Cover),
        }
    }

    fn choose(self, settings: &mut Settings) {
        // That the room may be seen was about what was chosen before.
        settings.background_shown = false;
        settings.background_effect = match self {
            Self::Room => BackgroundEffect::None,
            Self::Blur(strength) => {
                settings.background_blur = strength;
                BackgroundEffect::Blur
            }
            Self::Cover(at) => {
                settings.background_image = COVERS[at].id.into();
                BackgroundEffect::Image
            }
            Self::Own => {
                settings.background_image = OWN.into();
                BackgroundEffect::Image
            }
        };
    }
}

impl CallsView {
    fn tune(&self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        self.calling
            .update(cx, |calling, cx| calling.set(change, cx));
    }

    /// Everything but the devices themselves. `behind` leaves out the background where it
    /// stands somewhere else on the page.
    pub(super) fn tuning(&self, behind: bool, cx: &Context<Self>) -> Vec<AnyElement> {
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
        if behind {
            all.extend(self.backgrounds(cx));
        }
        all.extend(JOINING.map(|switch| {
            let on = *(switch.3)(&mut now);
            self.switch(switch, on, cx)
        }));
        all
    }

    /// What others see behind this person.
    pub(super) fn backgrounds(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut all = vec![];
        let calling = self.calling.read(cx);
        let now = calling.settings(cx);
        let (has_own, problem) = (calling.has_cover(), calling.cover_problem());
        let behind = Behind::of(now, has_own);
        let lacks =
            now.background_effect == BackgroundEffect::Image && matches!(behind, Behind::Blur(_));
        let own = has_own.then_some(("own", "My own picture", Behind::Own));
        let choices = BEHIND.into_iter().chain(own).map(|(key, words, choice)| {
            let id = format!("tuning.behind.{key}");
            self.toggle(&id, words, choice == behind, cx, move |this, _, cx| {
                this.tune(|all| choice.choose(all), cx);
            })
        });
        all.push(self.pick("behind", "Background", choices, cx));
        let allows = now.background_shown && now.background_effect != BackgroundEffect::None;
        let note = if allows {
            "You turned your camera on without it, so others can see your room. Choose a background again to change that."
        } else if lacks {
            "That picture isn’t on this computer any more, so your room is blurred."
        } else {
            "It is made on this computer. Nobody else gets your picture without it, and if it stops working, your \
             camera goes off."
        };
        let id = self.id("tuning.behind.note");
        all.push(kit::note(self.host.colors(cx), id, note).into_any_element());
        // 1.x hands over a blur for both, so nobody knows whether there was one.
        let past = self.people.read(cx).past();
        if !has_own && past.is_some_and(Past::was_blurred) {
            let note = "If you had a picture of your own in the earlier app, it stayed there. Choose it once more.";
            let id = self.id("tuning.behind.past");
            all.push(kit::note(self.host.colors(cx), id, note).into_any_element());
        }
        let add = "Use a picture of mine…";
        let add = self.act(
            "tuning.behind.add",
            add,
            kit::Kind::Other,
            cx,
            |this, _, cx| {
                this.choose_cover(cx);
            },
        );
        let forget = has_own.then(|| {
            let words = "Forget my picture";
            self.act(
                "tuning.behind.forget",
                words,
                kit::Kind::Other,
                cx,
                |this, _, cx| {
                    this.calling
                        .update(cx, |calling, cx| calling.forget_cover(cx));
                },
            )
        });
        let own = div().flex().flex_wrap().gap_2().child(add).children(forget);
        all.push(own.into_any_element());
        if let Some(why) = problem {
            let id = self.id("tuning.behind.problem");
            all.push(kit::status(self.host.colors(cx), id, why, true).into_any_element());
        }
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
        choices: impl IntoIterator<Item = E>,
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
