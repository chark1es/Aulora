//! Renderer-independent Ember Loam tokens.
//!
//! Colors come only from a [`Palette`], so a view has to say which theme it
//! draws. Resolve one with [`Theme::scheme`] and [`Scheme::palette`].

/// An opaque 0xRRGGBB color.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Color(pub u32);
/// A 0xRRGGBBAA color for shadows, scrims and selections.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Translucent(pub u32);

/// The appearance a window draws in.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Scheme {
    Dark,
    Light,
}
impl Scheme {
    pub const fn palette(self) -> &'static Palette {
        match self {
            Self::Dark => &DARK,
            Self::Light => &LIGHT,
        }
    }
}
/// What the reader chose. Dark is the default because 01g and the recorded
/// benchmark frames are dark.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Dark,
    Light,
    System,
}
impl Theme {
    /// The scheme to draw while the operating system uses `system`.
    pub const fn scheme(self, system: Scheme) -> Scheme {
        match self {
            Self::Dark => Scheme::Dark,
            Self::Light => Scheme::Light,
            Self::System => system,
        }
    }
}

/// Every color role in the interface.
#[derive(Debug, PartialEq, Eq)]
pub struct Palette {
    /// The window, title bar and tab strips.
    pub bg: Color,
    pub surface_1: Color,
    pub surface_2: Color,
    /// Selected and hovered controls.
    pub surface_3: Color,
    pub border: Color,
    pub text: Color,
    pub text_muted: Color,
    pub accent: Color,
    pub accent_text: Color,
    pub accent_soft: Color,
    pub on_accent: Color,
    pub secondary: Color,
    pub secondary_text: Color,
    pub success: Color,
    pub danger: Color,
    pub away: Color,
    pub rail: Color,
    pub rail_text: Color,
    pub chat: Color,
    pub call: Color,
    /// Field borders and disabled glyphs.
    pub control: Color,
    pub focus: Color,
    pub pane_focus: Color,
    pub thread: Color,
    /// Behind a document's paper.
    pub backdrop: Color,
    pub paper: Color,
    pub paper_focus: Color,
    pub ink: Color,
    pub ink_muted: Color,
    pub rule: Color,
    pub shade: Color,
    pub highlight: Color,
    pub selection: Color,
    pub editor: Color,
    pub thread_ink: Color,
    pub shadow: Translucent,
    pub scrim: Translucent,
    /// Selected text in a field, over that field's own surface.
    pub field_selection: Translucent,
}

/// The `:root` of the frozen 01g mockup.
pub static DARK: Palette = Palette {
    bg: Color(0x17181a),
    surface_1: Color(0x1e1f22),
    surface_2: Color(0x27282c),
    surface_3: Color(0x34353b),
    border: Color(0x3b3c42),
    text: Color(0xf7f6f4),
    text_muted: Color(0xb0b1bb),
    accent: Color(0xff9b68),
    accent_text: Color(0xffc39e),
    accent_soft: Color(0x49332a),
    on_accent: Color(0x271a13),
    secondary: Color(0x75dfb8),
    secondary_text: Color(0xa1eacc),
    success: Color(0x67d5aa),
    danger: Color(0xff8f80),
    away: Color(0xf5c565),
    rail: Color(0x141517),
    rail_text: Color(0xc4c4cc),
    chat: Color(0x222326),
    call: Color(0x213730),
    control: Color(0x878791),
    focus: Color(0xff9b68),
    pane_focus: Color(0xff9b68),
    thread: Color(0xc18a6c),
    backdrop: Color(0x27282c),
    paper: Color(0xf5f1e8),
    paper_focus: Color(0x206453),
    ink: Color(0x23292d),
    ink_muted: Color(0x515e65),
    rule: Color(0xd6dcda),
    shade: Color(0xeae7de),
    highlight: Color(0xffebad),
    selection: Color(0xcaebdf),
    editor: Color(0x206453),
    thread_ink: Color(0xa95f37),
    shadow: Translucent(0x090a0c52),
    scrim: Translucent(0x0b0c0eb3),
    field_selection: Translucent(0xff9b6855),
};
/// 01g has no light frame, so this palette is derived from it: warm neutrals,
/// a darker Ember, and the same paper and ink, so a document looks alike in both.
pub static LIGHT: Palette = Palette {
    bg: Color(0xefece6),
    surface_1: Color(0xf7f5f1),
    surface_2: Color(0xf3f0eb),
    surface_3: Color(0xe0dbd2),
    border: Color(0xd3cec4),
    text: Color(0x1f1d1a),
    text_muted: Color(0x5a564f),
    accent: Color(0xb0400f),
    accent_text: Color(0x923508),
    accent_soft: Color(0xf9dccb),
    on_accent: Color(0xffffff),
    secondary: Color(0x1c7a5c),
    secondary_text: Color(0x175c46),
    success: Color(0x1f805e),
    danger: Color(0xb3261e),
    away: Color(0x9a6200),
    rail: Color(0xebe7e0),
    rail_text: Color(0x46423c),
    chat: Color(0xffffff),
    call: Color(0xdceee6),
    control: Color(0x78746c),
    focus: Color(0xb0400f),
    pane_focus: Color(0xb0400f),
    thread: Color(0xa95f37),
    backdrop: Color(0xdedad2),
    paper: Color(0xf5f1e8),
    paper_focus: Color(0x206453),
    ink: Color(0x23292d),
    ink_muted: Color(0x515e65),
    rule: Color(0xd6dcda),
    shade: Color(0xeae7de),
    highlight: Color(0xffebad),
    selection: Color(0xcaebdf),
    editor: Color(0x206453),
    thread_ink: Color(0xa95f37),
    shadow: Translucent(0x3b302433),
    scrim: Translucent(0x2a262099),
    field_selection: Translucent(0xb0400f33),
};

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
pub const COPY_LINE: f32 = 22.;
pub const STATUS_BORDER: f32 = 2.;

