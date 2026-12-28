//! Undoes the compressions content, fonts' maps and forms may use. `None`
//! where one isn't known or the data is damaged: what was read before stands.

use crate::filter;
use crate::objects::{Object, Reader};
use crate::value::{Dict, Value};
use std::cell::Cell;

/// What one call may still inflate.
pub(crate) struct Room(Cell<u64>);

impl Room {
    pub fn new(reader: &Reader) -> Self {
        Self(Cell::new(reader.limits.inflated))
    }

    fn take(&self, bytes: usize) -> Option<()> {
        self.0.set(self.0.get().checked_sub(bytes as u64)?);
        Some(())
    }
}

/// The values of an entry that is one value or an array of them.
fn list<'d>(dict: &'d Dict, keys: [&[u8]; 2]) -> Vec<&'d Value> {
    let found = dict.get(keys[0]).or_else(|| dict.get(keys[1]));
    match found {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(array)) => array.items.iter().map(|i| &i.value).collect(),
        Some(value) => vec![value],
    }
}

/// A stream's data with every filter undone.
pub(crate) fn stream(reader: &Reader, object: &Object, room: &Room) -> Option<Vec<u8>> {
    let Value::Dict(dict) = &object.value else {
        return None;
    };
    let raw = reader.raw(object).ok()?;
    let filters = list(dict, [b"Filter", b"F"]);
    let parms = list(dict, [b"DecodeParms", b"DP"]);
    // More than any writer uses, and each could grow the data again.
    if filters.len() > 4 {
        return None;
    }
    let mut data = raw.to_vec();
    for (at, filter) in filters.into_iter().enumerate() {
        let Value::Name(name) = filter else {
            return None;
        };
        let parms = match parms.get(at) {
            Some(Value::Dict(parms)) => Some(parms),
            None | Some(Value::Null) => None,
            Some(_) => return None,
        };
        let most = room.0.get().min(reader.limits.stream);
        data = match name.as_slice() {
            b"FlateDecode" | b"Fl" => filter::inflate(&data, most).ok()?,
            b"LZWDecode" | b"LZW" => {
                let early = parms.and_then(|p| p.count(b"EarlyChange")).unwrap_or(1);
                lzw(&data, early != 0, usize::try_from(most).ok()?)?
            }
            b"ASCIIHexDecode" | b"AHx" => hex(&data)?,
            b"ASCII85Decode" | b"A85" => base85(&data)?,
            b"RunLengthDecode" | b"RL" => runs(&data, usize::try_from(most).ok()?)?,
            _ => return None,
        };
        room.take(data.len())?;
        if let Some(parms) = parms.filter(|p| p.has(b"Predictor")) {
            data = filter::unpredict(parms, data).ok()?;
        }
    }
    Some(data)
}

fn hex(data: &[u8]) -> Option<Vec<u8>> {
    let end = data.iter().position(|&b| b == b'>').unwrap_or(data.len());
    let digits = data[..end].iter().filter(|b| !b.is_ascii_whitespace());
    let digits = digits.map(|&b| char::from(b).to_digit(16).map(|d| d as u8));
    let digits = digits.collect::<Option<Vec<u8>>>()?;
    let pairs = digits.chunks(2);
    Some(
        pairs
            .map(|p| p[0] * 16 + p.get(1).copied().unwrap_or(0))
            .collect(),
    )
}

fn base85(data: &[u8]) -> Option<Vec<u8>> {
    let (mut out, mut group) = (Vec::with_capacity(data.len()), Vec::with_capacity(5));
    let data = data.strip_prefix(b"<~").unwrap_or(data);
    for &byte in data.iter().take_while(|&&b| b != b'~') {
        match byte {
            _ if byte.is_ascii_whitespace() || byte == 0 => continue,
            b'z' if group.is_empty() => out.extend([0; 4]),
            b'!'..=b'u' => group.push(u32::from(byte - b'!')),
            _ => return None,
        }
        if group.len() == 5 {
            out.extend(word(&group)?);
            group.clear();
        }
    }
    if group.is_empty() {
        return Some(out);
    }
    // A short last group stands for one byte fewer than it has digits.
    let kept = group.len() - 1;
    group.resize(5, 84);
    out.extend(&word(&group)?[..kept]);
    Some(out)
}

fn word(group: &[u32]) -> Option<[u8; 4]> {
    let value = group
        .iter()
        .try_fold(0u32, |n, &digit| n.checked_mul(85)?.checked_add(digit))?;
    Some(value.to_be_bytes())
}

