//! Read-state rules from the 18 to 20 December design audits, one module per
//! topic, with the scripted-reader helpers they share.
use super::reading::{history, position};
use super::*;

mod announcements;
mod focus;
mod held;
mod jump;
mod mark;
mod own_posts;
mod paging;
mod returning;
mod semantics;
mod share;
mod speech;
mod stranded;
mod walk;
mod window_focus;

impl Rig {
    /// Scrolls the unfocused window until `visible` of the body of the row
    /// at `seq` shows above the viewport's bottom edge, then restores focus
    /// and paints. Returns the height of the row above its body.
    pub(super) fn show_body(&mut self, seq: i64, visible: Pixels) -> Pixels {
        self.focus_window(false);
        let index = self.read(|s| s.live.as_ref().unwrap().index_of(seq).unwrap());
        let row_top = |s: &Shell| s.views.timelines[&DESIGN].list.bounds_for_item(index);
        // Only rows that start inside the viewport paint, so scroll down
        // until this one does. Nothing is read without window focus.
        BODIES.with_borrow_mut(|b| b.remove(&seq));
        self.paint();
        for _ in 0..40 {
            if BODIES.with_borrow(|b| b.contains_key(&seq)) {
                break;
            }
            self.nudge(|list| list.viewport_bounds().size.height * 0.5);
        }
        let (body, mask) = BODIES.with_borrow(|b| b[&seq]);
        self.nudge(|_| body.top() - (mask.bottom() - visible));
        let (body, mask) = BODIES.with_borrow(|b| b[&seq]);
        assert_eq!(mask.bottom() - body.top(), visible);
        let header = body.top() - self.read(row_top).unwrap().top();
        self.focus_window(true);
        self.paint();
        header
    }

    /// Scrolls the unfocused window until `visible` of the bottom of the body
    /// of the row at `seq` shows below the viewport's top edge, then restores
    /// focus and paints.
    fn show_body_bottom(&mut self, seq: i64, visible: Pixels) {
        self.focus_window(false);
        self.paint();
        let (body, mask) = BODIES.with_borrow(|b| b[&seq]);
        self.nudge(|_| body.bottom() - (mask.top() + visible));
        let (body, mask) = BODIES.with_borrow(|b| b[&seq]);
        assert_eq!(body.bottom() - mask.top(), visible);
        self.focus_window(true);
        self.paint();
    }

    /// How far below the top of the view the row at `index` starts.
    pub(super) fn top_gap(&mut self, index: usize) -> Pixels {
        let (row, viewport) = self.read(|s| {
            let list = &s.views.timelines[&DESIGN].list;
            (list.bounds_for_item(index), list.viewport_bounds())
        });
        row.unwrap().top() - viewport.top()
    }

    /// Asserts that the row at `index` starts just below the top of the view,
    /// with the whole last line of the previous message and that row's
    /// bottom padding above it, and not a second line.
    pub(super) fn lands_with_context(&mut self, index: usize) {
        let gap = self.top_gap(index);
        let line = px(t::COPY_LINE);
        assert!(
            gap >= row_padding() + line && gap < row_padding() + line * 2.,
            "row {index} starts {gap:?} down"
        );
    }

    /// The focused node's ID and accessible name.
    pub(super) fn focused(&mut self) -> (String, String) {
        self.cx.update(|w, cx| w.draw(cx).clear(cx));
        let tree = crate::tests::tree(&mut self.cx);
        let node = &tree["nodes"][tree["gpui_focus"].as_str().unwrap()]["aria"];
        let text = |key: &str| node[key].as_str().unwrap_or_default().to_owned();
        (text("tooltip"), text("label"))
    }

    /// Presses a key as a keyboard user would, including its release.
    pub(super) fn press(&mut self, key: &str) {
        self.cx.simulate_keystrokes(key);
        let os = self.cx.read(|cx| cx.platform_info().os);
        self.cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse_with_os(key, os).unwrap(),
        });
        self.cx.run_until_parked();
    }

    pub(super) fn jump(&mut self) -> Option<usize> {
        let target = self.shell.update(&mut self.cx, |s, cx| {
            cx.notify();
            s.jump(DESIGN)
        });
        self.paint();
        target
    }

    /// Scrolls the content up by a distance in pixels and paints. Unlike
    /// `scroll_by`, this also works from GPUI's end-of-list anchor.
    fn nudge(&mut self, distance: impl FnOnce(&ListState) -> Pixels) {
        self.shell.update(&mut self.cx, |s, cx| {
            let list = &s.views.timelines[&DESIGN].list;
            let offset = list.scroll_px_offset_for_scrollbar().y;
            list.set_offset_from_scrollbar(point(px(0.), offset - distance(list)));
            cx.notify();
        });
        self.paint();
    }

    pub(super) fn unread(&mut self) -> Vec<i64> {
        self.read(|s| s.reading().unwrap().unread.keys().copied().collect())
    }

    fn arrivals(&mut self, seqs: std::ops::RangeInclusive<i64>) {
        for seq in seqs {
            self.push(Update::Insert(row(seq, "theo", "Arrived while away")));
        }
    }

    pub(super) fn latest_label(&mut self) -> Option<String> {
        self.cx.update(|w, cx| w.draw(cx).clear(cx));
        let tree = crate::tests::tree(&mut self.cx);
        tree["nodes"]
            .as_object()
            .unwrap()
            .values()
            .find(|n| n["aria"]["tooltip"] == "latest")
            .map(|n| n["aria"]["label"].as_str().unwrap().to_owned())
    }

    fn label(&mut self, id: &str) -> String {
        self.cx.update(|w, cx| w.draw(cx).clear(cx));
        let tree = crate::tests::tree(&mut self.cx);
        tree["nodes"]
            .as_object()
            .unwrap()
            .values()
            .find(|n| n["aria"]["tooltip"] == id)
            .map(|n| n["aria"]["label"].as_str().unwrap().to_owned())
            .unwrap_or_else(|| panic!("no node {id}"))
    }

    fn top(&mut self) -> ListOffset {
        self.read(|s| s.views.timelines[&DESIGN].list.logical_scroll_top())
    }

    fn go(&mut self, route: Tab) {
        self.shell
            .update_in(&mut self.cx, |s, w, cx| s.navigate(route, w, cx));
        self.paint();
    }

    pub(super) fn scroll_to_end(&mut self) {
        self.shell.update(&mut self.cx, |s, cx| {
            s.views.timelines[&DESIGN].list.scroll_to_end();
            cx.notify();
        });
        self.paint();
        self.paint();
    }

    fn spoken_after_batch(&mut self) -> String {
        self.cx.run_until_parked();
        self.cx.executor().advance_clock(Duration::from_secs(1));
        self.cx.run_until_parked();
        self.read(|s| s.live.as_ref().unwrap().arrivals.spoken.clone())
    }

    pub(super) fn new_line(&mut self) -> Option<serde_json::Value> {
        self.cx.update(|w, cx| w.draw(cx).clear(cx));
        let tree = crate::tests::tree(&mut self.cx);
        let mut lines = tree["nodes"]
            .as_object()
            .unwrap()
            .values()
            .filter(|n| {
                n["aria"]["tooltip"]
                    .as_str()
                    .is_some_and(|id| id.ends_with(".new"))
            })
            .map(|n| n["aria"].clone());
        let line = lines.next();
        assert!(lines.next().is_none(), "one New line at most");
        line
    }
}
