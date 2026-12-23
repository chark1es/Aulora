//! Page Up and Page Down on a focused message move by one viewport using
//! measured row heights, and focus the first message that starts in view,
//! or else the one that fills it, so the focused row always intersects
//! the viewport. Page Down at the end keeps the end in view and focuses
//! the last message.
//!
//! The rows in view are always measured, so Page Down never needs more.
//! GPUI measures only a little above the view, so Page Up may first show
//! an estimate. Focus stays where it is until a layout of that view has
//! measured the rows, and then moves once, when the page lands exactly one
//! viewport up. A view that is not drawn, as behind another tab, keeps its
//! Page Up waiting and requests no frames until it is drawn again.
use super::*;

/// A Page Up waiting for the layout that measures the rows above.
#[derive(Clone, Copy)]
pub(in crate::chat) struct Paging {
    /// Where the top of the view was. It ends at the bottom edge.
    from: ListOffset,
    /// The estimate on screen. Any other position means the reader moved.
    shown: ListOffset,
    /// The row with no height that the estimate measures.
    unmeasured: usize,
}

/// The top of the view `offset_in_item` into a row.
fn at(item_ix: usize, offset_in_item: Pixels) -> ListOffset {
    ListOffset {
        item_ix,
        offset_in_item,
    }
}

impl Timeline {
    /// A row's measured height, or zero if it has not been laid out since
    /// it arrived or the width changed. The scroll anchor, including GPUI's
    /// end-of-list anchor, is left as it was.
    fn height(&self, index: usize) -> Pixels {
        let anchor = self.list.logical_scroll_top();
        let start = |item_ix| {
            self.list.scroll_to(at(item_ix, px(0.)));
            -self.list.scroll_px_offset_for_scrollbar().y
        };
        let height = start(index + 1) - start(index);
        self.list.scroll_to(anchor);
        height
    }

    /// The scroll position as a row and an offset into it, also at GPUI's
    /// end-of-list anchor.
    fn top(&self) -> ListOffset {
        let top = self.list.logical_scroll_top();
        if top.item_ix < self.rows.len() {
            return top;
        }
        let end = -self.list.scroll_px_offset_for_scrollbar().y;
        self.list.scroll_to(ListOffset::default());
        self.list.scroll_by(end);
        let top = self.list.logical_scroll_top();
        self.list.scroll_to_end();
        top
    }

    #[cfg(test)]
    pub(in crate::chat) fn measured_height(&self, index: usize) -> Pixels {
        self.height(index)
    }

    fn viewport(&self) -> Pixels {
        self.list.viewport_bounds().size.height
    }

    /// Scrolls by one viewport and returns the row to focus. While a Page
    /// Up waits for a layout, that is `focused`, the row that has focus.
    pub(in crate::chat) fn page(&self, down: bool, focused: usize) -> usize {
        self.paging.set(None);
        let top = self.top();
        let target = if down {
            self.page_below(top)
        } else {
            match self.page_above(top) {
                Ok(target) => Some(target),
                Err((unmeasured, above)) => {
                    self.estimate(top, unmeasured, above, None);
                    return focused;
                }
            }
        };
        let Some(target) = target else {
            return self.show_end();
        };
        let first = self.first_in_view(target);
        self.list.scroll_to(target);
        first
    }

    /// The last row ends within a viewport: shows the end, with the last
    /// row in view, and focuses it. The end anchor is the final state, so
    /// repeated presses stay there.
    fn show_end(&self) -> usize {
        self.list.scroll_to_end();
        self.rows.len() - 1
    }

    /// One viewport down from `top`, or `None` past the end. The rows in
    /// view, including the one at the bottom edge, are measured.
    fn page_below(&self, top: ListOffset) -> Option<ListOffset> {
        let height = self.viewport();
        let mut below = self.height(top.item_ix) - top.offset_in_item;
        let mut index = top.item_ix;
        while below <= height {
            index += 1;
            if index >= self.rows.len() {
                return None;
            }
            let next = self.height(index);
            if next == px(0.) {
                // Only an unmeasured width leaves a visible row unmeasured.
                return Some(at(index, px(0.)));
            }
            below += next;
        }
        Some(at(index, self.height(index) - (below - height)))
    }

