//! One of two texts that stand next to each other, with marks where it differs and the button that
//! takes it.

use std::ops::Range;

use aulora_ui_gpui::kit;
use gpui::{Context, Div, HighlightStyle, SharedString, StyledText, div, prelude::*, relative};

use crate::paper::Shows;

pub struct Half {
    /// For the IDs.
    pub name: &'static str,
    /// Over it, if nothing else says which of the two it is.
    pub title: Option<SharedString>,
    pub text: String,
    /// Where it differs, in bytes, and which of these the choice is about.
    pub marks: Vec<(Range<usize>, bool)>,
    /// On the button.
    pub label: &'static str,
}

pub fn drawn<T: Shows>(
    view: &T,
    half: Half,
    cx: &Context<T>,
    take: impl Fn(&mut T, &mut Context<T>) + 'static,
) -> Div {
    let colors = view.at().colors(cx);
    let style = |(range, own): (Range<usize>, bool)| {
        // The choice stands out by its weight too, not by its colour alone.
        let style = if own {
            HighlightStyle {
                color: Some(kit::color(colors.ink).into()),
                background_color: Some(kit::color(colors.highlight).into()),
                font_weight: Some(gpui::FontWeight::BOLD),
                ..HighlightStyle::default()
            }
        } else {
            HighlightStyle {
                background_color: Some(kit::color(colors.surface_2).into()),
                ..HighlightStyle::default()
            }
        };
        (range, style)
    };
    let marks = half
        .marks
        .into_iter()
        .filter(|(range, _)| !range.is_empty());
    let shown = match half.text.is_empty() {
        true => kit::muted(colors, "Nothing").into_any_element(),
        false => StyledText::new(half.text)
            .with_highlights(marks.map(style))
            .into_any_element(),
    };
    div()
        .w(relative(0.5))
        .min_w_0()
        .px_2()
        .flex()
        .flex_col()
        .items_start()
        .gap_2()
        .children(half.title.map(|title| {
            let id = view.part(&format!("{}.title", half.name));
            kit::section(id, title)
        }))
        .child(
            div()
                .id(view.part(&format!("{}.text", half.name)))
                .w_full()
                .max_h(kit::space(32))
                .overflow_y_scroll()
                .child(shown),
        )
        .child(
            view.press(half.name, half.label, true, cx, move |this, _, cx| {
                take(this, cx)
            }),
        )
}
