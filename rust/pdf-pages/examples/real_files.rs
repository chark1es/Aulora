//! Draws real files as the server and the desktop would, without any font of the system, and
//! compares them with what another program makes of them with fonts.
//!
//! `real_files <the process> <PDFium's library> <folder from real.sh> <real.sha256>` prints a
//! table and writes both pictures side by side into `<folder>/both`. It says where to look.
//! What it means that a page looks different, somebody has to see.
//!
//! `AULORA_FALLBACK` can name the font for Chinese, Japanese and Korean, and `AULORA_LETTERS` the
//! one for Greek, Cyrillic and Hebrew.
//!
//! It fails if a listed file isn't there, or if any page isn't drawn and compared.
use aulora_pdf_pages::{Area, Fault, Limits, Pages, Setup};
use image::{GrayImage, Luma, RgbImage, imageops};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Instant,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const WIDE: u32 = 800;
/// Squares of this many pixels are compared.
const CELL: u32 = 16;

fn draw(pages: &mut Pages, page: u32) -> std::result::Result<RgbImage, Fault> {
    let size = pages.sizes()[page as usize];
    let scale = WIDE as f32 / size.width;
    let height = ((size.height * scale).round() as u32).clamp(1, 2048);
    let area = Area {
        x: 0,
        y: 0,
        width: WIDE,
        height,
    };
    let tile = pages.tile(page, scale, area)?;
    let (pixels, _) = tile.pixels.as_chunks::<4>();
    let rgb = pixels.iter().flat_map(|it| [it[2], it[1], it[0]]).collect();
    Ok(RgbImage::from_raw(WIDE, height, rgb).unwrap_or_default())
}

/// How dark each square is, from 0 to 255.
fn ink(picture: &RgbImage) -> GrayImage {
    let gray = imageops::grayscale(picture);
    let (across, down) = (gray.width().div_ceil(CELL), gray.height().div_ceil(CELL));
    GrayImage::from_fn(across, down, |x, y| {
        let (left, top) = (x * CELL, y * CELL);
        let (mut sum, mut count) = (0u32, 0u32);
        for y in top..(top + CELL).min(gray.height()) {
            for x in left..(left + CELL).min(gray.width()) {
                sum += 255 - u32::from(gray.get_pixel(x, y).0[0]);
                count += 1;
            }
        }
        Luma([(sum / count.max(1)) as u8])
    })
}

/// Of the squares where the other one has something, how many of a hundred are empty here,
/// and the other way round.
fn compare(ours: &RgbImage, theirs: &RgbImage) -> (u32, u32) {
    let (ours, theirs) = (ink(ours), ink(theirs));
    let share = |one: &GrayImage, other: &GrayImage| {
        let (mut there, mut missing) = (0u32, 0u32);
        for (x, y, dark) in one.enumerate_pixels() {
            if dark.0[0] < 24 {
                continue;
            }
            there += 1;
            // A letter that is a little further is no letter that is missing.
            let near = (x.saturating_sub(1)..=x + 1)
                .flat_map(|x| (y.saturating_sub(1)..=y + 1).map(move |y| (x, y)));
            let seen = near
                .filter(|(x, y)| *x < other.width() && *y < other.height())
                .any(|(x, y)| other.get_pixel(x, y).0[0] >= 8);
            missing += u32::from(!seen);
        }
        (missing * 100).div_ceil(there.max(1))
    };
    (share(&theirs, &ours), share(&ours, &theirs))
}

/// Of a hundred letters that the other program reads, how many are read here too.
fn letters(ours: &str, theirs: &str) -> Option<usize> {
    let mut count: HashMap<char, usize> = HashMap::new();
    for letter in ours.chars().filter(|c| !c.is_whitespace()) {
        *count.entry(letter).or_default() += 1;
    }
    let (mut all, mut found) = (0usize, 0usize);
    for letter in theirs.chars().filter(|c| !c.is_whitespace()) {
        all += 1;
        if let Some(left) = count.get_mut(&letter).filter(|left| **left > 0) {
            *left -= 1;
            found += 1;
        }
    }
    (all > 0).then(|| found * 100 / all)
}