#[cfg(test)]
mod tests {
    use super::*;

    const SCHEMES: [Scheme; 2] = [Scheme::Dark, Scheme::Light];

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
    fn contrast(a: Color, b: Color) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
    fn over(top: Translucent, base: Color) -> Color {
        let alpha = (top.0 & 255) as f64 / 255.;
        let mix = |shift: u32| {
            let top = ((top.0 >> (shift + 8)) & 255) as f64;
            let base = ((base.0 >> shift) & 255) as f64;
            ((top * alpha + base * (1. - alpha)).round() as u32) << shift
        };
        Color(mix(16) | mix(8) | mix(0))
    }
    /// Asserts each named pair in both schemes.
    fn check<const N: usize>(least: f64, pairs: fn(&Palette) -> [(&str, Color, Color); N]) {
        for scheme in SCHEMES {
            for (name, a, b) in pairs(scheme.palette()) {
                let ratio = contrast(a, b);
                assert!(ratio >= least, "{scheme:?} {name}: {ratio:.2} < {least}");
            }
        }
    }

    #[test]
    fn only_system_follows_the_operating_system() {
        assert_eq!(Theme::default(), Theme::Dark);
        for system in SCHEMES {
            assert_eq!(Theme::Dark.scheme(system), Scheme::Dark);
            assert_eq!(Theme::Light.scheme(system), Scheme::Light);
            assert_eq!(Theme::System.scheme(system), system);
        }
        assert_ne!(Scheme::Dark.palette(), Scheme::Light.palette());
    }
    #[test]
    fn text_contrast() {
        check(4.5, |p| {
            [
                ("text on window", p.text, p.bg),
                ("text on chat", p.text, p.chat),
                ("text on surface 1", p.text, p.surface_1),
                ("text on popover", p.text, p.surface_2),
                ("text on hover", p.text, p.surface_3),
                ("text on call", p.text, p.call),
                ("text on drop zone", p.text, p.accent_soft),
                ("muted on window", p.text_muted, p.bg),
                ("muted on chat", p.text_muted, p.chat),
                ("muted on surface 1", p.text_muted, p.surface_1),
                ("muted on popover", p.text_muted, p.surface_2),
                ("muted on hover", p.text_muted, p.surface_3),
                ("rail text on rail", p.rail_text, p.rail),
                ("rail text on chat", p.rail_text, p.chat),
                ("rail text on surface 1", p.rail_text, p.surface_1),
                ("rail text on hover", p.rail_text, p.surface_3),
                ("New line on chat", p.accent, p.chat),
                ("count badge", p.on_accent, p.accent),
                ("accent text on chat", p.accent_text, p.chat),
                ("accent text on hover", p.accent_text, p.surface_3),
                ("accent text on soft", p.accent_text, p.accent_soft),
                ("call text on call", p.secondary_text, p.call),
                ("call text on rail", p.secondary_text, p.rail),
                ("danger on chat", p.danger, p.chat),
                // Live-mode send states on a hovered or focused message.
                ("danger on hover", p.danger, p.surface_3),
                ("ink on paper", p.ink, p.paper),
                ("ink on hovered paper", p.ink, p.shade),
                ("ink on highlight", p.ink, p.highlight),
                ("ink on selection", p.ink, p.selection),
                ("muted ink on paper", p.ink_muted, p.paper),
                ("muted ink on shade", p.ink_muted, p.shade),
                (
                    "selected composer text",
                    p.text,
                    over(p.field_selection, p.surface_2),
                ),
                (
                    "selected search text",
                    p.text,
                    over(p.field_selection, p.surface_1),
                ),
            ]
        });
    }
    #[test]
    fn focus_contrast() {
        check(3., |p| {
            [
                ("focus on chat", p.focus, p.chat),
                ("focus on rail", p.focus, p.rail),
                ("focus on window", p.focus, p.bg),
                ("focus on surface 1", p.focus, p.surface_1),
                ("focus on surface 2", p.focus, p.surface_2),
                ("focus on surface 3", p.focus, p.surface_3),
                ("focus on call", p.focus, p.call),
                ("focus on drop zone", p.focus, p.accent_soft),
                ("pane focus on window", p.pane_focus, p.bg),
                ("paper focus on paper", p.paper_focus, p.paper),
            ]
        });
    }
    #[test]
    fn control_and_status_contrast() {
        check(3., |p| {
            [
                ("search border on window", p.control, p.bg),
                ("field border on surface 1", p.control, p.surface_1),
                ("composer border on chat", p.control, p.chat),
                ("composer border on itself", p.control, p.surface_2),
                ("toast border", p.control, p.surface_3),
                ("online on cutout", p.success, p.surface_1),
                ("away on cutout", p.away, p.surface_1),
                ("do not disturb on cutout", p.danger, p.surface_1),
                ("offline on cutout", p.text_muted, p.surface_1),
                ("call glyph on call", p.secondary, p.call),
                ("call glyph on surface 1", p.secondary, p.surface_1),
                ("thread on chat", p.thread, p.chat),
                ("thread end on highlight", p.thread_ink, p.highlight),
                ("checked task", p.paper, p.editor),
            ]
        });
    }
}
