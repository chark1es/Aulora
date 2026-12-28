//! A film and a sound for the offline demo, made here from numbers. So nobody has to ask whose
//! they are, and the app carries no file for them.
//!
//! The film is H.264 without any compression: each second begins with a whole picture, and the
//! others say that nothing has moved. Every player of a phone can read that.

const WIDE: u32 = 128;
const HIGH: u32 = 96;
/// Pictures in a second, and seconds.
const PICTURES: u32 = 10;
const SECONDS: u32 = 30;
/// Each side of a block, by which H.264 goes.
const BLOCK: u32 = 16;
/// In a second of the sound.
const SAMPLES: u32 = 8_000;

/// Writes numbers of any length one after the other, as H.264 has them.
#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    /// How many are used of the last byte. Zero means all.
    used: u32,
}

impl Bits {
    fn put(&mut self, length: u32, value: u32) {
        for at in (0..length).rev() {
            if self.used == 0 {
                self.bytes.push(0);
            }
            let bit = ((value >> at) & 1) as u8;
            if let Some(last) = self.bytes.last_mut() {
                *last |= bit << (7 - self.used);
            }
            self.used = (self.used + 1) % 8;
        }
    }

    /// A small number takes little room.
    fn small(&mut self, value: u32) {
        let value = value + 1;
        let length = u32::BITS - value.leading_zeros();
        self.put(length - 1, 0);
        self.put(length, value);
    }

    fn all_small(&mut self, values: &[u32]) {
        for value in values {
            self.small(*value);
        }
    }

    fn end(mut self) -> Vec<u8> {
        self.put(1, 1);
        self.bytes
    }
}

/// How bright a point is, and its blue and red. The sun rises over a dark field.
fn point(x: u32, y: u32, second: u32) -> [u8; 3] {
    let sun = 90 - 3 * second;
    let away = x.abs_diff(64).pow(2) + y.abs_diff(sun).pow(2);
    let [light, blue, red] = if y >= 80 {
        [60, 110, 130]
    } else if away <= 196 {
        [210, 60, 170]
    } else {
        [90 + 3 * second + y / 2, 140, 115 + second]
    };
    // None is ever zero, or a player would take it for the beginning of something else.
    [light as u8, blue as u8, red as u8]
}

fn whole_picture(second: u32) -> Vec<u8> {
    let mut bits = Bits::default();
    bits.put(8, 0x65);
    bits.all_small(&[0, 7, 0]);
    bits.put(4, 0);
    bits.small(second % 2);
    bits.put(2, 0);
    bits.all_small(&[0, 1]);
    for top in (0..HIGH).step_by(BLOCK as usize) {
        for left in (0..WIDE).step_by(BLOCK as usize) {
            // A block without compression begins at a whole byte.
            bits.small(25);
            bits.used = 0;
            for (part, step) in [(0, 1), (1, 2), (2, 2)] {
                for y in (0..BLOCK).step_by(step) {
                    for x in (0..BLOCK).step_by(step) {
                        bits.bytes.push(point(left + x, top + y, second)[part]);
                    }
                }
            }
        }
    }
    bits.end()
}

/// The same picture once more. `number` counts from the last whole one.
fn same_picture(number: u32) -> Vec<u8> {
    let mut bits = Bits::default();
    bits.put(8, 0x41);
    bits.all_small(&[0, 5, 0]);
    bits.put(4, number);
    bits.put(3, 0);
    bits.all_small(&[0, 1, WIDE * HIGH / BLOCK / BLOCK]);
    bits.end()
}

/// What a player has to know before the first picture.
fn about() -> [Vec<u8>; 2] {
    let mut size = Bits::default();
    for byte in [0x67, 66, 0xc0, 20] {
        size.put(8, byte);
    }
    size.all_small(&[0, 0, 2, 1]);
    size.put(1, 0);
    size.all_small(&[WIDE / BLOCK - 1, HIGH / BLOCK - 1]);
    size.put(4, 0b1100);
    let mut way = Bits::default();
    way.put(8, 0x68);
    way.all_small(&[0, 0]);
    way.put(2, 0);
    way.all_small(&[0, 0, 0]);
    way.put(3, 0);
    way.all_small(&[0, 0, 0]);
    way.put(3, 0b100);
    [size.end(), way.end()]
}

fn words(all: &[u32]) -> Vec<u8> {
    all.iter().flat_map(|word| word.to_be_bytes()).collect()
}

fn halves(all: &[u16]) -> Vec<u8> {
    all.iter().flat_map(|half| half.to_be_bytes()).collect()
}

fn boxed(name: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let inside = parts.concat();
    [&words(&[inside.len() as u32 + 8])[..], name, &inside].concat()
}

