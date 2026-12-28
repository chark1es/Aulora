//! The system tray on Windows and Linux (I-14 Window). macOS has the Dock.
//! [`Event::TrayPresent`] says whether the icon is somewhere people can see
//! it, because only then may the app go on without a window.
#[cfg(any(target_os = "linux", target_os = "windows"))]
use crate::Event;
use aulora_client_chat::unread::label;
use aulora_client_notices::Badge;
use aulora_ui_gpui::CallState;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::Tray;
#[cfg(all(test, target_os = "linux"))]
pub use linux::tests::Bus;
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

/// What the icon stands for, in words. Its mark alone would say it only to those who see it.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn words(call: CallState, badge: Badge) -> String {
    let mut words = "Aulora".to_owned();
    if call.active {
        words += match (call.deafened, call.muted) {
            (true, _) => ", in a call, deafened",
            (false, true) => ", in a call, muted",
            (false, false) => ", in a call",
        };
    }
    if let Some(waiting) = waiting(badge) {
        words += ", ";
        words += &waiting;
    }
    words
}

/// What waits, in words. Nothing if nothing does.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn waiting(badge: Badge) -> Option<String> {
    if badge.count > 0 {
        Some(format!("{} for you", label(badge.count)))
    } else {
        badge.dot.then(|| "new messages".into())
    }
}

/// The mark alone in Aulora's color, as Windows wants its colors: blue first.
#[cfg(target_os = "windows")]
pub fn spot(size: u32, badge: Badge) -> Vec<u8> {
    let half = size as f32 / 2.;
    let points = (0..size * size).flat_map(|at| {
        let (x, y) = (
            (at % size) as f32 + 0.5 - half,
            (at / size) as f32 + 0.5 - half,
        );
        let from_middle = x.hypot(y) / half;
        let filled = from_middle < 0.95 && (badge.count > 0 || from_middle > 0.5);
        if filled {
            [0x68, 0x9b, 0xff, 0xff]
        } else {
            [0; 4]
        }
    });
    points.collect()
}

/// How the icon is marked: a filled circle for what is meant for this person, and a ring for
/// anything else that is new.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn marked(size: u32, badge: Badge) -> Vec<u8> {
    let mut pixels = icon(size);
    if badge == Badge::default() {
        return pixels;
    }
    let radius = size as f32 * 0.24;
    let middle = (size as f32 - radius, radius);
    for (at, pixel) in pixels.chunks_exact_mut(4).enumerate() {
        let (x, y) = (at as u32 % size, at as u32 / size);
        let (x, y) = (x as f32 + 0.5 - middle.0, y as f32 + 0.5 - middle.1);
        let from_middle = x.hypot(y) / radius;
        // A gap around it, so that it stands apart from the peak.
        if from_middle < 1.3 {
            let filled = from_middle < 1. && (badge.count > 0 || from_middle > 0.55);
            pixel.copy_from_slice(if filled { &[0xff; 4] } else { &[0; 4] });
        }
    }
    pixels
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
    fn the_icon_says_in_words_what_its_mark_means() {
        let badge = |count, dot| Badge { count, dot };
        let quiet = CallState::default();
        assert_eq!(words(quiet, badge(0, false)), "Aulora");
        assert_eq!(words(quiet, badge(0, true)), "Aulora, new messages");
        assert_eq!(words(quiet, badge(3, true)), "Aulora, 3 for you");
        assert_eq!(words(quiet, badge(250, true)), "Aulora, 99+ for you");
        let call = CallState {
            active: true,
            muted: true,
            deafened: false,
        };
        let both = words(call, badge(1, false));
        assert_eq!(both, "Aulora, in a call, muted, 1 for you");
    }

    #[test]
    fn the_two_marks_look_different() {
        let badge = |count, dot| marked(32, Badge { count, dot });
        assert_eq!(badge(0, false), icon(32));
        let white = |pixels: Vec<u8>| {
            let all = pixels.chunks(4);
            all.filter(|pixel| *pixel == [0xff; 4]).count()
        };
        let (count, dot) = (white(badge(1, true)), white(badge(0, true)));
        assert!(dot > 20 && count > dot + 20, "{count} {dot}");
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
