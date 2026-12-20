//! The jump control in the status row above the composer, and Esc. Both
//! are ways back to unread messages the reader has not seen yet.
use super::arrivals::count_text;
use super::*;

/// Where the jump control goes. It points down while an unread row reaches
/// below the viewport, and up while unread rows exist only above it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Direction {
    Down,
    Up,
}

impl Timeline {
    /// GPUI's end-of-list anchor, where it reports the item count as the
    /// top and gives no item bounds.
    pub(super) fn at_end(&self) -> bool {
        self.list.logical_scroll_top().item_ix >= self.rows.len()
    }

    /// Whether a row starts above the viewport's top edge. At the end anchor
    /// this compares where the row starts with the end scroll offset, using
    /// measured heights, then restores the anchor for the next layout.
    pub(super) fn above(&self, index: usize) -> bool {
        let top = self.list.logical_scroll_top();
        if !self.at_end() {
            return index < top.item_ix || (index == top.item_ix && top.offset_in_item > px(0.));
        }
        let end = self.list.max_offset_for_scrollbar().y;
        let start_of = |item_ix| {
            self.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: px(0.),
            });
            -self.list.scroll_px_offset_for_scrollbar().y
        };
        let (start, next, total) = (
            start_of(index),
            start_of(index + 1),
            start_of(self.rows.len()),
        );
        self.list.scroll_to_end();
        // A row with no measured height has not painted since it arrived. It
        // was skipped if measured rows follow it, and is new if none do.
        total > start && (next == start || start < end)
    }

    /// Whether any part of a row lies below the viewport. Nothing does at
    /// the end anchor. Elsewhere a row that has not been measured since it
    /// arrived is not on screen yet, so it does.
    fn reaches_below(&self, index: usize) -> bool {
        let bottom = self.list.viewport_bounds().bottom();
        !self.at_end()
            && self
                .list
                .bounds_for_item(index)
                .is_none_or(|row| row.bottom() > bottom)
    }

    /// Puts a row just below the top of the view, with about one line of
    /// the previous message above it so the reader can see where they left
    /// off. With the previous row unmeasured, it starts at the top instead.
    pub(super) fn show_with_context(&self, index: usize) {
        let at = |item_ix, offset_in_item| {
            self.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item,
            });
            -self.list.scroll_px_offset_for_scrollbar().y
        };
        let start = at(index, px(0.));
        let Some(previous) = index.checked_sub(1) else {
            return;
        };
        let height = start - at(previous, px(0.));
        at(previous, (height - s(6)).max(px(0.)));
    }
}

impl Shell {
    /// Unread rows above or at and below the top of a view, oldest first.
    fn unread_rows(&self, tab: Tab, above: bool) -> Vec<usize> {
        let (Some(live), Some(read), Some(view)) = (
            self.live.as_ref(),
            self.reading(),
            self.views.timelines.get(&tab),
        ) else {
            return vec![];
        };
        read.unread
            .keys()
            .filter_map(|&seq| live.index_of(seq))
            .filter(|&index| view.above(index) == above)
            .collect()
    }

    /// The control's direction and the unread rows it covers. Rows already
    /// on screen are marked by the New line, so they offer no control.
    pub(super) fn jump_rows(&self, tab: Tab) -> Option<(Direction, Vec<usize>)> {
        let view = self.views.timelines.get(&tab)?;
        let below = self.unread_rows(tab, false);
        if below.iter().any(|&index| view.reaches_below(index)) {
            return Some((Direction::Down, below));
        }
        let above = self.unread_rows(tab, true);
        (below.is_empty() && !above.is_empty()).then_some((Direction::Up, above))
    }

    /// Puts the oldest row the control covers just below the top of the
    /// view, with the New line above it when it starts the run. Only rows
    /// that then paint are read. Pressing again continues down. Returns the
    /// row it moved to.
    pub(super) fn jump(&mut self, tab: Tab) -> Option<usize> {
        let (_, rows) = self.jump_rows(tab)?;
        let index = *rows.first()?;
        self.views.timelines.get(&tab)?.show_with_context(index);
        Some(index)
    }

    /// A keyboard user lands on the row the control moved to, whose name
    /// starts "New messages. " when it begins the run. A pointer click
    /// leaves the reader in the composer.
    pub(super) fn activate_latest(
        &mut self,
        tab: Tab,
        keyboard: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.jump(tab);
        let focus = match target {
            Some(index) if keyboard => self.views.timelines[&tab].rows[index].focus.clone(),
            _ => self.editor(tab).focus_handle(cx),
        };
        w.focus(&focus, cx);
        cx.notify();
    }

    /// Esc in the composer or timeline of a displayed Design view marks the
    /// conversation read and clears the New line, as in Slack and Discord.
    /// It is an explicit act, so inference still needs painted bodies.
    /// Returns false, so Esc propagates, when there is nothing to clear.
    pub(crate) fn escape_marks_read(&mut self, w: &Window, cx: &mut Context<Self>) -> bool {
        if self.live.is_none() || self.reading().is_none_or(|r| !r.has_unread_state()) {
            return false;
        }
        let inside = self.views.timelines.iter().any(|(&tab, view)| {
            self.showing_design(tab)
                && (self.editor(tab).focus_handle(cx).is_focused(w)
                    || view.rows.iter().any(|r| r.focus.contains_focused(w, cx)))
        });
        if inside {
            self.reading_mut().mark_read();
            cx.notify();
        }
        inside
    }

    pub(in crate::chat) fn latest(&self, tab: Tab, cx: &Context<Self>) -> Option<Control> {
        let (direction, rows) = self.jump_rows(tab)?;
        let text = count_text(rows.len());
        let (name, glyph) = match direction {
            Direction::Down => ("Jump to new messages", "down"),
            Direction::Up => ("Jump to earlier new messages", "up"),
        };
        Some(
            control("latest", format!("{text}. {name}"))
                .stable(view_id(tab, "latest"))
                .h(s(6))
                .px_2()
                .gap_1()
                .bg(c(t::SURFACE_2))
                // Graphite: 01g keeps Ember for focus and for-you items, and
                // these are plain unread messages.
                .text_color(c(t::TEXT))
                .hover(|x| x.bg(c(t::SURFACE_3)))
                .child(tiny(text).font_weight(weight(Weight::Semibold)))
                .child(icon(glyph))
                .on_click(cx.listener(move |shell, e: &ClickEvent, w, cx| {
                    shell.activate_latest(tab, e.is_keyboard(), w, cx)
                })),
        )
    }
}
