//! What stands in for a picture until it is there: a few soft colors, which come with the
//! message as a [blurhash](https://github.com/woltapp/blurhash). 1.x makes them, and so does
//! 2.0. Whoever sent it could have written anything, so nothing here trusts it.

const DIGITS: &[u8; 83] =
    b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz#$%*+,-.:;=?@[]^_{|}~";
/// The longer side. It is only drawn large, and smooth.
const SIDE: u32 = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Colors {
    wide: u32,
    high: u32,
    /// Red, green and blue of each point, by rows from the top.
    points: Vec<[u8; 3]>,
}

impl Colors {
    /// As a BMP, which both systems read and nobody has to compress.
    fn file(&self) -> Vec<u8> {
        const HEAD: u32 = 54;
        // Each row ends at a multiple of four bytes.
        let row = (self.wide * 3).next_multiple_of(4);
        let size = row * self.high;
        let mut file = b"BM".to_vec();
        for number in [HEAD + size, 0, HEAD, 40, self.wide, self.high] {
            file.extend(number.to_le_bytes());
        }
        // One plane with 24 bits for each point.
        file.extend([1, 0, 24, 0]);
        for number in [0, size, 2835, 2835, 0, 0] {
            file.extend(number.to_le_bytes());
        }
        // From the last row to the first.
        for own in self.points.chunks(self.wide as usize).rev() {
            file.extend(own.iter().flat_map(|[red, green, blue]| [blue, green, red]));
            file.extend(vec![0; (row - self.wide * 3) as usize]);
        }
        file
    }
}

fn number(text: &[u8]) -> Option<u32> {
    text.iter().try_fold(0, |sum: u32, byte| {
        let digit = DIGITS.iter().position(|own| own == byte)?;
        sum.checked_mul(83)?.checked_add(digit as u32)
    })
}

fn to_light(value: u32) -> f32 {
    let value = (value & 255) as f32 / 255.;
    if value <= 0.040_45 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn to_screen(light: f32) -> u8 {
    let value = if light <= 0.003_130_8 {
        light * 12.92
    } else {
        1.055 * light.powf(1. / 2.4) - 0.055
    };
    // What is outside of that ends at its edge.
    (value * 255.).round() as u8
}

/// A small picture for `hash` as a file, in the shape of the real one. Nothing if it makes no
/// sense. Draw it as large as that one, and smooth.
pub fn stand_in(hash: &str, shape: Option<(u32, u32)>) -> Option<Vec<u8>> {
    Some(colors(hash, shape)?.file())
}

fn colors(hash: &str, shape: Option<(u32, u32)>) -> Option<Colors> {
    let hash = hash.as_bytes();
    let size = number(hash.get(..1)?)? as usize;
    let (across, down) = (size % 9 + 1, size / 9 + 1);
    if hash.len() != 4 + 2 * across * down {
        return None;
    }
    let most = (number(&hash[1..2])? + 1) as f32 / 166.;
    let average = number(&hash[2..6])?;
    let mut parts = vec![[
        to_light(average >> 16),
        to_light(average >> 8),
        to_light(average),
    ]];
    for pair in hash[6..].as_chunks::<2>().0 {
        let value = number(pair)?;
        let part = |digit: u32| {
            let from_middle = (digit as f32 - 9.) / 9.;
            from_middle * from_middle.abs() * most
        };
        parts.push([
            part(value / (19 * 19)),
            part(value / 19 % 19),
            part(value % 19),
        ]);
    }
    let (wide, high) = shape.unwrap_or((4, 3));
    let long = wide.max(high).max(1);
    let side = |length: u32| {
        let length = u64::from(length) * u64::from(SIDE) / u64::from(long);
        (length as u32).max(1)
    };
    let (wide, high) = (side(wide), side(high));
    let waves = |count: usize, length: u32| -> Vec<f32> {
        let points = (0..length).map(|at| at as f32 * std::f32::consts::PI / length as f32);
        points
            .flat_map(|at| (0..count).map(move |wave| (at * wave as f32).cos()))
            .collect()
    };
    let (columns, rows) = (waves(across, wide), waves(down, high));
    let mut points = Vec::with_capacity((wide * high) as usize);
    for row in rows.chunks(down) {
        for column in columns.chunks(across) {
            let mut sum = [0_f32; 3];
            for (at, color) in parts.iter().enumerate() {
                let weight = column[at % across] * row[at / across];
                for (sum, part) in sum.iter_mut().zip(color) {
                    *sum += part * weight;
                }
            }
            points.push(sum.map(to_screen));
        }
    }
    Some(Colors { wide, high, points })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From the example of the algorithm's own page.
    const EXAMPLE: &str = "LEHV6nWB2yk8pyo0adR*.7kCMdnj";

    #[test]
    fn it_has_the_colors_and_the_shape_of_the_picture() {
        let found = colors(EXAMPLE, Some((4000, 3000))).unwrap();
        assert_eq!((found.wide, found.high), (32, 24));
        assert_eq!(found.points.len(), 32 * 24);
        let tall = colors(EXAMPLE, Some((100, 10_000))).unwrap();
        assert_eq!((tall.wide, tall.high), (1, 32));
        // One color alone: 0x4080C0 is "00" "4-digit average".
        let digits = |mut value: u32| {
            let mut text = [0_u8; 4];
            for digit in text.iter_mut().rev() {
                *digit = DIGITS[(value % 83) as usize];
                value /= 83;
            }
            String::from_utf8(text.to_vec()).unwrap()
        };
        let plain = colors(&format!("00{}", digits(0x40_80c0)), None).unwrap();
        assert!(
            plain
                .points
                .iter()
                .all(|point| *point == [0x40, 0x80, 0xc0])
        );
    }

    #[test]
    fn the_file_is_a_picture_with_its_first_row_at_the_end() {
        let picture = Colors {
            wide: 1,
            high: 2,
            points: vec![[1, 2, 3], [4, 5, 6]],
        };
        let file = picture.file();
        assert_eq!((&file[..2], file.len()), (&b"BM"[..], 62));
        assert_eq!(file[2..6], 62_u32.to_le_bytes());
        assert_eq!(file[10..14], 54_u32.to_le_bytes());
        assert_eq!((file[18], file[22], file[28]), (1, 2, 24));
        assert_eq!(file[54..], [6, 5, 4, 0, 3, 2, 1, 0]);
        assert!(stand_in(EXAMPLE, None).is_some());
    }

    #[test]
    fn whatever_somebody_sends_does_no_harm() {
        for hash in [
            "", "0", "00", "00000", "é00000", "LEHV6n", "~~~~~~", "00 000",
        ] {
            assert_eq!(colors(hash, None), None, "{hash}");
        }
        for end in 0..EXAMPLE.len() {
            assert_eq!(colors(&EXAMPLE[..end], None), None, "{end}");
        }
        let odd = [(0, 0), (u32::MAX, 1), (1, u32::MAX)];
        for shape in odd {
            let found = colors(EXAMPLE, Some(shape)).unwrap();
            assert!(found.wide.max(found.high) <= SIDE);
        }
    }
}
