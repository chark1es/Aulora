//! Page Up and Page Down on a focused message move by about a viewport,
//! using measured row heights, and keep the focused row in view.
use super::*;
use core::prelude::v1::test;

impl Rig {
    /// The focused row, which must intersect the viewport.
    fn focused_in_view(&mut self) -> usize {
        if self.read(|s| s.views.timelines[&DESIGN].at_end()) {
            // GPUI gives no row bounds at its end anchor. Anchor the same
            // position to a row.
            self.shell.update(&mut self.cx, |s, cx| {
                let list = &s.views.timelines[&DESIGN].list;
                let end = -list.scroll_px_offset_for_scrollbar().y;
                list.scroll_to(ListOffset::default());
                list.scroll_by(end);
                cx.notify();
            });
            self.paint();
        }
        let shell = self.shell.clone();
        self.cx.update(|w, cx| {
            let view = &shell.read(cx).views.timelines[&DESIGN];
            let index = view
                .rows
                .iter()
                .position(|r| r.focus.is_focused(w))
                .unwrap();
            let bounds = view.list.bounds_for_item(index).unwrap();
            let viewport = view.list.viewport_bounds();
            assert!(
                bounds.top() < viewport.bottom() && bounds.bottom() > viewport.top(),
                "row {index} at {bounds:?} is outside {viewport:?}"
            );
            index
        })
    }

    fn page(&mut self, key: &str) -> usize {
        self.press(key);
        self.paint();
        self.focused_in_view()
    }

    fn viewport_height(&mut self) -> Pixels {
        self.read(|s| {
            s.views.timelines[&DESIGN]
                .list
                .viewport_bounds()
                .size
                .height
        })
    }

    fn row_height(&mut self, index: usize) -> Pixels {
        self.read(|s| {
            s.views.timelines[&DESIGN]
                .list
                .bounds_for_item(index)
                .unwrap()
                .size
                .height
        })
    }
}

/// A report taller than three viewports after 24 short messages, with the
/// message before it focused at the top of the view.
fn tall_report() -> Rig {
    let mut rig = Rig::new();
    let mut rows = history();
    rows.push(row(25, "theo", &"A long field report. ".repeat(600)));
    rows.extend((26..=30).map(|n| row(n, "mira", "After the report")));
    rig.push(Update::Reset(rows));
    rig.paint();
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        let view = &s.views.timelines[&DESIGN];
        view.list.scroll_to(ListOffset {
            item_ix: 23,
            offset_in_item: px(0.),
        });
        w.focus(&view.rows[23].focus, cx);
    });
    rig.paint();
    rig.paint();
    let (height, tall) = (rig.viewport_height(), rig.row_height(24));
    assert!(tall > height * 3., "{tall:?} {height:?}");
    rig
}

#[test]
fn page_keys_move_through_a_message_taller_than_the_view() {
    let mut rig = tall_report();
    let height = rig.viewport_height();
    // Down: the report fills the view, so focus stays on it until the next
    // message starts in view. Each step moves one viewport.
    let mut seen = vec![];
    for _ in 0..8 {
        let before = rig.top();
        let index = rig.page("pagedown");
        seen.push(index);
        let after = rig.top();
        if after.item_ix == 24 && before.item_ix == 24 {
            assert_eq!(after.offset_in_item - before.offset_in_item, height);
        }
        if index == 25 {
            break;
        }
    }
    assert_eq!(seen.first(), Some(&24), "{seen:?}");
    assert_eq!(seen.last(), Some(&25), "{seen:?}");
    assert!(seen.windows(2).all(|w| w[0] <= w[1]), "{seen:?}");
    // Up: the same rows in reverse, ending on the message before it.
    let mut seen = vec![];
    for _ in 0..8 {
        let index = rig.page("pageup");
        seen.push(index);
        if index == 23 {
            break;
        }
    }
    assert!(seen.contains(&24) && seen.last() == Some(&23), "{seen:?}");
}

