//! Preferences that every window shares, and the Settings screen. The app
//! stores them: see [`Saved`]. Nothing here is private.
use super::*;
use aulora_workspace::commands::Keymap;

mod view;
pub(super) use view::SettingsFeature;

/// What the reader chose, in the form the app writes to disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    /// Percent of the design size. One of [`TEXT_SIZES`].
    pub text_size: u16,
    pub reduce_motion: bool,
    pub quit_on_close: bool,
    /// The shortcuts that differ from the defaults, as `Keymap::changes`.
    pub keys: String,
}
impl Default for Saved {
    fn default() -> Self {
        Self {
            text_size: 100,
            reduce_motion: false,
            quit_on_close: false,
            keys: String::new(),
        }
    }
}

/// The preferences in force. Observe the global to store changes.
pub struct Settings {
    text_size: u16,
    reduce_motion: bool,
    quit_on_close: bool,
    keymap: Keymap,
    system: System,
}

/// What the operating system reports, which the app keeps current.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct System {
    /// It asks apps for less motion.
    pub reduce_motion: bool,
    /// Aulora's icon is in a tray that is really there, so the app can keep
    /// running without a window (I-14 Window).
    pub tray: bool,
}

impl Global for Settings {}

pub(super) fn init(cx: &mut App) {
    cx.set_global(Settings {
        text_size: 100,
        reduce_motion: false,
        quit_on_close: false,
        keymap: Keymap::default(),
        system: System::default(),
    });
    set_text_size(100, cx);
    cx.on_text_scale_factor_change(|cx| {
        let size = Settings::get(cx).text_size;
        set_text_size(size, cx);
    })
    .detach();
    features::reset();
    features::register(SettingsFeature);
    features::register(diagnostics::DiagnosticsFeature);
}

impl Settings {
    pub fn get(cx: &App) -> &Self {
        cx.global()
    }

    pub fn saved(&self) -> Saved {
        Saved {
            text_size: self.text_size,
            reduce_motion: self.reduce_motion,
            quit_on_close: self.quit_on_close,
            keys: self.keymap.changes(),
        }
    }

    /// Applies preferences from disk. A size that isn't offered becomes the
    /// nearest one, so an edited file can't make the app unusable.
    pub fn load(saved: &Saved, cx: &mut App) {
        let text_size = TEXT_SIZES
            .into_iter()
            .min_by_key(|size| size.abs_diff(saved.text_size))
            .unwrap_or(100);
        let mut keymap = Keymap::default();
        keymap.apply(&saved.keys);
        Self::change(cx, |settings| {
            settings.text_size = text_size;
            settings.reduce_motion = saved.reduce_motion;
            settings.quit_on_close = saved.quit_on_close;
            settings.keymap = keymap;
        });
    }

    pub fn set_system(system: System, cx: &mut App) {
        if Self::get(cx).system != system {
            Self::change(cx, |settings| settings.system = system);
        }
    }

    /// Every change comes through here, so none forgets to take effect.
    fn change(cx: &mut App, f: impl FnOnce(&mut Self)) {
        let settings = cx.global_mut::<Self>();
        f(settings);
        let (size, still) = (
            settings.text_size,
            settings.reduce_motion || settings.system.reduce_motion,
        );
        set_text_size(size, cx);
        cx.set_reduce_motion(still);
        cx.refresh_windows();
    }

    pub fn keymap(&self) -> &Keymap {
        &self.keymap
    }
    pub fn system(&self) -> System {
        self.system
    }

    /// Whether closing the last window ends the app (I-14 Window). Without a
    /// tray there would be no way back to it. macOS has the Dock.
    pub fn quits_on_close(&self) -> bool {
        !cfg!(target_os = "macos") && (self.quit_on_close || !self.system.tray)
    }

    pub(super) fn step_text(larger: Option<bool>, cx: &mut App) {
        Self::change(cx, |settings| {
            settings.text_size = match larger {
                Some(larger) => scale::step(settings.text_size, larger),
                None => 100,
            };
        });
    }
}

/// For the status region, which takes fixed messages.
pub(super) fn text_size_name(cx: &App) -> &'static str {
    const NAMES: [&str; TEXT_SIZES.len()] = [
        "Text size 80%",
        "Text size 90%",
        "Text size 100%",
        "Text size 110%",
        "Text size 125%",
        "Text size 150%",
        "Text size 175%",
        "Text size 200%",
        "Text size 250%",
    ];
    let size = Settings::get(cx).text_size;
    let index = TEXT_SIZES.iter().position(|it| *it == size);
    index.map_or("", |index| NAMES[index])
}

/// The shortcut to show beside a command, or an empty string.
pub(super) fn shortcut(id: &str, cx: &App) -> SharedString {
    Settings::get(cx).keymap.label(id).into()
}

#[cfg(test)]
mod tests;
