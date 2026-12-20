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
    /// Read through this sequence by the signed-in author posting: the head
    /// at a local save, or a post from another device. Arrivals at or below
    /// it are never unread.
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

    pub(super) fn has_unread_state(&self) -> bool {
        !self.unread.is_empty() || !self.following.is_empty() || self.first.is_some()
    }

    /// Esc: the reader declares the conversation read. Watched arrivals stop
    /// waiting for paint and the New line goes until the next run.
    pub(super) fn mark_read(&mut self) {
        self.unread.clear();
        self.following.clear();
        self.needs_paint.clear();
        self.hold = None;
        self.first = None;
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

    /// Esc read every pending arrival, so the status region says that
    /// instead of their count.
    pub(super) fn marked_read(&mut self) {
        self.cancel();
        self.spoken = jump::MARKED_READ.into();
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

    pub(crate) fn live_frame(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let marker = self.live.as_mut()?.frame(w);
        for view in self.views.timelines.values_mut() {
            view.settle_landing();
            view.tail_focused = view.rows.last().is_some_and(|r| r.focus.is_focused(w));
        }
        self.update_conversation(w);
        self.keep_focus_off_a_missing_control(w, cx);
        // Each view is laid out this frame, so its landing settles in the next.
        let waiting = self.views.timelines.values().map(Timeline::lay_out_landing);
        if waiting.fold(false, |any, one| any | one) {
            w.request_animation_frame();
        }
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
    /// About one line of the previous message stays above it.
    fn land_on(&mut self, id: usize) {
        let Some(index) = self.messages.iter().position(|m| m.id == id) else {
            return;
        };
        for (&tab, view) in &self.views.timelines {
            // At the end anchor rows that arrived while away have no height
            // yet, so land anyway. The layout keeps the end if all fits.
            if self.showing_design(tab) && (view.at_end() || view.above(index)) {
                view.land(index);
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

    pub(super) fn showing_any(&self) -> bool {
        self.views
            .timelines
            .keys()
            .any(|&tab| self.showing_design(tab))
    }

    pub(in crate::chat) fn reading(&self) -> Option<&Reading> {
        self.live.as_ref()?.reads.get(&(self.server, DESIGN))
    }

    pub(super) fn reading_mut(&mut self) -> &mut Reading {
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

    /// The sidebar marks the conversation unread only while no open,
    /// non-collapsed view displays it, as Slack, Teams and Discord do.
    pub(crate) fn live_unread(&self) -> bool {
        self.reading().is_some_and(|r| !r.unread.is_empty()) && !self.showing_any()
    }

    /// Following normally keeps the end in view. While the window is
    /// unfocused it stops before the first unseen arrival would scroll above
    /// the viewport, and an arrival above pending or failed messages is
    /// revealed the same way, so no unseen message leaves the top unread.
    /// The hold skips a view the reader has scrolled past its row, so the
    /// next arrival never undoes the reader's own scroll.
    pub(super) fn follow(&mut self, pinned: &[Tab]) {
        let target = self.follow_target();
        for tab in pinned {
            let view = &self.views.timelines[tab];
            match target.filter(|&(index, hold)| !hold || !view.above(index)) {
                Some((index, _)) => view.land(index),
                None => view.list.scroll_to_end(),
            }
        }
    }

    /// The row following should keep in view, and whether it is the hold.
    fn follow_target(&self) -> Option<(usize, bool)> {
        let live = self.live.as_ref()?;
        let read = self.reading()?;
        let behind = live.entries.last().is_some_and(|e| e.seq == 0);
        let (seq, hold) = match read.hold {
            Some(seq) => (seq, true),
            None if behind => (*read.following.keys().next()?, false),
            None => return None,
        };
        Some((live.index_of(seq)?, hold))
    }

    pub(super) fn reveal_tail(&mut self, tab: Tab) {
        if let Some(view) = self.views.timelines.get(&tab) {
            view.list.scroll_to_end();
        }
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

    /// The signed-in author posted at `seq`: a post from another device, as
    /// an event or a snapshot row. A local save passes the head it had then.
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
        // A later Esc must change the status region to be spoken again.
        if live.arrivals.spoken == jump::MARKED_READ {
            live.arrivals.spoken.clear();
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
}