/// `at` is where the first picture begins in the file.
fn description(pictures: &[Vec<u8>], at: u32) -> Vec<u8> {
    const LONG: u32 = PICTURES * SECONDS;
    // Upright, and as large as it is.
    let matrix = words(&[0x1_0000, 0, 0, 0, 0x1_0000, 0, 0, 0, 0x4000_0000]);
    let [size, way] = about();
    let how = boxed(
        b"avcC",
        &[
            &[1, 66, 0xc0, 20, 0xff, 0xe1],
            &halves(&[size.len() as u16]),
            &size,
            &[1],
            &halves(&[way.len() as u16]),
            &way,
        ],
    );
    let codec = boxed(
        b"avc1",
        &[
            &words(&[0]),
            &halves(&[0, 1]),
            &[0; 16],
            &halves(&[WIDE as u16, HIGH as u16]),
            &words(&[0x48_0000, 0x48_0000, 0]),
            &halves(&[1]),
            &[0; 32],
            &halves(&[24, 0xffff]),
            &how,
        ],
    );
    let wholes: Vec<u32> = (0..SECONDS).map(|second| 1 + PICTURES * second).collect();
    let sizes: Vec<u32> = pictures.iter().map(|own| own.len() as u32).collect();
    let table = boxed(
        b"stbl",
        &[
            &boxed(b"stsd", &[&words(&[0, 1]), &codec]),
            &boxed(b"stts", &[&words(&[0, 1, LONG, 1])]),
            &boxed(b"stss", &[&words(&[0, SECONDS]), &words(&wholes)]),
            &boxed(b"stsc", &[&words(&[0, 1, 1, LONG, 1])]),
            &boxed(b"stsz", &[&words(&[0, 0, LONG]), &words(&sizes)]),
            &boxed(b"stco", &[&words(&[0, 1, at])]),
        ],
    );
    let here = boxed(b"url ", &[&words(&[1])]);
    let places = boxed(b"dinf", &[&boxed(b"dref", &[&words(&[0, 1]), &here])]);
    let inside = boxed(
        b"minf",
        &[&boxed(b"vmhd", &[&words(&[1, 0, 0])]), &places, &table],
    );
    let media = boxed(
        b"mdia",
        &[
            &boxed(
                b"mdhd",
                &[&words(&[0, 0, 0, PICTURES, LONG]), &halves(&[0x55c4, 0])],
            ),
            &boxed(b"hdlr", &[&words(&[0, 0]), b"vide", &[0; 13]]),
            &inside,
        ],
    );
    let head = boxed(
        b"tkhd",
        &[
            &words(&[3, 0, 0, 1, 0, LONG, 0, 0, 0, 0]),
            &matrix,
            &words(&[WIDE << 16, HIGH << 16]),
        ],
    );
    let film = boxed(
        b"mvhd",
        &[
            &words(&[0, 0, 0, PICTURES, LONG, 0x1_0000]),
            &halves(&[0x100, 0]),
            &words(&[0, 0]),
            &matrix,
            &[0; 24],
            &words(&[2]),
        ],
    );
    boxed(b"moov", &[&film, &boxed(b"trak", &[&head, &media])])
}

/// Half a minute as an MP4, without sound.
pub fn film() -> Vec<u8> {
    let pictures: Vec<Vec<u8>> = (0..PICTURES * SECONDS)
        .map(|at| {
            let picture = match at % PICTURES {
                0 => whole_picture(at / PICTURES),
                number => same_picture(number),
            };
            [words(&[picture.len() as u32]), picture].concat()
        })
        .collect();
    let kind = boxed(b"ftyp", &[b"isom", &words(&[0x200]), b"isomavc1"]);
    // It is as long wherever the pictures begin.
    let before = kind.len() + description(&pictures, 0).len() + 8;
    let about = description(&pictures, before as u32);
    [kind, about, boxed(b"mdat", &[&pictures.concat()])].concat()
}

/// Half a minute of a quiet tone that comes and goes, as a WAV.
pub fn sound() -> Vec<u8> {
    const TONE: i32 = 220;
    let rate = SAMPLES as i32;
    let long = SAMPLES * SECONDS * 2;
    let mut file = b"RIFF".to_vec();
    file.extend((36 + long).to_le_bytes());
    file.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    file.extend(SAMPLES.to_le_bytes());
    file.extend((SAMPLES * 2).to_le_bytes());
    file.extend(b"\x02\0\x10\0data");
    file.extend(long.to_le_bytes());
    for at in 0..rate * SECONDS as i32 {
        // Both go up and down between zero and half a second.
        let wave = (at * TONE % rate - rate / 2).abs() - rate / 4;
        let swell = rate - (at % (2 * rate) - rate).abs();
        let sample = wave * swell / rate;
        file.extend((sample as i16).to_le_bytes());
    }
    file
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_media_kind::kind;
    use std::io::Cursor;

    /// The checksum of PNG and ZIP files.
    fn checksum(bytes: &[u8]) -> u32 {
        let sum = bytes.iter().fold(u32::MAX, |sum, byte| {
            (0..8).fold(sum ^ u32::from(*byte), |sum, _| {
                (sum >> 1) ^ (0xedb8_8320 * (sum & 1))
            })
        });
        !sum
    }

    const FILM_SIZE: usize = 560_464;
    const FILM_SUM: u32 = 0xcecb_3aff;

    /// FFmpeg has decoded a film with this sum, and every point was as it is meant here.
    #[test]
    fn the_film_is_the_one_that_a_player_has_shown() {
        let film = film();
        assert_eq!((film.len(), checksum(&film)), (FILM_SIZE, FILM_SUM));
        let found = kind(&mut Cursor::new(film)).unwrap().unwrap();
        assert_eq!(
            (found.ending, found.words().as_str()),
            ("mp4", "H.264 video")
        );
        assert_eq!(found.upright(), Some((WIDE, HIGH)));
    }

    #[test]
    fn the_sound_is_quiet_and_as_long_as_it_says() {
        let sound = sound();
        let found = kind(&mut Cursor::new(&sound)).unwrap().unwrap();
        assert_eq!((found.ending, found.is_film), ("wav", false));
        assert_eq!(sound.len(), 44 + 2 * (SAMPLES * SECONDS) as usize);
        let samples = sound[44..].as_chunks::<2>().0;
        let loudest = samples.iter().map(|own| i16::from_le_bytes(*own).abs());
        assert_eq!(loudest.max(), Some(2_000));
    }
}
