use super::*;
use std::collections::{BTreeMap, HashSet};

#[derive(Default)]
pub(in crate::chat) struct Reading {
    pub(in crate::chat) first: Option<usize>,
    pub(super) unread: BTreeMap<i64, usize>,
    through: i64,
}

impl Reading {
    pub(super) fn retain(&mut self, keep: &HashSet<i64>, messages: &[Message]) {
        self.unread.retain(|seq, _| keep.contains(seq));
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
                    b.top() < viewport.bottom() && b.bottom() > viewport.top()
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
                .and_then(|owner| root.leaf(owner))
                .is_some_and(|leaf| leaf.active() == tab)
    }

    pub(crate) fn live_frame(&mut self, w: &mut Window) -> Option<Div> {
        let marker = self.live.as_mut()?.frame(w);
        for view in self.views.timelines.values_mut() {
            view.tail_focused = view.rows.last().is_some_and(|r| r.focus.is_focused(w));
        }
        self.update_conversation();
        marker
    }

    pub(crate) fn update_conversation(&mut self) {
        if self.live.is_none() {
            return;
        }
        let showing = self
            .views
            .timelines
            .keys()
            .any(|&tab| self.showing_design(tab));
        let live = self.live.as_mut().unwrap();
        let key = (self.server, DESIGN);
        live.reads.entry(key).or_default();
        for (draft, read) in &mut live.reads {
            if *draft != key || !showing {
                read.first = None;
            }
        }
    }

    pub(in crate::chat) fn reading(&self) -> Option<&Reading> {
        self.live.as_ref()?.reads.get(&(self.server, DESIGN))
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
        if pinned.iter().any(|&tab| self.showing_design(tab)) {
            self.mark_read();
        }
    }

    fn mark_read(&mut self) {
        let live = self.live.as_mut().unwrap();
        let read = live.reads.entry((self.server, DESIGN)).or_default();
        read.through = live.head.unwrap_or_default();
        read.unread.clear();
        // Keep the divider until the last visible view leaves Design.
    }

    pub(super) fn reveal_tail(&mut self, tab: Tab) {
        if let Some(view) = self.views.timelines.get(&tab) {
            view.list.scroll_to_end();
            if self.showing_design(tab) {
                self.mark_read();
            }
        }
    }

    pub(super) fn read_tail(&mut self, cx: &mut Context<Self>) {
        if self.reading().is_some_and(|read| !read.unread.is_empty())
            && self
                .views
                .timelines
                .iter()
                .any(|(&tab, view)| self.showing_design(tab) && view.pinned())
        {
            self.mark_read();
            cx.notify();
        }
    }

    pub(super) fn incoming_row(
        &mut self,
        seq: i64,
        id: usize,
        pinned: &[Tab],
        cx: &mut Context<Self>,
    ) {
        let visible = self
            .views
            .timelines
            .keys()
            .any(|&tab| self.showing_design(tab));
        let seen = pinned.iter().any(|&tab| self.showing_design(tab));
        let live = self.live.as_mut().unwrap();
        let key = (self.server, DESIGN);
        live.reads.entry(key).or_default();
        for (draft, read) in &mut live.reads {
            if seq <= read.through || (*draft == key && seen) {
                continue;
            }
            if *draft == key && visible && read.unread.is_empty() {
                read.first = Some(id);
            }
            read.unread.insert(seq, id);
        }
        live.arrivals.announce(seq, cx);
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
                    shell.reveal_tail(tab);
                    w.focus(&shell.editor(tab).focus_handle(cx), cx);
                    cx.notify();
                })),
        )
    }
}
