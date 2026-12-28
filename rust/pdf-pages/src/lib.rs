//! Pages of a PDF, drawn by PDFium in a process of its own. See the README.
//!
//! [`Pages`] is the app's side. It starts `aulora-pdf-worker` for one file, asks it for
//! tiles and text, and ends it when it takes too long. Everything here blocks, so call it
//! away from the thread that draws the app.
#![deny(unsafe_op_in_unsafe_fn)]

mod guard;
mod pages;
mod pdfium;
mod process;
mod wire;
mod worker;

pub use guard::Guard;
pub use pages::{Fault, Held, Limits, Pages, Setup, Tile};
pub use wire::{Area, Refusal, Size, Text};
pub use worker::run as run_worker;

/// The longest side of a tile, in pixels.
pub const MOST_SIDE: u32 = 2048;
/// The longest side of a whole page at the scale that is asked for, in pixels.
pub const MOST_PAGE: f32 = 200_000.0;
/// More pages than this aren't offered.
pub const MOST_PAGES: u32 = 100_000;
/// More letters of one page than this aren't given.
pub const MOST_LETTERS: usize = 200_000;
