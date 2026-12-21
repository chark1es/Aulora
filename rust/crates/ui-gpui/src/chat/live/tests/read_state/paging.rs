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
