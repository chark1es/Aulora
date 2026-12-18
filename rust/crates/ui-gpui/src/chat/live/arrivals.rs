use super::*;

#[derive(Default)]
pub(in crate::chat) struct Unseen {
    pub(in crate::chat) first: Option<usize>,
    pub(super) count: usize,
}

#[derive(Default)]
pub(super) struct Batch {
    pending: usize,
    pub(super) spoken: String,
    timer: Option<Task<()>>,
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
    pub(super) fn pinned(&self) -> bool {
        self.list.logical_scroll_top().item_ix == self.rows.len()
            || self.list.is_scrolled_to_end() == Some(true)
    }

    // Reading clears the count only. 01g keeps the New line until the
    // conversation is left, so the reader can still find where the run began.
    fn read_latest(&mut self) {
        self.unseen.count = 0;
        self.list.scroll_to_end();
    }
}

impl Shell {
    pub(super) fn read_tail(&mut self, cx: &mut Context<Self>) {
        for view in self.views.timelines.values_mut() {
            if view.unseen.count > 0 && view.pinned() {
                view.read_latest();
                cx.notify();
            }
        }
    }

    pub(super) fn arrival(&mut self, row: aulora_sync::Row, cx: &mut Context<Self>) {
        let incoming = row.author != self.live.as_ref().unwrap().client.author;
        let before = self.messages.len();
        self.insert_live(row, cx);
        if !incoming || self.messages.len() == before {
            return;
        }
        for view in self.views.timelines.values_mut() {
            if !view.pinned() {
                // A new unread run starts once the previous one was read.
                if view.unseen.count == 0 {
                    view.unseen.first = Some(self.messages[before].id);
                }
                view.unseen.count += 1;
            }
        }
        let batch = &mut self.live.as_mut().unwrap().arrivals;
        batch.pending += 1;
        if batch.pending > 1 {
            return;
        }
        batch.spoken.clear();
        batch.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let _ = this.update(cx, |shell, cx| {
                if let Some(live) = &mut shell.live {
                    let count = std::mem::take(&mut live.arrivals.pending);
                    if count > 0 {
                        live.arrivals.spoken = count_text(count);
                        cx.notify();
                    }
                }
            });
        }));
    }

    pub(crate) fn arrival_status(&self) -> Option<Control> {
        let message = self.live.as_ref()?.arrivals.spoken.clone();
        Some(
            div()
                .id("live-arrivals")
                .role(Role::Status)
                .aria_label(message)
                .a11y_synthetic_children(|builder| {
                    builder.parent_node().set_live(accesskit::Live::Polite);
                })
                .absolute()
                .size(px(1.)),
        )
    }

    pub(in crate::chat) fn latest(&self, tab: Tab, cx: &Context<Self>) -> Option<Control> {
        let count = self.views.timelines[&tab].unseen.count;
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
                    shell.views.timelines.get_mut(&tab).unwrap().read_latest();
                    w.focus(&shell.editor(tab).focus_handle(cx), cx);
                    cx.notify();
                })),
        )
    }
}
