//! Arrivals and the displayed conversation: following, returning, window
//! focus and what each reads.
use super::reading::Reading;
use super::*;

impl Timeline {
    fn pinned(&self) -> bool {
        let viewport = self.list.viewport_bounds();
        let last = self.rows.len().checked_sub(1);
        let tail = last.and_then(|last| self.list.bounds_for_item(last));
        // With unmeasured history, require the final row's bottom edge, so
        // a row taller than the viewport can still pin but a sliver of its
        // top cannot. Focus on that row pins only while its bottom edge is
        // visible, or before it has a layout: a keyboard jump onto the top
        // of a tall final row is not at the end.
        let bottom =
            tail.is_some_and(|b| b.bottom() > viewport.top() && b.bottom() <= viewport.bottom());
        (self.tail_focused && tail.is_none())
            || bottom
            || self.list.logical_scroll_top().item_ix == self.rows.len()
            || self.list.is_scrolled_to_end() == Some(true)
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
        self.release_holds();
        self.keep_focus_on_the_conversation(w, cx);
        self.live.as_mut()?.arrivals.frame(w, cx);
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
        self.live.as_mut().unwrap().collapsed = collapsed;
        self.set_active(w);
        let showing = self.showing_any();
        let live = self.live.as_mut().unwrap();
        let key = (self.server, DESIGN);
        if !showing {
            live.arrivals.cancel();
            live.alt_press = None;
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
            if !read.showing && visible {
                // Leaving and returning ends a manual mark.
                read.marked = None;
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
        if self.live.is_none() {
            return;
        }
        self.set_active(w);
        // Repaint so rows on screen when focus returns count as read.
        cx.notify();
    }

    /// The conversation can be read only in a focused window that the
    /// palette does not cover.
    pub(crate) fn set_active(&mut self, w: &Window) {
        let covered = self.covered();
        let Some(live) = self.live.as_mut() else {
            return;
        };
        let active = live.focused(w) && !covered;
        if active == std::mem::replace(&mut live.active, active) {
            return;
        }
        if !active {
            // Nothing is announced for a conversation that is out of view.
            live.arrivals.cancel();
            live.alt_press = None;
            live.drawn_active = false;
        }
    }

    /// The first frame of a readable conversation shows the first unseen
    /// arrival, where following held it, so following may move on after it.
    /// Until then an arrival polled with the change leaves it in view.
    fn release_holds(&mut self) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        if live.active && !std::mem::replace(&mut live.drawn_active, true) {
            for read in live.reads.values_mut() {
                read.hold = None;
            }
        }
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
    /// A later arrival skips the hold in a view the reader has scrolled
    /// past its row, so it never undoes the reader's own scroll. The arrival
    /// that sets the hold is always held: it was just inserted, perhaps above
    /// pending messages, so it is above the view only because it is new.
    pub(super) fn follow(&mut self, pinned: &[Tab]) {
        let target = self.follow_target();
        for tab in pinned {
            let view = &self.views.timelines[tab];
            match target.filter(|&(index, hold, new)| !hold || new || !view.above(index)) {
                Some((index, ..)) => view.land(index),
                None => view.list.scroll_to_end(),
            }
        }
        if self.live.is_some() {
            self.reading_mut().hold_new = false;
        }
    }

    /// The row following should keep in view, whether it is the hold, and
    /// whether that hold is new.
    fn follow_target(&self) -> Option<(usize, bool, bool)> {
        let live = self.live.as_ref()?;
        let read = self.reading()?;
        let behind = live.entries.last().is_some_and(|e| e.seq == 0);
        let (seq, hold) = match read.hold {
            Some(seq) => (seq, true),
            None if behind => (*read.following.keys().next()?, false),
            None => return None,
        };
        Some((live.index_of(seq)?, hold, hold && read.hold_new))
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

    /// A send or retry was submitted and is waiting for its local save.
    pub(super) fn submitted(&mut self) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        for read in live.reads.values_mut() {
            read.submitted();
        }
    }

    /// A send from this device reads up to the head it had.
    pub(super) fn sent(&mut self, head: i64, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        for read in live.reads.values_mut() {
            read.sent(head);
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
        // A later confirmation must change the status region to be spoken
        // again, but only once a frame has drawn this one.
        if live.arrivals.confirming() && live.arrivals.drawn {
            live.arrivals.say(String::new());
        }
        if showing && active {
            live.arrivals.announce(seq, cx);
        }
    }
}
