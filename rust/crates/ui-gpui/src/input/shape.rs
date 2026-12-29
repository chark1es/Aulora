//! A field's text as it is drawn: broken into lines, or hidden behind dots.
use super::{TextInput, visual::Lines};
use aulora_text_layout::{Line, VisualLine as Model};
use gpui::{
    App, Font, Hsla, IndentAdjustment, LineFragment, Pixels, ShapedLine, SharedString, TextRun,
    TextStyle, Window, px,
};
use std::{borrow::Cow, cell::OnceCell, ops::Range, rc::Rc};

/// What takes the place of each character of a password.
pub(super) const DOT: &str = "•";

#[derive(Clone)]
pub(super) struct Shaped {
    /// What the field held then. A key or a press can come before the next
    /// frame, and then this no longer fits.
    pub content: SharedString,
    hidden: bool,
    /// The room, the size, the color and the font that it was made for.
    made_for: (Option<Pixels>, Pixels, Hsla, Font),
    /// Each line's part of the text, without the break after it.
    pub lines: Rc<Vec<(Range<usize>, ShapedLine)>>,
    /// The caret stops of the lines that an earlier text had too.
    known: Rc<Vec<Option<Rc<Model>>>>,
    /// Made once, however often a frame and the keys ask for it.
    order: Rc<OnceCell<Rc<Lines>>>,
    /// How many paragraphs were shaped for it, and not taken from the text before.
    #[cfg(test)]
    pub made: usize,
}

/// What an earlier text and this one have in common, in whole paragraphs. Shaping takes
/// most of the time that a key press has, and in a long text it is for one paragraph.
struct Same {
    /// So many bytes at the start of both.
    head: usize,
    /// Where the rest begins that both have: in the earlier text and in this one.
    tail: Option<(usize, usize)>,
}

impl Same {
    fn of(old: &str, new: &str) -> Self {
        let (old, new) = (old.as_bytes(), new.as_bytes());
        let first = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        let left = old[first..].iter().rev().zip(new[first..].iter().rev());
        let last = left.take_while(|(a, b)| a == b).count();
        let breaks = |byte: &u8| *byte == b'\n';
        let head = new[..first].iter().rposition(breaks).map_or(0, |at| at + 1);
        // The paragraph that is changed goes on to the next break.
        let tail = new[new.len() - last..].iter().position(breaks);
        let tail = tail.map(|at| last - at - 1);
        Self {
            head,
            tail: tail.map(|rest| (old.len() - rest, new.len() - rest)),
        }
    }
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
        let made_for = (width, size, style.color, style.font());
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
        let mut known = vec![];
        #[cfg(test)]
        let mut made = 1;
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
            lines.push((all, shape(input.shown(), style.color)));
        } else {
            let last = input.last_layout.as_ref().filter(|last| {
                last.made_for == made_for && !last.hidden && !last.content.is_empty()
            });
            let same = last.map(|last| (last, Same::of(&last.content, &content)));
            let index = |last: &Self, at: usize| last.lines.partition_point(|it| it.0.start < at);
            let mut start = 0;
            let mut changed = &content[..];
            if let Some((last, same)) = &same {
                let before = index(last, same.head);
                lines.extend_from_slice(&last.lines[..before]);
                known.extend((0..before).map(|i| last.model_of(i)));
                start = same.head;
                changed = match same.tail {
                    Some((_, tail)) => &content[start..tail - 1],
                    None => &content[start..],
                };
            }
            #[cfg(test)]
            {
                made = changed.split('\n').count();
            }
            for paragraph in changed.split('\n') {
                let wraps = width.map(|width| wraps(paragraph, &style.font(), size, width, cx));
                let mut from = 0;
                for to in wraps.into_iter().flatten().chain([paragraph.len()]) {
                    let part = SharedString::from(paragraph[from..to].to_owned());
                    lines.push((start + from..start + to, shape(part, style.color)));
                    from = to;
                }
                start += paragraph.len() + 1;
            }
            known.resize(lines.len(), None);
            if let Some((last, Same { tail, .. })) = &same
                && let Some((from, to)) = *tail
            {
                for i in index(last, from)..last.lines.len() {
                    let (bytes, line) = &last.lines[i];
                    let bytes = bytes.start - from + to..bytes.end - from + to;
                    lines.push((bytes, line.clone()));
                    known.push(last.model_of(i));
                }
            }
        }
        known.resize(lines.len(), None);
        Self {
            content,
            hidden: input.hidden,
            made_for,
            lines: Rc::new(lines),
            known: Rc::new(known),
            order: Rc::default(),
            #[cfg(test)]
            made,
        }
    }

    pub(super) fn fits(&self, input: &TextInput) -> bool {
        self.content == input.content && self.hidden == input.hidden
    }

    /// The order on screen, to move in it.
    pub(super) fn visual(&self) -> Rc<Lines> {
        let make = || {
            let lines = self.lines.iter().zip(&*self.known);
            let lines = lines.map(|((bytes, line), known)| Line {
                bytes: bytes.clone(),
                shape: known
                    .clone()
                    .unwrap_or_else(|| Rc::new(self.model(bytes, line))),
            });
            Rc::new(Lines::new(lines.collect()))
        };
        self.order.get_or_init(make).clone()
    }

    /// The caret stops of a line, if somebody has asked for them.
    fn model_of(&self, line: usize) -> Option<Rc<Model>> {
        let made = self.order.get().map(|lines| lines.shape(line));
        made.or_else(|| self.known[line].clone())
    }

    fn model(&self, bytes: &Range<usize>, line: &ShapedLine) -> Model {
        // An empty field shapes its placeholder, which has no caret stops.
        let mut text = Cow::Borrowed(&self.content[bytes.clone()]);
        if self.hidden {
            return Model::dots(&text, line.width().as_f32());
        }
        // Only a field of one line has breaks in a line, and shows them as spaces.
        if text.contains(super::BREAKS) {
            text = text.replace(super::BREAKS, " ").into();
        }
        let runs = line.runs.iter();
        let glyphs: Vec<_> = runs
            .flat_map(|run| run.glyphs.iter().map(|g| (g.index, g.position.x.as_f32())))
            .collect();
        Model::from_glyphs(&text, line.width().as_f32(), &glyphs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn whole_paragraphs_are_kept_around_a_change() {
        let kept = |old: &str, new: &str| {
            let Same { head, tail } = Same::of(old, new);
            assert_eq!(old[..head], new[..head]);
            let rest = tail.map_or("", |(from, to)| {
                assert_eq!(old[from..], new[to..]);
                assert!(to > head && from > head && new[..to].ends_with('\n'));
                &new[to..]
            });
            (new[..head].to_owned(), rest.to_owned())
        };
        for (old, new, head, tail) in [
            ("a\nb\nc", "a\nbb\nc", "a\n", "c"),
            ("a\nb\nc", "a\nc", "a\n", ""),
            ("a\nc\nd", "a\nb\nc\nd", "a\n", "d"),
            ("a\nb", "a\nb\n", "a\n", ""),
            ("a\n\n", "a\n\n\n", "a\n\n", ""),
            ("a", "b", "", ""),
            // The second byte is the same in both.
            ("é\nx", "ũ\nx", "", "x"),
            ("x\nx\nx", "x\nx", "x\n", ""),
        ] {
            assert_eq!(
                kept(old, new),
                (head.into(), tail.into()),
                "{old:?} {new:?}"
            );
        }
    }
}
