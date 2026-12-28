//! What is in a file of sound or video, by its bytes. Its name and its type come from whoever
//! sent it, and mean nothing. Only what is known here ever reaches the player of the system:
//! never a playlist, and no film that takes a part of itself from somewhere else.

use std::io::{self, Read, Seek, SeekFrom};

/// The part that describes a film. Hours of film need a few megabytes.
const MOST: u64 = 48 * 1024 * 1024;
/// A film in parts has many boxes, but not more than this.
const BOXES: usize = 100_000;
/// What describes the tracks of other files stands at their beginning.
const START: u64 = 64 * 1024;

/// How far a picture has to be turned to stand upright, clockwise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Turn {
    #[default]
    None,
    Quarter,
    Half,
    ThreeQuarters,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kind {
    /// What a file like this is called at its end, for the system's player.
    pub ending: &'static str,
    /// Whether there is a picture. It is only a guess until the player has the file.
    pub is_film: bool,
    /// How its picture and its sound are stored, in the words that people know.
    pub codecs: Vec<&'static str>,
    pub turn: Turn,
    /// As it is stored, before it is turned.
    pub stored: Option<(u32, u32)>,
}

impl Kind {
    fn of(ending: &'static str, codecs: Vec<&'static str>) -> Self {
        Self {
            ending,
            is_film: codecs.iter().any(|codec| FILMS.contains(codec)),
            codecs,
            turn: Turn::None,
            stored: None,
        }
    }

    /// How wide and high its picture is once it stands upright.
    pub fn upright(&self) -> Option<(u32, u32)> {
        let (wide, high) = self.stored?;
        Some(match self.turn {
            Turn::None | Turn::Half => (wide, high),
            Turn::Quarter | Turn::ThreeQuarters => (high, wide),
        })
    }

    /// For "nothing here plays …".
    pub fn words(&self) -> String {
        match self.codecs.as_slice() {
            [] => format!("{} files", self.ending.to_uppercase()),
            [one] => (*one).to_owned(),
            [first @ .., last] => format!("{} and {last}", first.join(", ")),
        }
    }
}

/// Why a file isn't given to a player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Neither sound nor video that is known here.
    Unknown,
    /// It says that a part of it is somewhere else.
    Elsewhere,
    /// It can't be read.
    Unread,
}

const FILMS: [&str; 9] = [
    "H.264 video",
    "H.265 video",
    "AV1 video",
    "VP8 video",
    "VP9 video",
    "Theora video",
    "MPEG-4 video",
    "ProRes video",
    "Motion JPEG video",
];

/// By the names in MP4 and QuickTime files.
fn by_code(code: &[u8]) -> Option<&'static str> {
    Some(match code {
        b"avc1" | b"avc3" => "H.264 video",
        b"hvc1" | b"hev1" | b"dvh1" | b"dvhe" => "H.265 video",
        b"av01" => "AV1 video",
        b"vp08" => "VP8 video",
        b"vp09" => "VP9 video",
        b"mp4v" => "MPEG-4 video",
        b"apch" | b"apcn" | b"apcs" | b"apco" | b"ap4h" | b"ap4x" => "ProRes video",
        b"jpeg" | b"mjpa" | b"mjpb" => "Motion JPEG video",
        b"mp4a" => "AAC sound",
        b"Opus" => "Opus sound",
        b"alac" => "Apple Lossless sound",
        b"fLaC" => "FLAC sound",
        b".mp3" => "MP3 sound",
        b"samr" | b"sawb" => "AMR sound",
        b"ac-3" | b"ec-3" => "Dolby sound",
        _ => return None,
    })
}

