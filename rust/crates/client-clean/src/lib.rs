//! Takes out of photos and films where, when and with what they were taken, before they
//! leave the device. Nothing is encoded again: a cleaned file is made of pieces of the
//! original, and a few new bytes.
//!
//! [`Cleaner`] reads nothing itself. It asks for a few bytes at a time, so it works for a
//! `Blob` in a browser as well as for a film of 4 GB on a disk. [`plan`] does the asking
//! for everything that can be read and searched.
#![forbid(unsafe_code)]

mod boxes;
mod edits;
mod exif;
mod film;
mod gain;
mod gif;
mod heif;
mod jpeg;
mod png;
mod sound;
mod source;
mod tells;
mod webm;
mod webp;

pub use edits::{Piece, Plan};
pub use tells::{Doing, Question, Tells, question};

use source::{Slot, Source};
use std::{
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

/// The most that [`Step::Read`] ever asks for at once.
pub const MAX_READ: u64 = source::BLOCK;

/// Goes up whenever the outcome for any file could be another one. Keep it with an upload
/// that isn't finished: with another number it has to begin again.
pub const RULES: u32 = 2;

/// What to say about an [`Outcome::Uncleanable`] file. It waits for an answer, which counts
/// for this one file, and nothing is chosen beforehand.
pub const WARNING: &str = "Aulora can’t remove the place and camera data from this file. \
                           Whoever gets it may see where it was taken.";
/// The two answers to [`WARNING`].
pub const SEND: &str = "Send anyway";
pub const REMOVE: &str = "Remove";

/// By the content of a file, never by its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Jpeg,
    Png,
    Webp,
    Gif,
    /// HEIC and AVIF.
    Heif,
    /// MP4, MOV, M4V, 3GP, WebM and Matroska.
    Film,
    /// M4A, voices in the containers of films, MP3, WAV, FLAC and Ogg. Never uncleanable:
    /// one that can't be read for sure is [`Outcome::Other`].
    Sound,
    /// TIFF and what cameras store without developing it. Never cleaned.
    Raw,
    /// JPEG XL, JPEG 2000, Photoshop, AVI, WMV and AVCHD. Never cleaned.
    Rare,
}

/// Why a file can't be cleaned for sure.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Why {
    /// It isn't built as its kind should be.
    Damaged,
    /// It uses something that this doesn't know.
    Unsupported,
    /// Its tables are larger than any real file needs.
    TooLarge,
    /// It couldn't be read, or it was changed meanwhile.
    Unread,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// No photo, film or sound that this knows. Send it as it is.
    Other,
    /// There is nothing to take out. Send it as it is.
    Clean(Kind),
    /// Send what this describes instead.
    Cleaned(Plan),
    /// It may hold a place, and nothing of it was taken out. Ask the person, with
    /// [`WARNING`].
    Uncleanable(Kind, Why),
}

/// What a [`Cleaner`] needs next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Read these bytes of the file, and hand them to [`Cleaner::give`].
    Read(Range<u64>),
    Done(Outcome),
}

type Work = Pin<Box<dyn Future<Output = Outcome> + Send>>;

enum State {
    Working(Work),
    Done(Outcome),
}

/// Looks at one file. The same file always has the same outcome, so after a restart it
/// can simply be looked at again.
pub struct Cleaner {
    slot: Arc<Mutex<Slot>>,
    state: State,
}

impl Cleaner {
    /// `size` is that of the file in bytes.
    pub fn new(size: u64) -> Self {
        let slot = Arc::new(Mutex::new(Slot::default()));
        let source = Source::new(size, slot.clone());
        Self {
            slot,
            state: State::Working(Box::pin(look(source))),
        }
    }

    /// Asks for the same bytes again until they are given.
    pub fn step(&mut self) -> Step {
        if let State::Working(work) = &mut self.state {
            // Nobody has to be woken: it goes on when it is asked again.
            let mut context = Context::from_waker(Waker::noop());
            let polled = work.as_mut().poll(&mut context);
            if let Poll::Ready(outcome) = polled {
                self.state = State::Done(outcome);
            }
        }
        match &self.state {
            State::Done(outcome) => Step::Done(outcome.clone()),
            State::Working(_) => Step::Read(source::lock(&self.slot).wanted.clone()),
        }
    }

