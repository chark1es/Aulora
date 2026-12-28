//! Damage to a PDF that gets past its first lines of defence, for the long run and its test.
use super::synthetic::Dice;
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use std::{
    io::{Read, Write},
    ops::Range,
};

/// Most of one stream that is unpacked.
const UNPACKED: u64 = 4 << 20;
/// Numbers that programs forget.
const NUMBERS: [&str; 16] = [
    "0",
    "-1",
    "1",
    "255",
    "256",
    "65535",
    "65536",
    "2147483647",
    "-2147483648",
    "4294967295",
    "4294967296",
    "9223372036854775807",
    "1e38",
    "-0.0000001",
    "3.4028236e38",
    "99999999999999999999",
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// Objects, their entries and the table.
    Plain,
    Packed,
    /// A stream that is left alone.
    Picture,
}

fn find(bytes: &[u8], what: &[u8], from: usize) -> Option<usize> {
    let rest = bytes.get(from..)?;
    let at = rest.windows(what.len()).position(|it| it == what)?;
    Some(from + at)
}

fn holds(bytes: &[u8], what: &[u8]) -> bool {
    find(bytes, what, 0).is_some()
}

/// The whole file in parts, each of one kind.
pub fn parts(file: &[u8]) -> Vec<(Range<usize>, Kind)> {
    let (mut all, mut from, mut search) = (Vec::new(), 0, 0);
    while let Some(at) = find(file, b"stream", search) {
        let line = file[at + 6..]
            .iter()
            .take(2)
            .take_while(|b| b"\r\n".contains(b));
        let start = at + 6 + line.count();
        let Some(end) = find(file, b"endstream", start) else {
            break;
        };
        // Its entries stand in front of it.
        let head = &file[from.max(at.saturating_sub(2000))..at];
        let picture = [
            &b"/Image"[..],
            b"DCTDecode",
            b"JPXDecode",
            b"JBIG2",
            b"CCITT",
        ];
        let kind = if picture.iter().any(|name| holds(head, name)) {
            Kind::Picture
        } else if holds(head, b"FlateDecode") {
            Kind::Packed
        } else {
            Kind::Plain
        };
        all.push((from..start, Kind::Plain));
        all.push((start..end, kind));
        // The end of a stream has the same word in it.
        (from, search) = (end, end + b"endstream".len());
    }
    all.push((from..file.len(), Kind::Plain));
    all.retain(|(range, _)| !range.is_empty());
    all
}

fn border(byte: u8) -> bool {
    byte.is_ascii_whitespace() || b"<>[]()/{}%".contains(&byte)
}

/// The word around this place.
fn word(bytes: &[u8], at: usize) -> Range<usize> {
    let before = bytes[..at].iter().rev().take_while(|b| !border(**b));
    let after = bytes[at..].iter().take_while(|b| !border(**b));
    at - before.count()..at + after.count()
}

/// One change that a careless or evil program could make.
fn damage(bytes: &mut Vec<u8>, dice: &mut Dice) {
    if bytes.is_empty() {
        return;
    }
    let at = dice.below(bytes.len());
    let here = word(bytes, at);
    match dice.below(8) {
        0..3 => {
            let number = NUMBERS[dice.below(NUMBERS.len())].as_bytes();
            // The next number after this place, or the word here.
            let next = (at..bytes.len().min(at + 200)).find(|at| bytes[*at].is_ascii_digit());
            let there = next.map_or(here, |at| word(bytes, at));
            let mut new = number.to_vec();
            // As long as before, so that the table of the file stays right.
            if dice.below(2) == 0 && new.len() < there.len() {
                new.resize(there.len(), b' ');
            }
            bytes.splice(there, new);
        }
        3 => drop(bytes.drain(here)),
        4 => {
            let from = dice.below(bytes.len());
            let other = bytes[word(bytes, from)].to_vec();
            bytes.splice(here, other);
        }
        5 => bytes[at] ^= 1 << dice.below(8),
        6 => {
            let end = (at + dice.below(400)).min(bytes.len());
            let part = bytes[at..end].to_vec();
            for _ in 0..=dice.below(6) {
                bytes.splice(at..at, part.iter().copied());
            }
        }
        _ => {
            let open = [&b"["[..], b"<<", b"q ", b"BT ", b"("][dice.below(5)];
            let many = open.repeat(1 + dice.below(300));
            bytes.splice(at..at, many);
        }
    }
}

/// Says the new length in front of a stream, if it was said there as a number.
fn length(head: &mut Vec<u8>, new: usize) {
    let from = head.len().saturating_sub(2000);
    let Some(at) = find(head, b"/Length ", from) else {
        return;
    };
    let number = word(head, at + 8);
    if head[number.end..].starts_with(b" 0 R") {
        return;
    }
    head.splice(number, new.to_string().into_bytes());
}

/// The file with a few changes. Its parts are told apart once, in the good file, so that no
/// change makes the next one take a picture for something else.
pub fn damaged(file: &[u8], dice: &mut Dice) -> Vec<u8> {
    let (ranges, kinds): (Vec<_>, Vec<_>) = parts(file).into_iter().unzip();
    let mut pieces: Vec<Vec<u8>> = ranges.into_iter().map(|it| file[it].to_vec()).collect();
    let open = |at: &usize| kinds[*at] != Kind::Picture;
    let open: Vec<usize> = (0..pieces.len()).filter(open).collect();
    if open.is_empty() {
        return Vec::new();
    }
    for _ in 0..=dice.below(4) {
        let at = open[dice.below(open.len())];
        if kinds[at] == Kind::Packed {
            let mut plain = Vec::new();
            // What was unpacked before an error counts too.
            let _ = ZlibDecoder::new(&pieces[at][..])
                .take(UNPACKED)
                .read_to_end(&mut plain);
            for _ in 0..=dice.below(4) {
                damage(&mut plain, dice);
            }
            let mut packed = ZlibEncoder::new(Vec::new(), Compression::fast());
            if packed.write_all(&plain).is_err() {
                continue;
            }
            pieces[at] = packed.finish().unwrap_or_default();
        } else {
            damage(&mut pieces[at], dice);
        }
        let new = pieces[at].len();
        // Its entries, if this is a stream, are what stands in front of it.
        if at > 0 && kinds[at - 1] == Kind::Plain && dice.below(4) > 0 {
            length(&mut pieces[at - 1], new);
        }
    }
    pieces.concat()
}