#[test]
fn page_up_from_the_end_moves_most_of_a_viewport() {
    let mut rig = Rig::new();
    let rows: Vec<_> = (1..=100)
        .map(|n| row(n, "theo", "The same short line"))
        .collect();
    rig.push(Update::Reset(rows));
    rig.paint();
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        w.focus(&s.views.timelines[&DESIGN].rows[99].focus, cx)
    });
    rig.paint();
    let height = rig.viewport_height();
    // GPUI gives no row bounds at its end anchor, so measure after a press.
    rig.page("pageup");
    let first = rig.top().item_ix;
    let row_height = rig.row_height(first);
    let pixels = |top: ListOffset| row_height * top.item_ix as f32 + top.offset_in_item;
    // The end of the content is where the first press started.
    let mut position = row_height * 100. - height;
    let mut now = pixels(rig.top());
    let mut presses = 1;
    loop {
        let moved = position - now;
        assert!(
            moved >= height * 0.8 || now == px(0.),
            "press {presses} moved {moved:?} of {height:?}"
        );
        if now == px(0.) {
            break;
        }
        position = now;
        rig.page("pageup");
        let top = rig.top();
        assert_eq!(rig.row_height(top.item_ix), row_height);
        now = pixels(top);
        presses += 1;
        assert!(presses < 20);
    }
    // And back down to the end, where the last step may be shorter.
    let end = row_height * 100. - height;
    let mut previous = px(0.);
    while previous < end {
        rig.page("pagedown");
        let now = pixels(rig.top());
        assert!(
            now - previous >= height * 0.8 || now == end,
            "{now:?} {previous:?}"
        );
        previous = now;
        presses += 1;
        assert!(presses < 40);
    }
}

impl Rig {
    /// The design view's focused row, if any, without drawing.
    fn focused_row(&mut self) -> Option<usize> {
        let shell = self.shell.clone();
        self.cx.update(|w, cx| {
            let view = &shell.read(cx).views.timelines[&DESIGN];
            view.rows.iter().position(|r| r.focus.is_focused(w))
        })
    }

    fn focus_row(&mut self, index: usize) {
        self.shell.update_in(&mut self.cx, |s, w, cx| {
            w.focus(&s.views.timelines[&DESIGN].rows[index].focus, cx)
        });
        self.paint();
    }

    /// Draws one frame and returns how many frames it requested.
    fn frame(&mut self) -> usize {
        self.cx.update(|w, cx| w.draw(cx).clear(cx));
        self.cx.update(|w, cx| w.simulate_next_frame(cx))
    }

    fn paging(&mut self) -> bool {
        self.read(|s| s.views.timelines[&DESIGN].paging.get().is_some())
    }

    fn at_end(&mut self) -> bool {
        self.read(|s| s.views.timelines[&DESIGN].at_end())
    }
}

/// Short rows of mixed heights after the shared history, ending in a run
/// of one-line messages, with the newest focused at the end of the view.
fn mixed_history(newest: i64) -> Rig {
    let mut rig = Rig::new();
    let mut rows = history();
    rows.extend((25..=newest).map(|n| {
        let body = match n % 4 {
            0 => "A longer update that wraps onto more lines. ".repeat(6),
            1 => "Short".to_owned(),
            _ => "The same short line".to_owned(),
        };
        row(n, "theo", &body)
    }));
    rig.push(Update::Reset(rows));
    rig.paint();
    let last = newest as usize - 1;
    rig.focus_row(last);
    assert!(rig.at_end());
    rig
}

#[test]
fn page_down_at_the_end_stays_at_the_end_on_the_last_row() {
    let mut rig = mixed_history(100);
    for press in 0..4 {
        rig.press("pagedown");
        rig.paint();
        rig.paint();
        assert!(rig.at_end(), "press {press} left {:?}", rig.top());
        assert_eq!(rig.focused_row(), Some(99), "press {press}");
    }
    // A step that reaches the end from just above it keeps focus moving on.
    rig.shell.update(&mut rig.cx, |s, cx| {
        let list = &s.views.timelines[&DESIGN].list;
        let end = -list.scroll_px_offset_for_scrollbar().y;
        list.scroll_to(ListOffset::default());
        list.scroll_by(end - list.viewport_bounds().size.height * 0.25);
        cx.notify();
    });
    rig.paint();
    assert!(!rig.at_end());
    rig.focus_row(99);
    rig.press("pagedown");
    rig.paint();
    assert!(rig.at_end(), "{:?}", rig.top());
    assert_eq!(rig.focused_row(), Some(99));
    // Measuring a row, as every step does, leaves the end anchor in place.
    let anchors = rig.read(|s| {
        let view = &s.views.timelines[&DESIGN];
        let before = view.list.logical_scroll_top();
        (95..100).for_each(|i| _ = view.measured_height(i));
        (before, view.list.logical_scroll_top())
    });
    assert_eq!(anchors.0, anchors.1);
}

