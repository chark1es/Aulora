//! A virtual list for conversations of any length.
//!
//! It follows GPUI 0.3's `elements/list.rs` (Apache-2.0, see
//! `GPUI-LICENSE-APACHE`) for a list that grows from its end, with these
//! changes:
//!
//! - A new width, text size or content marks every row stale at once. GPUI
//!   rebuilds the whole list, on every frame while a pane is being resized.
//!   Stale rows keep their old height as an estimate, so the view stays put.
//! - Heights are remembered per message, revision, width and text size, so
//!   returning to a width doesn't lay its rows out again.
//! - Offsets are summed in `f64`. At 100,000 rows an `f32` is off by whole
//!   pixels.
//! - The row with focus is found without asking every row on every frame.
//! - Each frame counts the rows it touched, which the tests hold to a limit
//!   that doesn't depend on the length of the list.
use super::*;
pub use aulora_text_layout::RowKey;
use aulora_text_layout::{HeightCache, RowLayout};
use std::{cell::RefCell, collections::VecDeque, ops::Range, rc::Rc};
use sum_tree::{Bias, SumTree};

/// Several screens of rows at a handful of widths, per list.
const REMEMBERED: usize = 4096;
/// Keys for rows that have no ID of their own start here.
const UNNAMED: u64 = 1 << 63;

type RenderRow = dyn FnMut(usize, &mut Window, &mut App) -> AnyElement;

pub fn list(
    state: ListState,
    render: impl FnMut(usize, &mut Window, &mut App) -> AnyElement + 'static,
) -> List {
    List {
        state,
        render: Box::new(render),
        style: StyleRefinement::default(),
    }
}

pub struct List {
    state: ListState,
    render: Box<RenderRow>,
    style: StyleRefinement,
}

/// The rows and scroll position, kept by the view that draws the list.
#[derive(Clone)]
pub struct ListState(Rc<RefCell<Inner>>);

struct Inner {
    bounds: Option<Bounds<Pixels>>,
    items: SumTree<Item>,
    /// `None` follows the end.
    anchor: Option<Anchor>,
    /// The list begins at the top and never follows its end.
    from_top: bool,
    overdraw: Pixels,
    layout: Option<RowLayout>,
    /// Counts layouts. Only a row with the current stamp has a true height.
    stamp: u64,
    epoch: u32,
    cache: HeightCache,
    unnamed: u64,
    /// The rows the last frame drew, and the focused one, which stays drawn
    /// while scrolled out of view so that its keys keep working.
    drawn: Range<usize>,
    focused: Option<usize>,
    /// The focus that no row turned out to have.
    elsewhere: Option<WeakFocusHandle>,
    #[cfg(test)]
    work: Work,
}

/// Rows touched, summed over frames until read.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Work {
    /// Built and laid out, whether visible or only measured.
    pub rendered: usize,
    /// Compared while looking for the one with focus.
    pub searched: usize,
}

#[derive(Clone, Copy, Default)]
struct Anchor {
    position: ListOffset,
    pending: Option<Pending>,
}

/// How to place the top row once its new height is known.
#[derive(Clone, Copy)]
enum Pending {
    Absolute(Pixels),
    Proportional(f32),
}

#[derive(Clone)]
struct Item {
    key: RowKey,
    /// The last measured height, or zero before the first layout.
    height: Pixels,
    /// The layout that measured `height`. Zero is no layout.
    stamp: u64,
    focus: Option<FocusHandle>,
}