    /// One viewport up from `top`, or the first row with no height and
    /// how far above `top` it ends.
    fn page_above(&self, top: ListOffset) -> Result<ListOffset, (usize, Pixels)> {
        let height = self.viewport();
        let mut above = top.offset_in_item;
        let mut index = top.item_ix;
        while above < height {
            let Some(previous) = index.checked_sub(1) else {
                return Ok(ListOffset::default());
            };
            index = previous;
            let next = self.height(index);
            if next == px(0.) {
                return Err((index, above));
            }
            above += next;
        }
        Ok(at(index, above - height))
    }

    /// Shows the rows that should fill the rest of the step at the top, so
    /// the next layout measures them. The estimate uses the height of the
    /// row at the top of the view. If the last estimate did not measure
    /// `unmeasured`, this one starts there.
    fn estimate(&self, from: ListOffset, unmeasured: usize, above: Pixels, last: Option<usize>) {
        let typical = self.height(from.item_ix).max(px(1.));
        let rows = ((self.viewport() - above) / typical).ceil().max(1.) as usize;
        let first = match last {
            Some(last) if last == unmeasured => unmeasured,
            _ => (unmeasured + 1).saturating_sub(rows),
        };
        let shown = at(first, px(0.));
        self.list.scroll_to(shown);
        // Only a layout after this one measures the rows it shows.
        self.drawn.set(false);
        self.paging.set(Some(Paging {
            from,
            shown,
            unmeasured,
        }));
    }

    /// Called once per frame before layout. Returns the row to focus when
    /// a pending Page Up lands. Nothing advances until a layout of this
    /// view has drawn rows since the estimate, so a hidden view waits.
    fn settle_page(&self) -> Option<usize> {
        let drawn = self.drawn.replace(false);
        let paging = self.paging.get()?;
        if !drawn {
            return None;
        }
        self.paging.set(None);
        if self.list.logical_scroll_top() != paging.shown || paging.from.item_ix >= self.rows.len()
        {
            return None;
        }
        match self.page_above(paging.from) {
            Ok(target) => {
                let first = self.first_in_view(target);
                self.list.scroll_to(target);
                Some(first)
            }
            Err((unmeasured, above)) => {
                self.estimate(paging.from, unmeasured, above, Some(paging.unmeasured));
                None
            }
        }
    }

    /// Called by the list for each row it lays out. A waiting Page Up asks
    /// for the frame that lands it, once per frame and only while drawn.
    pub(in crate::chat) fn mark_drawn(&self, w: &Window) {
        if !self.drawn.replace(true) && self.paging.get().is_some() {
            w.request_animation_frame();
        }
    }

    /// The first row that starts within a viewport whose top is at `top`,
    /// or else the row at its top edge.
    fn first_in_view(&self, top: ListOffset) -> usize {
        let last = self.rows.len() - 1;
        let index = top.item_ix.min(last);
        if top.offset_in_item == px(0.) || index == last {
            return index;
        }
        let next = self.height(index) - top.offset_in_item;
        if next < self.viewport() {
            index + 1
        } else {
            index
        }
    }
}

impl Shell {
    /// Lands a pending Page Up once a layout has measured the rows above.
    /// Focus follows only while it is still on one of the view's rows.
    pub(crate) fn settle_pages(&mut self, w: &mut Window, cx: &mut App) {
        for view in self.views.timelines.values() {
            let Some(index) = view.settle_page() else {
                continue;
            };
            if view.rows.iter().any(|r| r.focus.is_focused(w)) {
                w.focus(&view.rows[index].focus, cx);
            }
        }
    }
}
