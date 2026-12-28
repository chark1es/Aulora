//! A presentation as slides and shapes, with the geometry and formatting a
//! client shows and changes, and the edits that change its structure: one at a
//! time, each checked against what the model says must come of it.

mod design;
mod edit;
mod model;
mod order;
mod props;
mod shapes;
mod text;

pub use design::{Background, Image};
pub use model::{
    DeckModel, Geometry, LayoutModel, Line, Paint, ShapeKind, ShapeModel, SlideModel,
    SlideParagraph,
};

pub(crate) use design::bytes as image;
pub(crate) use edit::plan;
pub(crate) use model::read;

use crate::{Align, ListKind, TextFormat};
use serde::{Deserialize, Serialize};

/// A change to a presentation's structure or look. Slides count from zero in the
/// order they are shown. A shape is named by its ID, and its text as in
/// [`Edit::Slide`](crate::Edit::Slide): by [`ShapeModel::text`] and paragraph.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum SlideEdit {
    /// Take a slide out and put it back as number `to`.
    MoveSlide {
        /// The slides there were.
        seen: usize,
        from: usize,
        to: usize,
    },
    /// Add an empty slide as number `at`, with a layout's placeholders.
    AddSlide {
        seen: usize,
        at: usize,
        layout: usize,
    },
    /// Add a copy of a slide after it, with its notes.
    DuplicateSlide {
        seen: usize,
        slide: usize,
    },
    RemoveSlide {
        seen: usize,
        slide: usize,
    },
    /// Move, resize or turn a shape.
    PlaceShape {
        slide: usize,
        shape: u32,
        /// Where it was; None if the layout says nothing of it either.
        seen: Option<Geometry>,
        geometry: Geometry,
    },
    /// Set what is stated and leave the rest.
    StyleShape {
        slide: usize,
        shape: u32,
        #[serde(default)]
        fill: Option<Paint>,
        #[serde(default)]
        line: Option<Line>,
    },
    FormatText {
        slide: usize,
        text: usize,
        paragraph: usize,
        seen: String,
        start: usize,
        end: usize,
        format: TextFormat,
        /// First take away what the text's runs set themselves.
        #[serde(default)]
        clear: bool,
    },
    /// Set what is stated and leave the rest.
    FormatParagraph {
        slide: usize,
        text: usize,
        paragraph: usize,
        seen: String,
        #[serde(default)]
        align: Option<Align>,
        /// How far it is indented, from 0 to 8.
        #[serde(default)]
        level: Option<u8>,
        #[serde(default)]
        list: Option<ListKind>,
        /// Show no bullet or number.
        #[serde(default)]
        no_list: bool,
    },
    /// End the paragraph at `at`; what follows becomes a new one like it.
    SplitParagraph {
        slide: usize,
        text: usize,
        paragraph: usize,
        seen: String,
        at: usize,
    },
    /// Put the next paragraph's content at the end of this one.
    JoinParagraphs {
        slide: usize,
        text: usize,
        paragraph: usize,
        seen: String,
    },
}