    /// The bytes that [`Step::Read`] named. If they can't be read, give none: the file is
    /// then [`Why::Unread`].
    pub fn give(&mut self, bytes: Vec<u8>) {
        source::lock(&self.slot).given = Some(bytes);
    }
}

/// Looks at something that can be read here and now.
///
/// # Errors
///
/// If it can't be read.
pub fn plan(file: &mut (impl Read + Seek)) -> io::Result<Outcome> {
    let size = file.seek(SeekFrom::End(0))?;
    let mut cleaner = Cleaner::new(size);
    loop {
        match cleaner.step() {
            Step::Done(outcome) => return Ok(outcome),
            Step::Read(range) => {
                let length = usize::try_from(range.end - range.start);
                let mut bytes = vec![0; length.map_err(io::Error::other)?];
                file.seek(SeekFrom::Start(range.start))?;
                file.read_exact(&mut bytes)?;
                cleaner.give(bytes);
            }
        }
    }
}

async fn look(mut source: Source) -> Outcome {
    let kind = match identify(&mut source).await {
        Ok(Some(kind)) => kind,
        Ok(None) => return Outcome::Other,
        // Nobody knows yet what it is, and it can be a photo.
        Err(why) => return Outcome::Uncleanable(Kind::Rare, why),
    };
    let webm = source.holds(0, webm::SIGNATURE).await == Ok(true);
    let tagged = match source.read(0, source.size.min(12)).await {
        Ok(start) => sound::is_tagged(start),
        Err(_) => false,
    };
    let done = match kind {
        Kind::Jpeg => jpeg::pieces(&mut source).await,
        Kind::Png => png::pieces(&mut source).await,
        Kind::Webp => webp::pieces(&mut source).await,
        Kind::Gif => gif::pieces(&mut source).await,
        Kind::Film | Kind::Sound if webm => webm::pieces(&mut source).await,
        Kind::Sound if tagged => sound::pieces(&mut source).await,
        Kind::Heif | Kind::Film | Kind::Sound => {
            boxes::pieces(&mut source, kind == Kind::Sound).await
        }
        Kind::Raw | Kind::Rare => Err(Why::Unsupported),
    };
    finish(source, kind, done).await
}

/// Makes an outcome of what was found.
async fn finish(mut source: Source, kind: Kind, done: Result<Vec<Piece>, Why>) -> Outcome {
    let mut settled = match done {
        Ok(pieces) => edits::settle(&mut source, kind, pieces).await,
        Err(why) => Err(why),
    };
    if let Ok(Outcome::Cleaned(plan)) = &settled {
        // Nobody would look a second time at a file that isn't what it was, or that nobody
        // can open any more. So it is never sent.
        source.becomes(plan);
        match identify(&mut source).await {
            Ok(Some(same)) if same == kind => {}
            Err(Why::Unread) => settled = Err(Why::Unread),
            _ => settled = Err(Why::Unsupported),
        }
    }
    match settled {
        Ok(outcome) => outcome,
        // As in 1.x: nobody expects a question about music.
        Err(_) if kind == Kind::Sound => Outcome::Other,
        Err(why) => Outcome::Uncleanable(kind, why),
    }
}

/// What it is for people: a film without pictures is a sound.
async fn identify(source: &mut Source) -> Result<Option<Kind>, Why> {
    let kind = recognise(source).await?;
    if kind != Some(Kind::Film) {
        return Ok(kind);
    }
    let sound = if source.holds(0, webm::SIGNATURE).await == Ok(true) {
        webm::is_sound(source).await
    } else {
        boxes::is_sound(source).await
    };
    let sound = sound == Ok(true);
    Ok(Some(if sound { Kind::Sound } else { Kind::Film }))
}

