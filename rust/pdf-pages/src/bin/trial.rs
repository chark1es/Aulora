//! Measures what the plan asks of PDFium, and prints a table in Markdown. It fails if the
//! process can reach something or a file brings more than its own process down.
//!
//! `trial <PDFium's library> [<host:port> outside of this machine]`
use aulora_pdf_pages::{Area, Fault, Limits, Pages, Setup, Size};
use std::{
    net::{TcpStream, ToSocketAddrs},
    path::PathBuf,
    process::ExitCode,
    time::{Duration, Instant},
};

#[path = "../synthetic.rs"]
mod synthetic;
use synthetic::{Dice, damaged, hostile, report, simple};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const PAGES: usize = 1000;
const DAMAGED: usize = 300;
/// A page of A4 this large fills a window of 1,200 pixels in height.
const SCALE: f32 = 1200.0 / 842.0;

fn row(what: &str, found: impl std::fmt::Display, limit: &str, met: Option<bool>) {
    let met = match met {
        None => "",
        Some(true) => "yes",
        Some(false) => "**no**",
    };
    println!("| {what} | {found} | {limit} | {met} |");
}

fn ms(time: Duration) -> String {
    format!("{:.1} ms", time.as_secs_f64() * 1000.0)
}

/// The middle one, and one that only 5 of 100 are above.
fn spread(times: &mut [Duration]) -> (Duration, Duration) {
    times.sort();
    let at = |share: usize| times[(times.len() * share / 100).min(times.len() - 1)];
    (at(50), at(95))
}

fn timed(what: &str, mut times: Vec<Duration>, most: u64) {
    let (middle, late) = spread(&mut times);
    let limit = Duration::from_millis(most);
    let found = format!("{}, 95%: {}", ms(middle), ms(late));
    row(
        what,
        found,
        &format!("95% in {most} ms"),
        Some(late <= limit),
    );
}

fn whole(size: Size, scale: f32) -> Area {
    Area {
        x: 0,
        y: 0,
        width: (size.width * scale) as u32,
        height: (size.height * scale) as u32,
    }
}

fn speed(setup: &Setup) -> Result<()> {
    let small = simple("");
    let mut starts = Vec::new();
    for _ in 0..20 {
        let started = Instant::now();
        let mut pages = Pages::open(setup, &small, None)?;
        let area = whole(pages.sizes()[0], 1.0);
        pages.tile(0, 1.0, area)?;
        starts.push(started.elapsed());
    }
    timed("Start, open a small file and draw it", starts, 300);

    let long = report(PAGES);
    let started = Instant::now();
    let mut pages = Pages::open(setup, &long, None)?;
    let opened = started.elapsed();
    let what = format!("Open {PAGES} pages ({:.1} MB)", long.len() as f64 / 1e6);
    let fine = opened <= Duration::from_secs(1);
    row(&what, ms(opened), "1 s", Some(fine));
    let sizes = pages.sizes().to_vec();
    if sizes.len() != PAGES {
        return Err("pages are missing".into());
    }
    let (mut drawn, mut read) = (Vec::new(), Vec::new());
    for (page, size) in sizes.iter().enumerate() {
        let (page, area) = (page as u32, whole(*size, SCALE));
        let started = Instant::now();
        pages.tile(page, SCALE, area)?;
        drawn.push(started.elapsed());
        let started = Instant::now();
        let text = pages.text(page)?;
        read.push(started.elapsed());
        if !text.text.contains(&format!("Page {page}, line 47")) {
            return Err(format!("text of page {page} is missing").into());
        }
    }
    timed("Draw a page, 1,200 pixels high", drawn, 50);
    timed("Text of a page with every letter's place", read, 50);
    let tile = Area {
        x: 1000,
        y: 1000,
        width: 1024,
        height: 1024,
    };
    let mut zoomed = Vec::new();
    for page in 0..50 {
        let started = Instant::now();
        pages.tile(page, 8.0, tile)?;
        zoomed.push(started.elapsed());
    }
    timed("Draw a tile of 1,024 pixels, zoomed in 8 times", zoomed, 50);
    let memory = pages.memory() >> 20;
    let what = format!("Memory after all {PAGES} pages");
    row(
        &what,
        format!("{memory} MiB"),
        "300 MiB",
        Some(memory <= 300),
    );
    Ok(())
}