#[derive(Clone, Debug, Default)]
struct Summary {
    count: usize,
    height: f64,
    /// The oldest stamp of any row.
    oldest: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Count(usize);
#[derive(Clone, Copy, Debug, Default)]
struct Height(f64);

impl sum_tree::Item for Item {
    type Summary = Summary;
    fn summary(&self, (): ()) -> Summary {
        Summary {
            count: 1,
            height: self.height.as_f32().into(),
            oldest: Some(self.stamp),
        }
    }
}
impl sum_tree::ContextLessSummary for Summary {
    fn zero() -> Self {
        Self::default()
    }
    fn add_summary(&mut self, other: &Self) {
        self.count += other.count;
        self.height += other.height;
        self.oldest = match (self.oldest, other.oldest) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
    }
}
impl<'a> sum_tree::Dimension<'a, Summary> for Count {
    fn zero((): ()) -> Self {
        Self::default()
    }
    fn add_summary(&mut self, summary: &'a Summary, (): ()) {
        self.0 += summary.count;
    }
}
impl sum_tree::SeekTarget<'_, Summary, Summary> for Count {
    fn cmp(&self, other: &Summary, (): ()) -> std::cmp::Ordering {
        self.0.cmp(&other.count)
    }
}
impl sum_tree::SeekTarget<'_, Summary, Summary> for Height {
    fn cmp(&self, other: &Summary, (): ()) -> std::cmp::Ordering {
        self.0.total_cmp(&other.height)
    }
}

fn replace(
    items: &SumTree<Item>,
    range: Range<usize>,
    new: impl IntoIterator<Item = Item>,
) -> SumTree<Item> {
    let mut cursor = items.cursor::<Count>(());
    let mut result = cursor.slice(&Count(range.start), Bias::Right);
    cursor.seek_forward(&Count(range.end), Bias::Right);
    result.extend(new, ());
    result.append(cursor.suffix(), ());
    result
}

impl ListState {
    /// `overdraw` is how far outside the view rows are measured, so that they
    /// have a height before they scroll in.
    pub fn new(count: usize, overdraw: Pixels) -> Self {
        let state = Self(Rc::new(RefCell::new(Inner {
            bounds: None,
            items: SumTree::new(()),
            anchor: None,
            from_top: false,
            overdraw,
            layout: None,
            stamp: 0,
            epoch: 0,
            cache: HeightCache::new(REMEMBERED),
            unnamed: UNNAMED,
            drawn: 0..0,
            focused: None,
            elsewhere: None,
            #[cfg(test)]
            work: Work::default(),
        })));
        state.splice(0..0, count);
        state
    }

    /// For a list that isn't a conversation, such as a column of a board. It begins at the
    /// top, also while it is shorter than its view, and stays where it is when rows are added
    /// at its end.
    #[must_use]
    pub fn from_top(self) -> Self {
        {
            let state = &mut *self.0.borrow_mut();
            state.from_top = true;
            state.anchor = Some(Anchor::default());
        }
        self
    }

    pub fn item_count(&self) -> usize {
        self.0.borrow().items.summary().count
    }

    /// Replaces the rows in `range` with `count` rows that have no ID, so
    /// their heights are not remembered across widths.
    pub fn splice(&self, range: Range<usize>, count: usize) {
        let first = {
            let mut state = self.0.borrow_mut();
            let first = state.unnamed;
            state.unnamed += count as u64;
            first
        };
        self.splice_rows(
            range,
            (0..count as u64).map(|i| (RowKey::from(first + i), None)),
        );
    }

    /// Replaces the rows in `range`. A view above or below them stays where
    /// it is, whatever the new rows turn out to measure. A list [`Self::from_top`]
    /// that is at its top stays there, and shows what is new above.
    pub fn splice_rows(
        &self,
        range: Range<usize>,
        rows: impl IntoIterator<Item = (RowKey, Option<FocusHandle>)>,
    ) {
        let state = &mut *self.0.borrow_mut();
        let elsewhere = state.elsewhere.take();
        let mut found = None;
        let mut count = 0;
        let new = rows.into_iter().map(|(key, focus)| {
            if let (Some(row), Some(sought)) = (&focus, &elsewhere)
                && row == sought
            {
                found = Some(range.start + count);
            }
            count += 1;
            Item {
                key,
                height: px(0.),
                stamp: 0,
                focus,
            }
        });
        state.items = replace(&state.items, range.clone(), new);

        // Where an index points after the change, or `None` for a removed row.
        let shift = |index: usize| {
            if index < range.start {
                Some(index)
            } else if index < range.end {
                None
            } else {
                Some(index - range.len() + count)
            }
        };
        let at_top = |anchor: &Anchor| anchor.position == ListOffset::default();
        let stays = state.from_top && state.anchor.as_ref().is_some_and(at_top);
        if let Some(anchor) = state.anchor.as_mut().filter(|_| !stays) {
            match shift(anchor.position.item_ix) {
                Some(index) => anchor.position.item_ix = index,
                None => {
                    *anchor = Anchor {
                        position: ListOffset {
                            item_ix: range.start,
                            offset_in_item: px(0.),
                        },
                        pending: None,
                    }
                }
            }
        }
        // A removed row may have taken the focus with it, so look again.
        let lost = state.focused.is_some_and(|index| shift(index).is_none());
        state.focused = state.focused.and_then(shift).or(found);
        state.elsewhere = elsewhere.filter(|_| found.is_none() && !lost);
        let start = shift(state.drawn.start).unwrap_or(range.start);
        let end = shift(state.drawn.end).unwrap_or(range.start + count);
        state.drawn = start..end.max(start);
    }

