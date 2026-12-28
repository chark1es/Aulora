//! Undoes the compression of the two kinds of stream that have to be read:
//! cross-reference and object streams. Flate, with or without PNG prediction.

use crate::Refusal;
use crate::limits::{Budget, Limits, TOO_MUCH};
use crate::parse::DAMAGED;
use crate::value::{Dict, Value};
use std::io::{ErrorKind, Read};

const UNSUPPORTED: Refusal = Refusal("the file uses a compression that isn't supported");

/// The single entry of `key`, whether or not it is wrapped in an array.
fn single<'a>(dict: &'a Dict, key: &[u8]) -> Result<Option<&'a Value>, Refusal> {
    match dict.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(array)) => match array.items.as_slice() {
            [] => Ok(None),
            [only] => Ok(Some(&only.value)),
            _ => Err(UNSUPPORTED),
        },
        Some(value) => Ok(Some(value)),
    }
}

pub(crate) fn decode(
    dict: &Dict,
    raw: &[u8],
    limits: &Limits,
    budget: &Budget,
) -> Result<Vec<u8>, Refusal> {
    let room = budget.room(limits);
    let data = match single(dict, b"Filter")? {
        None => raw.to_vec(),
        Some(Value::Name(name)) if name == b"FlateDecode" => inflate(raw, room)?,
        Some(_) => return Err(UNSUPPORTED),
    };
    if data.len() as u64 > room {
        return Err(TOO_MUCH);
    }
    budget.inflate(data.len());
    let mut data = data;
    data.shrink_to_fit();
    match single(dict, b"DecodeParms")? {
        None | Some(Value::Null) => Ok(data),
        Some(Value::Dict(parms)) => unpredict(parms, data).map(|mut out| {
            out.shrink_to_fit();
            out
        }),
        Some(_) => Err(UNSUPPORTED),
    }
}

/// At most `room` bytes and one more, however much the stream would give.
pub(crate) fn inflate(raw: &[u8], room: u64) -> Result<Vec<u8>, Refusal> {
    let mut data = Vec::new();
    let decoder = flate2::read::ZlibDecoder::new(raw);
    let read = decoder.take(room.saturating_add(1)).read_to_end(&mut data);
    // Some writers end at a sync flush and never close the stream. All that
    // was written is then there, and what reads it counts what it needs.
    let flushed = raw.ends_with(&[0, 0, 0xff, 0xff]);
    match read {
        Err(error) if !(flushed && error.kind() == ErrorKind::UnexpectedEof) => {
            return Err(DAMAGED);
        }
        _ => {}
    }
    if data.len() as u64 > room {
        return Err(TOO_MUCH);
    }
    Ok(data)
}

pub(crate) fn unpredict(parms: &Dict, data: Vec<u8>) -> Result<Vec<u8>, Refusal> {
    let setting = |key: &[u8], default| match parms.get(key) {
        None => Ok(default),
        Some(_) => parms.count(key).ok_or(UNSUPPORTED),
    };
    let predictor = setting(b"Predictor", 1)?;
    if predictor == 1 {
        return Ok(data);
    }
    let columns = setting(b"Columns", 1)?;
    let plain = setting(b"Colors", 1)? == 1 && setting(b"BitsPerComponent", 8)? == 8;
    if !(10..=15).contains(&predictor) || !plain || !(1..=4096).contains(&columns) {
        return Err(UNSUPPORTED);
    }
    png(&data, columns as usize)
}

/// PNG's row filters, one byte a pixel.
fn png(data: &[u8], columns: usize) -> Result<Vec<u8>, Refusal> {
    let mut out: Vec<u8> = Vec::with_capacity(data.len());
    for row in data.chunks(columns + 1) {
        if row.len() != columns + 1 {
            return Err(DAMAGED);
        }
        let start = out.len();
        for (i, &byte) in row[1..].iter().enumerate() {
            let left = if i > 0 { out[start + i - 1] } else { 0 };
            let up = if start > 0 {
                out[start - columns + i]
            } else {
                0
            };
            let corner = if start > 0 && i > 0 {
                out[start - columns + i - 1]
            } else {
                0
            };
            let guess = match row[0] {
                0 => 0,
                1 => left,
                2 => up,
                3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
                4 => paeth(left, up, corner),
                _ => return Err(DAMAGED),
            };
            out.push(byte.wrapping_add(guess));
        }
    }
    Ok(out)
}

fn paeth(left: u8, up: u8, corner: u8) -> u8 {
    let guess = i16::from(left) + i16::from(up) - i16::from(corner);
    let off = |value: u8| (guess - i16::from(value)).abs();
    if off(left) <= off(up) && off(left) <= off(corner) {
        left
    } else if off(up) <= off(corner) {
        up
    } else {
        corner
    }
}
