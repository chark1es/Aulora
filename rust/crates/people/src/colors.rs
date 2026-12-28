//! The colours of roles. People choose them, so one can be hard to read on a light or on a dark
//! page. The rules and numbers are those of 1.x (`packages/core/src/role-color.ts`).

/// Some that can be read on both, and that differ from each other.
pub const PRESETS: [(&str, &str); 8] = [
    ("#c2410c", "Rust"),
    ("#e4571c", "Orange"),
    ("#0e9f8e", "Teal"),
    ("#248a3d", "Green"),
    ("#7c5cff", "Violet"),
    ("#b24592", "Plum"),
    ("#d70015", "Red"),
    ("#8e8e93", "Gray"),
];

/// Below this a role's name is hard to read. It is the number of WCAG AA for large text.
const LOW: f64 = 3.;

/// Red, green and blue, of `#rgb` or `#rrggbb`, also without the `#`.
pub fn parse(text: &str) -> Option<[u8; 3]> {
    let text = text.trim();
    let hex = text.strip_prefix('#').unwrap_or(text);
    if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let part = |from: usize, to: usize| u8::from_str_radix(hex.get(from..to)?, 16).ok();
    match hex.len() {
        3 => {
            let twice = |at: usize| Some(part(at, at + 1)? * 17);
            Some([twice(0)?, twice(1)?, twice(2)?])
        }
        6 => Some([part(0, 2)?, part(2, 4)?, part(4, 6)?]),
        _ => None,
    }
}

/// As the server takes it.
pub fn hex([red, green, blue]: [u8; 3]) -> String {
    format!("#{red:02x}{green:02x}{blue:02x}")
}

fn luminance(color: [u8; 3]) -> f64 {
    let [red, green, blue] = color.map(|part| {
        let part = f64::from(part) / 255.;
        if part <= 0.040_45 {
            part / 12.92
        } else {
            ((part + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * red + 0.7152 * green + 0.0722 * blue
}

/// How much two colours differ for the eye, from 1 to 21, as WCAG counts it.
pub fn contrast(one: [u8; 3], other: [u8; 3]) -> f64 {
    let (one, other) = (luminance(one), luminance(other));
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

/// Whether a name in this colour can be read on that page.
pub fn is_readable(color: [u8; 3], page: [u8; 3]) -> bool {
    contrast(color, page) >= LOW
}

/// The colour itself, or the shade nearest to it that can be read on all of these pages.
/// Nothing if they differ so much that no shade can.
pub fn shade(color: [u8; 3], pages: &[[u8; 3]]) -> Option<[u8; 3]> {
    const STEPS: u32 = 64;
    let mix = |to: u8, step: u32| {
        color.map(|part| {
            let sum = u32::from(part) * (STEPS - step) + u32::from(to) * step;
            // Between the two, so it always fits.
            u8::try_from(sum / STEPS).unwrap_or(to)
        })
    };
    let mut shades = (0..=STEPS).flat_map(|step| [mix(0, step), mix(u8::MAX, step)]);
    shades.find(|shade| pages.iter().all(|page| is_readable(*shade, *page)))
}

/// What to say about a colour, for a `light` and a `dark` page.
pub fn advice(color: [u8; 3], light: [u8; 3], dark: [u8; 3]) -> &'static str {
    match (is_readable(color, light), is_readable(color, dark)) {
        (true, true) => "Easy to read in light and dark.",
        (true, false) => "Hard to read in dark. Choose a lighter one.",
        (false, true) => "Hard to read in light. Choose a darker one.",
        (false, false) => "Hard to read in light and in dark.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: [u8; 3] = [255; 3];
    const BLACK: [u8; 3] = [0; 3];

    #[test]
    fn a_colour_is_read_as_people_write_it() {
        assert_eq!(parse(" #0E9f8e "), Some([0x0e, 0x9f, 0x8e]));
        assert_eq!(parse("fa0"), Some([0xff, 0xaa, 0]));
        assert_eq!(hex([0x0e, 0x9f, 0x8e]), "#0e9f8e");
        for wrong in ["", "#", "#12", "#12345g", "red", "#1234567", "äöü"] {
            assert_eq!(parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_colour_that_is_hard_to_read_gets_the_nearest_shade_that_isnt() {
        let yellow = [255, 255, 0];
        assert_eq!(shade(yellow, &[BLACK]), Some(yellow));
        let darker = shade(yellow, &[WHITE]).unwrap();
        assert!(is_readable(darker, WHITE));
        // Still a yellow, and not much darker than it has to be.
        assert!(darker[0] == darker[1] && darker[2] == 0 && darker[0] > 120);
        let blue = shade([0, 0, 90], &[BLACK, [40; 3]]).unwrap();
        assert!(blue[2] > blue[0] && is_readable(blue, [40; 3]));
        // Nothing can be read on every gray at once.
        let grays: Vec<[u8; 3]> = (0..=255).map(|gray| [gray; 3]).collect();
        assert_eq!(shade(yellow, &grays), None);
    }

    #[test]
    fn what_is_hard_to_read_is_said() {
        assert!((contrast(WHITE, BLACK) - 21.).abs() < 0.01);
        assert!((contrast(WHITE, WHITE) - 1.).abs() < 0.01);
        assert!(advice([255, 255, 0], WHITE, BLACK).contains("in light. Choose a darker"));
        assert!(advice([0, 0, 90], WHITE, BLACK).contains("in dark. Choose a lighter"));
        for (preset, name) in PRESETS {
            let color = parse(preset).unwrap();
            assert_eq!(hex(color), preset);
            assert!(advice(color, WHITE, BLACK).starts_with("Easy"), "{name}");
        }
    }
}