    /// The content of one row changed. The view stays where it is.
    pub fn revise(&self, index: usize) {
        let state = &mut *self.0.borrow_mut();
        let Some(mut item) = state.item(index).cloned() else {
            return;
        };
        item.key.revision += 1;
        item.stamp = 0;
        if let Some(anchor) = &mut state.anchor
            && anchor.position.item_ix == index
        {
            anchor.pending = Some(Pending::Absolute(anchor.position.offset_in_item));
        }
        state.items = replace(&state.items, index..index + 1, [item]);
    }

    /// The same for a row whose owner counts its revisions.
    pub fn change(&self, index: usize, key: RowKey) {
        self.revise(index);
        let state = &mut *self.0.borrow_mut();
        if let Some(mut item) = state.item(index).cloned() {
            item.key = key;
            state.items = replace(&state.items, index..index + 1, [item]);
        }
    }

    /// Any row may have changed. Keeps the same part of the top row in view.
    pub fn remeasure(&self) {
        let state = &mut *self.0.borrow_mut();
        if let Some(position) = state.anchor.map(|anchor| anchor.position) {
            let height = state.item(position.item_ix).map_or(px(0.), |it| it.height);
            if height > px(0.) {
                let part = (position.offset_in_item / height).clamp(0., 1.);
                state.anchor = Some(Anchor {
                    position,
                    pending: Some(Pending::Proportional(part)),
                });
            }
        }
        state.epoch += 1;
    }

    /// A row's height in the current layout, or zero if it has none.
    pub fn height(&self, index: usize) -> Pixels {
        let state = &mut *self.0.borrow_mut();
        let Some(item) = state.item(index).cloned() else {
            return px(0.);
        };
        // A revised row still tells how tall it was.
        if item.stamp == 0 {
            return item.height;
        }
        state.known(&item).unwrap_or_default()
    }

    /// Whether the end is in view. `None` while that isn't known, because a
    /// row has no height yet or everything fits.
    pub fn is_scrolled_to_end(&self) -> Option<bool> {
        let state = self.0.borrow();
        state.bounds?;
        let stale = |stamp| stamp != state.stamp;
        if state.items.summary().oldest.is_some_and(stale) {
            return None;
        }
        let most = state.most();
        (most > 0.).then(|| state.scroll_top(state.top()) >= most)
    }

    pub fn logical_scroll_top(&self) -> ListOffset {
        self.0.borrow().top()
    }

    pub fn scroll_by(&self, distance: Pixels) {
        if distance == px(0.) {
            return;
        }
        let state = &mut *self.0.borrow_mut();
        let y = state.scroll_top(state.top()) + f64::from(distance.as_f32());
        state.set_anchor(state.offset_at(y.max(0.)));
    }

    pub fn scroll_to_end(&self) {
        let state = &mut *self.0.borrow_mut();
        state.set_anchor(state.end());
    }

    pub fn scroll_to(&self, top: ListOffset) {
        let state = &mut *self.0.borrow_mut();
        state.set_anchor(if top.item_ix < state.items.summary().count {
            top
        } else {
            state.end()
        });
    }

