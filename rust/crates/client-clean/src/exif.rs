//! A camera's notes. A picture needs one thing in them: which way up it was held.
use crate::source::{be16, be32};

const TAG: u16 = 0x0112;

/// Lists of fields, each with a number that says what it is.
pub struct Notes<'a> {
    bytes: &'a [u8],
    little: bool,
}

impl<'a> Notes<'a> {
    /// They begin with their byte order, or with `Exif` before it.
    pub fn open(notes: &'a [u8]) -> Option<Self> {
        let bytes = notes.strip_prefix(b"Exif\0\0").unwrap_or(notes);
        let little = match bytes.get(..4)? {
            b"II*\0" => true,
            b"MM\0*" => false,
            _ => return None,
        };
        Some(Self { bytes, little })
    }

    fn two(&self, at: usize) -> Option<u16> {
        let value = be16(self.bytes, at).ok()?;
        Some(if self.little {
            value.swap_bytes()
        } else {
            value
        })
    }

    fn four(&self, at: usize) -> Option<u32> {
        let value = be32(self.bytes, at).ok()?;
        Some(if self.little {
            value.swap_bytes()
        } else {
            value
        })
    }

    /// Where the first list is.
    pub fn first(&self) -> Option<usize> {
        usize::try_from(self.four(4)?).ok()
    }

    /// The number of each field in a list, and its value taken for a place.
    pub fn tags(&self, list: usize) -> Option<Vec<(u16, usize)>> {
        let count = usize::from(self.two(list)?);
        let places = (0..count).map(|entry| list.checked_add(2 + entry * 12));
        places
            .map(|at| {
                let at = at?;
                let value = usize::try_from(self.four(at + 8)?).ok()?;
                Some((self.two(at)?, value))
            })
            .collect()
    }
}

/// A number from 2 to 8, or `None` for a picture that is the right way up. Notes that
/// can't be read turn nothing.
pub fn turned(notes: &[u8]) -> Option<u8> {
    let notes = Notes::open(notes)?;
    let first = notes.first()?;
    let count = usize::from(notes.two(first)?);
    for entry in 0..count {
        let at = first.checked_add(2 + entry * 12)?;
        if notes.two(at)? != TAG {
            continue;
        }
        let value = match notes.two(at + 2)? {
            3 => u32::from(notes.two(at + 8)?),
            4 => notes.four(at + 8)?,
            _ => return None,
        };
        return u8::try_from(value).ok().filter(|way| (2..=8).contains(way));
    }
    None
}

/// Notes that say this and nothing else.
pub fn fresh(way: u8) -> [u8; 26] {
    let mut notes = *b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\0\0\0\0\0\0\0";
    notes[19] = way;
    notes
}

/// Notes that say nothing.
pub const EMPTY: &[u8; 14] = b"MM\0*\0\0\0\x08\0\0\0\0\0\0";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_notes_are_read_back() {
        for way in 2..=8 {
            assert_eq!(turned(&fresh(way)), Some(way));
            let mut marked = b"Exif\0\0".to_vec();
            marked.extend(fresh(way));
            assert_eq!(turned(&marked), Some(way));
        }
        assert_eq!(turned(&fresh(1)), None);
        assert_eq!(turned(&fresh(9)), None);
        assert_eq!(turned(EMPTY), None);
    }

    #[test]
    fn both_byte_orders_are_read_and_nonsense_turns_nothing() {
        let little = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        assert_eq!(turned(little), Some(6));
        for end in 0..little.len() - 4 {
            let _ = turned(&little[..end]);
        }
        assert_eq!(turned(b"II*\0\xff\xff\xff\xff"), None);
        assert_eq!(turned(b""), None);
    }
}
