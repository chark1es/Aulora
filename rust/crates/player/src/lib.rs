//! Sound and video, played by what each system has: AVFoundation, Media Foundation and
//! GStreamer. Aulora brings no decoder of its own. See the README.
//!
//! [`look_at`] says whether a file can be given to a player at all, and [`Player`] plays it.
//! [`View`] is what someone sees of that, for the chat, for Drive and for everything else.

mod coming;
mod engine;
mod kind;
mod shelf;
#[cfg(any(target_os = "linux", target_os = "windows", test))]
mod thread;
mod view;

use std::{
    fmt,
    fs::File,
    io::{Read, Seek},
    path::Path,
};

pub use self::{
    coming::Coming,
    kind::{Kind, Turn},
    shelf::{LocalCopy, clear},
    view::{View, keep_lent, pause_all},
};

use coming::Leash;

/// What tests of screens need: files, and a player that does what they say.
#[cfg(any(test, feature = "fixtures"))]
pub mod fixtures {
    pub use crate::{
        engine::fake::{Played, played},
        kind::samples,
    };
}

/// The longest sides of a picture that is drawn. A larger one is made smaller while it plays.
const WIDE: u32 = 1_920;
const HIGH: u32 = 1_080;

/// Why something can't be played. It says so in words for the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// It isn't sound or video that Aulora knows.
    Unknown,
    /// Parts of it are somewhere else, and Aulora doesn't fetch those.
    Elsewhere,
    /// This computer has nothing for what is in it, such as "H.265 video".
    Missing(String),
    /// Nothing that plays sound or video is installed at all.
    Nothing,
    /// It could be played, but something is wrong with it.
    Broken,
    /// The copy on this computer can't be read.
    Unread,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown => f.write_str("Aulora can’t play this kind of file."),
            Self::Elsewhere => f.write_str(
                "This file takes parts of itself from somewhere else, so Aulora doesn’t play it.",
            ),
            Self::Missing(what) => write!(f, "This computer has nothing that plays {what}."),
            Self::Nothing => f.write_str(if cfg!(target_os = "linux") {
                "This computer has nothing that plays sound and video. Install GStreamer for that."
            } else {
                "This computer has nothing that plays sound and video."
            }),
            Self::Broken => f.write_str("This file is damaged and can’t be played."),
            Self::Unread => f.write_str("This file can’t be read any more."),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    /// The player looks at the file.
    #[default]
    Opening,
    Paused,
    Playing,
    /// It has come to its end by itself.
    Ended,
}

/// How far a player is. Times are in seconds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub state: State,
    pub at: f64,
    /// Nothing while the player doesn't know it.
    pub length: Option<f64>,
    /// Something that is missing, while the rest plays: a film without its sound, for example.
    pub lacks: Option<String>,
    /// It has ended for good.
    pub problem: Option<Problem>,
}

/// One picture of a film, with the four bytes blue, green, red and alpha for each point.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub wide: u32,
    pub high: u32,
    pub bytes: Vec<u8>,
}

impl Frame {
    /// Copies the rows out of a system's buffer, where more can stand after each of them.
    /// Nothing if it is shorter than it says.
    #[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
    fn from_rows(rows: &[u8], stride: usize, wide: u32, high: u32) -> Option<Self> {
        let row = (wide as usize).checked_mul(4)?;
        if row == 0 || high == 0 || stride < row {
            return None;
        }
        let mut bytes = Vec::with_capacity(row.checked_mul(high as usize)?);
        for at in 0..high as usize {
            let from = at.checked_mul(stride)?;
            bytes.extend_from_slice(rows.get(from..from + row)?);
        }
        Some(Self { wide, high, bytes })
    }

    /// Turned until it stands upright.
    fn turned(self, turn: Turn) -> Self {
        let Self { wide, high, bytes } = self;
        let (w, h) = (wide as usize, high as usize);
        if turn == Turn::None || bytes.len() != w * h * 4 {
            return Self { wide, high, bytes };
        }
        let points = bytes.as_chunks::<4>().0;
        let mut turned = Vec::with_capacity(bytes.len());
        let mut put = |x: usize, y: usize| turned.extend_from_slice(&points[y * w + x]);
        match turn {
            Turn::Quarter => (0..w).for_each(|x| (0..h).rev().for_each(|y| put(x, y))),
            Turn::ThreeQuarters => (0..w).rev().for_each(|x| (0..h).for_each(|y| put(x, y))),
            Turn::Half | Turn::None => {
                (0..h)
                    .rev()
                    .for_each(|y| (0..w).rev().for_each(|x| put(x, y)));
            }
        }
        let (wide, high) = if turn == Turn::Half {
            (wide, high)
        } else {
            (high, wide)
        };
        Self {
            wide,
            high,
            bytes: turned,
        }
    }
}

/// The largest size with the same shape that is still drawn.
#[cfg_attr(target_os = "linux", allow(dead_code))]
fn fitting(wide: u32, high: u32) -> (u32, u32) {
    let (long, short) = (wide.max(high).max(1), wide.min(high).max(1));
    let by = (f64::from(WIDE) / f64::from(long)).min(f64::from(HIGH) / f64::from(short));
    if by >= 1. {
        return (wide, high);
    }
    // Some players only make pictures with even sides.
    let side = |side: u32| ((f64::from(side) * by / 2.) as u32 * 2).max(2);
    (side(wide), side(high))
}