/// By the names in WebM and Matroska files.
const IN_WEBM: [(&[u8], &str); 11] = [
    (b"V_VP8", "VP8 video"),
    (b"V_VP9", "VP9 video"),
    (b"V_AV1", "AV1 video"),
    (b"V_MPEG4/ISO/AVC", "H.264 video"),
    (b"V_MPEGH/ISO/HEVC", "H.265 video"),
    (b"A_OPUS", "Opus sound"),
    (b"A_VORBIS", "Vorbis sound"),
    (b"A_AAC", "AAC sound"),
    (b"A_FLAC", "FLAC sound"),
    (b"A_MPEG/L3", "MP3 sound"),
    (b"A_AC3", "Dolby sound"),
];
const IN_OGG: [(&[u8], &str); 5] = [
    (b"\x80theora", "Theora video"),
    (b"OpusHead", "Opus sound"),
    (b"\x01vorbis", "Vorbis sound"),
    (b"\x7fFLAC", "FLAC sound"),
    (b"Speex   ", "Speex sound"),
];

fn named(start: &[u8], names: &[(&[u8], &'static str)]) -> Vec<&'static str> {
    let has = |name: &[u8]| start.windows(name.len()).any(|some| some == name);
    let found = names.iter().filter(|(name, _)| has(name));
    found.map(|(_, codec)| *codec).collect()
}

/// Looks at a whole file.
///
/// # Errors
///
/// Why no player gets it.
pub fn look_at(file: &mut (impl Read + Seek)) -> Result<Kind, Refused> {
    kind(file).unwrap_or(Err(Refused::Unread))
}

fn kind(file: &mut (impl Read + Seek)) -> io::Result<Result<Kind, Refused>> {
    file.seek(SeekFrom::Start(0))?;
    let mut start = vec![];
    file.by_ref().take(START).read_to_end(&mut start)?;
    let begins = |with: &[u8]| start.starts_with(with);
    let at = |from: usize, with: &[u8]| start.get(from..).is_some_and(|x| x.starts_with(with));
    let found = if begins(&[0x1a, 0x45, 0xdf, 0xa3]) {
        let is_webm = start.windows(4).any(|some| some == b"webm");
        let ending = if is_webm { "webm" } else { "mkv" };
        Kind::of(ending, named(&start, &IN_WEBM))
    } else if begins(b"OggS") {
        Kind::of("ogg", named(&start, &IN_OGG))
    } else if begins(b"RIFF") && at(8, b"WAVE") {
        Kind::of("wav", vec!["WAV sound"])
    } else if begins(b"fLaC") {
        Kind::of("flac", vec!["FLAC sound"])
    } else if begins(b"FORM") && (at(8, b"AIFF") || at(8, b"AIFC")) {
        Kind::of("aiff", vec!["AIFF sound"])
    } else if begins(b"caff") {
        Kind::of("caf", vec!["CAF sound"])
    } else if begins(b"#!AMR") {
        Kind::of("amr", vec!["AMR sound"])
    } else if at(4, b"ftyp") || at(4, b"moov") || at(4, b"mdat") || at(4, b"wide") {
        return film(file);
    } else if begins(b"ID3") {
        Kind::of("mp3", vec!["MP3 sound"])
    } else if let [0xff, second, ..] = start.as_slice() {
        // The bits after the mark name the layer, and AAC has none.
        match (second & 0xf6 == 0xf0, second & 0xe0 == 0xe0, second & 0x06) {
            (true, ..) => Kind::of("aac", vec!["AAC sound"]),
            (_, true, 2 | 4 | 6) => Kind::of("mp3", vec!["MP3 sound"]),
            _ => return Ok(Err(Refused::Unknown)),
        }
    } else {
        return Ok(Err(Refused::Unknown));
    };
    Ok(Ok(found))
}

fn number(bytes: &[u8], at: usize) -> Option<u32> {
    let four = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes(four.try_into().ok()?))
}

/// The boxes in this one, by their names. It ends at the first one that makes no sense.
fn boxes(mut rest: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let name = rest.get(4..8)?;
        let (from, size) = match number(rest, 0)? {
            0 => (8, rest.len()),
            1 => {
                let size = (u64::from(number(rest, 8)?) << 32) | u64::from(number(rest, 12)?);
                (16, usize::try_from(size).ok()?)
            }
            size => (8, usize::try_from(size).ok()?),
        };
        let inside = rest.get(from..size)?;
        rest = &rest[size..];
        Some((name, inside))
    })
}