async fn recognise(source: &mut Source) -> Result<Option<Kind>, Why> {
    const RAW: [&[u8]; 9] = [
        b"II*\0",
        b"MM\0*",
        b"II+\0",
        b"MM\0+",
        b"IIU\0",
        b"IIRO",
        b"IIRS",
        b"MMOR",
        b"FUJIFILMCCD-RAW",
    ];
    const RARE: [&[u8]; 2] = [b"8BPS", b"\x30\x26\xb2\x75\x8e\x66\xcf\x11"];
    let start = source.size.min(16);
    let start = source.read(0, start).await?.to_vec();
    let riff = start.strip_prefix(b"RIFF").and_then(|rest| rest.get(4..8));
    let kind = if start.starts_with(&[0xff, 0xd8, 0xff]) {
        Kind::Jpeg
    } else if start.starts_with(png::SIGNATURE) {
        Kind::Png
    } else if start.starts_with(b"GIF87a") || start.starts_with(b"GIF89a") {
        Kind::Gif
    } else if riff == Some(&b"WEBP"[..]) {
        Kind::Webp
    } else if RAW.iter().any(|raw| start.starts_with(raw)) {
        Kind::Raw
    } else if start.starts_with(webm::SIGNATURE) {
        Kind::Film
    } else if sound::is_tagged(&start) {
        Kind::Sound
    } else if RARE.iter().any(|rare| start.starts_with(rare))
        || riff == Some(&b"AVI "[..])
        || is_stream(source).await?
    {
        Kind::Rare
    } else {
        return boxes::recognise(source, &start).await;
    };
    Ok(Some(kind))
}

/// Films of camcorders come in packets of one length, each with the same first byte. Some
/// have the time before it.
async fn is_stream(source: &mut Source) -> Result<bool, Why> {
    for (start, length) in [(0, 188), (4, 192)] {
        let mut same = source.size > start + 3 * length;
        for packet in 0..4 {
            same = same && source.byte(start + packet * length).await? == 0x47;
        }
        if same {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILM: &[u8] = b"\0\0\0\x14ftypisom\0\0\0\0isom\0\0\0\x0cmdatdata";

    /// What comes out if the cleaning of [`FILM`] had made these pieces.
    fn finished(kind: Kind, pieces: Vec<Piece>, readable: bool) -> Outcome {
        let slot = Arc::new(Mutex::new(Slot::default()));
        let source = Source::new(FILM.len() as u64, slot.clone());
        let mut cleaner = Cleaner {
            slot,
            state: State::Working(Box::pin(finish(source, kind, Ok(pieces)))),
        };
        loop {
            match cleaner.step() {
                Step::Done(outcome) => return outcome,
                Step::Read(range) if readable => {
                    cleaner.give(FILM[range.start as usize..range.end as usize].to_vec());
                }
                Step::Read(_) => cleaner.give(Vec::new()),
            }
        }
    }

    #[test]
    fn what_is_something_else_afterwards_is_never_sent() {
        let Outcome::Cleaned(plan) = finished(
            Kind::Film,
            vec![Piece::Keep(0..28), Piece::New(b"none".to_vec())],
            true,
        ) else {
            panic!("a film that still is one");
        };
        assert_eq!(plan.size(), 32);

        let nothing = || vec![Piece::Zeros(8), Piece::Keep(8..32)];
        let picture = vec![
            Piece::Keep(0..8),
            Piece::New(b"heic".to_vec()),
            Piece::Keep(12..32),
        ];
        // Its first box is gone, and the rest stands where nobody expects it.
        let shorter = vec![Piece::Keep(20..32), Piece::New(b"more".to_vec())];
        let refused = Outcome::Uncleanable(Kind::Film, Why::Unsupported);
        assert_eq!(finished(Kind::Film, nothing(), true), refused);
        assert_eq!(finished(Kind::Film, picture, true), refused);
        assert_eq!(
            finished(Kind::Heif, shorter, true),
            Outcome::Uncleanable(Kind::Heif, Why::Unsupported)
        );
        // Nobody is asked about a sound.
        assert_eq!(finished(Kind::Sound, nothing(), true), Outcome::Other);
        let unread = Outcome::Uncleanable(Kind::Film, Why::Unread);
        assert_eq!(finished(Kind::Film, nothing(), false), unread);
    }
}
