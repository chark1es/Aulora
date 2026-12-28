//! How much of a message body must paint to count as read, and pinning
//! with a final row taller than the viewport.
use super::*;
use core::prelude::v1::test;

#[test]
fn final_row_taller_than_the_viewport_pins_at_its_bottom_edge() {
    let mut rig = Rig::new();
    let mut rows = history();
    let long = "Long paste with every trail note in one message. ".repeat(70);
    rows[23].body = long.trim_end().into();
    rig.cx.simulate_resize(size(px(1440.), px(480.)));
    rig.push(Update::Reset(rows));
    rig.scroll(DESIGN, 23);
    rig.paint();
    let offset = rig.read(|s| {
        let list = &s.views.timelines[&DESIGN].list;
        let (row, viewport) = (list.bounds_for_item(23).unwrap(), list.viewport_bounds());
        assert!(row.size.height > viewport.size.height);
        row.size.height - viewport.size.height
    });
    rig.shell.update(&mut rig.cx, |s, cx| {
        s.views.timelines[&DESIGN].list.scroll_to(ListOffset {
            item_ix: 23,
            offset_in_item: offset,
        });
        cx.notify();
    });
    rig.paint();
    rig.read(|s| {
        let list = &s.views.timelines[&DESIGN].list;
        let (row, viewport) = (list.bounds_for_item(23).unwrap(), list.viewport_bounds());
        assert_eq!(list.is_scrolled_to_end(), None);
        assert!(row.top() < viewport.top());
        assert_eq!(row.bottom(), viewport.bottom());
    });
    rig.push(Update::Insert(row(25, "theo", "Follow the tall row")));
    rig.paint();
    assert_eq!(rig.read(position), (25, px(0.), None, 0));
}

#[test]
fn keyboard_jump_onto_a_tall_final_row_is_not_pinned() {
    let mut rig = Rig::new();
    assert_eq!(
        rig.cx.update(|w, _| w.viewport_size()),
        size(px(1440.), px(900.))
    );
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 3);
    let long = "Long paste with every trail note in one message. ".repeat(TALL);
    rig.push(Update::Insert(row(25, "theo", long.trim_end())));
    rig.paint();
    rig.press("shift-tab");
    rig.press("enter");
    rig.paint();
    assert_eq!(rig.focused().0, "row.2024");
    let (height, viewport) = rig.read(|s| {
        let list = &s.views.timelines[&DESIGN].list;
        (
            list.bounds_for_item(24).unwrap().size.height,
            list.viewport_bounds().size.height,
        )
    });
    assert!(height > viewport * 2., "{height:?} in {viewport:?}");
    // Focus is on the final row, but most of it is below the view, so the
    // next arrival leaves the reader where they are.
    let top = rig.top();
    rig.push(Update::Insert(row(26, "theo", "After the long paste")));
    rig.paint();
    assert_eq!(rig.top(), top);
    assert_eq!(rig.focused().0, "row.2024");
    assert!(rig.unread().contains(&26));
}

/// Keep more than half the message below the initial viewport.
const TALL: usize = 80;

#[test]
fn tall_row_with_only_its_first_line_visible_is_not_read() {
    let mut rig = Rig::new();
    rig.cx.simulate_resize(size(px(1440.), px(480.)));
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 14);
    let long = "Long paste with every trail note in one message. ".repeat(70);
    rig.push(Update::Insert(row(25, "theo", long.trim_end())));
    assert_eq!(rig.read(position).3, 1);
    rig.show_body(25, px(t::COPY_LINE));
    assert_eq!(rig.read(position).3, 1);
    // Half the viewport of the body is enough.
    let half = rig.read(|s| {
        s.views.timelines[&DESIGN]
            .list
            .viewport_bounds()
            .size
            .height
    }) * 0.5;
    rig.show_body(25, half - px(1.));
    assert_eq!(rig.read(position).3, 1);
    rig.show_body(25, half);
    assert_eq!(rig.read(position).3, 0);
}

#[test]
fn share_rule_is_the_same_at_both_edges() {
    let mask = Bounds::new(point(px(0.), px(100.)), size(px(600.), px(400.)));
    let body =
        |top: f32, height: f32| Bounds::new(point(px(0.), px(top)), size(px(600.), px(height)));
    // 2 px of a 22 px body at the top edge, and 1 px at the bottom edge.
    assert!(!seen(body(80., 22.), mask));
    assert!(!seen(body(499., 22.), mask));
    // The whole body, at either edge.
    assert!(seen(body(100., 22.), mask));
    assert!(seen(body(478., 22.), mask));
    // A tall body is read once it fills half the viewport, at either edge.
    assert!(!seen(body(-701., 1000.), mask));
    assert!(seen(body(-700., 1000.), mask));
    assert!(seen(body(300., 1000.), mask));
    assert!(!seen(body(301., 1000.), mask));
}

#[test]
fn sliver_of_a_body_bottom_at_the_top_edge_is_not_read() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 3);
    rig.arrivals(25..=44);
    rig.focus_window(false);
    rig.jump();
    // Row 25 is on screen in the unfocused window, so nothing is read yet.
    assert!(rig.unread().contains(&25));
    rig.show_body_bottom(25, px(2.));
    assert!(rig.unread().contains(&25));
    // The same rule reads the whole body at that edge.
    let height = BODIES.with_borrow(|b| b[&25].0.size.height);
    rig.show_body_bottom(25, height);
    assert!(!rig.unread().contains(&25));
}

#[test]
fn one_pixel_of_a_body_top_at_the_bottom_edge_is_not_read() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 3);
    rig.arrivals(25..=25);
    rig.show_body(25, px(1.));
    assert_eq!(rig.unread(), [25]);
    let height = BODIES.with_borrow(|b| b[&25].0.size.height);
    rig.show_body(25, height);
    assert!(rig.unread().is_empty());
}