fn inside<'a>(bytes: &'a [u8], name: &'a [u8]) -> impl Iterator<Item = &'a [u8]> {
    let named = boxes(bytes).filter(move |(own, _)| *own == name);
    named.map(|(_, inside)| inside)
}

/// MP4 and QuickTime: boxes in boxes. What a player follows is in `moov`.
fn film(file: &mut (impl Read + Seek)) -> io::Result<Result<Kind, Refused>> {
    let end = file.seek(SeekFrom::End(0))?;
    let mut found = Kind::of("mp4", vec![]);
    let (mut at, mut described) = (0_u64, false);
    for _ in 0..BOXES {
        if end - at < 8 {
            break;
        }
        file.seek(SeekFrom::Start(at))?;
        let mut head = vec![];
        file.by_ref().take(16).read_to_end(&mut head)?;
        let (from, size) = match (number(&head, 0), number(&head, 8), number(&head, 12)) {
            (Some(0), ..) => (8, end - at),
            (Some(1), Some(high), Some(low)) => (16, (u64::from(high) << 32) | u64::from(low)),
            (Some(size), ..) => (8, u64::from(size)),
            _ => break,
        };
        if size < from || size > end - at {
            // The last one can be cut off. What a player would make of it, nobody knows.
            break;
        }
        let name = head.get(4..8).unwrap_or_default();
        if name == b"ftyp" {
            let brand = head.get(8..12).unwrap_or_default();
            match brand {
                b"qt  " => found.ending = "mov",
                b"M4A " | b"M4B " => found.ending = "m4a",
                // Pictures come in the same boxes.
                b"heic" | b"heix" | b"mif1" | b"msf1" | b"avif" | b"avis" | b"crx " => {
                    return Ok(Err(Refused::Unknown));
                }
                _ => {}
            }
        }
        if name == b"moov" {
            if size > MOST {
                return Ok(Err(Refused::Unknown));
            }
            file.seek(SeekFrom::Start(at + from))?;
            let mut moov = vec![];
            file.by_ref().take(size - from).read_to_end(&mut moov)?;
            if let Err(refused) = describe(&moov, &mut found) {
                return Ok(Err(refused));
            }
            described = true;
        }
        at += size;
    }
    found.is_film = found.codecs.iter().any(|codec| FILMS.contains(codec));
    Ok(if described {
        Ok(found)
    } else {
        Err(Refused::Unknown)
    })
}

fn describe(moov: &[u8], found: &mut Kind) -> Result<(), Refused> {
    for (name, _) in boxes(moov) {
        match name {
            // A film that only names other films.
            b"rmra" => return Err(Refused::Elsewhere),
            // Its description is packed, so nobody can say what is in it.
            b"cmov" => return Err(Refused::Unknown),
            _ => {}
        }
    }
    for track in inside(moov, b"trak") {
        let mut is_film = false;
        for media in inside(track, b"mdia").flat_map(|media| inside(media, b"minf")) {
            for place in inside(media, b"dinf").flat_map(|places| inside(places, b"dref")) {
                let entries = place.get(8..).unwrap_or_default();
                // The last bit says that it is in this file.
                let here =
                    |(_, entry): (&[u8], &[u8])| number(entry, 0).is_some_and(|x| x & 1 == 1);
                if !boxes(entries).all(here) {
                    return Err(Refused::Elsewhere);
                }
            }
            for table in inside(media, b"stbl").flat_map(|table| inside(table, b"stsd")) {
                for (code, _) in boxes(table.get(8..).unwrap_or_default()) {
                    let Some(codec) = by_code(code) else { continue };
                    is_film |= FILMS.contains(&codec);
                    if !found.codecs.contains(&codec) {
                        found.codecs.push(codec);
                    }
                }
            }
        }
        if let Some(head) = inside(track, b"tkhd").next().filter(|_| is_film) {
            (found.turn, found.stored) = shape(head);
        }
    }
    // The picture first, as people say it.
    found.codecs.sort_by_key(|codec| !FILMS.contains(codec));
    Ok(())
}

