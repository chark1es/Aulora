//! Choosing what to share. On Wayland the system asks by itself, and only after this has asked
//! about the sound.
use super::{page::CallsView, pictures};
use aulora_calls::words;
use aulora_media::{
    engine::Command,
    settings::ShareResolution,
    share::{Permission, ShareError, SourceId, SourceKind, SystemAudio},
};
use aulora_ui_gpui::kit::{self, Kind};
use gpui::{
    AnyElement, App, Context, ObjectFit, RenderImage, SharedString, Task, div, img, prelude::*,
};
use std::sync::Arc;

/// What matters more, in words, and what that means for the picture. Whoever brought other
/// values from 1.x keeps them until they choose.
const QUALITIES: [(&str, &str, ShareResolution, u32); 2] = [
    ("text", "Sharp text", ShareResolution::P1440, 15),
    ("film", "Smooth motion", ShareResolution::P1080, 60),
];

struct Choice {
    id: SourceId,
    kind: SourceKind,
    name: SharedString,
    preview: Option<Arc<RenderImage>>,
}

enum Found {
    Looking,
    Choices(Vec<Choice>),
    /// The system shows its own list. It knows nothing of our sound and quality, so those are
    /// chosen here first.
    System,
    /// Why there is nothing to choose, and whether the system's settings help.
    Nothing(&'static str, bool),
}

/// Open while someone chooses.
pub struct Picker {
    found: Found,
    sound: SystemAudio,
    _looks: Task<()>,
}

impl Picker {
    /// The windows keep previews until they are told.
    pub fn close(self, cx: &mut App) {
        if let Found::Choices(choices) = self.found {
            pictures::forget(choices.into_iter().filter_map(|one| one.preview), cx);
        }
    }
}

impl CallsView {
    pub(super) fn open_picker(&mut self, cx: &mut Context<Self>) {
        self.close_panel(cx);
        let Some(screens) = self.calling.read(cx).screens.clone() else {
            return;
        };
        let sound = screens.system_audio();
        // All of it can take a while, and the system can ask something meanwhile.
        let looks = cx.background_executor().spawn(async move {
            match screens.permission(true) {
                Permission::Denied { can_open_settings } => {
                    Err((ShareError::Denied, can_open_settings))
                }
                Permission::Granted | Permission::AskedEachTime => {
                    screens.sources().map_err(|error| (error, false))
                }
            }
        });
        self.picker = Some(Picker {
            found: Found::Looking,
            sound,
            _looks: cx.spawn(async move |this, cx| {
                let found = looks.await;
                let _ = this.update(cx, |this, cx| {
                    let found = match found {
                        Err((error, settings)) => Found::Nothing(words::share(&error), settings),
                        Ok(all) if all.is_empty() => {
                            Found::Nothing("There is nothing to share here.", false)
                        }
                        Ok(all) if all.len() == 1 && all[0].id == SourceId::SystemPicker => {
                            Found::System
                        }
                        Ok(all) => {
                            let choices = all.into_iter().map(|one| Choice {
                                id: one.id,
                                kind: one.kind,
                                name: one.name.into(),
                                preview: one.preview.and_then(|frame| pictures::image(&frame)),
                            });
                            Found::Choices(choices.collect())
                        }
                    };
                    if let Some(picker) = &mut this.picker {
                        picker.found = found;
                    }
                    cx.notify();
                });
            }),
        });
        cx.notify();
    }

    fn share(&mut self, source: SourceId, cx: &mut Context<Self>) {
        self.close_panel(cx);
        self.command(Command::Share(source), cx);
    }

    pub(super) fn picker(&self, picker: &Picker, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let choices = match &picker.found {
            Found::Looking => vec![
                kit::status(colors, self.id("share.status"), "Loading…", false).into_any_element(),
            ],
            Found::Nothing(words, settings) => {
                let open = settings.then(|| {
                    let words = "Open the system’s settings";
                    self.act("share.settings", words, Kind::Other, cx, |this, _, cx| {
                        let screens = this.calling.read(cx).screens.clone();
                        if let Some(screens) = screens {
                            let opens = async move { drop(screens.open_settings()) };
                            cx.background_executor().spawn(opens).detach();
                        }
                    })
                    .into_any_element()
                });
                let words = kit::status(colors, self.id("share.status"), *words, true);
                [words.into_any_element()].into_iter().chain(open).collect()
            }
            Found::System => {
                let words = "Next, your system asks which screen or window to share. Nobody sees \
                    or hears anything before you have chosen one there.";
                let goes_on =
                    self.act("share.system", "Continue", Kind::Main, cx, |this, _, cx| {
                        this.share(SourceId::SystemPicker, cx);
                    });
                vec![
                    kit::note(colors, self.id("share.next"), words).into_any_element(),
                    goes_on.into_any_element(),
                ]
            }
            Found::Choices(choices) => {
                let of = |kind: SourceKind, title: &'static str| {
                    let own = choices.iter().filter(move |one| one.kind == kind);
                    let rows: Vec<_> = own.map(|one| self.source(one, cx)).collect();
                    let id = self.id(&format!("share.{title}"));
                    let title =
                        (!rows.is_empty()).then(|| kit::section(id, title).into_any_element());
                    title.into_iter().chain(rows).collect::<Vec<_>>()
                };
                let mut all = of(SourceKind::Screen, "Screens");
                all.extend(of(SourceKind::Window, "Windows"));
                all
            }
        };
        let settings = self.calling.read(cx).settings(cx);
        let now = (settings.stream_resolution, settings.stream_frame_rate);
        let qualities = QUALITIES.map(|(id, words, size, rate)| {
            let id = format!("share.quality.{id}");
            let chosen = now == (size, rate);
            self.toggle(&id, words, chosen, cx, move |this, _, cx| {
                this.calling.update(cx, |calling, cx| {
                    calling.set(
                        |settings| {
                            settings.stream_resolution = size;
                            settings.stream_frame_rate = rate;
                        },
                        cx,
                    );
                });
            })
        });
        let qualities = self
            .group("share.quality", "What matters more")
            .flex()
            .flex_wrap()
            .gap_2()
            .children(qualities);
        let on = settings.stream_audio;
        let has_sound = picker.sound != SystemAudio::Unsupported;
        let sound = has_sound.then(|| {
            let words = "Share the computer’s sound";
            self.toggle("share.sound", words, on, cx, move |this, _, cx| {
                this.calling.update(cx, |calling, cx| {
                    calling.set(|settings| settings.stream_audio = !on, cx);
                });
            })
        });
        let echo = picker.sound == SystemAudio::WithCall && on;
        let echo = echo.then(|| {
            let words = "The others may hear themselves faintly, because this system can’t leave \
                the call out.";
            kit::note(colors, self.id("share.echo"), words)
        });
        self.panel("Share your screen", cx)
            .child(qualities)
            .children(sound)
            .children(echo)
            .children(choices)
            .into_any_element()
    }

    fn source(&self, choice: &Choice, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let id = choice.id;
        let preview = choice.preview.clone().map(|preview| {
            img(preview)
                .w_full()
                .h(kit::space(32))
                .object_fit(ObjectFit::Contain)
        });
        let spoken = format!("Share {}", choice.name);
        kit::entry(colors, self.id(&format!("share.{id}")), spoken)
            .children(preview)
            .child(div().w_full().truncate().child(choice.name.clone()))
            .on_click(cx.listener(move |this, _, _, cx| this.share(id, cx)))
            .into_any_element()
    }
}
