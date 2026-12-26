//! The theme this window draws, and how it follows the operating system.
use super::*;

/// The account menu and Jump offer the same three choices.
pub(super) const CHOICES: [(&str, Theme); 3] = [
    ("Dark theme", Theme::Dark),
    ("Light theme", Theme::Light),
    ("Match system theme", Theme::System),
];

/// Someone picked this theme here. The shell stores nothing itself, so tests
/// and diagnostics never touch a saved preference.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct ThemeChosen(pub Theme);
impl EventEmitter<ThemeChosen> for Shell {}

fn scheme(appearance: WindowAppearance) -> Scheme {
    match appearance {
        WindowAppearance::Dark | WindowAppearance::VibrantDark => Scheme::Dark,
        WindowAppearance::Light | WindowAppearance::VibrantLight => Scheme::Light,
    }
}

impl Shell {
    /// Applies a theme saved earlier. It isn't a new choice, so nothing is
    /// announced or emitted.
    pub fn restore_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify()
    }
    pub(super) fn colors(&self) -> Colors {
        self.theme.scheme(self.system).palette()
    }
    /// Watches the system appearance and returns what it is now.
    pub(super) fn observe_system(window: &mut Window, cx: &mut Context<Self>) -> Scheme {
        cx.observe_window_appearance(window, |this, w, cx| {
            this.system_changed(w.appearance(), cx)
        })
        .detach();
        scheme(window.appearance())
    }
    /// Records the change under every theme, so choosing System later is
    /// right at once, but redraws only where it shows.
    pub(super) fn system_changed(&mut self, appearance: WindowAppearance, cx: &mut Context<Self>) {
        let before = self.colors();
        self.system = scheme(appearance);
        if self.colors() != before {
            cx.notify()
        }
    }
    pub(super) fn use_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.emit(ThemeChosen(theme));
        self.speak(
            match theme {
                Theme::Dark => "Dark theme on",
                Theme::Light => "Light theme on",
                Theme::System => "Matching the system theme",
            },
            cx,
        )
    }
}
