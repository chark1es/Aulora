//! Convert GPUI's logical pixels at the boundary with the text layout model.
pub(super) use aulora_text_layout::Caret;
use gpui::{Pixels, ShapedLine, px};
use std::ops::Range;

#[derive(Default)]
pub(super) struct VisualLine(aulora_text_layout::VisualLine);

fn pixels(range: Range<f32>) -> Range<Pixels> {
    px(range.start)..px(range.end)
}

impl VisualLine {
    pub(super) fn new(line: &ShapedLine) -> Self {
        let glyphs: Vec<_> = line
            .runs
            .iter()
            .flat_map(|run| run.glyphs.iter().map(|g| (g.index, g.position.x.as_f32())))
            .collect();
        Self(aulora_text_layout::VisualLine::from_glyphs(
            &line.text,
            line.width().as_f32(),
            &glyphs,
        ))
    }

    pub(super) fn hit(&self, x: Pixels) -> Caret {
        self.0.hit(x.as_f32())
    }
    pub(super) fn x(&self, caret: Caret) -> Pixels {
        px(self.0.x(caret))
    }
    pub(super) fn character(&self, byte: usize) -> Range<Pixels> {
        pixels(self.0.character(byte))
    }
    pub(super) fn extent(&self, run: &Range<usize>) -> (Range<Pixels>, bool) {
        let (extent, rtl) = self.0.extent(run);
        (pixels(extent), rtl)
    }
    pub(super) fn spans(&self, bytes: &Range<usize>) -> Vec<Range<Pixels>> {
        self.0.spans(bytes).into_iter().map(pixels).collect()
    }
    pub(super) fn fragments(&self, bytes: &Range<usize>) -> Vec<Range<Pixels>> {
        self.0.fragments(bytes).into_iter().map(pixels).collect()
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
    pub(super) fn runs(&self) -> Vec<Range<usize>> {
        self.0.runs()
    }
}