    /// Scrolls no further than needed to show the whole row.
    pub fn scroll_to_reveal_item(&self, index: usize) {
        let state = &mut *self.0.borrow_mut();
        let mut top = state.top();
        if index <= top.item_ix {
            top = ListOffset {
                item_ix: index,
                offset_in_item: px(0.),
            };
        } else {
            let height = state.view_height();
            let mut cursor = state.items.cursor::<Summary>(());
            cursor.seek(&Count(index + 1), Bias::Right);
            let goal = (cursor.start().height - height).max(0.);
            cursor.seek(&Height(goal), Bias::Left);
            if cursor.start().count >= top.item_ix {
                top = ListOffset {
                    item_ix: cursor.start().count,
                    offset_in_item: px((goal - cursor.start().height) as f32),
                };
            }
        }
        state.set_anchor(top);
    }

    /// Where a row is in the window, if it is measured and not above the view.
    pub fn bounds_for_item(&self, index: usize) -> Option<Bounds<Pixels>> {
        let state = self.0.borrow();
        let bounds = state.bounds.unwrap_or_default();
        let top = state.top();
        if index < top.item_ix {
            return None;
        }
        let scrolled = state.scroll_top(top);
        let (start, _, item) = state
            .items
            .find::<Summary, _>((), &Count(index), Bias::Right);
        let item = item.filter(|it| it.stamp == state.stamp && start.count == index)?;
        let y = bounds.top() + px((start.height - scrolled) as f32);
        Some(Bounds::from_corners(
            point(bounds.left(), y),
            point(bounds.right(), y + item.height),
        ))
    }

    /// The rows that someone sees at least a part of, since the last layout. Also while the
    /// list follows its end, when no row is the top one and [`Self::bounds_for_item`] knows
    /// of none.
    pub fn in_view(&self) -> Range<usize> {
        let state = self.0.borrow();
        if state.bounds.is_none() {
            return 0..0;
        }
        let from = match state.anchor {
            Some(anchor) => state.scroll_top(anchor.position),
            None => state.most(),
        };
        let mut cursor = state.items.cursor::<Summary>(());
        cursor.seek(&Height(from), Bias::Right);
        let first = cursor.start().count;
        cursor.seek(&Height(from + state.view_height()), Bias::Left);
        let last = cursor.start().count;
        first..(last + 1).min(state.items.summary().count).max(first)
    }

    /// How far the content could scroll by the heights known so far.
    pub fn max_offset_for_scrollbar(&self) -> Point<Pixels> {
        point(px(0.), px(self.0.borrow().most() as f32))
    }

    /// How far the content has scrolled, as a negative offset.
    pub fn scroll_px_offset_for_scrollbar(&self) -> Point<Pixels> {
        let state = self.0.borrow();
        let y = if state.anchor.is_none() {
            state.most()
        } else {
            state.scroll_top(state.top())
        };
        point(px(0.), px(-y as f32))
    }

    /// Scrolls to `offset` pixels from the top, negative as above. The last
    /// place there is follows the end.
    pub fn set_offset_from_scrollbar(&self, offset: Point<Pixels>) {
        let state = &mut *self.0.borrow_mut();
        let most = state.most();
        let y = f64::from(-offset.y.as_f32()).clamp(0., most);
        if y == most {
            state.anchor = None;
        } else {
            state.set_anchor(state.offset_at(y));
        }
    }

    /// `None` for a row without a height in this layout.
    #[cfg(test)]
    pub fn item_is_below_viewport(&self, index: usize) -> Option<bool> {
        if index < self.logical_scroll_top().item_ix {
            return Some(false);
        }
        let bottom = self.viewport_bounds().bottom();
        Some(self.bounds_for_item(index)?.top() >= bottom)
    }

    pub fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.0.borrow().bounds.unwrap_or_default()
    }

    #[cfg(test)]
    pub(super) fn take_work(&self) -> Work {
        std::mem::take(&mut self.0.borrow_mut().work)
    }
}

