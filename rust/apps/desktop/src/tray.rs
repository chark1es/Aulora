//! The system tray on Windows and Linux (I-14 Window). macOS has the Dock.
//! [`Event::TrayPresent`] says whether the icon is somewhere people can see
//! it, because only then may the app go on without a window.
#[cfg(any(target_os = "linux", target_os = "windows"))]
use crate::Event;
use aulora_ui_gpui::CallState;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::Tray;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::Tray;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Mute,
    Deafen,
    LeaveCall,
    Show,
    Quit,
}

/// Follows an icon that has to be asked about. Explorer is gone for a moment
/// when it restarts, which is no reason to bring a window back.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[derive(Debug, Default)]
pub struct Sighting {
    present: bool,
    missed: u8,
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
impl Sighting {
    /// How often to miss it before it counts as gone.
    const PATIENCE: u8 = 3;

    /// Takes the latest answer, or `None` if nobody could say. Returns whether
    /// the icon is there if that has changed.
    pub fn saw(&mut self, there: Option<bool>) -> Option<bool> {
        let there = there?;
        self.missed = if there {
            0
        } else {
            self.missed.saturating_add(1)
        };
        let present = there || (self.present && self.missed < Self::PATIENCE);
        (std::mem::replace(&mut self.present, present) != present).then_some(present)
    }

    /// Whether to rely on it now, with no time to wait. After a no it counts
    /// as gone until it is seen again.
    pub fn check(&mut self, there: Option<bool>) -> bool {
        match there {
            Some(false) => self.present = false,
            Some(true) => return true,
            None => {}
        }
        self.present
    }
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    pub choice: Choice,
    pub label: &'static str,
    /// Set for a switch, to its state.
    pub checked: Option<bool>,
}

/// The menu, in the order 01g gives.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn items(call: CallState) -> Vec<Item> {
    let item = |choice, label, checked| Item {
        choice,
        label,
        checked,
    };
    let mut items = vec![];
    if call.active {
        items.extend([
            item(Choice::Mute, "Mute", Some(call.muted)),
            item(Choice::Deafen, "Deafen", Some(call.deafened)),
            item(Choice::LeaveCall, "Leave call", None),
        ]);
    }
    items.extend([
        item(Choice::Show, "Show Aulora", None),
        item(Choice::Quit, "Quit Aulora", None),
    ]);
    items
}

/// Aulora's peak as RGBA, drawn here so the app needs no image decoder.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn icon(size: u32) -> Vec<u8> {
    const SAMPLES: u32 = 4;
    // Two legs that meet at the top, with a bar between them.
    let inside = |x: f32, y: f32| {
        let half = 0.46 * y;
        let from_middle = (x - 0.5).abs();
        let leg = (half - 0.2..=half).contains(&from_middle);
        let bar = (0.62..0.76).contains(&y) && from_middle <= half;
        leg || bar
    };
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let covered = (0..SAMPLES * SAMPLES)
                .filter(|i| {
                    let at = |pixel: u32, part: u32| {
                        (pixel as f32 + (part as f32 + 0.5) / SAMPLES as f32) / size as f32
                    };
                    inside(at(x, i % SAMPLES), at(y, i / SAMPLES))
                })
                .count() as u32;
            let alpha = covered * 255 / (SAMPLES * SAMPLES);
            // The Ember accent.
            pixels.extend([0xff, 0x9b, 0x68, alpha as u8]);
        }
    }
    pixels
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn send(events: &async_channel::Sender<Event>, choice: Choice) {
    // Fails only once the app is ending.
    let _ = events.try_send(Event::Tray(choice));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_keeps_its_order_in_and_outside_a_call() {
        let labels = |call| items(call).iter().map(|it| it.label).collect::<Vec<_>>();
        assert_eq!(labels(CallState::default()), ["Show Aulora", "Quit Aulora"]);
        let call = CallState {
            active: true,
            muted: true,
            deafened: false,
        };
        assert_eq!(
            labels(call),
            ["Mute", "Deafen", "Leave call", "Show Aulora", "Quit Aulora"]
        );
        let checks: Vec<_> = items(call).iter().map(|it| it.checked).collect();
        assert_eq!(checks, [Some(true), Some(false), None, None, None]);
    }

    #[test]
    fn an_icon_counts_once_it_is_seen_and_until_it_stays_away() {
        let mut sighting = Sighting::default();
        struct Icon<'a>(&'a mut Sighting);
        impl Icon<'_> {
            fn saw(&mut self, there: bool) -> Option<bool> {
                self.0.saw(Some(there))
            }
        }
        let mut icon = Icon(&mut sighting);
        // Windows refused it at first.
        assert_eq!([icon.saw(false), icon.saw(false)], [None, None]);
        assert_eq!([icon.saw(true), icon.saw(true)], [Some(true), None]);
        // Explorer restarts.
        assert_eq!([icon.saw(false), icon.saw(true)], [None, None]);
        assert_eq!([icon.saw(false), icon.saw(false)], [None, None]);
        assert_eq!([icon.saw(false), icon.saw(false)], [Some(false), None]);
        assert_eq!(icon.saw(true), Some(true));
        assert!(!icon.0.check(Some(false)));
        assert_eq!([icon.saw(false), icon.saw(true)], [None, Some(true)]);
    }

    /// Asking a hung Explorer would hang this app as well.
    #[test]
    fn an_icon_nobody_can_ask_about_stays_as_it_was() {
        let mut icon = Sighting::default();
        assert!(!icon.check(None));
        assert_eq!(icon.saw(Some(true)), Some(true));
        for _ in 0..10 {
            assert_eq!(icon.saw(None), None);
        }
        assert!(icon.check(None));
        assert!(!icon.check(Some(false)) && !icon.check(None));
    }

    #[test]
    fn the_icon_is_visible_and_has_clear_corners() {
        let pixels = icon(32);
        assert_eq!(pixels.len(), 32 * 32 * 4);
        let shown = pixels.chunks(4).filter(|pixel| pixel[3] > 128).count();
        assert!((200..700).contains(&shown), "{shown}");
        assert_eq!((pixels[3], pixels[32 * 4 - 1]), (0, 0));
    }
}
