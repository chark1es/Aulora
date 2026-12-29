//! Adapted from GPUI 0.3.0 examples/input.rs, Copyright 2022 - 2025 Zed Industries, Inc.
//! Apache-2.0, see GPUI-LICENSE-APACHE. Adds Aulora styling, accessibility,
//! caret scrolling and composer-specific key bindings.
use super::*;

impl TextInput {
    /// A part of a line. `bounds` is where the field's view is now, which can
    /// have moved since it was drawn.
    fn on_screen(
        &self,
        line: usize,
        part: Range<Pixels>,
        bounds: Bounds<Pixels>,
    ) -> Bounds<Pixels> {
        let drawn = self.viewport.map_or(self.text_y, |viewport| viewport.top());
        let top = bounds.top() + (self.text_y - drawn) + self.line_height * line as f32;
        Bounds::from_corners(
            point(self.text_x + part.start, top),
            point(self.text_x + part.end, top + self.line_height),
        )
    }

    /// Whoever goes on to something else has chosen the word that stands there. The system
    /// doesn't say so, and the field would count as composing from then on.
    pub(super) fn end_with_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let here = window.window_handle().window_id();
        if self
            .leaves
            .as_ref()
            .is_some_and(|(known, _)| *known == here)
        {
            return;
        }
        let focus = self.focus_handle.clone();
        let leaves = cx.on_blur(&focus, window, |this, window, cx| {
            // With another app in front, the input method goes on with the same word later.
            if window.is_window_active() && this.marked_range.is_some() {
                this.unmark_text(window, cx);
            }
        });
        self.leaves = Some((here, leaves));
    }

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
        self.column = None;
        self.follow = true;
        if !self.hidden && !self.history.composed(&self.content) {
            self.history.edited(&before, range, new_text, kind);
        }
        self.catch_up(cx);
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
        if self.hidden {
            return None;
        }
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
        self.catch_up(cx);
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
        // The Tab key goes on to the next control. If nothing around the field has taken it,
        // the system delivers it as text, and nobody could leave the field by keyboard. A tab
        // in something that is pasted doesn't come this way.
        if new_text == "\t" {
            return;
        }
        let Some(new_text) = self.accepted(new_text) else {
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
        let Some(new_text) = self.accepted(new_text) else {
            return;
        };
        let new_text = &*new_text;
        let before = self.content.clone();
        if self.marked_range.is_none() {
            self.settled = before.clone();
            self.waiting = None;
        }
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
            cx.set_global(super::Composing(cx.weak_entity()));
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
        self.column = None;
        self.follow = true;
        if self.hidden {
            // Nothing of a password is kept anywhere else.
        } else if self.marked_range.is_some() {
            self.history.compose(&before, range);
        } else if !self.history.composed(&self.content) {
            self.history.edited(&before, range, new_text, Kind::Whole);
        }
        if self.marked_range.is_none() {
            self.catch_up(cx);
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
        let layout = self.last_layout.as_ref().filter(|it| it.fits(self))?;
        let range = self.range_from_utf16(&range_utf16);
        let lines = layout.visual();
        let (line, left, right) = if range.is_empty() {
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
            let x = lines.x(caret);
            (lines.at(caret), x, x)
        } else {
            // The first line of it, where a candidate window belongs.
            let (line, spans) = lines.spans(&range).into_iter().next()?;
            (line, spans.first()?.start, spans.last()?.end)
        };
        Some(self.on_screen(line, left..right, bounds))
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
        let Some(layout) = self.last_layout.as_ref().filter(|it| it.fits(self)) else {
            return vec![];
        };
        let lines = layout.visual().fragments(&range).into_iter();
        lines
            .flat_map(|(line, parts)| parts.into_iter().map(move |part| (line, part)))
            .map(|(line, part)| self.on_screen(line, part, bounds))
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        point: gpui::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.viewport?.localize(&point)?;
        let layout = self.last_layout.as_ref().filter(|it| it.fits(self))?;
        let line = self.line_at(point.y);
        let caret = layout.visual().hit(line, point.x - self.text_x);
        Some(self.offset_to_utf16(caret.offset))
    }
}
