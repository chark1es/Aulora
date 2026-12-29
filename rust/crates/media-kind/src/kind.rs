//! What is in a file of sound or video, by its bytes. Its name and its type come from whoever
//! sent it, and mean nothing. Only what is known here ever reaches the player of the system:
//! never a playlist, and no film that takes a part of itself from somewhere else.

use std::io::{self, Read, Seek, SeekFrom};

/// The part that describes a film. Hours of film need a few megabytes.
const MOST: u64 = 48 * 1024 * 1024;
/// A film in parts has many boxes, but not more than this.
const BOXES: usize = 100_000;
/// The list of the tracks in a WebM file. Real ones have a few hundred bytes.
const LIST: u64 = 4 * 1024 * 1024;
/// What describes the sound of other files stands at their beginning.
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

/// A track with pictures whose codec has no name here. The player finds out what it is.
const OTHER: &str = "an unknown kind of video";
const FILMS: [&str; 10] = [
    "H.264 video",
    "H.265 video",
    "AV1 video",
    "VP8 video",
    "VP9 video",
    "Theora video",
    "MPEG-4 video",
    "ProRes video",
    "Motion JPEG video",
    OTHER,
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

/// By the names in WebM and Matroska files, which can go on with a profile.
const IN_WEBM: [(&[u8], &str); 12] = [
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
    (b"A_EAC3", "Dolby sound"),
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
        return webm(file);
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

// In WebM and Matroska files.
const DOC_TYPE: u32 = 0x4282;
const SEGMENT: u32 = 0x1853_8067;
const SEEK_HEAD: u32 = 0x114d_9b74;
const SEEK: u32 = 0x4dbb;
const SEEK_ID: u32 = 0x53ab;
const SEEK_POSITION: u32 = 0x53ac;
const TRACKS: u32 = 0x1654_ae6b;
const CLUSTER: u32 = 0x1f43_b675;
const TRACK: u32 = 0xae;
const TRACK_TYPE: u32 = 0x83;
const CODEC: u32 = 0x86;

/// An element of such a file. Without an end it was written before anybody knew its length.
struct Element {
    id: u32,
    body: u64,
    end: Option<u64>,
}

/// What an element begins with: its number, its length if that is known, and how many bytes both
/// take.
fn element_head(bytes: &[u8]) -> Option<(u32, Option<u64>, usize)> {
    let wide = bytes.first()?.leading_zeros() as usize + 1;
    if wide > 4 {
        return None;
    }
    let id = bytes.get(..wide)?.iter();
    let id = id.fold(0, |id, byte| (id << 8) | u32::from(*byte));
    let first = *bytes.get(wide)?;
    let long = first.leading_zeros() as usize + 1;
    if long > 8 {
        return None;
    }
    let first = u64::from(first) & ((1_u64 << (8 - long)) - 1);
    let rest = bytes.get(wide + 1..wide + long)?.iter();
    let length = rest.fold(first, |length, byte| (length << 8) | u64::from(*byte));
    let is_known = length != (1_u64 << (7 * long)) - 1;
    Some((id, is_known.then_some(length), wide + long))
}

/// The element that begins here. Nothing at the end, or if it makes no sense.
fn element(file: &mut (impl Read + Seek), at: u64, limit: u64) -> io::Result<Option<Element>> {
    if at >= limit {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(at))?;
    let mut head = vec![];
    file.by_ref()
        .take((limit - at).min(12))
        .read_to_end(&mut head)?;
    Ok(element_head(&head).map(|(id, length, size)| {
        let body = at + size as u64;
        let end = length.map(|length| body.saturating_add(length));
        Element { id, body, end }
    }))
}

/// All that a short element holds. Nothing if it isn't short.
fn held(file: &mut (impl Read + Seek), own: &Element) -> io::Result<Option<Vec<u8>>> {
    let Some(size) = own
        .end
        .map(|end| end - own.body)
        .filter(|size| *size <= LIST)
    else {
        return Ok(None);
    };
    file.seek(SeekFrom::Start(own.body))?;
    let mut held = vec![];
    file.by_ref().take(size).read_to_end(&mut held)?;
    Ok(Some(held))
}

/// The elements in this one, by their numbers. It ends at the first one that makes no sense.
fn elements(mut rest: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    std::iter::from_fn(move || {
        let (id, length, size) = element_head(rest)?;
        let end = size.checked_add(usize::try_from(length?).ok()?)?;
        let inside = rest.get(size..end)?;
        rest = &rest[end..];
        Some((id, inside))
    })
}

fn of_number(bytes: &[u8], number: u32) -> Option<&[u8]> {
    let mut all = elements(bytes);
    all.find_map(|(id, inside)| (id == number).then_some(inside))
}

/// Where the list of the tracks stands, as the index says, counted from the start of the segment.
fn told(index: &[u8]) -> Option<u64> {
    let seeks = elements(index).filter(|(id, _)| *id == SEEK);
    let mut seeks = seeks.map(|(_, seek)| seek);
    let seek =
        seeks.find(|seek| of_number(seek, SEEK_ID).is_some_and(|id| id == TRACKS.to_be_bytes()))?;
    let place = of_number(seek, SEEK_POSITION).filter(|place| place.len() <= 8)?;
    Some(
        place
            .iter()
            .fold(0, |at, byte| (at << 8) | u64::from(*byte)),
    )
}

/// WebM and Matroska. The list of the tracks says what is in it. It mostly stands at the beginning,
/// but anything can come before it, such as room for an index, and it can be at the very end.
fn webm(file: &mut (impl Read + Seek)) -> io::Result<Result<Kind, Refused>> {
    const UNKNOWN: Result<Kind, Refused> = Err(Refused::Unknown);
    let all = file.seek(SeekFrom::End(0))?;
    let Some(header) = element(file, 0, all)? else {
        return Ok(UNKNOWN);
    };
    let (Some(end), Some(about)) = (header.end, held(file, &header)?) else {
        return Ok(UNKNOWN);
    };
    let is_webm = of_number(&about, DOC_TYPE).is_some_and(|kind| kind.starts_with(b"webm"));
    let segment = element(file, end, all)?.filter(|own| own.id == SEGMENT);
    let Some(segment) = segment else {
        return Ok(UNKNOWN);
    };
    let limit = segment.end.map_or(all, |end| end.min(all));
    let (mut at, mut index) = (segment.body, None);
    for _ in 0..BOXES {
        let Some(own) = element(file, at, limit)? else {
            break;
        };
        match own.id {
            TRACKS => {
                let list = held(file, &own)?.unwrap_or_default();
                return Ok(tracks(&list, if is_webm { "webm" } else { "mkv" }));
            }
            SEEK_HEAD => index = index.or(held(file, &own)?.as_deref().and_then(told)),
            // The pictures begin, and the list wasn't before them. They can be very long.
            CLUSTER => {
                let place = index
                    .take()
                    .and_then(|place| segment.body.checked_add(place));
                if let Some(place) = place.filter(|place| *place > at)
                    && element(file, place, limit)?.is_some_and(|own| own.id == TRACKS)
                {
                    at = place;
                    continue;
                }
            }
            _ => {}
        }
        // What has no length ends where something begins that can't be in it.
        at = own.end.unwrap_or(own.body);
    }
    Ok(UNKNOWN)
}

fn tracks(list: &[u8], ending: &'static str) -> Result<Kind, Refused> {
    let names = &IN_WEBM;
    let mut codecs = vec![];
    let mut plays = false;
    for (_, track) in elements(list).filter(|(id, _)| *id == TRACK) {
        let kind = of_number(track, TRACK_TYPE).and_then(<[u8]>::last);
        let name = of_number(track, CODEC).unwrap_or_default();
        let known = names.iter().find(|(own, _)| name.starts_with(own));
        let codec = match (kind, known) {
            (Some(1 | 2), Some((_, codec))) => Some(*codec),
            (Some(1), None) => Some(OTHER),
            _ => None,
        };
        plays |= matches!(kind, Some(1 | 2));
        codecs.extend(codec.filter(|codec| !codecs.contains(codec)));
    }
    if !plays {
        return Err(Refused::Unknown);
    }
    // The picture first, as people say it.
    codecs.sort_by_key(|codec| !FILMS.contains(codec));
    Ok(Kind::of(ending, codecs))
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
        // A track of pictures, whatever its codec. One that is off has the pictures of chapters.
        let is_on = inside(track, b"tkhd").any(|head| head.get(3).is_some_and(|x| x & 1 == 1));
        let mut handlers = inside(track, b"mdia").flat_map(|media| inside(media, b"hdlr"));
        let has_pictures =
            is_on && handlers.any(|own| own.get(8..12).is_some_and(|kind| kind == b"vide"));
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
        if has_pictures && !is_film {
            is_film = true;
            if !found.codecs.contains(&OTHER) {
                found.codecs.push(OTHER);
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
        let head = boxed(b"tkhd", &[&[0, 0, 0, 1], &[0; 36], &matrix, &sides]);
        let count: [u8; 8] = [0, 0, 0, 0, 0, 0, 0, 1];
        let place = boxed(b"url ", &[&[0, 0, 0, flags]]);
        let places = boxed(b"dinf", &[&boxed(b"dref", &[&count, &place])]);
        let table = |codec| {
            boxed(
                b"stbl",
                &[&boxed(b"stsd", &[&count, &boxed(codec, &[&[0; 78]])])],
            )
        };
        let track = |head: &[u8], handler: &[u8; 4], codec| {
            let handler = boxed(b"hdlr", &[&[0; 8], handler, &[0; 13]]);
            let media = boxed(b"minf", &[&places, &table(codec)]);
            boxed(b"trak", &[head, &boxed(b"mdia", &[&handler, &media])])
        };
        let tracks = [track(&[], b"soun", b"mp4a"), track(&head, b"vide", codec)].concat();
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

    fn element(id: &[u8], parts: &[&[u8]]) -> Vec<u8> {
        let inside = parts.concat();
        let size = (inside.len() as u64) | (1 << 56);
        [id, &size.to_be_bytes(), &inside].concat()
    }

    /// Where the list of the tracks stands in a [`webm`].
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum List {
        /// Behind so many bytes that are left free.
        After(usize),
        /// Behind the pictures, and an index at the beginning says so, or nobody does.
        Last { told: bool },
    }

    /// A film with sound, or only sound if there is no codec for pictures.
    pub fn webm(codec: Option<&[u8]>, list: List) -> Vec<u8> {
        let track = |kind: u8, codec: &[u8]| {
            let parts = [element(b"\x83", &[&[kind]]), element(b"\x86", &[codec])];
            element(b"\xae", &[&parts.concat()])
        };
        let film = codec.map(|codec| track(1, codec)).unwrap_or_default();
        let tracks = element(b"\x16\x54\xae\x6b", &[&track(2, b"A_OPUS"), &film]);
        // It has no length, as in what a browser records, and names a codec that isn't in there.
        let block = element(b"\xa3", &[&[7; 2_000], b"V_THEORA"]);
        let pictures = [&b"\x1f\x43\xb6\x75\xff"[..], &block].concat();
        let index = |place: u64| {
            let parts = [
                element(b"\x53\xab", &[b"\x16\x54\xae\x6b"]),
                element(b"\x53\xac", &[&place.to_be_bytes()]),
            ];
            element(
                b"\x11\x4d\x9b\x74",
                &[&element(b"\x4d\xbb", &[&parts.concat()])],
            )
        };
        let inside = match list {
            List::After(free) => [element(b"\xec", &[&vec![0; free]]), tracks, pictures].concat(),
            List::Last { told } => {
                let place = (index(0).len() + pictures.len()) as u64;
                let index = if told { index(place) } else { vec![] };
                [index, pictures, tracks].concat()
            }
        };
        let header = element(b"\x1a\x45\xdf\xa3", &[&element(b"\x42\x82", &[b"webm"])]);
        [&header[..], b"\x18\x53\x80\x67\xff", &inside].concat()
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
    use super::{samples::List, *};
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
        // A photo is no sound.
        assert_eq!(of(&[0xff, 0xd8, 0xff, 0xe0]), Err(Refused::Unknown));
    }

    #[test]
    fn a_film_is_one_wherever_the_list_of_its_tracks_stands() {
        // Far behind what is read of other files, and behind the pictures.
        let far = List::After(200 * 1024);
        let last = [true, false].map(|told| List::Last { told });
        for list in [List::After(0), far].into_iter().chain(last) {
            let film = of(&samples::webm(Some(b"V_VP9"), list)).unwrap();
            assert_eq!((film.ending, film.is_film), ("webm", true), "{list:?}");
            assert_eq!(film.words(), "VP9 video and Opus sound", "{list:?}");
            let sound = of(&samples::webm(None, list)).unwrap();
            assert_eq!((sound.ending, sound.is_film), ("webm", false), "{list:?}");
            assert_eq!(sound.words(), "Opus sound", "{list:?}");
        }
        // Without such a list nobody knows, and that isn't the same as sound.
        let film = samples::webm(Some(b"V_VP9"), List::Last { told: true });
        assert_eq!(of(&film[..1_000]), Err(Refused::Unknown));
    }

    #[test]
    fn pictures_in_a_codec_without_a_name_are_a_film_too() {
        let words = "an unknown kind of video and AAC sound";
        let film = of(&samples::film(b"vvc1", 1, true)).unwrap();
        assert_eq!((film.is_film, film.words()), (true, words.into()));
        assert_eq!(film.upright(), Some((360, 640)));
        let film = of(&samples::webm(Some(b"V_MPEG2"), List::After(0))).unwrap();
        assert!(film.is_film && film.words().starts_with("an unknown kind of video"));
    }

    #[test]
    fn broken_files_end_quietly() {
        let films = [
            samples::film(b"avc1", 1, false),
            samples::webm(Some(b"V_VP9"), List::After(8)),
            samples::webm(Some(b"V_VP9"), List::Last { told: true }),
        ];
        for film in films {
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
}
