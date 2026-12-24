//! What a call holds at once, counted by the allocator, for the largest file of
//! a corpus and for the worst file that can be built against each limit.

mod common;
mod fixtures;
#[path = "fixtures/worst.rs"]
mod worst;

use aulora_pdf::{Document, Highlight, Limits};
use common::*;
use fixtures::long_headers;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

/// Bytes held, and the most held since it was last reset.
struct Counting;

static HELD: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn took(bytes: usize) {
    PEAK.fetch_max(HELD.fetch_add(bytes, SeqCst) + bytes, SeqCst);
}

// SAFETY: every call goes to `System`; only the sizes are counted.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        took(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        HELD.fetch_sub(layout.size(), SeqCst);
        unsafe { System.dealloc(pointer, layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // Both blocks can stand at once while the old one is copied.
        took(size);
        HELD.fetch_sub(layout.size(), SeqCst);
        unsafe { System.realloc(pointer, layout, size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// The most the README says a call holds beyond the file it is given.
const STATED: usize = 512 << 20;

/// The most `work` held beyond what was held before it.
fn peak(work: impl FnOnce()) -> usize {
    let before = HELD.load(SeqCst);
    PEAK.store(before, SeqCst);
    work();
    PEAK.load(SeqCst) - before
}

/// Open the file and highlight it, and say what that held.
fn call(bytes: &[u8], asked: &[Highlight]) -> (usize, Option<&'static str>) {
    let mut refused = None;
    let held = peak(|| {
        let result = Document::open(bytes, Limits::default()).and_then(|document| {
            let done = document.highlight(&seen(&document), asked);
            done.map(|done| done.bytes.len())
        });
        refused = result.err().map(|why| why.0);
    });
    (held, refused)
}

/// The count is the process's, so everything is measured in one test, in turn.
#[test]
fn what_a_call_holds_stays_within_what_is_stated() {
    let bytes = long_headers(8, 250_000);
    let (held, why) = call(&bytes, &[]);
    assert_eq!(why, Some("the file is too complex to edit"));
    assert!(held < 32 << 20, "{held}");
    // Only the names asked for are kept from the arrays read.
    let (name, bytes, asked) = worst::long_names();
    let (held, why) = call(&bytes, &asked);
    println!("{name}: {held}");
    assert!(why.is_none() && held < 8 << 20, "{why:?} {held}");
    let mut worst = 0;
    for (name, bytes, asked) in worst::files() {
        let (held, why) = call(&bytes, &asked);
        println!(
            "{name}: {} MiB file, {} MiB held, {why:?}",
            bytes.len() >> 20,
            held >> 20
        );
        worst = worst.max(held);
    }
    assert!(worst < STATED, "{} MiB", worst >> 20);
}

#[test]
#[ignore = "needs AULORA_FILES_CORPUS"]
fn the_largest_file_of_a_corpus() {
    let list = std::env::var("AULORA_FILES_CORPUS").expect("AULORA_FILES_CORPUS");
    let list = match list.strip_prefix('@') {
        Some(file) => std::fs::read_to_string(file).unwrap(),
        None => list,
    };
    let mut files: Vec<(u64, &str)> = list
        .lines()
        .filter(|p| p.to_ascii_lowercase().ends_with(".pdf"))
        .filter_map(|p| Some((std::fs::metadata(p).ok()?.len(), p)))
        .collect();
    files.sort_unstable_by(|a, b| b.cmp(a));
    let measured = files.iter().filter_map(|&(_, path)| {
        let bytes = std::fs::read(path).unwrap();
        let document = Document::open(&bytes, Limits::default()).ok()?;
        let page = document.pages()[document.pages().len() / 2];
        let asked = [highlight(page.number, middle(&page), "memory")];
        drop(document);
        let (held, why) = call(&bytes, &asked);
        why.is_none().then_some((path, bytes.len(), held))
    });
    for (path, size, held) in measured.take(1) {
        println!("largest edited file {path}: {size} bytes, {held} held");
    }
}
