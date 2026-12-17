//! Renderer-independent Ember Loam tokens. RGB unless explicitly RGBA.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Color(pub u32);
pub const BG: Color = Color(0x17181a);
pub const SURFACE_1: Color = Color(0x1e1f22);
pub const SURFACE_2: Color = Color(0x27282c);
pub const SURFACE_3: Color = Color(0x34353b);
pub const BORDER: Color = Color(0x3b3c42);
pub const TEXT: Color = Color(0xf7f6f4);
pub const TEXT_MUTED: Color = Color(0xb0b1bb);
pub const ACCENT: Color = Color(0xff9b68);
pub const ACCENT_TEXT: Color = Color(0xffc39e);
pub const ACCENT_SOFT: Color = Color(0x49332a);
pub const ON_ACCENT: Color = Color(0x271a13);
pub const SECONDARY: Color = Color(0x75dfb8);
pub const SECONDARY_TEXT: Color = Color(0xa1eacc);
pub const SUCCESS: Color = Color(0x67d5aa);
pub const RAIL: Color = Color(0x141517);
pub const RAIL_TEXT: Color = Color(0xc4c4cc);
pub const CHAT: Color = Color(0x222326);
pub const CONTROL: Color = Color(0x878791);
pub const SHADOW_RGBA: u32 = 0x090a0c52;
pub const HIGHLIGHT: Color = Color(0xffebad);
pub const SELECTION: Color = Color(0xcaebdf);
pub const PAPER: Color = Color(0xf5f1e8);
pub const INK: Color = Color(0x23292d);
pub const INK_MUTED: Color = Color(0x515e65);
pub const RULE: Color = Color(0xd6dcda);
pub const SHADE: Color = Color(0xeae7de);
pub const EDITOR: Color = Color(0x206453);
pub const CALL: Color = Color(0x213730);
pub const AWAY: Color = Color(0xf5c565);
pub const THREAD: Color = Color(0xc18a6c);

pub const FOCUS: Color = ACCENT;
pub const PAPER_FOCUS: Color = EDITOR;
pub const TAB_ACTIVE_FOCUSED: Color = ACCENT;
pub const TAB_ACTIVE_UNFOCUSED: Color = CONTROL;
pub const BODY: &str = "DM Sans";
pub const DISPLAY: &str = "Space Grotesk";
#[derive(Copy, Clone)]
pub enum Size {
    Tiny = 12,
    Ui = 14,
    Copy = 15,
    Head = 18,
    Sub = 20,
    Title = 36,
}
#[derive(Copy, Clone)]
pub enum Weight {
    Regular = 400,
    Medium = 500,
    Semibold = 600,
    Bold = 700,
}
pub const fn space(units: u16) -> f32 {
    (units * 4) as f32
}
pub const DIRECTORY_WIDTH: f32 = space(56);
pub const RAIL_WIDTH: f32 = space(16);
pub const SERVER_WIDTH: f32 = space(14);
pub const CONVERSATION_MIN: f32 = space(130);
pub const DANGER: Color = Color(0xff8f80);
pub const SCRIM_RGBA: u32 = 0x0b0c0eb3;
pub const THREAD_INK: Color = Color(0xa95f37);
pub const PANE_FOCUS: Color = ACCENT;
pub const COPY_LINE: f32 = 22.;
pub const STATUS_BORDER: f32 = 2.;

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(color: Color) -> f64 {
        let channel = |shift: u32| {
            let value = ((color.0 >> shift) & 255) as f64 / 255.;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }
    #[test]
    fn focus_contrast() {
        for darker in [
            CHAT,
            RAIL,
            BG,
            SURFACE_1,
            SURFACE_2,
            SURFACE_3,
            CALL,
            ACCENT_SOFT,
        ] {
            assert!((luminance(FOCUS) + 0.05) / (luminance(darker) + 0.05) >= 3.);
        }
        assert!((luminance(PAPER) + 0.05) / (luminance(PAPER_FOCUS) + 0.05) >= 3.);
    }
    #[test]
    fn hover_contrast() {
        for (lighter, darker) in [
            (SECONDARY_TEXT, RAIL),
            (ACCENT_TEXT, ON_ACCENT),
            (TEXT, SURFACE_3),
            (TEXT, ACCENT_SOFT),
            (TEXT_MUTED, SURFACE_3),
            (ACCENT_TEXT, ACCENT_SOFT),
            (RAIL_TEXT, SURFACE_3),
            // Live-mode send states on a hovered or focused message.
            (DANGER, SURFACE_3),
            (ACCENT_TEXT, SURFACE_3),
        ] {
            assert!((luminance(lighter) + 0.05) / (luminance(darker) + 0.05) >= 4.5);
        }
    }
}
