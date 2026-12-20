use super::*;
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashSet},
    rc::Rc,
};

#[derive(Default)]
pub(in crate::chat) struct Reading {
    pub(in crate::chat) first: Option<usize>,
    pub(super) unread: BTreeMap<i64, usize>,
    showing: bool,
    // Automatic following is a scroll request, not evidence of presentation.
    following: BTreeMap<i64, usize>,
    needs_paint: HashSet<i64>,
    painted: Rc<RefCell<HashSet<i64>>>,
    rendered: bool,
    /// The signed-in author's latest post. Posting reads everything before
    /// it, so arrivals at or below this sequence are never unread.
    through: i64,
    /// The first arrival followed while the window was unfocused. Following
    /// stops before it would scroll above the viewport, so the reader lands
    /// on it when focus returns.
    hold: Option<i64>,
}

impl Reading {
    pub(super) fn watch(&self, seq: i64) -> Option<Rc<RefCell<HashSet<i64>>>> {
        self.needs_paint
            .contains(&seq)
            .then(|| self.painted.clone())
    }

    /// Only a painted message body is evidence that a message was seen, so
    /// every arrival from others is watched until enough of it paints.
    fn arrive(&mut self, seq: i64, id: usize, following: bool, active: bool) {
        if seq <= self.through {
            return;
        }
        self.needs_paint.insert(seq);
        if following {
            // Wait one frame before showing a count. Most followed arrivals
            // paint immediately, but a burst can push them above the mask.
            self.following.insert(seq, id);
            self.rendered = false;
            if !active && self.hold.is_none() {
                self.hold = Some(seq);
            }
        } else {
            self.unseen(seq, id);
        }
    }

    fn unseen(&mut self, seq: i64, id: usize) {
        let new_run = self.unread.is_empty();
        self.unread.insert(seq, id);
        if new_run || self.first.is_none() {
            self.first = self.unread.values().next().copied();
        }
    }

    /// Reading requires window focus. While the window is inactive, paint
    /// evidence is discarded and followed arrivals become unread. They keep
    /// their paint watch, so the first focused paint reads the visible ones.
    /// Scrolling, End and the jump control never read rows by themselves.
    fn consume(&mut self, active: bool) -> bool {
        let before = (self.unread.len(), self.first);
        let painted = std::mem::take(&mut *self.painted.borrow_mut());
        if active {
            for seq in painted {
                self.needs_paint.remove(&seq);
                self.following.remove(&seq);
                self.unread.remove(&seq);
            }
        }
        if self.rendered || !self.showing || !active {
            for (seq, id) in std::mem::take(&mut self.following) {
                self.unseen(seq, id);
            }
        }
        if self.hold.is_some_and(|seq| {
            !self.unread.contains_key(&seq) && !self.following.contains_key(&seq)
        }) {
            self.hold = None;
        }
        before != (self.unread.len(), self.first)
    }

    /// The signed-in author posted at `seq`. Posting implies the reader has
    /// caught up on everything before it, including events that arrive late.
    fn caught_up(&mut self, seq: i64) {
        if seq <= self.through {
            return;
        }
        self.through = seq;
        self.unread.retain(|&s, _| s > seq);
        self.following.retain(|&s, _| s > seq);
        self.needs_paint.retain(|&s| s > seq);
        self.hold = self.hold.filter(|&s| s > seq);
        self.first = self.unread.values().next().copied();
    }

    pub(super) fn retain(&mut self, keep: &HashSet<i64>, messages: &[Message]) {
        self.unread.retain(|seq, _| keep.contains(seq));
        self.needs_paint.retain(|seq| keep.contains(seq));
        self.following.retain(|seq, _| keep.contains(seq));
        self.hold = self.hold.filter(|seq| keep.contains(seq));
        if self
            .first
            .is_some_and(|id| !messages.iter().any(|m| m.id == id))
        {
            self.first = self.unread.values().next().copied();
        }
    }
}

#[derive(Default)]
pub(super) struct Batch {
    pending: HashSet<i64>,
    pub(super) spoken: String,
    timer: Option<Task<()>>,
    // A timer acts only while its generation is current, so a cancelled or
    // emptied batch can never speak early or consume a later batch.
    generation: u64,
}

impl Batch {
    pub(super) fn retain(&mut self, keep: &HashSet<i64>) {
        self.pending.retain(|seq| keep.contains(seq));
        if self.pending.is_empty() {
            self.stop();
        }
    }

    // The wording names only a count, so it is true only for the
    // conversation in view of a focused window (WCAG 4.1.3).
    fn cancel(&mut self) {
        self.pending.clear();
        self.stop();
    }

    fn stop(&mut self) {
        self.timer = None;
        self.generation += 1;
    }
}

// Capped like a count badge so a long absence never widens the status row.
pub(super) fn count_text(count: usize) -> String {
    match count {
        1 => "1 new message".into(),
        2..=99 => format!("{count} new messages"),
        _ => "99+ new messages".into(),
    }
}

