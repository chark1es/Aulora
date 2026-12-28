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
        let leg = from_middle <= half && from_middle >= half - 0.2;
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
    fn the_icon_is_visible_and_has_clear_corners() {
        let pixels = icon(32);
        assert_eq!(pixels.len(), 32 * 32 * 4);
        let shown = pixels.chunks(4).filter(|pixel| pixel[3] > 128).count();
        assert!((200..700).contains(&shown), "{shown}");
        assert_eq!((pixels[3], pixels[32 * 4 - 1]), (0, 0));
    }
}
