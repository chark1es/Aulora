//! Images, text, Markdown, CSV and code: read, edited and saved in the format
//! they came in. Bytes in, bytes out, and nothing a file holds is ever run.
//! See `../README.md`.
#![forbid(unsafe_code)]

mod csv;
mod history;
mod picture;
mod text;

pub use csv::{CsvEdit, CsvLimits, Field, Grid};
pub use picture::{ImageEdit, ImageKind, ImageLimits, ImageModel, Picture, Preview, Saved};
pub use text::{Found, Kind, Line, LineEnding, TextEdit, TextFile, TextLimits, TextModel};

/// Why something was not done. The message can be shown to a user: it is one
/// of a fixed set and carries nothing from the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, thiserror::Error)]
#[error("{0}")]
pub struct Refusal(pub &'static str);
