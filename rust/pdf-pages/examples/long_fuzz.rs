//! Damages files for as long as it is told, and never in the pixels of a picture, where most
//! damage does nothing. What is compressed is unpacked, damaged and packed again, so that it
//! gets past the decompression.
//!
//! `long_fuzz <the process> <PDFium's library> <seconds> <folder for what it finds> <PDFs>...`
//!
//! A file may end its own process, and that is written down, for PDFium's authors. It fails if
//! one does more than that: an answer that makes no sense, a call that isn't allowed, or a
//! process that isn't ended in time.
use aulora_pdf_pages::{Area, Fault, Limits, Pages, Setup};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    ops::Range,
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

#[path = "../src/synthetic.rs"]
mod synthetic;
use synthetic::{Dice, hostile, report, simple};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Most of one stream that is unpacked.
const UNPACKED: u64 = 4 << 20;
/// How many files are kept of each kind of end.
const KEPT: u64 = 20;
const LIMITS: Limits = Limits {
    memory: 256,
    open: Duration::from_secs(10),
    answer: Duration::from_secs(5),
};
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

#[derive(Clone, Copy, PartialEq)]
enum Kind {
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

/// The file in parts, each of one kind.
fn parts(file: &[u8]) -> Vec<(Range<usize>, Kind)> {
    let (mut all, mut from) = (Vec::new(), 0);
    while let Some(at) = find(file, b"stream", from) {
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
        from = end;
    }
    all.push((from..file.len(), Kind::Plain));
    all.retain(|(range, kind)| !range.is_empty() && *kind != Kind::Picture);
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

fn damaged(file: &[u8], dice: &mut Dice) -> Vec<u8> {
    let mut file = file.to_vec();
    for _ in 0..=dice.below(4) {
        let parts = parts(&file);
        let Some((range, kind)) = parts.get(dice.below(parts.len())).cloned() else {
            break;
        };
        let mut part = file[range.clone()].to_vec();
        if kind == Kind::Packed {
            let mut plain = Vec::new();
            // What was unpacked before an error counts too.
            let _ = ZlibDecoder::new(&part[..])
                .take(UNPACKED)
                .read_to_end(&mut plain);
            for _ in 0..=dice.below(4) {
                damage(&mut plain, dice);
            }
            let mut packed = ZlibEncoder::new(Vec::new(), Compression::fast());
            if packed.write_all(&plain).is_err() {
                continue;
            }
            part = packed.finish().unwrap_or_default();
        } else {
            damage(&mut part, dice);
        }
        let mut head = file[..range.start].to_vec();
        if head.ends_with(b"\n") && dice.below(4) > 0 {
            length(&mut head, part.len());
        }
        head.extend(part);
        head.extend(&file[range.end..]);
        file = head;
    }
    file
}

fn once(setup: &Setup, bytes: &[u8]) -> std::result::Result<(), Fault> {
    let mut pages = Pages::open(setup, bytes, None)?;
    for page in 0..pages.sizes().len().min(3) {
        let size = pages.sizes()[page];
        let width = (size.width as u32).clamp(1, 600);
        let height = (size.height as u32).clamp(1, 800);
        let area = Area {
            x: 0,
            y: 0,
            width,
            height,
        };
        match pages.tile(page as u32, 1.0, area).map(drop) {
            Ok(()) | Err(Fault::No(_)) => {}
            Err(fault) => return Err(fault),
        }
        match pages.text(page as u32).map(drop) {
            Ok(()) | Err(Fault::No(_)) => {}
            Err(fault) => return Err(fault),
        }
    }
    Ok(())
}

fn name(end: &std::result::Result<(), Fault>) -> (&'static str, bool) {
    match end {
        Ok(()) => ("drawn", true),
        Err(Fault::No(_)) => ("refused", true),
        Err(Fault::Ended) => ("ended its process", true),
        Err(Fault::TooSlow) => ("too slow", true),
        Err(Fault::TooMuchMemory) => ("too much memory", true),
        Err(Fault::Forbidden) => ("a forbidden call", false),
        Err(Fault::Nonsense) => ("an answer without sense", false),
        Err(Fault::Broken(_) | Fault::Io(_)) => ("the process didn't work", false),
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let mut next = || args.next().map(PathBuf::from).ok_or("more has to be named");
    let (worker, library, seconds, found) = (next()?, next()?, next()?, next()?);
    let seconds: u64 = seconds.to_string_lossy().parse()?;
    let mut seeds = vec![simple(""), report(3)];
    // Those that are only large would take all the time.
    seeds.extend(
        hostile()
            .into_iter()
            .map(|it| it.1)
            .filter(|it| it.len() < 100_000),
    );
    for file in args {
        let bytes = std::fs::read(file)?;
        if bytes.len() < 1_500_000 {
            seeds.push(bytes);
        }
    }
    let setup = Setup {
        worker,
        argument: None,
        library: std::path::absolute(library)?,
        limits: LIMITS,
    };
    std::fs::create_dir_all(&found)?;
    let start = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    let first = start.as_secs() << 24;
    let until = Instant::now() + Duration::from_secs(seconds);
    let (number, ends) = (AtomicU64::new(0), Mutex::new(BTreeMap::new()));
    let (wrong, slowest) = (AtomicU64::new(0), AtomicU64::new(0));
    let many = std::thread::available_parallelism()?.get();
    std::thread::scope(|scope| {
        for _ in 0..many {
            scope.spawn(|| {
                while Instant::now() < until {
                    let number = first + number.fetch_add(1, Relaxed);
                    let mut dice = Dice(number.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
                    let seed = &seeds[dice.below(seeds.len())];
                    let file = damaged(seed, &mut dice);
                    let started = Instant::now();
                    let end = once(&setup, &file);
                    let took = started.elapsed();
                    slowest.fetch_max(took.as_millis() as u64, Relaxed);
                    let (name, mut fine) = name(&end);
                    // Every wait has its own limit, and there are seven.
                    fine &= took < LIMITS.open * 2 + LIMITS.answer * 7;
                    wrong.fetch_add(u64::from(!fine), Relaxed);
                    let mut ends = ends.lock().unwrap_or_else(|e| e.into_inner());
                    let count: &mut u64 = ends.entry(name).or_default();
                    *count += 1;
                    let odd = !matches!(end, Ok(()) | Err(Fault::No(_)));
                    if (odd && *count <= KEPT) || !fine {
                        let to = format!("{}-{number}.pdf", name.replace([' ', '\''], "-"));
                        let _ = std::fs::write(found.join(to), &file);
                    }
                }
            });
        }
    });
    let all = number.load(Relaxed);
    println!(
        "## {all} damaged files in {seconds} s, from {} good ones\n",
        seeds.len()
    );
    println!("| What became of them | How many |\n| --- | --- |");
    for (name, count) in ends.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        println!("| {name} | {count} |");
    }
    println!(
        "\nThe slowest took {} ms. The first has the number {first}.",
        slowest.load(Relaxed)
    );
    match wrong.load(Relaxed) {
        0 => Ok(()),
        wrong => Err(format!("{wrong} files did more than they may").into()),
    }
}