impl Timeline {
    /// Whether a row starts above the viewport's top edge. At the end of the
    /// list GPUI reports the item count as the top, so every row counts.
    fn above(&self, index: usize) -> bool {
        let top = self.list.logical_scroll_top();
        index < top.item_ix || (index == top.item_ix && top.offset_in_item > px(0.))
    }

    fn pinned(&self) -> bool {
        self.tail_focused
            || self.list.logical_scroll_top().item_ix == self.rows.len()
            || self.list.is_scrolled_to_end() == Some(true)
            || self.rows.len().checked_sub(1).is_some_and(|last| {
                self.list.bounds_for_item(last).is_some_and(|b| {
                    let viewport = self.list.viewport_bounds();
                    // With unmeasured history, require the final row's bottom
                    // edge, so a row taller than the viewport can still pin
                    // but a sliver of its top cannot.
                    b.bottom() > viewport.top() && b.bottom() <= viewport.bottom()
                })
            })
    }
}

impl Shell {
    pub(super) fn showing_design(&self, tab: Tab) -> bool {
        let root = self.workspace.root();
        !self.detached
            && self.views.routes.get(&tab) == Some(&DESIGN)
            && root
                .owner(tab)
                .filter(|&owner| {
                    !self.live.as_ref().unwrap().collapsed || owner == self.workspace.focused()
                })
                .and_then(|owner| root.leaf(owner))
                .is_some_and(|leaf| leaf.active() == tab)
    }

    pub(crate) fn live_frame(&mut self, w: &mut Window) -> Option<Div> {
        let marker = self.live.as_mut()?.frame(w);
        for view in self.views.timelines.values_mut() {
            view.tail_focused = view.rows.last().is_some_and(|r| r.focus.is_focused(w));
        }
        self.update_conversation(w);
        let read = self.reading_mut();
        read.rendered = read.showing;
        marker
    }

    pub(crate) fn update_conversation(&mut self, w: &Window) {
        if self.live.is_none() {
            return;
        }
        let width = self.width(w);
        let collapsed = self.columns(width).collapsed(width);
        let live = self.live.as_mut().unwrap();
        live.collapsed = collapsed;
        live.active = live.focused(w);
        let showing = self.showing_any();
        let live = self.live.as_mut().unwrap();
        let key = (self.server, DESIGN);
        if !showing {
            live.arrivals.cancel();
        }
        live.reads.entry(key).or_default();
        let active = live.active;
        let mut returned = None;
        for (draft, read) in &mut live.reads {
            let visible = *draft == key && showing;
            if read.showing && !visible {
                read.first = None;
                read.showing = false;
                read.consume(active);
            }
            if !read.showing && visible && !read.unread.is_empty() {
                // Returning with unread messages draws the line above the oldest.
                read.first = read.first.or(read.unread.values().next().copied());
                returned = read.first;
            }
            read.showing = visible;
        }
        if let Some(id) = returned {
            self.land_on(id);
        }
    }

    /// Lands each displayed view on the New line when it starts above the
    /// viewport, so no unseen message is skipped on the first frame back.
    fn land_on(&mut self, id: usize) {
        let Some(index) = self.messages.iter().position(|m| m.id == id) else {
            return;
        };
        for (&tab, view) in &self.views.timelines {
            if self.showing_design(tab) && view.above(index) {
                view.list.scroll_to(ListOffset {
                    item_ix: index,
                    offset_in_item: px(0.),
                });
            }
        }
    }

    /// Called when the OS activates or deactivates the window.
    pub(crate) fn live_activation(&mut self, w: &Window, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        live.active = live.focused(w);
        if live.active {
            // The view already holds the first unseen arrival at the top.
            for read in live.reads.values_mut() {
                read.hold = None;
            }
        } else {
            // Nothing is announced while another app has focus.
            live.arrivals.cancel();
        }
        // Repaint so rows on screen when focus returns count as read.
        cx.notify();
    }

    fn showing_any(&self) -> bool {
        self.views
            .timelines
            .keys()
            .any(|&tab| self.showing_design(tab))
    }

    pub(in crate::chat) fn reading(&self) -> Option<&Reading> {
        self.live.as_ref()?.reads.get(&(self.server, DESIGN))
    }

    fn reading_mut(&mut self) -> &mut Reading {
        self.live
            .as_mut()
            .unwrap()
            .reads
            .entry((self.server, DESIGN))
            .or_default()
    }

    pub(super) fn pinned_tabs(&self) -> Vec<Tab> {
        self.views
            .timelines
            .iter()
            .filter_map(|(&tab, view)| view.pinned().then_some(tab))
            .collect()
    }

    pub(crate) fn live_unread(&self) -> bool {
        self.reading().is_some_and(|r| !r.unread.is_empty())
    }