/// Looks at a file on this computer. It reads, so call it away from the interface's thread.
///
/// # Errors
///
/// Why no player gets this file.
pub fn look_at(path: &Path) -> Result<Kind, Problem> {
    known(&mut File::open(path).map_err(|_| Problem::Unread)?)
}

fn known(file: &mut (impl Read + Seek)) -> Result<Kind, Problem> {
    let found = kind::kind(file).map_err(|_| Problem::Unread)?;
    found.map_err(|refused| match refused {
        kind::Refused::Unknown => Problem::Unknown,
        kind::Refused::Elsewhere => Problem::Elsewhere,
    })
}

/// What someone wants of a player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Order {
    /// Goes on, or begins again after the end.
    Play,
    Pause,
    /// To this second.
    Seek(f64),
    /// From 0 to 1.
    Volume(f64),
    /// 1 is as it was recorded. Voices keep their pitch.
    Speed(f64),
}

/// What each system does for a [`Player`]. Nothing here may take long, except in a thread of
/// its own, see `thread`.
trait Engine {
    fn order(&mut self, order: Order);
    fn look(&mut self) -> Look;
    /// The newest picture, if there is one that wasn't here before. Not turned yet.
    fn frame(&mut self) -> Option<Frame>;
}

/// What a player reads: a whole copy, or one that is still coming.
#[derive(Clone)]
pub enum Source {
    Here(LocalCopy),
    Coming(Coming),
}

#[cfg(any(test, feature = "fixtures"))]
impl Source {
    fn path(&self) -> &Path {
        match self {
            Self::Here(copy) => copy.path(),
            Self::Coming(coming) => coming.path(),
        }
    }
}

impl From<LocalCopy> for Source {
    fn from(copy: LocalCopy) -> Self {
        Self::Here(copy)
    }
}

impl From<Coming> for Source {
    fn from(coming: Coming) -> Self {
        Self::Coming(coming)
    }
}

/// Plays one file. It belongs to the interface's thread, and nothing in it waits. Ask it how
/// far it is as often as you draw. It is silent as soon as it is dropped.
pub struct Player {
    /// It goes first, since the engine can't end while it waits for a part.
    _leash: Option<Leash>,
    engine: Box<dyn Engine>,
    kind: Kind,
}

impl Player {
    /// Opens a file that [`look_at`] or [`Coming::look_at`] knows, and doesn't begin to play.
    ///
    /// # Errors
    ///
    /// If there is no player. What is wrong with the file is in [`Look::problem`] later.
    pub fn open(source: &Source, kind: &Kind) -> Result<Self, Problem> {
        let (engine, leash) = engine::open(source, kind)?;
        Ok(Self {
            _leash: leash,
            engine,
            kind: kind.clone(),
        })
    }

    pub fn order(&mut self, order: Order) {
        let order = match order {
            Order::Seek(to) => Order::Seek(if to.is_finite() { to.max(0.) } else { 0. }),
            Order::Volume(volume) => Order::Volume(volume.clamp(0., 1.)),
            Order::Speed(speed) => Order::Speed(speed.clamp(0.5, 2.)),
            other => other,
        };
        self.engine.order(order);
    }

    pub fn look(&mut self) -> Look {
        self.engine.look()
    }

    /// The newest picture, upright. Nothing if it is still the one from before.
    pub fn frame(&mut self) -> Option<Frame> {
        let frame = self.engine.frame()?;
        // Some players have turned it themselves.
        let as_stored = self
            .kind
            .stored
            .is_none_or(|(wide, high)| (wide > high) == (frame.wide > frame.high) || wide == high);
        let turn = if as_stored {
            self.kind.turn
        } else {
            Turn::None
        };
        Some(frame.turned(turn))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(wide: u32, points: &[u8]) -> Frame {
        Frame {
            wide,
            high: points.len() as u32 / wide,
            bytes: points.iter().flat_map(|point| [*point; 4]).collect(),
        }
    }

    #[test]
    fn a_picture_is_turned_upright() {
        // 1 2 3
        // 4 5 6
        let lies = || frame(3, &[1, 2, 3, 4, 5, 6]);
        assert_eq!(lies().turned(Turn::None), lies());
        assert_eq!(lies().turned(Turn::Quarter), frame(2, &[4, 1, 5, 2, 6, 3]));
        assert_eq!(lies().turned(Turn::Half), frame(3, &[6, 5, 4, 3, 2, 1]));
        let turned = lies().turned(Turn::ThreeQuarters);
        assert_eq!(turned, frame(2, &[3, 6, 2, 5, 1, 4]));
    }

    #[test]
    fn rows_come_without_what_stands_after_them() {
        let rows = [1, 1, 1, 1, 9, 9, 2, 2, 2, 2];
        assert_eq!(Frame::from_rows(&rows, 6, 1, 2), Some(frame(1, &[1, 2])));
        assert_eq!(Frame::from_rows(&rows, 6, 1, 3), None);
        assert_eq!(Frame::from_rows(&rows, 3, 1, 1), None);
    }

    #[test]
    fn a_large_film_is_made_smaller_and_keeps_its_shape() {
        assert_eq!(fitting(1_280, 720), (1_280, 720));
        assert_eq!(fitting(3_840, 2_160), (1_920, 1_080));
        assert_eq!(fitting(2_160, 3_840), (1_080, 1_920));
    }

    #[test]
    fn what_is_missing_is_named() {
        let missing = Problem::Missing("H.265 video".into());
        let words = "This computer has nothing that plays H.265 video.";
        assert_eq!(missing.to_string(), words);
    }
}