fn beside(ours: &RgbImage, theirs: &RgbImage, to: &Path) -> Result<()> {
    let height = ours.height().max(theirs.height());
    let mut both = RgbImage::from_pixel(2 * WIDE + 10, height, image::Rgb([200, 0, 0]));
    imageops::replace(&mut both, ours, 0, 0);
    imageops::replace(&mut both, theirs, i64::from(WIDE) + 10, 0);
    both.save(to)?;
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [worker, library, folder, list] = &args[..] else {
        return Err("name the process, the library, the folder and the list".into());
    };
    let setup = Setup {
        worker: worker.clone(),
        argument: None,
        library: std::path::absolute(library)?,
        fallback: std::env::var_os("AULORA_FALLBACK").map(PathBuf::from),
        letters: std::env::var_os("AULORA_LETTERS").map(PathBuf::from),
        limits: Limits::default(),
    };
    std::fs::create_dir_all(folder.join("both"))?;
    let list = std::fs::read_to_string(list)?;
    let addresses = list.lines().filter(|line| !line.starts_with('#'));
    let names = addresses.filter_map(|line| line.rsplit('/').next());
    let mut files: Vec<PathBuf> = names.map(|name| folder.join("files").join(name)).collect();
    files.sort();
    if files.is_empty() {
        return Err("no file is listed".into());
    }
    let mut missing = Vec::new();
    println!(
        "## {} real files without the system's fonts\n\nLeft ours, right Poppler with fonts, in \
         the artifact. *Empty here* are squares of the page where only Poppler has something.\n\n\
         | File | Page | Drawn in | Memory | Empty here | Only here | Letters found | Holes |\n\
         | --- | --- | --- | --- | --- | --- | --- | --- |",
        files.len()
    );
    for file in &files {
        let name = file.file_stem().unwrap_or_default().to_string_lossy();
        let Ok(bytes) = std::fs::read(file) else {
            println!("| {name} | | **not there** | | | | |");
            missing.push(format!("{name}: it couldn't be fetched, or has changed"));
            continue;
        };
        let mut pages = match Pages::open(&setup, &bytes, None) {
            Ok(pages) => pages,
            Err(why) => {
                println!("| {name} | | **{why}** | | | | |");
                missing.push(format!("{name}: {why}"));
                continue;
            }
        };
        if pages.sizes().is_empty() {
            println!("| {name} | | **no pages** | | | | |");
            missing.push(format!("{name}: no pages"));
        }
        for page in 0..pages.sizes().len().min(2) as u32 {
            let started = Instant::now();
            let ours = match draw(&mut pages, page) {
                Ok(ours) => ours,
                Err(why) => {
                    println!("| {name} | {} | **{why}** | | | | |", page + 1);
                    missing.push(format!("{name}, page {}: {why}", page + 1));
                    break;
                }
            };
            let took = started.elapsed().as_millis();
            let read = pages.text(page).unwrap_or_default();
            let holes = if read.missing { "says so" } else { "" };
            let other = folder
                .join("reference")
                .join(format!("{name}-{}", page + 1));
            let Ok(theirs) = image::open(other.with_added_extension("png")) else {
                println!(
                    "| {name} | {} | {took} ms | | **no reference** | | |",
                    page + 1
                );
                missing.push(format!(
                    "{name}, page {}: no picture of Poppler's",
                    page + 1
                ));
                continue;
            };
            let theirs = theirs.to_rgb8();
            let (empty, only) = compare(&ours, &theirs);
            let text = std::fs::read_to_string(other.with_added_extension("txt"));
            let found = letters(&read.text, &text.unwrap_or_default());
            let found = found.map_or("no text".into(), |share| format!("{share} %"));
            println!(
                "| {name} | {} | {took} ms | {} MiB | {empty} % | {only} % | {found} | {holes} |",
                page + 1,
                pages.memory() >> 20
            );
            let to = format!("both/{name}-{}.png", page + 1);
            beside(&ours, &theirs, &folder.join(to))?;
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    for what in &missing {
        eprintln!("{what}");
    }
    Err(format!("{} files or pages weren't compared", missing.len()).into())
}