/// How a track is turned, and how large it is before that.
fn shape(head: &[u8]) -> (Turn, Option<(u32, u32)>) {
    // Newer ones have longer times before it.
    let matrix = if head.first() == Some(&1) { 52 } else { 40 };
    let sign = |at: usize| number(head, matrix + at * 4).map_or(0, |x| x.cast_signed().signum());
    let turn = match (sign(0), sign(1), sign(3), sign(4)) {
        (0, 1, -1, 0) => Turn::Quarter,
        (-1, 0, 0, -1) => Turn::Half,
        (0, -1, 1, 0) => Turn::ThreeQuarters,
        _ => Turn::None,
    };
    let side = |at: usize| number(head, matrix + 36 + at * 4).map(|side| side >> 16);
    let stored = side(0).zip(side(1));
    (turn, stored.filter(|(wide, high)| *wide > 0 && *high > 0))
}

/// Files for tests, made here.
#[cfg(any(test, feature = "fixtures"))]
pub mod samples {
    fn boxed(name: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
        let inside = parts.concat();
        let size = u32::try_from(inside.len() + 8).unwrap_or(u32::MAX);
        [&size.to_be_bytes()[..], name, &inside].concat()
    }

    /// The description of a film, whose picture is somewhere else if `flags` is 0.
    pub fn film(codec: &[u8; 4], flags: u8, turned: bool) -> Vec<u8> {
        let one = 0x1_0000_i32;
        let matrix = if turned {
            [0, one, 0, -one, 0, 0, 0, 0, 0x4000_0000]
        } else {
            [one, 0, 0, 0, one, 0, 0, 0, 0x4000_0000]
        };
        let matrix: Vec<u8> = matrix.into_iter().flat_map(i32::to_be_bytes).collect();
        let sides = [(640_u32 << 16).to_be_bytes(), (360_u32 << 16).to_be_bytes()].concat();
        let head = boxed(b"tkhd", &[&[0; 40], &matrix, &sides]);
        let count: [u8; 8] = [0, 0, 0, 0, 0, 0, 0, 1];
        let place = boxed(b"url ", &[&[0, 0, 0, flags]]);
        let places = boxed(b"dinf", &[&boxed(b"dref", &[&count, &place])]);
        let table = |codec| {
            boxed(
                b"stbl",
                &[&boxed(b"stsd", &[&count, &boxed(codec, &[&[0; 78]])])],
            )
        };
        let track = |head: &[u8], codec| {
            let media = boxed(b"minf", &[&places, &table(codec)]);
            boxed(b"trak", &[head, &boxed(b"mdia", &[&media])])
        };
        let tracks = [track(&[], b"mp4a"), track(&head, codec)].concat();
        let kind = boxed(b"ftyp", &[b"isom", &[0; 4]]);
        [
            kind,
            boxed(b"mdat", &[&[7; 32]]),
            boxed(b"moov", &[&tracks]),
        ]
        .concat()
    }

    /// One that is at least this long, and describes itself only at its end.
    pub fn long_film(size: usize) -> Vec<u8> {
        // Its first two boxes go, for longer ones.
        let film = film(b"avc1", 1, false);
        let kind = boxed(b"ftyp", &[b"isom", &[0; 4]]);
        let rest = &film[kind.len() + 40..];
        [&kind[..], &boxed(b"mdat", &[&vec![7; size]]), rest].concat()
    }

