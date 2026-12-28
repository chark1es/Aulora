//! Convert GPUI's logical pixels at the boundary with the text layout model.
pub(super) use aulora_text_layout::Caret;
use aulora_text_layout::{Line, Lines as Model, VisualLine as LineModel};
use gpui::{Pixels, px};
use std::{ops::Range, rc::Rc};

/// The lines of a field, never without one.
pub(super) struct Lines(Model);

fn pixels(range: Range<f32>) -> Range<Pixels> {
    px(range.start)..px(range.end)
}
/// The number of a line, and parts of it.
type Parts = Vec<(usize, Vec<Range<Pixels>>)>;
fn parts(all: Vec<(usize, Vec<Range<f32>>)>) -> Parts {
    let line = |(i, parts): (usize, Vec<_>)| (i, parts.into_iter().map(pixels).collect());
    all.into_iter().map(line).collect()
}

impl Lines {
    pub(super) fn new(lines: Vec<Line>) -> Self {
        Self(Model::new(lines))
    }
    pub(super) fn shape(&self, line: usize) -> Rc<LineModel> {
        let mut lines = self.0.iter();
        lines.nth(line).expect("a line of this text").shape.clone()
    }
    pub(super) fn count(&self) -> usize {
        self.0.iter().len()
    }
    pub(super) fn iter(&self) -> impl Iterator<Item = VisualLine<'_>> {
        self.0.iter().map(VisualLine)
    }
    pub(super) fn at(&self, caret: Caret) -> usize {
        self.0.at(caret)
    }
    pub(super) fn x(&self, caret: Caret) -> Pixels {
        px(self.0.x(caret))
    }
    pub(super) fn hit(&self, line: isize, x: Pixels) -> Caret {
        self.0.hit(line, x.as_f32())
    }
    pub(super) fn vertical(&self, caret: Caret, down: bool, x: Pixels) -> Caret {
        self.0.vertical(caret, down, x.as_f32())
    }
    pub(super) fn edge(&self, caret: Caret, end: bool) -> Caret {
        self.0.edge(caret, end)
    }
    pub(super) fn step(&self, caret: Caret, right: bool) -> Caret {
        self.0.step(caret, right)
    }
    pub(super) fn start_selection(&self, caret: Caret, right: bool) -> (Caret, Caret) {
        self.0.start_selection(caret, right)
    }
    pub(super) fn extend(
        &self,
        range: &Range<usize>,
        reversed: bool,
        right: bool,
    ) -> Option<Caret> {
        self.0.extend(range, reversed, right)
    }
    pub(super) fn end(&self, range: &Range<usize>, right: bool) -> Caret {
        self.0.end(range, right)
    }
    pub(super) fn spans(&self, bytes: &Range<usize>) -> Parts {
        parts(self.0.spans(bytes))
    }
    pub(super) fn fragments(&self, bytes: &Range<usize>) -> Parts {
        parts(self.0.fragments(bytes))
    }
}

/// One line. Its offsets count in the whole text.
pub(super) struct VisualLine<'a>(&'a Line);

impl VisualLine<'_> {
    pub(super) fn bytes(&self) -> Range<usize> {
        self.0.bytes.clone()
    }
    fn shape(&self) -> &LineModel {
        &self.0.shape
    }
    fn local(&self, range: &Range<usize>) -> Range<usize> {
        range.start - self.0.bytes.start..range.end - self.0.bytes.start
    }
    pub(super) fn character(&self, byte: usize) -> Range<Pixels> {
        pixels(self.shape().character(byte - self.0.bytes.start))
    }
    pub(super) fn extent(&self, run: &Range<usize>) -> (Range<Pixels>, bool) {
        let (extent, rtl) = self.shape().extent(&self.local(run));
        (pixels(extent), rtl)
    }
    pub(super) fn runs(&self) -> Vec<Range<usize>> {
        let runs = self.shape().runs().into_iter();
        let start = self.0.bytes.start;
        runs.map(|run| run.start + start..run.end + start).collect()
    }
}
