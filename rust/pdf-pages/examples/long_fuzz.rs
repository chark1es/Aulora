//! Damages files for as long as it is told, and never in the pixels of a picture, where most
//! damage does nothing. What is compressed is unpacked, damaged and packed again, so that it
//! gets past the decompression.
//!
//! `long_fuzz <the process> <PDFium's library> <seconds> <folder for what it finds> <PDFs>...`
//!
//! A file may end its own process, and that is written down, for PDFium's authors. It fails if
//! one does more than that: an answer that makes no sense, a call that isn't allowed, or a
//! process that isn't ended in time. It also fails if it did too little to say anything.
//! The first line says which, and [`verdict`] decides it.
use aulora_pdf_pages::{Area, Fault, Limits, Pages, Setup};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

#[path = "../src/damage.rs"]
mod damage;
#[path = "../src/synthetic.rs"]
mod synthetic;
#[path = "../src/verdict.rs"]
mod verdict;
use damage::damaged;
use synthetic::{Dice, hostile, report, simple};
use verdict::{Run, faults};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// How often it says how far it is, so that a run that is stopped has said something.
const TELLS: Duration = Duration::from_secs(300);
/// How many files are kept of each kind of end, and of those that did more than they may. A
/// disk that is full would end the whole run.
const KEPT: u64 = 20;
const LIMITS: Limits = Limits {
    memory: 256,
    open: Duration::from_secs(10),
    answer: Duration::from_secs(5),
};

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
        Err(Fault::Unguarded | Fault::Broken(_) | Fault::Io(_)) => {
            ("the process didn't work", false)
        }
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
    let made = seeds.len();
    for file in args {
        let bytes = std::fs::read(file)?;
        if bytes.len() < 1_500_000 {
            seeds.push(bytes);
        }
    }
    let real = seeds.len() - made;
    let setup = Setup {
        worker,
        argument: None,
        library: std::path::absolute(library)?,
        fallback: std::env::var_os("AULORA_FALLBACK").map(PathBuf::from),
        letters: std::env::var_os("AULORA_LETTERS").map(PathBuf::from),
        limits: LIMITS,
    };
    // Without a process every file would "fail", and none of that would mean anything.
    once(&setup, &seeds[0]).map_err(|why| format!("a good file isn't drawn: {why}"))?;
    std::fs::create_dir_all(&found)?;
    let start = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    let first = start.as_secs() << 24;
    let until = Instant::now() + Duration::from_secs(seconds);
    let (number, ends) = (AtomicU64::new(0), Mutex::new(BTreeMap::new()));
    let (wrong, slowest) = (AtomicU64::new(0), AtomicU64::new(0));
    let broken = AtomicBool::new(false);
    let many = std::thread::available_parallelism()?.get();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut told = Instant::now();
            while Instant::now() < until && !broken.load(Relaxed) {
                std::thread::sleep(Duration::from_secs(1));
                if told.elapsed() >= TELLS {
                    told = Instant::now();
                    let left = until.saturating_duration_since(told).as_secs() / 60;
                    let (all, wrong) = (number.load(Relaxed), wrong.load(Relaxed));
                    eprintln!("{all} files, {wrong} of them wrong, {left} minutes left");
                }
            }
        });
        for _ in 0..many {
            scope.spawn(|| {
                while Instant::now() < until && !broken.load(Relaxed) {
                    let number = first + number.fetch_add(1, Relaxed);
                    let mut dice = Dice(number.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
                    let seed = &seeds[dice.below(seeds.len())];
                    let file = damaged(seed, &mut dice);
                    let started = Instant::now();
                    let end = once(&setup, &file);
                    let took = started.elapsed();
                    slowest.fetch_max(took.as_millis() as u64, Relaxed);
                    if let Err(why @ (Fault::Unguarded | Fault::Broken(_) | Fault::Io(_))) = &end {
                        // That is this machine's fault, and goes on with every file.
                        eprintln!("the process doesn't start any more: {why}");
                        broken.store(true, Relaxed);
                        break;
                    }
                    let (name, mut fine) = name(&end);
                    // Every wait has its own limit, and there are seven.
                    fine &= took < LIMITS.open * 2 + LIMITS.answer * 7;
                    let before = wrong.fetch_add(u64::from(!fine), Relaxed);
                    let mut ends = ends.lock().unwrap_or_else(|e| e.into_inner());
                    let count: &mut u64 = ends.entry(name).or_default();
                    *count += 1;
                    let odd = !matches!(end, Ok(()) | Err(Fault::No(_)));
                    if (odd && *count <= KEPT) || (!fine && before < KEPT) {
                        let to = format!("{}-{number}.pdf", name.replace([' ', '\''], "-"));
                        let _ = std::fs::write(found.join(to), &file);
                    }
                }
            });
        }
    });
    let ends = ends.into_inner().unwrap_or_else(|e| e.into_inner());
    let run = Run {
        seconds,
        real,
        all: ends.values().sum(),
        drawn: ends.get("drawn").copied().unwrap_or_default(),
        wrong: wrong.load(Relaxed),
        broken: broken.load(Relaxed),
    };
    let why = faults(&run);
    let word = if why.is_empty() { "Passed" } else { "Failed" };
    println!(
        "## {word}: {} damaged files in {seconds} s, from {} good ones, of which {real} are real\n",
        run.all,
        seeds.len()
    );
    for why in &why {
        println!("- {why}");
    }
    println!("\n| What became of them | How many |\n| --- | --- |");
    for (name, count) in &ends {
        println!("| {name} | {count} |");
    }
    println!(
        "\nThe slowest took {} ms. The first has the number {first}.",
        slowest.load(Relaxed)
    );
    match why.is_empty() {
        true => Ok(()),
        false => Err(why.join(" ").into()),
    }
}
