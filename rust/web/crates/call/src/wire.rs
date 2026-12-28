//! As much of Protocol Buffers as LiveKit's signalling needs.

/// Writes fields in the order of the calls. Like every encoder of proto3 it
/// leaves out numbers and texts that are empty.
#[derive(Default)]
pub struct Writer(Vec<u8>);

impl Writer {
    fn varint(&mut self, mut value: u64) {
        while value > 127 {
            self.0.push((value & 127) as u8 | 128);
            value >>= 7;
        }
        self.0.push(value as u8);
    }

    #[must_use]
    pub fn number(mut self, field: u32, value: u64) -> Self {
        if value != 0 {
            self.varint(u64::from(field) << 3);
            self.varint(value);
        }
        self
    }

    #[must_use]
    pub fn flag(self, field: u32, value: bool) -> Self {
        self.number(field, u64::from(value))
    }

    #[must_use]
    pub fn text(self, field: u32, value: &str) -> Self {
        if value.is_empty() {
            self
        } else {
            self.bytes(field, value.as_bytes())
        }
    }

    /// A message inside, or an entry of a list. It is also written when empty.
    #[must_use]
    pub fn bytes(mut self, field: u32, value: &[u8]) -> Self {
        self.varint((u64::from(field) << 3) | 2);
        self.varint(value.len() as u64);
        self.0.extend_from_slice(value);
        self
    }

    #[must_use]
    pub fn done(self) -> Vec<u8> {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value<'a> {
    Number(u64),
    Bytes(&'a [u8]),
    Float(f32),
    /// A kind that none of the messages here use.
    Other,
}

impl<'a> Value<'a> {
    #[must_use]
    pub fn number(self) -> u64 {
        if let Self::Number(value) = self {
            value
        } else {
            0
        }
    }

    #[must_use]
    pub fn flag(self) -> bool {
        self.number() != 0
    }

    #[must_use]
    pub fn bytes(self) -> &'a [u8] {
        if let Self::Bytes(value) = self {
            value
        } else {
            &[]
        }
    }

    #[must_use]
    pub fn text(self) -> String {
        core::str::from_utf8(self.bytes())
            .unwrap_or_default()
            .to_owned()
    }

    #[must_use]
    pub fn float(self) -> f32 {
        if let Self::Float(value) = self {
            value
        } else {
            0.0
        }
    }
}

fn varint(bytes: &mut &[u8]) -> Option<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let (first, rest) = bytes.split_first()?;
        *bytes = rest;
        value |= u64::from(first & 127) << shift;
        if first & 128 == 0 {
            return Some(value);
        }
    }
    None
}

fn take<'a>(bytes: &mut &'a [u8], count: usize) -> Option<&'a [u8]> {
    let (taken, rest) = bytes.split_at_checked(count)?;
    *bytes = rest;
    Some(taken)
}

/// The fields of one message, or nothing if it is cut off or garbled.
#[must_use]
pub fn fields(mut bytes: &[u8]) -> Option<Vec<(u32, Value<'_>)>> {
    let mut found = Vec::new();
    while !bytes.is_empty() {
        let key = varint(&mut bytes)?;
        let value = match key & 7 {
            0 => Value::Number(varint(&mut bytes)?),
            1 => {
                take(&mut bytes, 8)?;
                Value::Other
            }
            2 => {
                let length = usize::try_from(varint(&mut bytes)?).ok()?;
                Value::Bytes(take(&mut bytes, length)?)
            }
            5 => {
                let raw = take(&mut bytes, 4)?;
                Value::Float(f32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
            }
            _ => return None,
        };
        found.push((u32::try_from(key >> 3).ok()?, value));
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_what_the_specification_shows() {
        // The two examples of the encoding guide.
        assert_eq!(Writer::default().number(1, 150).done(), [0x08, 0x96, 0x01]);
        assert_eq!(
            Writer::default().text(2, "testing").done(),
            [0x12, 7, b't', b'e', b's', b't', b'i', b'n', b'g']
        );
    }

    #[test]
    fn reads_back_what_it_wrote() {
        let bytes = Writer::default()
            .number(1, u64::MAX)
            .flag(18, true)
            .text(3, "ä")
            .bytes(4, &[])
            .done();
        assert_eq!(
            fields(&bytes),
            Some(vec![
                (1, Value::Number(u64::MAX)),
                (18, Value::Number(1)),
                (3, Value::Bytes("ä".as_bytes())),
                (4, Value::Bytes(&[])),
            ])
        );
    }

    #[test]
    fn leaves_out_what_is_empty() {
        assert!(
            Writer::default()
                .number(1, 0)
                .flag(2, false)
                .text(3, "")
                .done()
                .is_empty()
        );
    }

    #[test]
    fn refuses_every_message_that_is_cut_off() {
        let bytes = Writer::default().number(1, 300).text(2, "whole").done();
        for end in [1, 2, 4, 5, bytes.len() - 1] {
            assert_eq!(fields(&bytes[..end]), None, "cut after {end}");
        }
        // A length that no memory has, and a number without an end.
        assert_eq!(fields(&[0x12, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f]), None);
        assert_eq!(fields(&[0xff; 11]), None);
        // Groups went out of the format long ago.
        assert_eq!(fields(&[0x0b]), None);
    }

    #[test]
    fn reads_floats_and_skips_what_it_does_not_know() {
        let mut bytes = vec![0x15];
        bytes.extend(0.5f32.to_le_bytes());
        bytes.push(0x19);
        bytes.extend([0; 8]);
        assert_eq!(
            fields(&bytes),
            Some(vec![(2, Value::Float(0.5)), (3, Value::Other)])
        );
    }

    #[test]
    fn a_wrong_kind_is_empty_and_never_a_panic() {
        assert_eq!(Value::Number(3).text(), "");
        assert_eq!(Value::Bytes(&[0xff]).text(), "");
        assert_eq!(Value::Bytes(&[1]).number(), 0);
        assert_eq!(Value::Other.float(), 0.0);
    }
}