struct Laid {
    index: usize,
    element: AnyElement,
    height: Pixels,
}

struct Rows {
    top: ListOffset,
    laid: VecDeque<Laid>,
}

pub struct Prepainted {
    hitbox: Hitbox,
    rows: Rows,
}

impl Inner {
    fn item(&self, index: usize) -> Option<&Item> {
        if index >= self.items.summary().count {
            return None;
        }
        self.items
            .find::<Count, _>((), &Count(index), Bias::Right)
            .2
    }

    /// The height in the current layout, measured now or remembered.
    fn known(&mut self, item: &Item) -> Option<Pixels> {
        if item.stamp == self.stamp {
            return Some(item.height);
        }
        self.cache.get(item.key, self.layout?).map(px)
    }

    fn measured(&mut self, item: &Item, height: Pixels) -> Item {
        if let Some(layout) = self.layout {
            self.cache.insert(item.key, layout, height.as_f32());
        }
        Item {
            height,
            stamp: self.stamp,
            ..item.clone()
        }
    }

    fn end(&self) -> ListOffset {
        ListOffset {
            item_ix: self.items.summary().count,
            offset_in_item: px(0.),
        }
    }

    fn top(&self) -> ListOffset {
        self.anchor.map_or_else(|| self.end(), |it| it.position)
    }

    fn set_anchor(&mut self, position: ListOffset) {
        let pending = self
            .anchor
            .and_then(|anchor| anchor.pending)
            .filter(|_| position.item_ix < self.items.summary().count)
            .and_then(|pending| match pending {
                Pending::Absolute(_) => Some(Pending::Absolute(position.offset_in_item)),
                Pending::Proportional(_) => {
                    let height = self.item(position.item_ix)?.height;
                    (height > px(0.)).then(|| {
                        Pending::Proportional((position.offset_in_item / height).clamp(0., 1.))
                    })
                }
            });
        self.anchor = Some(Anchor { position, pending });
    }

    fn view_height(&self) -> f64 {
        self.bounds.unwrap_or_default().size.height.as_f32().into()
    }

    fn most(&self) -> f64 {
        (self.items.summary().height - self.view_height()).max(0.)
    }

    fn scroll_top(&self, top: ListOffset) -> f64 {
        let (start, ..) = self
            .items
            .find::<Summary, _>((), &Count(top.item_ix), Bias::Right);
        start.height + f64::from(top.offset_in_item.as_f32())
    }

    fn offset_at(&self, y: f64) -> ListOffset {
        let (start, ..) = self.items.find::<Summary, _>((), &Height(y), Bias::Right);
        ListOffset {
            item_ix: start.count,
            offset_in_item: px((y - start.height) as f32),
        }
    }

    fn scroll(&mut self, top: ListOffset, delta: Pixels, view: EntityId, cx: &mut App) {
        if delta == px(0.) {
            return;
        }
        let most = self.most();
        let y = (self.scroll_top(top) - f64::from(delta.as_f32())).clamp(0., most);
        if y == most {
            self.anchor = None;
        } else {
            self.set_anchor(self.offset_at(y));
        }
        cx.notify(view);
    }

    fn render(
        &mut self,
        index: usize,
        width: Pixels,
        render: &mut RenderRow,
        w: &mut Window,
        cx: &mut App,
    ) -> Laid {
        #[cfg(test)]
        {
            self.work.rendered += 1;
        }
        let mut element = render(index, w, cx);
        let space = size(AvailableSpace::Definite(width), AvailableSpace::MinContent);
        let height = element.layout_as_root(space, w, cx).height;
        Laid {
            index,
            element,
            height,
        }
    }

