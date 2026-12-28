//! How a file is written and drawn wherever it shows up: its name, its size, and the room for
//! its picture. All three come from whoever sent it, so none of them is believed.

const NAMELESS: &str = "File without a name";
/// Longer names are shortened in their middle. File systems take 255 bytes.
const LONGEST_NAME: usize = 120;
/// No side of a picture is longer than that. Whoever says so is wrong.
const LONGEST_SIDE: u32 = 100_000;

/// The name of a file that somebody else chose, to be shown and to save it under. It is
/// one name and no path, isn't hidden, and shows its true ending on one line.
pub fn clean(name: &str) -> String {
    let harmful = |letter: char| {
        (letter.is_control() && !letter.is_whitespace())
            || matches!(letter, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            // These turn the direction of what follows, so that another ending is seen.
            || matches!(letter, '\u{61c}' | '\u{200e}' | '\u{200f}')
            || matches!(letter, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            // Nobody sees these, and many of them push the ending out of sight.
            || matches!(letter, '\u{200b}' | '\u{2060}' | '\u{feff}')
            || matches!(letter, '\u{2800}' | '\u{3164}' | '\u{ffa0}')
    };
    let name: String = name.chars().filter(|letter| !harmful(*letter)).collect();
    // The same goes for spaces and new lines.
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = name.trim_matches(|letter: char| letter == '.' || letter.is_whitespace());
    if name.is_empty() {
        return NAMELESS.into();
    }
    if name.len() <= LONGEST_NAME {
        return name.into();
    }
    // The ending says what it is, so it stays.
    let ending = name.rfind('.').map_or("", |at| &name[at..]);
    let ending = if ending.len() <= 16 { ending } else { "" };
    let mut end = LONGEST_NAME - ending.len() - '…'.len_utf8();
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…{ending}", &name[..end])
}

/// A size as both phones write it, in steps of a thousand.
pub fn size(bytes: u64) -> String {
    match bytes {
        1 => return "1 byte".into(),
        0..1000 => return format!("{bytes} bytes"),
        _ => {}
    }
    let mut unit = 1000;
    for name in ["kB", "MB", "GB"] {
        let whole = bytes.saturating_add(unit / 2) / unit;
        if whole < 1000 || name == "GB" {
            let tenths = bytes.saturating_mul(10).saturating_add(unit / 2) / unit;
            return if tenths < 100 && !tenths.is_multiple_of(10) {
                format!("{}.{} {name}", tenths / 10, tenths % 10)
            } else {
                format!("{whole} {name}")
            };
        }
        unit *= 1000;
    }
    unreachable!("the last unit takes everything")
}

/// Reads `1280x720`. The uploader measured it, so it can be anything.
pub fn shape(text: &str) -> Option<(u32, u32)> {
    let (width, height) = text.split_once('x')?;
    let side = |text: &str| {
        let side = text.parse().ok()?;
        (1..=LONGEST_SIDE).contains(&side).then_some(side)
    };
    Some((side(width)?, side(height)?))
}

/// How large a picture is drawn in a row that is `width` wide, and at most `highest` high.
/// A small one isn't made larger, and a very long one keeps a side that a finger can hit.
pub fn fit((wide, high): (u32, u32), width: f32, highest: f32, least: f32) -> (f32, f32) {
    let (wide, high) = (wide as f32, high as f32);
    let scale = (width / wide).min(highest / high).min(1.);
    let side = |length: f32, most: f32| (length * scale).max(least).min(most);
    (side(wide, width), side(high, highest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_never_a_path_and_shows_its_true_ending() {
        let names = [
            ("../../etc/passwd", "etcpasswd"),
            (".hidden", "hidden"),
            ("bill\u{202e}fdp.exe", "billfdp.exe"),
            ("a\nb\u{2028}c.txt", "a b c.txt"),
            ("photo.jpg \u{2800}  \u{3000} .exe", "photo.jpg .exe"),
            ("Größe 😀.txt", "Größe 😀.txt"),
            ("..", NAMELESS),
            ("", NAMELESS),
        ];
        for (name, cleaned) in names {
            assert_eq!(clean(name), cleaned, "{name:?}");
        }
        let long = clean(&format!("{}.pdf", "ä".repeat(200)));
        assert!(
            long.len() <= LONGEST_NAME && long.ends_with("….pdf"),
            "{long}"
        );
        let odd = clean(&"ä.".repeat(200));
        assert!(odd.len() <= LONGEST_NAME, "{odd}");
    }

    #[test]
    fn sizes_are_short() {
        let sizes = [
            (0, "0 bytes"),
            (1, "1 byte"),
            (999, "999 bytes"),
            (1000, "1 kB"),
            (1449, "1.4 kB"),
            (999_499, "999 kB"),
            (999_500, "1 MB"),
            (25_000_000, "25 MB"),
            (3_200_000_000, "3.2 GB"),
        ];
        for (bytes, text) in sizes {
            assert_eq!(size(bytes), text);
        }
        assert!(size(u64::MAX).ends_with(" GB"));
    }

    #[test]
    fn only_a_shape_that_can_be_true_is_used() {
        assert_eq!(shape("3x2"), Some((3, 2)));
        for wrong in ["", "3", "0x5", "-1x5", "3x2x1", "999999999x1"] {
            assert_eq!(shape(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_picture_fits_and_a_finger_can_hit_it() {
        assert_eq!(fit((600, 300), 300., 400., 48.), (300., 150.));
        assert_eq!(fit((300, 800), 300., 400., 48.), (150., 400.));
        assert_eq!(fit((100, 100), 300., 400., 48.), (100., 100.));
        assert_eq!(fit((100_000, 1), 300., 400., 48.), (300., 48.));
    }
}
