//! What it costs a small server to draw pages for clients that can't: time, memory and the
//! size of a picture, for one reader and for several at once. Prints tables in Markdown.
//!
//! `small_server <the process> <PDFium's library>`, best in a container with the limits of
//! such a server. It fails if the process isn't closed there, or if a page can't be drawn.
use aulora_pdf_pages::{Area, Limits, Pages, Setup, Text, Tile};
use image::{
    ExtendedColorType, ImageEncoder,
    codecs::{
        jpeg::JpegEncoder,
        png::{CompressionType, FilterType, PngEncoder},
        webp::WebPEncoder,
    },
};
use std::{
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};

#[path = "../src/synthetic.rs"]
mod synthetic;
use synthetic::{Dice, drawing, report, scans};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const TRIES: usize = 20;
/// The longest side of one tile.
const SIDE: u32 = aulora_pdf_pages::MOST_SIDE;

fn ms(time: Duration) -> String {
    format!("{:.0} ms", time.as_secs_f64() * 1000.0)
}

fn spread(times: &mut [Duration]) -> String {
    times.sort();
    let at = |share: usize| times[(times.len() * share / 100).min(times.len() - 1)];
    format!("{}, 95%: {}", ms(at(50)), ms(at(95)))
}

/// A sheet of A4 at 200 dots per inch as a scanner gives it: paper that isn't quite white,
/// and words.
fn scan() -> Result<Vec<u8>> {
    let (width, height) = (1654u32, 2339u32);
    let mut dice = Dice(0x5ca7);
    let mut pixels = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        for x in 0..width {
            let inside = (150..width - 150).contains(&x) && (200..height - 200).contains(&y);
            let word = (x / 11 + y / 40 * 7) % 9 != 0;
            let ink = inside && word && y % 40 < 22 && (x * 7 + y * 3) % 11 < 4;
            let light = if ink { 40 } else { 236 } + dice.below(14) as u8;
            pixels.extend([light, light, light.saturating_sub(6)]);
        }
    }
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 80).write_image(
        &pixels,
        width,
        height,
        ExtendedColorType::Rgb8,
    )?;
    Ok(bytes)
}

/// A whole page so many pixels wide, which can take more than one tile.
fn page(pages: &mut Pages, number: u32, width: u32) -> Result<Tile> {
    let size = pages.sizes()[number as usize];
    let scale = width as f32 / size.width;
    let height = (size.height * scale).round() as u32;
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for y in (0..height).step_by(SIDE as usize) {
        let area = Area {
            x: 0,
            y: y as i32,
            width,
            height: SIDE.min(height - y),
        };
        pixels.extend(pages.tile(number, scale, area)?.pixels);
    }
    Ok(Tile {
        width,
        height,
        pixels,
    })
}

fn rgb(tile: &Tile) -> Vec<u8> {
    let (each, _) = tile.pixels.as_chunks::<4>();
    let each = each.iter();
    each.flat_map(|it| [it[2], it[1], it[0]]).collect()
}

fn write(encoder: impl ImageEncoder, tile: &Tile, pixels: &[u8]) -> Result<()> {
    encoder.write_image(pixels, tile.width, tile.height, ExtendedColorType::Rgb8)?;
    Ok(())
}

fn png(tile: &Tile) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let encoder =
        PngEncoder::new_with_quality(&mut bytes, CompressionType::Fast, FilterType::Adaptive);
    write(encoder, tile, &rgb(tile))?;
    Ok(bytes)
}

fn jpeg(tile: &Tile) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    write(
        JpegEncoder::new_with_quality(&mut bytes, 85),
        tile,
        &rgb(tile),
    )?;
    Ok(bytes)
}

fn webp(tile: &Tile) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    write(WebPEncoder::new_lossless(&mut bytes), tile, &rgb(tile))?;
    Ok(bytes)
}

fn written(tile: &Tile, how: fn(&Tile) -> Result<Vec<u8>>) -> Result<String> {
    let started = Instant::now();
    let bytes = how(tile)?;
    Ok(format!(
        "{} kB in {}",
        bytes.len() / 1000,
        ms(started.elapsed())
    ))
}

/// Everything for one page: a new process, the file, the picture and the text.
fn once(setup: &Setup, file: &[u8], number: u32, width: u32) -> Result<(Tile, Text, u64)> {
    let mut pages = Pages::open(setup, file, None)?;
    let tile = page(&mut pages, number, width)?;
    let text = pages.text(number)?;
    Ok((tile, text, pages.memory()))
}

/// How much of the container's memory was used at the most, if it says so.
fn peak() -> String {
    let read = std::fs::read_to_string("/sys/fs/cgroup/memory.peak");
    let bytes = read.ok().and_then(|text| text.trim().parse::<u64>().ok());
    bytes.map_or("unknown".into(), |bytes| format!("{} MiB", bytes >> 20))
}