#[test]
fn page_up_moves_focus_once_when_the_page_lands() {
    let mut rig = mixed_history(100);
    let mut estimated = 0;
    for press in 0..12 {
        let before = rig.focused_row().unwrap();
        if before == 0 {
            break;
        }
        rig.press("pageup");
        estimated += usize::from(rig.paging());
        let mut seen = vec![before];
        // The press itself may move focus, before any frame lands it.
        let pressed = rig.focused_row().unwrap();
        if pressed != before {
            seen.push(pressed);
        }
        for _ in 0..8 {
            rig.frame();
            let now = rig.focused_row().unwrap();
            if seen.last() != Some(&now) {
                seen.push(now);
            }
            if !rig.paging() && seen.len() > 1 {
                break;
            }
        }
        assert!(!rig.paging(), "press {press} still waiting");
        assert_eq!(seen.len(), 2, "press {press} moved focus {seen:?}");
        assert!(seen[1] < before, "press {press} {seen:?}");
        assert_eq!(rig.focused_in_view(), seen[1], "press {press}");
    }
    assert!(estimated > 0, "no Page Up used an estimate");
}

/// A report taller than three viewports between runs of short messages,
/// with the newest focused at the end of the view. Paging up from the end
/// reaches the report before GPUI has measured it.
fn report_above_the_end() -> Rig {
    let mut rig = Rig::new();
    let mut rows = history();
    rows.extend((25..=60).map(|n| row(n, "mira", "Before the report")));
    rows.push(row(61, "theo", &"A long field report. ".repeat(600)));
    rows.extend((62..=120).map(|n| row(n, "mira", "After the report")));
    rig.push(Update::Reset(rows));
    rig.paint();
    rig.focus_row(119);
    assert!(rig.at_end());
    rig
}

impl Rig {
    /// Presses Page Up and draws until it lands.
    fn page_up_landed(&mut self) {
        self.press("pageup");
        for _ in 0..8 {
            if !self.paging() {
                return;
            }
            self.frame();
        }
        panic!("Page Up never landed");
    }

    fn active_tab(&mut self) -> Tab {
        self.read(|s| s.workspace.current().active())
    }
}

#[test]
fn a_page_up_behind_another_tab_waits_without_frames() {
    let mut rig = report_above_the_end();
    // Five pages reach the rows below the report. The sixth estimate shows
    // the report, which fills the view, so its first layout leaves the rows
    // below it unmeasured and the Page Up needs another estimate.
    (0..5).for_each(|_| rig.page_up_landed());
    let (tab, focused, before) = (rig.active_tab(), rig.focused_row(), rig.top());
    rig.press("pageup");
    assert!(rig.paging(), "the sixth Page Up estimates");
    // The tab switch's frame makes the next estimate, which is never drawn.
    rig.press("ctrl-tab");
    assert_ne!(rig.active_tab(), tab);
    assert!(rig.paging(), "the estimate needs another layout");
    let shown = rig.top();
    // Frames requested while the tab was still drawn.
    rig.cx.update(|w, cx| w.simulate_next_frame(cx));
    for frame in 0..6 {
        assert_eq!(rig.frame(), 0, "hidden frame {frame} requested another");
        assert!(rig.paging(), "hidden frame {frame} dropped the Page Up");
        assert_eq!(rig.top(), shown, "hidden frame {frame} moved the view");
    }
    // Back on the tab, the page lands once drawn, and the frames stop.
    rig.press("ctrl-shift-tab");
    assert_eq!(rig.active_tab(), tab);
    let mut frames = 0;
    while rig.paging() {
        rig.frame();
        frames += 1;
        assert!(frames < 8, "the Page Up never landed");
    }
    (0..4).for_each(|_| _ = rig.frame());
    assert_eq!(rig.frame(), 0, "frames continued after landing");
    let top = rig.top();
    assert!(top.item_ix < before.item_ix, "{top:?} from {before:?}");
    if let Some(row) = rig.focused_row() {
        assert!(Some(row) <= focused, "{row} {focused:?}");
        assert_eq!(rig.focused_in_view(), row);
    }
}