    /// A quarter of a second of silence.
    pub fn silence() -> Vec<u8> {
        let samples = [0_u8; 4_000];
        let rate = 8_000_u32;
        let mut file = b"RIFF".to_vec();
        file.extend((36 + samples.len() as u32).to_le_bytes());
        file.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        file.extend(rate.to_le_bytes());
        file.extend((rate * 2).to_le_bytes());
        file.extend(b"\x02\0\x10\0data");
        file.extend((samples.len() as u32).to_le_bytes());
        file.extend(samples);
        file
    }

    /// A film that only names another one.
    pub fn reference() -> Vec<u8> {
        let place = boxed(
            b"rdrf",
            &[&[0; 4], b"url ", b"https://example.org/film.mov"],
        );
        let film = boxed(b"rmra", &[&boxed(b"rmda", &[&place])]);
        [
            boxed(b"ftyp", &[b"qt  ", &[0; 4]]),
            boxed(b"moov", &[&film]),
        ]
        .concat()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn of(bytes: &[u8]) -> Result<Kind, Refused> {
        kind(&mut Cursor::new(bytes)).unwrap()
    }

    #[test]
    fn a_film_says_what_is_in_it() {
        let film = of(&samples::film(b"hvc1", 1, true)).unwrap();
        assert_eq!((film.ending, film.is_film), ("mp4", true));
        assert_eq!(film.words(), "H.265 video and AAC sound");
        assert_eq!((film.turn, film.stored), (Turn::Quarter, Some((640, 360))));
        assert_eq!(film.upright(), Some((360, 640)));
        let film = of(&samples::film(b"avc1", 1, false)).unwrap();
        assert_eq!(film.turn, Turn::None);
    }

    #[test]
    fn nothing_that_leads_elsewhere_reaches_a_player() {
        assert_eq!(
            of(&samples::film(b"avc1", 0, false)),
            Err(Refused::Elsewhere)
        );
        assert_eq!(of(&samples::reference()), Err(Refused::Elsewhere));
        for list in [
            "#EXTM3U\nhttps://example.org/a.ts\n",
            "[playlist]\nFile1=https://example.org/a.mp3\n",
            "<smil><body><video src=\"https://example.org/a\"/></body></smil>",
            "<?xml version=\"1.0\"?><MPD><BaseURL>https://example.org</BaseURL></MPD>",
            "",
        ] {
            assert_eq!(of(list.as_bytes()), Err(Refused::Unknown), "{list}");
        }
        // Windows Media files can name an address to open.
        assert_eq!(
            of(&[0x30, 0x26, 0xb2, 0x75, 0x8e, 0x66]),
            Err(Refused::Unknown)
        );
    }

    #[test]
    fn sounds_are_known_by_their_first_bytes() {
        let ending = |bytes: &[u8]| of(bytes).unwrap().ending;
        assert_eq!(ending(&samples::silence()), "wav");
        assert_eq!(ending(b"ID3\x04"), "mp3");
        assert_eq!(ending(&[0xff, 0xfb, 0x90]), "mp3");
        assert_eq!(ending(&[0xff, 0xf1, 0x50]), "aac");
        let voice = of(b"OggS\0\x02\0\0\0\0\0\0\0\0OpusHead\x01").unwrap();
        assert_eq!((voice.ending, voice.is_film), ("ogg", false));
        assert_eq!(voice.words(), "Opus sound");
        let film = of(b"\x1a\x45\xdf\xa3\x42\x82\x84webm\x86\x85V_VP9\x86\x86A_OPUS").unwrap();
        assert_eq!((film.ending, film.is_film), ("webm", true));
        assert_eq!(film.words(), "VP9 video and Opus sound");
        // A photo is no sound.
        assert_eq!(of(&[0xff, 0xd8, 0xff, 0xe0]), Err(Refused::Unknown));
    }

    #[test]
    fn broken_files_end_quietly() {
        let film = samples::film(b"avc1", 1, false);
        for end in 0..film.len() {
            let _ = of(&film[..end]);
        }
        for at in 0..film.len() {
            for with in [0, 1, 0x7f, 0xff] {
                let mut film = film.clone();
                film[at] = with;
                let _ = of(&film);
            }
        }
    }
}
