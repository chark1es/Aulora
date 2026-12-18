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

fn count_text(count: usize) -> String {
    let noun = if count == 1 { "message" } else { "messages" };
    format!("{count} new {noun}")
}

impl Timeline {
    pub(super) fn pinned(&self) -> bool {
        self.list.logical_scroll_top().item_ix == self.rows.len()
            || self.list.is_scrolled_to_end() == Some(true)
    }

    fn read_latest(&mut self) {
        self.unseen = Unseen::default();
        self.list.scroll_to_end();
    }
}

impl Shell {
    pub(super) fn read_tail(&mut self, cx: &mut Context<Self>) {
        for view in self.views.timelines.values_mut() {
            if view.unseen.first.is_some() && view.pinned() {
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
                view.unseen.first.get_or_insert(self.messages[before].id);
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
                .text_color(c(t::ACCENT_TEXT))
                .hover(|x| x.bg(c(t::SURFACE_3)).text_color(c(t::TEXT)))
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
