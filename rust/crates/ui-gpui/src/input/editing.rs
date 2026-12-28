//! Adapted from GPUI 0.3.0 examples/input.rs, Copyright 2022 - 2025 Zed Industries, Inc.
//! Apache-2.0, see GPUI-LICENSE-APACHE. Adds Aulora styling, accessibility,
//! caret scrolling and composer-specific key bindings.
use super::*;
use std::borrow::Cow;

/// These fields shape one line. A break inside other text becomes a space, one
/// for one, so the offsets that come with the text still fit. `None` if there is
/// nothing else, since a platform may deliver Return as text.
fn one_line(text: &str) -> Option<Cow<'_, str>> {
    const BREAKS: [char; 2] = ['\r', '\n'];
    if !text.contains(BREAKS) {
        return Some(text.into());
    }
    (!text.trim_matches(BREAKS).is_empty()).then(|| text.replace(BREAKS, " ").into())
}

impl TextInput {
    /// Puts `new_text` in the place of `range`, or else of the composition or
    /// the selection.
    pub(super) fn replace(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        kind: Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.content.clone();
        let range = range
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.selection_reversed = false;
        self.leading = false;
        if !new_text.is_empty()
            && let Some(r) = &mut self.replay
        {
            r.commits += 1;
        }
        self.marked_range.take();
        if !self.history.composed(&self.content) {
            self.history.edited(&before, range, new_text, kind);
        }
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        self.leading = false;
        self.selection_changed(window, cx);
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_some()
            && let Some(r) = &mut self.replay
        {
            r.commits += 1;
        }
        self.marked_range = None;
        self.history.composed(&self.content);
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(new_text) = one_line(new_text) else {
            return;
        };
        let range = range_utf16.map(|range| self.range_from_utf16(&range));
        self.replace(range, &new_text, Kind::Key, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(new_text) = one_line(new_text) else {
            return;
        };
        let new_text = &*new_text;
        let before = self.content.clone();
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        if !new_text.is_empty() {
            if let Some(r) = &mut self.replay {
                r.preedits += 1;
            }
            self.marked_range = Some(range.start..range.start + new_text.len());
        } else {
            self.marked_range = None;
        }
        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let inserted_length_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                self.range_from_utf16(
                    &(insertion_start_utf16 + selected.start.min(inserted_length_utf16)
                        ..insertion_start_utf16 + selected.end.min(inserted_length_utf16)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;
        self.leading = false;
        if self.marked_range.is_some() {
            self.history.compose(&before, range);
        } else if !self.history.composed(&self.content) {
            self.history.edited(&before, range, new_text, Kind::Whole);
        }

        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let last_layout = self.last_layout.as_ref()?;
        if last_layout.text != self.content {
            return None;
        }
        let range = self.range_from_utf16(&range_utf16);
        let line = VisualLine::new(last_layout);
        let (left, right) = if range.is_empty() {
            // Match the painted caret. Elsewhere use the start of the text that
            // follows, so a candidate window opens where a composition begins.
            let caret = if self.selected_range == range {
                self.caret()
            } else {
                Caret {
                    offset: range.start,
                    leading: true,
                }
            };
            let x = line.x(caret);
            (x, x)
        } else {
            let spans = line.spans(&range);
            (spans.first()?.start, spans.last()?.end)
        };
        Some(Bounds::from_corners(
            point(self.text_x + left, bounds.top()),
            point(self.text_x + right, bounds.bottom()),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16);
        if range.is_empty() {
            return self
                .bounds_for_range(range_utf16, bounds, window, cx)
                .into_iter()
                .collect();
        }
        let Some(line) = self
            .last_layout
            .as_ref()
            .filter(|line| line.text == self.content)
        else {
            return vec![];
        };
        VisualLine::new(line)
            .fragments(&range)
            .into_iter()
            .map(|part| {
                Bounds::from_corners(
                    point(self.text_x + part.start, bounds.top()),
                    point(self.text_x + part.end, bounds.bottom()),
                )
            })
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        point: gpui::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.viewport?.localize(&point)?;
        let last_layout = self.last_layout.as_ref()?;

        if last_layout.text != self.content {
            return None;
        }
        let caret = VisualLine::new(last_layout).hit(point.x - self.text_x);
        Some(self.offset_to_utf16(caret.offset))
    }
}