    fn lay_out(
        &mut self,
        view: Size<Pixels>,
        render: &mut RenderRow,
        w: &mut Window,
        cx: &mut App,
    ) -> Rows {
        let old = self.items.clone();
        let mut measured = VecDeque::new();
        let mut laid = VecDeque::new();
        let mut filled = px(0.);
        let mut top = self.top();
        let mut focused = None;

        // From the top of the view down, and measured a little past it.
        let mut cursor = old.cursor::<Count>(());
        cursor.seek(&Count(top.item_ix), Bias::Right);
        for (nth, item) in cursor.by_ref().enumerate() {
            let visible = filled - top.offset_in_item;
            if visible >= view.height + self.overdraw {
                break;
            }
            let below = visible >= view.height;
            let height = match self.known(item).filter(|_| below) {
                Some(height) => height,
                None => {
                    let row = self.render(top.item_ix + nth, view.width, render, w, cx);
                    let height = row.height;
                    if nth == 0
                        && let Some(anchor) = &mut self.anchor
                        && let Some(pending) = anchor.pending.take()
                    {
                        top.offset_in_item = match pending {
                            Pending::Absolute(offset) => offset.min(height),
                            Pending::Proportional(part) => height * part,
                        };
                        anchor.position = top;
                    }
                    if !below {
                        if item.contains_focused(w, cx) {
                            focused = Some(row.index);
                        }
                        laid.push_back(row);
                    }
                    height
                }
            };
            filled += height;
            measured.push_back(self.measured(item, height));
        }

        // If the end is in view, fill upward from it and follow it.
        cursor.seek(&Count(top.item_ix), Bias::Right);
        if filled - top.offset_in_item < view.height {
            while filled < view.height {
                cursor.prev();
                let Some(item) = cursor.item() else { break };
                let row = self.render(cursor.start().0, view.width, render, w, cx);
                filled += row.height;
                measured.push_front(self.measured(item, row.height));
                if item.contains_focused(w, cx) {
                    focused = Some(row.index);
                }
                laid.push_front(row);
            }
            let short = filled < view.height;
            top = ListOffset {
                item_ix: cursor.start().0,
                offset_in_item: if self.from_top && short {
                    px(0.)
                } else {
                    filled - view.height
                },
            };
            self.anchor = self.from_top.then_some(Anchor {
                position: top,
                pending: None,
            });
        }

        // Measure a little above the view.
        let mut above = top.offset_in_item;
        while above < self.overdraw {
            cursor.prev();
            let Some(item) = cursor.item() else { break };
            let height = match self.known(item) {
                Some(height) => height,
                None => {
                    self.render(cursor.start().0, view.width, render, w, cx)
                        .height
                }
            };
            above += height;
            measured.push_front(self.measured(item, height));
        }
        let start = cursor.start().0;
        self.items = replace(&old, start..start + measured.len(), measured);

        if focused.is_some() {
            self.elsewhere = None;
        } else {
            focused = self.focus_out_of_view(w, cx);
            if let Some(index) = focused {
                laid.push_back(self.render(index, view.width, render, w, cx));
            }
        }
        self.focused = focused;
        let first = laid.front().map_or(0, |row| row.index);
        // The focused row out of view is last in `laid`, not in order.
        self.drawn = first..first + laid.len();
        Rows { top, laid }
    }

    /// The row outside the view that has focus, or holds what has it. Focus
    /// inside a row can only be found if the last frame drew that row. Focus
    /// on a row itself is looked up once each time the focus changes.
    fn focus_out_of_view(&mut self, w: &Window, cx: &App) -> Option<usize> {
        let focus = w.focused(cx)?;
        for index in self.focused.into_iter().chain(self.drawn.clone()) {
            #[cfg(test)]
            {
                self.work.searched += 1;
            }
            if self
                .item(index)
                .is_some_and(|item| item.contains_focused(w, cx))
            {
                return Some(index);
            }
        }
        if self.elsewhere.as_ref().is_some_and(|it| focus == *it) {
            return None;
        }
        #[cfg(test)]
        {
            self.work.searched += self.items.summary().count;
        }
        let found = self
            .items
            .iter()
            .position(|item| item.focus.as_ref() == Some(&focus));
        self.elsewhere = found.is_none().then(|| focus.downgrade());
        found
    }

