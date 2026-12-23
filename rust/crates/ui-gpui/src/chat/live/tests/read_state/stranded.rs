//! A message menu whose "More actions" button is no longer on screen, and
//! the menus and composer around it.
use super::mark::at_end;
use super::*;
use core::prelude::v1::test;

/// The menu open on the message at `seq`, from its button.
fn open_on(rig: &mut Rig, seq: i64) {
    let index = rig.index(seq);
    rig.open_menu_at(DESIGN, index);
    assert!(rig.menu_open());
}

fn assert_closed_to_composer(rig: &mut Rig, how: &str) {
    rig.paint();
    rig.paint();
    assert!(!rig.menu_open(), "{how}");
    assert_eq!(rig.focused().0, "composer", "{how}");
    assert!(rig.unread().is_empty(), "{how}");
}

#[test]
fn scrolling_the_button_out_of_view_closes_the_message_menu() {
    let mut rig = at_end();
    open_on(&mut rig, 20);
    let position = rig.text_of(20);
    for _ in 0..8 {
        rig.cx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(200.))),
            ..Default::default()
        });
        rig.paint();
    }
    assert_closed_to_composer(&mut rig, "wheel");
}

#[test]
fn resizing_the_button_out_of_view_closes_the_message_menu() {
    let mut rig = at_end();
    open_on(&mut rig, 20);
    rig.cx.simulate_resize(size(px(1440.), px(420.)));
    assert_closed_to_composer(&mut rig, "resize");
}

#[test]
fn followed_arrivals_pushing_the_row_out_close_the_message_menu() {
    let mut rig = at_end();
    open_on(&mut rig, 20);
    for seq in 25..=44 {
        rig.push(Update::Insert(row(seq, "theo", "Arrived while away")));
    }
    rig.paint();
    rig.paint();
    assert!(!rig.menu_open());
    assert_eq!(rig.focused().0, "composer");
}

#[test]
fn a_press_on_chrome_over_the_clipped_part_of_the_button_dismisses() {
    let mut rig = Rig::new();
    let mut rows = history();
    // Rows below, so the view can scroll row 20 up to its top edge.
    rows.extend((25..=44).map(|seq| row(seq, "mira", "My own notes")));
    rig.push(Update::Reset(rows));
    let index = rig.index(20);
    let show = |rig: &mut Rig, offset_in_item: Pixels| {
        rig.shell.update(&mut rig.cx, |s, cx| {
            s.views.timelines[&DESIGN].list.scroll_to(ListOffset {
                item_ix: index,
                offset_in_item,
            });
            cx.notify();
        });
        rig.paint();
        rig.paint();
    };
    show(&mut rig, px(0.));
    open_on(&mut rig, 20);
    let top = rig.read(|s| s.views.timelines[&DESIGN].list.viewport_bounds().top());
    // The button's upper half goes above the message list.
    show(&mut rig, px(14.));
    let button = rig.more_button(20);
    assert!(
        button.top() < top && button.bottom() > top,
        "{button:?} {top:?}"
    );
    assert!(rig.menu_open(), "half the button is still visible");
    rig.cx.simulate_mouse_down(
        point(button.center().x, top - px(3.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    rig.cx.run_until_parked();
    assert!(!rig.menu_open());
}

#[test]
fn focus_moved_out_of_a_menu_dismisses_it_and_stays_there() {
    let mut rig = at_end();
    let index = rig.index(20);
    for menu in ["message", "servers"] {
        if menu == "message" {
            rig.open_menu_at(DESIGN, index);
        } else {
            rig.shell.update_in(&mut rig.cx, |s, w, cx| {
                s.open_menu(Menu::Servers, None, w, cx)
            });
            rig.paint();
        }
        // What an assistive technology's Focus action does.
        rig.shell.update_in(&mut rig.cx, |s, w, cx| {
            w.focus(&s.views.timelines[&DESIGN].rows[index].focus, cx)
        });
        rig.paint();
        assert!(!rig.menu_open(), "{menu}");
        let id = rig.message_id(20);
        assert_eq!(rig.focused().0, format!("row.{id}"), "{menu}");
    }
}

#[test]
fn enter_on_a_composer_button_does_not_send_the_draft() {
    let mut rig = at_end();
    rig.shell.update(&mut rig.cx, |s, cx| {
        s.input.update(cx, |f, cx| f.restore("Draft".into(), cx))
    });
    rig.paint();
    for name in ["Add to message", "Format", "Emoji", "Mention"] {
        rig.shell.update_in(&mut rig.cx, |s, w, cx| {
            w.focus(&s.editor(DESIGN).focus_handle(cx), cx)
        });
        rig.paint();
        for _ in 0..6 {
            rig.press("tab");
            if rig.focused().0 == name {
                break;
            }
        }
        assert_eq!(rig.focused().0, name);
        rig.press("enter");
        assert!(rig.sent().is_none(), "{name}");
        if rig.menu_open() {
            rig.press("escape");
        }
    }
    // Send itself still sends, once.
    rig.press("tab");
    assert_eq!(rig.focused().0, "Send");
    rig.press("enter");
    assert_eq!(rig.sent().unwrap().1, "Draft");
    assert!(rig.sent().is_none());
}
