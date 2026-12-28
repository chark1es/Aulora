//! One hue for each seed, in one of six tones. The eyes are always clear to see on the body, and
//! the body on a light and on a dark page.

use std::f64::consts::PI;

use crate::traits::Traits;

/// OKLCh: lightness, chroma, and the hue in degrees.
#[derive(Clone, Copy)]
struct Color {
    l: f64,
    c: f64,
    h: f64,
}

/// The darkest page that a picture is made for.
const DARK_PAGE: Color = Color {
    l: 0.145,
    c: 0.0,
    h: 0.0,
};

/// Up to which number a tone is taken, and its lightness and chroma.
const TONES: [(f64, f64, f64); 6] = [
    (0.2, 0.86, 0.085),
    (0.36, 0.9, 0.028),
    (0.62, 0.73, 0.135),
    (0.8, 0.62, 0.165),
    (0.93, 0.87, 0.16),
    (1.0, 0.34, 0.035),
];

impl Color {
    /// Linear sRGB. A screen may not have this colour.
    fn linear(self) -> [f64; 3] {
        let angle = self.h * PI / 180.0;
        let (a, b) = (self.c * angle.cos(), self.c * angle.sin());
        let l = self.l + 0.3963377774 * a + 0.2158037573 * b;
        let m = self.l - 0.1055613458 * a - 0.0638541728 * b;
        let s = self.l - 0.0894841775 * a - 1.291485548 * b;
        let (l, m, s) = (l * l * l, m * m * m, s * s * s);
        [
            4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
            -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
            -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
        ]
    }

    fn fits(self) -> bool {
        self.linear()
            .iter()
            .all(|v| (-1e-4..=1.0 + 1e-4).contains(v))
    }

    /// One that every screen has, with less chroma if it takes that.
    fn shown(self) -> [f64; 3] {
        let mut color = self;
        if !color.fits() {
            let (mut low, mut high) = (0.0, self.c);
            for _ in 0..12 {
                let c = f64::midpoint(low, high);
                if (Self { c, ..self }).fits() {
                    low = c;
                } else {
                    high = c;
                }
            }
            color.c = low;
        }
        color.linear().map(|v| v.clamp(0.0, 1.0))
    }

    fn luminance(self) -> f64 {
        let [r, g, b] = self.shown();
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    /// As WCAG counts it.
    fn contrast(self, other: Self) -> f64 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// Lighter or darker, until it stands out that much.
    fn clear_of(self, other: Self, least: f64) -> Self {
        if self.contrast(other) >= least {
            return self;
        }
        let lean = if self.l >= other.l { 1.0 } else { -1.0 };
        for way in [lean, -lean] {
            let mut color = self;
            for _ in 0..60 {
                color.l = (color.l + way * 0.02).clamp(0.0, 1.0);
                if color.contrast(other) >= least {
                    return color;
                }
                if color.l == 0.0 || color.l == 1.0 {
                    break;
                }
            }
        }
        // No tone gets here.
        let [black, white] = [0.0, 1.0].map(|l| Self {
            l,
            c: 0.0,
            h: self.h,
        });
        if black.contrast(other) >= white.contrast(other) {
            black
        } else {
            white
        }
    }

    /// Such as `#e8976e`.
    fn hex(self) -> String {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut text = String::from("#");
        for v in self.shown() {
            let v = if v <= 0.0031308 {
                12.92 * v
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            };
            let byte = (v * 255.0 + 0.5).floor() as u8;
            for digit in [byte >> 4, byte & 15] {
                text.push(char::from(DIGITS[usize::from(digit)]));
            }
        }
        text
    }
}

pub struct Colors {
    pub body: String,
    pub eyes: String,
}

impl Colors {
    pub fn of(traits: &Traits) -> Self {
        let (h, tone) = (traits.between("hue", 0.0, 360.0), traits.at("tone"));
        let found = TONES.iter().find(|(edge, ..)| tone < *edge);
        let (_, l, c) = *found.unwrap_or(&TONES[0]);
        let body = Color { l, c, h }.clear_of(DARK_PAGE, 1.5);
        // Dark eyes on a light body, and light ones on a dark body.
        let (l, c) = if body.l >= 0.5 {
            (0.17, 0.02)
        } else {
            (0.97, 0.012)
        };
        let light_page = Color {
            l: 0.965,
            c: 0.01,
            h,
        };
        let body = body.clear_of(light_page, 1.25);
        let eyes = Color { l, c, h }.clear_of(body, 4.5);
        Self {
            body: body.hex(),
            eyes: eyes.hex(),
        }
    }
}