    fn prepaint(
        &mut self,
        bounds: Bounds<Pixels>,
        autoscroll: bool,
        render: &mut RenderRow,
        w: &mut Window,
        cx: &mut App,
    ) -> Result<Rows, ListOffset> {
        w.transact(|w| {
            let mut rows = self.lay_out(bounds.size, render, w, cx);
            // Only requests from the rows count.
            w.take_autoscroll();
            if bounds.size.height <= px(0.) {
                rows.laid.clear();
            }
            let mut origin = bounds.origin;
            origin.y -= rows.top.offset_in_item;
            for row in &mut rows.laid {
                w.with_content_mask(Some(ContentMask { bounds }), |w| {
                    row.element.prepaint_at(origin, w, cx);
                });
                if let Some(target) = w.take_autoscroll().filter(|_| autoscroll) {
                    let above = target.top() < bounds.top();
                    if above || target.bottom() > bounds.bottom() {
                        // From where the row starts to where the view should.
                        let into = if above {
                            target.top() - origin.y
                        } else {
                            target.bottom() - origin.y - bounds.size.height
                        };
                        return Err(self.offset_from(
                            row.index,
                            into,
                            bounds.size.width,
                            render,
                            w,
                            cx,
                        ));
                    }
                }
                origin.y += row.height;
            }
            Ok(rows)
        })
    }

    /// The place `into` pixels from the start of a row, which can be negative.
    fn offset_from(
        &mut self,
        mut index: usize,
        mut into: Pixels,
        width: Pixels,
        render: &mut RenderRow,
        w: &mut Window,
        cx: &mut App,
    ) -> ListOffset {
        while into < px(0.) {
            let Some(previous) = index.checked_sub(1) else {
                into = px(0.);
                break;
            };
            index = previous;
            let known = self.item(index).cloned().and_then(|it| self.known(&it));
            into += known.unwrap_or_else(|| self.render(index, width, render, w, cx).height);
        }
        ListOffset {
            item_ix: index,
            offset_in_item: into,
        }
    }
}

impl Item {
    fn contains_focused(&self, w: &Window, cx: &App) -> bool {
        self.focus
            .as_ref()
            .is_some_and(|focus| focus.contains_focused(w, cx))
    }
}

impl Element for List {
    type RequestLayoutState = ();
    type PrepaintState = Prepainted;

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        w: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.refine(&self.style);
        (w.request_layout(style, None, cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        w: &mut Window,
        cx: &mut App,
    ) -> Prepainted {
        let state = &mut *self.state.0.borrow_mut();
        let hitbox = w.insert_hitbox(bounds, HitboxBehavior::Normal);
        let layout = RowLayout::new(bounds.size.width.as_f32(), zoom(), state.epoch);
        if state.layout != Some(layout) {
            state.layout = Some(layout);
            state.stamp += 1;
        }
        let mut autoscroll = true;
        let rows = loop {
            match state.prepaint(bounds, autoscroll, &mut *self.render, w, cx) {
                Ok(rows) => break rows,
                Err(top) => {
                    state.set_anchor(top);
                    autoscroll = false;
                }
            }
        };
        state.bounds = Some(bounds);
        Prepainted { hitbox, rows }
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        prepainted: &mut Prepainted,
        w: &mut Window,
        cx: &mut App,
    ) {
        // Registered before the rows, so theirs run first when bubbling and
        // can keep a scroll to themselves.
        let state = self.state.clone();
        let view = w.current_view();
        let top = prepainted.rows.top;
        let hitbox = prepainted.hitbox.id;
        let mut scrolled = ScrollDelta::default();
        w.on_mouse_event(move |event: &ScrollEvent, phase, w, cx| {
            if phase == DispatchPhase::Bubble && hitbox.should_handle_scroll(w) {
                scrolled = scrolled.coalesce(event.delta);
                let delta = scrolled.pixel_delta(px(20.)).y;
                state.0.borrow_mut().scroll(top, delta, view, cx);
            }
        });
        w.with_content_mask(Some(ContentMask { bounds }), |w| {
            for row in &mut prepainted.rows.laid {
                row.element.paint(w, cx);
            }
        });
    }
}

impl Styled for List {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

#[cfg(test)]
mod tests;
