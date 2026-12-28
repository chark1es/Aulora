//! The words of one paragraph, with their marks.

use std::ops::Range;

use aulora_client_chat::markup::Span;
use aulora_tokens::Palette;
use aulora_ui_gpui::kit;
use gpui::{FontStyle, FontWeight, HighlightStyle, UnderlineStyle, px};

/// A paragraph as one text, with what differs in it.
#[derive(Default)]
pub struct Line {
    pub text: String,
    pub styles: Vec<(Range<usize>, HighlightStyle)>,
    /// Where links stand, and their addresses.
    pub links: Vec<(Range<usize>, String)>,
}

impl Line {
    pub fn of(spans: &[Span], colors: &Palette) -> Self {
        let mut line = Self::default();
        line.add(spans, HighlightStyle::default(), colors);
        line
    }

    fn push(&mut self, text: &str, style: HighlightStyle) -> Range<usize> {
        let start = self.text.len();
        self.text.push_str(text);
        let range = start..self.text.len();
        if style != HighlightStyle::default() && !range.is_empty() {
            self.styles.push((range.clone(), style));
        }
        range
    }

    fn add(&mut self, spans: &[Span], style: HighlightStyle, colors: &Palette) {
        for span in spans {
            match span {
                Span::Text(text) => {
                    self.push(text, style);
                }
                Span::Code(text) => {
                    let background_color = Some(kit::color(colors.surface_2).into());
                    self.push(
                        text,
                        HighlightStyle {
                            background_color,
                            ..style
                        },
                    );
                }
                Span::Bold(inner) => {
                    let font_weight = Some(FontWeight::BOLD);
                    let style = HighlightStyle {
                        font_weight,
                        ..style
                    };
                    self.add(inner, style, colors);
                }
                Span::Italic(inner) => {
                    let font_style = Some(FontStyle::Italic);
                    let style = HighlightStyle {
                        font_style,
                        ..style
                    };
                    self.add(inner, style, colors);
                }
                Span::Link(address) => {
                    let underline = Some(UnderlineStyle {
                        thickness: px(1.),
                        ..UnderlineStyle::default()
                    });
                    let range = self.push(address, HighlightStyle { underline, ..style });
                    self.links.push((range, address.clone()));
                }
                Span::Name { text, .. } => {
                    let style = HighlightStyle {
                        color: Some(kit::color(colors.accent_text).into()),
                        font_weight: Some(FontWeight::MEDIUM),
                        ..style
                    };
                    self.push(text, style);
                }
            }
        }
    }
}
