//! What the app and the process say to each other: a head in JSON and a body in bytes, each
//! with its length in front, over two pipes.
use crate::guard::Guard;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fmt,
    io::{self, ErrorKind, Read, Write},
    net::SocketAddr,
    path::PathBuf,
};

/// Width and height in points, as the page is shown. Both are 0 if it can't be read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

/// Part of a page in pixels, at the scale that is asked for. It may go past the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// The letters of a page in the order in which it draws them, and between them what is written
/// in its fields and text boxes. A box to tick is `\u{2611}` or `\u{2610}`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Text {
    pub text: String,
    /// For each `char`: left, top, right and bottom in points from the top left corner of
    /// the page as it is shown. All 0 for a space or line end that was added. In a field each
    /// letter has the same part of it, since PDFium doesn't say where they are.
    pub boxes: Vec<[f32; 4]>,
    /// False if the page has more letters than are given.
    pub complete: bool,
    /// Some letters can't be drawn, because their font isn't in the file. Say so beside the
    /// page, or somebody takes the holes for what is in it.
    pub missing: bool,
}

/// Something that the process must not be able to do. Only to find out whether it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Reach {
    File(PathBuf),
    Connection(SocketAddr),
    Program(PathBuf),
}

/// Why there is no page. The process goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refusal {
    Damaged,
    Password,
    /// A kind of encryption that PDFium doesn't know.
    Encryption,
    NoSuchPage,
    /// Of a tile or a scale.
    TooLarge,
    /// Something was asked before a file was opened.
    NotOpen,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Damaged => "the file is damaged or no PDF",
            Self::Password => "the file needs a password",
            Self::Encryption => "the file is encrypted in a way that isn't supported",
            Self::NoSuchPage => "there is no such page",
            Self::TooLarge => "that is too large to draw at once",
            Self::NotOpen => "no file is open",
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum Ask {
    /// First, and once. `memory` is in MiB.
    Start {
        library: PathBuf,
        fallback: Option<PathBuf>,
        letters: Option<PathBuf>,
        memory: u64,
    },
    /// The file is the body.
    Open {
        password: Option<String>,
    },
    Tile {
        page: u32,
        scale: f32,
        area: Area,
    },
    Text {
        page: u32,
    },
    Reach(Reach),
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum Answer {
    Ready(Guard),
    /// The library can't be used, and the process ends.
    Broken(String),
    Opened(Vec<Size>),
    /// The body has four bytes for each pixel: blue, green, red and 255.
    Tile,
    Text(Text),
    /// Whether it could.
    Reached(bool),
    No(Refusal),
}

/// The most of a head and of a body that somebody accepts.
#[derive(Clone, Copy)]
pub(crate) struct Most {
    pub head: u64,
    pub body: u64,
}

pub(crate) fn encode(head: &impl Serialize) -> io::Result<Vec<u8>> {
    Ok(serde_json::to_vec(head)?)
}

pub(crate) fn send(out: &mut impl Write, head: &[u8], body: &[u8]) -> io::Result<()> {
    let mut lengths = [0; 16];
    lengths[..8].copy_from_slice(&(head.len() as u64).to_le_bytes());
    lengths[8..].copy_from_slice(&(body.len() as u64).to_le_bytes());
    out.write_all(&lengths)?;
    out.write_all(head)?;
    out.write_all(body)?;
    out.flush()
}

fn part(from: &mut impl Read, length: u64, most: u64) -> io::Result<Vec<u8>> {
    if length > most {
        return Err(ErrorKind::InvalidData.into());
    }
    // Only what arrives takes memory, whatever the length says.
    let mut part = Vec::new();
    from.take(length).read_to_end(&mut part)?;
    if part.len() as u64 != length {
        return Err(ErrorKind::UnexpectedEof.into());
    }
    Ok(part)
}

/// The next head and body, or `None` at the end.
pub(crate) fn receive<T: DeserializeOwned>(
    from: &mut impl Read,
    most: Most,
) -> io::Result<Option<(T, Vec<u8>)>> {
    let mut lengths = [0; 16];
    let mut read = 0;
    while read < lengths.len() {
        match from.read(&mut lengths[read..]) {
            Ok(0) if read == 0 => return Ok(None),
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(more) => read += more,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    let number = |at: usize| {
        let mut bytes = [0; 8];
        bytes.copy_from_slice(&lengths[at..at + 8]);
        u64::from_le_bytes(bytes)
    };
    let head = part(from, number(0), most.head)?;
    let body = part(from, number(8), most.body)?;
    Ok(Some((serde_json::from_slice(&head)?, body)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOST: Most = Most { head: 100, body: 5 };

    fn framed(head: &[u8], body: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        send(&mut bytes, head, body).unwrap();
        bytes
    }

    #[test]
    fn what_is_sent_arrives() {
        let head = encode(&Ask::Text { page: 7 }).unwrap();
        let mut bytes = framed(&head, b"12345");
        bytes.extend(framed(&head, b""));
        let mut from = bytes.as_slice();
        let (ask, body) = receive::<Ask>(&mut from, MOST).unwrap().unwrap();
        assert!(matches!(ask, Ask::Text { page: 7 }));
        assert_eq!(body, b"12345");
        assert!(receive::<Ask>(&mut from, MOST).unwrap().is_some());
        assert!(receive::<Ask>(&mut from, MOST).unwrap().is_none());
    }

    #[test]
    fn a_lying_or_broken_frame_is_an_error() {
        let head = encode(&Ask::Text { page: 7 }).unwrap();
        let whole = framed(&head, b"1234");
        for end in 1..whole.len() {
            assert!(receive::<Ask>(&mut &whole[..end], MOST).is_err(), "{end}");
        }
        assert!(receive::<Ask>(&mut framed(&head, b"123456").as_slice(), MOST).is_err());
        assert!(receive::<Ask>(&mut framed(&[b' '; 101], b"").as_slice(), MOST).is_err());
        assert!(receive::<Ask>(&mut framed(b"{}", b"").as_slice(), MOST).is_err());
        // Says that it has almost everything there is, and is refused before it is read.
        let mut huge = whole;
        huge[..8].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(receive::<Ask>(&mut huge.as_slice(), MOST).is_err());
    }
}