/// Whether a file did no more than it may.
fn survives(setup: &Setup, bytes: &[u8]) -> (bool, String) {
    let started = Instant::now();
    let outcome = Pages::open(setup, bytes, None).and_then(|mut pages| {
        let size = pages.sizes().first().copied().unwrap_or_default();
        let mut area = whole(size, 1.0);
        (area.width, area.height) = (area.width.clamp(1, 1024), area.height.clamp(1, 1024));
        pages.tile(0, 1.0, area)?;
        pages.text(0).map(drop)
    });
    let within = started.elapsed() < setup.limits.open * 2 + setup.limits.answer * 3;
    let fine = !matches!(
        outcome,
        Err(Fault::Nonsense | Fault::Forbidden | Fault::Io(_))
    );
    let said = match outcome {
        Ok(()) => "drawn".into(),
        Err(why) => why.to_string(),
    };
    (within && fine, said)
}

fn hostility(setup: &Setup) -> bool {
    let setup = Setup {
        limits: Limits {
            memory: 256,
            open: Duration::from_secs(10),
            answer: Duration::from_secs(3),
        },
        ..setup.clone()
    };
    let mut all = true;
    for (name, bytes) in hostile() {
        let started = Instant::now();
        let (fine, said) = survives(&setup, &bytes);
        all &= fine;
        let found = format!("{said}, after {}", ms(started.elapsed()));
        row(
            &format!("Hostile: {name}"),
            found,
            "the app goes on",
            Some(fine),
        );
    }
    let (good, mut dice) = (report(3), Dice(0x0a11_ce55));
    let (mut drawn, mut ended, mut wrong) = (0, 0, 0);
    for _ in 0..DAMAGED {
        let (fine, said) = survives(&setup, &damaged(&good, &mut dice));
        wrong += usize::from(!fine);
        drawn += usize::from(said == "drawn");
        ended += usize::from(said == Fault::Ended.to_string());
    }
    let refused = DAMAGED - drawn - ended - wrong;
    let found =
        format!("{drawn} drawn, {refused} refused, {ended} ended the process, {wrong} did more");
    let what = format!("{DAMAGED} files with random damage");
    row(&what, found, "0 do more", Some(wrong == 0));
    all && wrong == 0
}

fn sandbox(setup: &Setup, outside: Option<&str>) -> Result<bool> {
    let private = std::env::temp_dir().join(format!("aulora-trial-{}", std::process::id()));
    std::fs::write(&private, "synthetic")?;
    let held = setup.examine(&private, &setup.worker);
    std::fs::remove_file(&private)?;
    let held = held?;
    let mut all = true;
    let mut say = |what: &str, held: bool| {
        all &= held;
        let found = if held { "refused" } else { "possible" };
        row(what, found, "refused", Some(held));
    };
    say("Open a file of the person's", held.no_files);
    say("Connect to this machine", held.no_network);
    say("Start a program", held.no_programs);
    if let Some(outside) = outside {
        let address = outside.to_socket_addrs()?.find(|it| it.is_ipv4());
        let address = address.ok_or("no such address")?;
        // Otherwise a missing network would look like a closed one.
        TcpStream::connect_timeout(&address, Duration::from_secs(10))?;
        say("Connect to the Internet", !setup.reaches_network(address)?);
    }
    let guard = Pages::open(setup, &simple(""), None)?.guard();
    row("Memory limited by the system", guard.memory, "", None);
    row("Ended for a forbidden call", guard.ends, "", None);
    Ok(all)
}

fn run() -> Result<bool> {
    let mut args = std::env::args().skip(1);
    let library = args.next().map(PathBuf::from).ok_or("name the library")?;
    let outside = args.next();
    let name = format!("aulora-pdf-worker{}", std::env::consts::EXE_SUFFIX);
    let setup = Setup {
        worker: std::env::current_exe()?.with_file_name(name),
        argument: None,
        library: std::path::absolute(library)?,
        fallback: None,
        letters: None,
        limits: Limits::default(),
    };
    println!(
        "## PDFium on {}, {}\n\n| What | Found | Limit | Met |\n| --- | --- | --- | --- |",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    for (what, path) in [("PDFium", &setup.library), ("Our process", &setup.worker)] {
        let size = std::fs::metadata(path)?.len() as f64 / 1e6;
        row(
            &format!("Size of {what}"),
            format!("{size:.1} MB"),
            "",
            None,
        );
    }
    speed(&setup)?;
    // Both, so that the table is whole.
    let closed = sandbox(&setup, outside.as_deref())?;
    Ok(hostility(&setup) && closed)
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => {
            eprintln!("the process isn't as closed as it has to be");
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("the trial broke off: {e}");
            ExitCode::FAILURE
        }
    }
}
