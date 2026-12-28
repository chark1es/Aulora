//! A field's text as it is drawn: broken into lines, or hidden behind dots.
use super::{TextInput, visual::Lines};
use aulora_text_layout::{Line, VisualLine as Model};
use gpui::{
    App, Font, Hsla, IndentAdjustment, LineFragment, Pixels, ShapedLine, SharedString, TextRun,
    TextStyle, Window, px,
};
use std::ops::Range;

/// What takes the place of each character of a password.
pub(super) const DOT: &str = "•";

#[derive(Clone)]
pub(super) struct Shaped {
    /// What the field held then. A key or a press can come before the next
    /// frame, and then this no longer fits.
    pub content: SharedString,
    hidden: bool,
    /// The room, the size and the color that it was made for.
    made_for: (Option<Pixels>, Pixels, Hsla),
    /// Each line's part of the text, without the break after it.
    pub lines: Vec<(Range<usize>, ShapedLine)>,
}

/// Where a text that is too wide goes on in the next line, in order.
fn wraps(text: &str, font: &Font, size: Pixels, width: Pixels, cx: &App) -> Vec<usize> {
    let mut wrapper = cx.text_system().line_wrapper(font.clone(), size);
    let text = [LineFragment::text(text)];
    let wraps = wrapper.wrap_line(&text, width, IndentAdjustment::NoIndent);
    wraps.map(|boundary| boundary.ix).collect()
}

/// Room for the caret behind the last letter of a full line.
pub(super) const CARET: Pixels = px(2.);

impl Shaped {
    /// `width` is the room for a line. Without any, only the text's own breaks
    /// count. What the last frame drew is used again if it still fits.
    pub(super) fn new(
        input: &TextInput,
        style: &TextStyle,
        width: Option<Pixels>,
        window: &Window,
        cx: &App,
    ) -> Self {
        let content = input.content.clone();
        let size = style.font_size.to_pixels(window.rem_size());
        let width = width
            .map(|width| width - CARET)
            .filter(|width| *width > Pixels::ZERO && input.rows > 1 && !input.hidden);
        let made_for = (width, size, style.color);
        if let Some(last) = &input.last_layout
            && !content.is_empty()
            && last.fits(input)
            && last.made_for == made_for
        {
            return last.clone();
        }
        let shape = |text: SharedString, color: Hsla| {
            let run = TextRun {
                len: text.len(),
                font: style.font(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let system = window.text_system();
            system.shape_line(text, size, &[run], None)
        };
        let all = 0..content.len();
        let mut lines = vec![];
        if content.is_empty() {
            let hint = if input.id == "search" {
                "Search".into()
            } else {
                input.placeholder.clone()
            };
            let muted = crate::c(input.colors.get().text_muted);
            lines.push((all, shape(hint, muted.into())));
        } else if input.hidden {
            lines.push((all, shape(input.shown(), style.color)));
        } else if input.rows == 1 {
            lines.push((all, shape(content.clone(), style.color)));
        } else {
            let mut start = 0;
            for paragraph in content.split('\n') {
                let wraps = width.map(|width| wraps(paragraph, &style.font(), size, width, cx));
                let mut from = 0;
                for to in wraps.into_iter().flatten().chain([paragraph.len()]) {
                    let part = SharedString::from(paragraph[from..to].to_owned());
                    lines.push((start + from..start + to, shape(part, style.color)));
                    from = to;
                }
                start += paragraph.len() + 1;
            }
        }
        Self {
            content,
            hidden: input.hidden,
            made_for,
            lines,
        }
    }

    pub(super) fn fits(&self, input: &TextInput) -> bool {
        self.content == input.content && self.hidden == input.hidden
    }

    /// The order on screen, to move in it.
    pub(super) fn visual(&self) -> Lines {
        let lines = self.lines.iter().map(|(bytes, line)| Line {
            bytes: bytes.clone(),
            shape: self.model(bytes, line),
        });
        Lines::new(lines.collect())
    }

    fn model(&self, bytes: &Range<usize>, line: &ShapedLine) -> Model {
        // An empty field shapes its placeholder, which has no caret stops.
        let text = &self.content[bytes.clone()];
        if self.hidden {
            return Model::dots(text, line.width().as_f32());
        }
        let runs = line.runs.iter();
        let glyphs: Vec<_> = runs
            .flat_map(|run| run.glyphs.iter().map(|g| (g.index, g.position.x.as_f32())))
            .collect();
        Model::from_glyphs(text, line.width().as_f32(), &glyphs)
    }
}