fn alone(setup: &Setup, files: &[(&str, u32, Vec<u8>)]) -> Result<()> {
    println!("### One page at a time, each with a process of its own\n");
    println!("| Page | Wide | Everything but the picture's format | Memory | PNG | JPEG | WebP |");
    println!("| --- | --- | --- | --- | --- | --- | --- |");
    for (name, number, file) in files {
        for width in [800, 1600] {
            let (mut times, mut memory, mut last) = (Vec::new(), 0, None);
            for _ in 0..TRIES {
                let started = Instant::now();
                let (tile, _, used) = once(setup, file, *number, width)?;
                times.push(started.elapsed());
                memory = memory.max(used);
                last = Some(tile);
            }
            let tile = last.ok_or("nothing was drawn")?;
            println!(
                "| {name}, {:.1} MB | {width} | {} | {} MiB | {} | {} | {} |",
                file.len() as f64 / 1e6,
                spread(&mut times),
                memory >> 20,
                written(&tile, png)?,
                written(&tile, jpeg)?,
                written(&tile, webp)?,
            );
        }
    }
    Ok(())
}

/// The same pages from a process that stays with its file.
fn kept(setup: &Setup, files: &[(&str, u32, Vec<u8>)]) -> Result<()> {
    println!("\n### The next page of a file that is still open, 1,600 pixels wide\n");
    println!("| Page | Picture | Text | Memory |\n| --- | --- | --- | --- |");
    for (name, _, file) in files {
        let mut pages = Pages::open(setup, file, None)?;
        let count = pages.sizes().len() as u32;
        let (mut drawn, mut read) = (Vec::new(), Vec::new());
        for number in 0..TRIES as u32 {
            let started = Instant::now();
            page(&mut pages, number % count, 1600)?;
            drawn.push(started.elapsed());
            let started = Instant::now();
            pages.text(number % count)?;
            read.push(started.elapsed());
        }
        println!(
            "| {name} | {} | {} | {} MiB |",
            spread(&mut drawn),
            spread(&mut read),
            pages.memory() >> 20
        );
    }
    Ok(())
}

/// Readers who never pause: each opens, draws, reads and writes a PNG again and again.
fn together(setup: &Setup, files: &[(&str, u32, Vec<u8>)]) -> Result<()> {
    println!("\n### Several at once, 1,600 pixels wide, with the picture as PNG\n");
    println!("| Page | At once | Pages in a second | Each takes | Memory of the container |");
    println!("| --- | --- | --- | --- | --- |");
    for (name, number, file) in files {
        for readers in [1, 2, 4, 8] {
            let times = Mutex::new(Vec::new());
            let started = Instant::now();
            let failed = std::thread::scope(|scope| {
                let reader = || -> std::result::Result<(), String> {
                    for _ in 0..TRIES / 2 {
                        let started = Instant::now();
                        let made = once(setup, file, *number, 1600);
                        let (tile, _, _) = made.map_err(|e| e.to_string())?;
                        png(&tile).map_err(|e| e.to_string())?;
                        let mut times = times.lock().map_err(|e| e.to_string())?;
                        times.push(started.elapsed());
                    }
                    Ok(())
                };
                let readers: Vec<_> = (0..readers).map(|_| scope.spawn(reader)).collect();
                let mut ends = readers.into_iter().map(|reader| reader.join());
                ends.find_map(|end| match end {
                    Ok(Ok(())) => None,
                    Ok(Err(why)) => Some(why),
                    Err(_) => Some("a reader broke off".into()),
                })
            });
            if let Some(why) = failed {
                return Err(why.into());
            }
            let whole = started.elapsed().as_secs_f64();
            let mut times = times.into_inner()?;
            println!(
                "| {name} | {readers} | {:.0} | {} | {} |",
                times.len() as f64 / whole,
                spread(&mut times),
                peak()
            );
        }
    }
    println!("\nThe memory is the highest so far, with everything that was measured before.");
    Ok(())
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let (Some(worker), Some(library)) = (args.next(), args.next()) else {
        return Err("name the process and the library".into());
    };
    let setup = Setup {
        worker,
        argument: None,
        library,
        fallback: None,
        letters: None,
        limits: Limits::default(),
    };
    let processors = std::thread::available_parallelism()?;
    println!("## Pages from a small server, {processors} processors\n");
    let report = report(100);
    let guard = Pages::open(&setup, &report, None)?.guard();
    println!("In this container: {guard:?}\n");
    if !guard.closed || !guard.ends {
        return Err("the process isn't closed in this container".into());
    }
    let sheet = scan()?;
    let files = [
        ("Text of a report", 3, report),
        ("Map of 100,000 lines", 0, drawing(100_000)),
        ("Scan, one page", 0, scans(1, (1654, 2339), &sheet)),
        ("Scans, 60 pages", 40, scans(60, (1654, 2339), &sheet)),
    ];
    alone(&setup, &files)?;
    kept(&setup, &files)?;
    together(&setup, &files)
}
