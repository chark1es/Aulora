//! The one thing in a camera's notes that a picture needs: which way up it was held.
use crate::source::{be16, be32};

const TAG: u16 = 0x0112;

/// A number from 2 to 8, or `None` for a picture that is the right way up. `notes` begin
/// with their byte order, or with `Exif` before it. Notes that can't be read turn nothing.
pub fn turned(notes: &[u8]) -> Option<u8> {
    let notes = notes.strip_prefix(b"Exif\0\0").unwrap_or(notes);
    let little = match notes.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let two = |at: usize| {
        let value = be16(notes, at).ok()?;
        Some(if little { value.swap_bytes() } else { value })
    };
    let four = |at: usize| {
        let value = be32(notes, at).ok()?;
        Some(if little { value.swap_bytes() } else { value })
    };
    let first = usize::try_from(four(4)?).ok()?;
    let count = usize::from(two(first)?);
    for entry in 0..count {
        let at = first.checked_add(2 + entry * 12)?;
        if two(at)? != TAG {
            continue;
        }
        let value = match two(at + 2)? {
            3 => u32::from(two(at + 8)?),
            4 => four(at + 8)?,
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