fn runs(data: &[u8], most: usize) -> Option<Vec<u8>> {
    let (mut out, mut at) = (Vec::new(), 0);
    while let Some(&length) = data.get(at) {
        let count = usize::from(length);
        match length {
            0..=127 => {
                out.extend_from_slice(data.get(at + 1..at + 2 + count)?);
                at += count + 2;
            }
            128 => break,
            _ => {
                let byte = *data.get(at + 1)?;
                out.resize(out.len() + 257 - count, byte);
                at += 2;
            }
        }
        if out.len() > most {
            return None;
        }
    }
    Some(out)
}

/// The variable-length codes of TIFF: 256 starts again, 257 ends.
fn lzw(data: &[u8], early: bool, most: usize) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::new();
    // Where in `out` each code past 257 was first written.
    let mut table: Vec<(usize, usize)> = Vec::new();
    let (mut held, mut bits, mut width) = (0u32, 0u32, 9u32);
    let mut last: Option<(usize, usize)> = None;
    for &byte in data {
        held = held << 8 | u32::from(byte);
        bits += 8;
        if bits < width {
            continue;
        }
        bits -= width;
        let code = (held >> bits) as usize & ((1 << width) - 1);
        held &= (1 << bits) - 1;
        match code {
            256 => {
                table.clear();
                (width, last) = (9, None);
                continue;
            }
            257 => break,
            _ => {}
        }
        let from = out.len();
        if code < 256 {
            out.push(code as u8);
        } else if let Some(&(start, length)) = table.get(code - 258) {
            out.extend_from_within(start..start + length);
        } else {
            // The one code that can be used as it is being defined.
            let (start, length) = last.filter(|_| code - 258 == table.len())?;
            out.extend_from_within(start..start + length);
            out.push(out[start]);
        }
        if out.len() > most {
            return None;
        }
        if let Some((start, length)) = last.filter(|_| table.len() < 4096 - 258) {
            // What was written before and the first byte now stand together.
            table.push((start, length + 1));
        }
        last = Some((from, out.len() - from));
        let next = table.len() + 258 + usize::from(early);
        width = match next {
            0..=511 => 9,
            512..=1023 => 10,
            1024..=2047 => 11,
            _ => 12,
        };
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_encoding_gives_back_its_text() {
        assert_eq!(hex(b"48 65 6C6c 7>rest").unwrap(), b"Hellp");
        assert_eq!(base85(b"<~87cURD]i,\"Ebo80~>").unwrap(), b"Hello World!");
        assert_eq!(base85(b"z87cUR").unwrap(), b"\0\0\0\0Hell");
        assert_eq!(runs(b"\x01ab\xfec\x80zz", 100).unwrap(), b"abccc");
        assert!(runs(b"\x81a", 100).is_none());
        // The example in the specification's section on LZW.
        let packed = [0x80, 0x0b, 0x60, 0x50, 0x22, 0x0c, 0x0c, 0x85, 0x01];
        let plain = [45, 45, 45, 45, 45, 65, 45, 45, 45, 66];
        assert_eq!(lzw(&packed, true, 100).unwrap(), plain);
        assert!(lzw(&packed, true, 5).is_none());
    }

    /// Long enough for codes of every width, against a plain encoder.
    #[test]
    fn long_lzw_data_is_read() {
        let plain: Vec<u8> = (0..60_000u32).map(|n| (n * n / 7 % 251) as u8).collect();
        let mut table = std::collections::HashMap::new();
        let (mut out, mut held, mut bits) = (Vec::new(), 0u64, 0u32);
        let mut width = 9;
        let mut put = |code: u32, width: u32| {
            held = held << width | u64::from(code);
            bits += width;
            while bits >= 8 {
                bits -= 8;
                out.push((held >> bits) as u8);
                held &= (1 << bits) - 1;
            }
        };
        put(256, 9);
        let mut run: Vec<u8> = Vec::new();
        let code = |table: &std::collections::HashMap<Vec<u8>, u32>, run: &[u8]| match run {
            [one] => u32::from(*one),
            _ => table[run],
        };
        for &byte in &plain {
            let longer = [run.as_slice(), &[byte]].concat();
            if longer.len() == 1 || table.contains_key(&longer) {
                run = longer;
                continue;
            }
            put(code(&table, &run), width);
            table.insert(longer, 258 + table.len() as u32);
            // The writer is one entry ahead of the reader.
            width = match table.len() + 258 {
                0..=511 => 9,
                512..=1023 => 10,
                1024..=2047 => 11,
                _ => 12,
            };
            if table.len() + 258 == 4095 {
                put(256, 12);
                table.clear();
                width = 9;
            }
            run = vec![byte];
        }
        put(code(&table, &run), width);
        put(257, 12);
        put(0, 7);
        let read = lzw(&out, true, 1 << 20).unwrap();
        assert!(read.starts_with(&plain));
    }
}
