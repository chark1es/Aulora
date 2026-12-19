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
}

impl Reading {
    pub(super) fn watch(&self, seq: i64) -> Option<Rc<RefCell<HashSet<i64>>>> {
        self.needs_paint
            .contains(&seq)
            .then(|| self.painted.clone())
    }

    fn arrive(&mut self, seq: i64, id: usize, following: bool, behind: bool) {
        if following || behind {
            self.needs_paint.insert(seq);
        }
        if following {
            // Wait one frame before showing a count. Most followed arrivals
            // paint immediately, but a backlog can push them above the mask.
            self.following.insert(seq, id);
            self.rendered = false;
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
    fn consume(&mut self, pinned: bool, active: bool) -> bool {
        let before = (self.unread.len(), self.first);
        let painted = std::mem::take(&mut *self.painted.borrow_mut());
        if active {
            for seq in painted {
                self.needs_paint.remove(&seq);
                self.following.remove(&seq);
                self.unread.remove(&seq);
            }
            if pinned {
                self.unread.retain(|seq, _| self.needs_paint.contains(seq));
            }
        }
        if self.rendered || !self.showing || !active {
            for (seq, id) in std::mem::take(&mut self.following) {
                self.unseen(seq, id);
            }
        }
        before != (self.unread.len(), self.first)
    }

    /// Posting implies the reader has caught up on everything before it.
    fn caught_up(&mut self, before: i64) {
        self.unread.retain(|&seq, _| seq >= before);
        self.following.retain(|&seq, _| seq >= before);
        self.needs_paint.retain(|&seq| seq >= before);
        self.first = self.unread.values().next().copied();
    }

    pub(super) fn retain(&mut self, keep: &HashSet<i64>, messages: &[Message]) {
        self.unread.retain(|seq, _| keep.contains(seq));
        self.needs_paint.retain(|seq| keep.contains(seq));
        self.following.retain(|seq, _| keep.contains(seq));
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
}

impl Batch {
    pub(super) fn retain(&mut self, keep: &HashSet<i64>) {
        self.pending.retain(|seq| keep.contains(seq));
        if self.pending.is_empty() {
            self.timer = None;
        }
    }

    // The wording names only a count, so it is true only for the
    // conversation in view (WCAG 4.1.3).
    fn cancel(&mut self) {
        self.pending.clear();
        self.timer = None;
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
    fn showing_design(&self, tab: Tab) -> bool {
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
        live.active = w.is_window_active();
        let showing = self.showing_any();
        let live = self.live.as_mut().unwrap();
        let key = (self.server, DESIGN);
        if !showing {
            live.arrivals.cancel();
        }
        live.reads.entry(key).or_default();
        let active = live.active;
        for (draft, read) in &mut live.reads {
            let visible = *draft == key && showing;
            if read.showing && !visible {
                read.first = None;
                read.showing = false;
                read.consume(false, active);
            }
            if !read.showing && visible && read.first.is_none() {
                // Returning with unread messages draws the line above the oldest.
                read.first = read.unread.values().next().copied();
            }
            read.showing = visible;
        }
    }

    /// Called when the OS activates or deactivates the window.
    pub(crate) fn live_activation(&mut self, w: &Window, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        live.active = w.is_window_active();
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

    pub(super) fn follow(&mut self, pinned: &[Tab]) {
        for tab in pinned {
            self.views.timelines[tab].list.scroll_to_end();
        }
    }

    pub(super) fn reveal_tail(&mut self, tab: Tab) {
        if let Some(view) = self.views.timelines.get(&tab) {
            view.list.scroll_to_end();
        }
    }

    pub(super) fn jump(&mut self, tab: Tab) {
        let read = self.reading().unwrap();
        if let Some(seq) = read
            .unread
            .keys()
            .find(|seq| read.needs_paint.contains(seq))
        {
            let live = self.live.as_ref().unwrap();
            let index = live.entries.iter().position(|e| e.seq == *seq).unwrap();
            self.views.timelines[&tab].list.scroll_to(ListOffset {
                item_ix: index,
                offset_in_item: px(0.),
            });
        } else {
            self.reveal_tail(tab);
            self.reading_mut().unread.clear();
        }
    }

    pub(super) fn read_tail(&mut self, cx: &mut Context<Self>) {
        if self
            .reading()
            .is_none_or(|r| r.unread.is_empty() && r.following.is_empty())
        {
            return;
        }
        let pinned = self
            .views
            .timelines
            .iter()
            .any(|(&tab, view)| self.showing_design(tab) && view.pinned());
        let active = self.live.as_ref().unwrap().active;
        if self.reading_mut().consume(pinned, active) {
            cx.notify();
        }
    }

    /// The signed-in author posted at `seq`, here or on another device
    /// (`i64::MAX` for a local send). Earlier messages count as read in
    /// every view of the stream, and the New line moves to any later run.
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
        let behind = live.entries.last().is_some_and(|e| e.seq != seq);
        let key = (self.server, DESIGN);
        live.reads.entry(key).or_default();
        for (draft, read) in &mut live.reads {
            read.arrive(seq, id, *draft == key && following, behind);
        }
        if showing {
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
        self.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let _ = this.update(cx, |shell, cx| {
                if let Some(live) = &mut shell.live {
                    let count = live.arrivals.pending.len();
                    live.arrivals.pending.clear();
                    live.arrivals.timer = None;
                    if count > 0 {
                        live.arrivals.spoken = count_text(count);
                        cx.notify();
                    }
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
        let count = self.reading()?.unread.len();
        if count == 0 {
            return None;
        }
        let text = count_text(count);
        Some(
            control("latest", format!("{text}. Jump to latest"))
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