    /// Following normally keeps the end in view. While the window is
    /// unfocused it stops before the first unseen arrival would scroll above
    /// the viewport, and an arrival above pending or failed messages is
    /// revealed the same way, so no unseen message leaves the top unread.
    pub(super) fn follow(&mut self, pinned: &[Tab]) {
        let target = self.follow_target();
        for tab in pinned {
            let list = &self.views.timelines[tab].list;
            match target {
                Some(item_ix) => list.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item: px(0.),
                }),
                None => list.scroll_to_end(),
            }
        }
    }

    fn follow_target(&self) -> Option<usize> {
        let live = self.live.as_ref()?;
        let read = self.reading()?;
        let behind = live.entries.last().is_some_and(|e| e.seq == 0);
        let seq = match read.hold {
            Some(seq) => seq,
            None if behind => *read.following.keys().next()?,
            None => return None,
        };
        live.index_of(seq)
    }

    pub(super) fn reveal_tail(&mut self, tab: Tab) {
        if let Some(view) = self.views.timelines.get(&tab) {
            view.list.scroll_to_end();
        }
    }

    /// Unread rows that start at or below the top of a view, oldest first.
    /// Rows above it were skipped by scrolling and stay unread, but the jump
    /// control only ever moves down, matching its icon.
    fn unread_below(&self, tab: Tab) -> Vec<usize> {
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
            .filter(|&index| !view.above(index))
            .collect()
    }

    /// Puts the oldest unread row below the top at the top of the view, with
    /// the New line above it when it starts the run. Only rows that then
    /// paint are read. Pressing again continues down.
    pub(super) fn jump(&mut self, tab: Tab) {
        let Some(&item_ix) = self.unread_below(tab).first() else {
            return;
        };
        let Some(view) = self.views.timelines.get(&tab) else {
            return;
        };
        view.list.scroll_to(ListOffset {
            item_ix,
            offset_in_item: px(0.),
        });
    }

    pub(super) fn read_tail(&mut self, cx: &mut Context<Self>) {
        if self
            .reading()
            .is_none_or(|r| r.unread.is_empty() && r.following.is_empty())
        {
            return;
        }
        let active = self.live.as_ref().unwrap().active;
        if self.reading_mut().consume(active) {
            cx.notify();
        }
    }

    /// The signed-in author posted at `seq`: an Ack, an echo, a snapshot row
    /// or a post from another device. A local save passes the current head.
    /// Earlier messages count as read in every view of the stream, and the
    /// New line moves to any later run.
    pub(super) fn caught_up(&mut self, seq: i64, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        for read in live.reads.values_mut() {
            read.caught_up(seq);
        }
        cx.notify();
    }

    pub(super) fn incoming_row(
        &mut self,
        seq: i64,
        id: usize,
        pinned: &[Tab],
        cx: &mut Context<Self>,
    ) {
        let following = pinned.iter().any(|&tab| self.showing_design(tab));
        let showing = self.showing_any();
        let live = self.live.as_mut().unwrap();
        let active = live.active;
        let key = (self.server, DESIGN);
        live.reads.entry(key).or_default();
        for (draft, read) in &mut live.reads {
            read.arrive(seq, id, *draft == key && following, active);
        }
        if showing && active {
            live.arrivals.announce(seq, cx);
        }
    }
}

impl Batch {
    fn announce(&mut self, seq: i64, cx: &mut Context<Shell>) {
        self.pending.insert(seq);
        if self.timer.is_some() {
            return;
        }
        self.spoken.clear();
        let generation = self.generation;
        self.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let _ = this.update(cx, |shell, cx| {
                let Some(live) = &mut shell.live else {
                    return;
                };
                let batch = &mut live.arrivals;
                if batch.generation != generation {
                    return;
                }
                let count = batch.pending.len();
                batch.pending.clear();
                batch.stop();
                if count > 0 {
                    batch.spoken = count_text(count);
                    cx.notify();
                }
            });
        }));
    }
}

impl Shell {
    pub(crate) fn arrival_status(&self) -> Option<Control> {
        let message = self.live.as_ref()?.arrivals.spoken.clone();
        Some(
            div()
                .id("live-arrivals")
                .stable("live-arrivals")
                .role(Role::Status)
                .aria_label(message.clone())
                .aria_value(message)
                .a11y_synthetic_children(|builder| {
                    let node = builder.parent_node();
                    node.set_live(accesskit::Live::Polite);
                    #[cfg(test)]
                    {
                        mirror_id(node);
                        node.set_role_description(format!("{:?}", node.live().unwrap()));
                    }
                })
                .absolute()
                .size(px(1.)),
        )
    }

    pub(in crate::chat) fn latest(&self, tab: Tab, cx: &Context<Self>) -> Option<Control> {
        let count = self.unread_below(tab).len();
        if count == 0 {
            return None;
        }
        let text = count_text(count);
        Some(
            control("latest", format!("{text}. Jump to new messages"))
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
                .child(icon("down"))
                .on_click(cx.listener(move |shell, _, w, cx| {
                    shell.jump(tab);
                    w.focus(&shell.editor(tab).focus_handle(cx), cx);
                    cx.notify();
                })),
        )
    }
}
