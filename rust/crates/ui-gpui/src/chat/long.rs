//! A conversation of 100,000 messages in the real shell (M1).
use super::*;
use crate::rows::Work;
use crate::tests::{press, shell, type_text};
use core::prelude::v1::test;

pub(crate) fn long_shell(count: usize) -> (VisualTestContext, Entity<Shell>) {
    let (mut v, s) = shell();
    v.update(|_, cx| {
        s.update(cx, |s, cx| {
            s.messages = long_history(count);
            let view = Timeline::new(DESIGN, 0, &s.messages, &[], cx);
            s.views.timelines.insert(DESIGN, view);
            cx.notify();
        })
    });
    v.run_until_parked();
    (v, s)
}

fn frame(v: &mut VisualTestContext, s: &Entity<Shell>) -> Work {
    v.run_until_parked();
    let list = v.update(|_, cx| s.read(cx).views.timelines[&DESIGN].list.clone());
    list.take_work();
    v.update(|w, cx| {
        w.refresh();
        w.draw(cx).clear(cx);
    });
    list.take_work()
}

/// The costs of the frames someone would notice, in rows.
fn costs(count: usize) -> Vec<Work> {
    let (mut v, s) = long_shell(count);
    let list = v.update(|_, cx| s.read(cx).views.timelines[&DESIGN].list.clone());
    let mut costs = vec![frame(&mut v, &s)];
    for _ in 0..40 {
        // From the end the first step has to clear the view itself.
        let end = list.logical_scroll_top().item_ix == list.item_count();
        let view = list.viewport_bounds().size.height;
        list.scroll_by(if end { -view - px(200.) } else { px(-200.) });
        costs.push(frame(&mut v, &s));
    }
    type_text(&mut v, "map");
    costs.push(frame(&mut v, &s));
    for step in 0..20 {
        v.update(|w, cx| s.update(cx, |s, cx| s.resize(808. - step as f32 * 3., w, cx)));
        costs.push(frame(&mut v, &s));
    }
    costs
}

#[test]
fn a_hundred_thousand_messages_draw_like_a_thousand() {
    let short = costs(1_000);
    let long = costs(LONG);
    for work in &long {
        assert!(work.rendered <= 60 && work.searched <= 140, "{work:?}");
    }
    assert_eq!(short, long);
}

/// A key on a message looks for its row beside the place it was drawn at.
#[test]
fn a_row_is_found_near_its_old_place() {
    let looked = std::cell::Cell::new(0);
    let find = |near, wanted| {
        looked.set(0);
        let found = timeline::nearest(LONG, near, |i| {
            looked.set(looked.get() + 1);
            i == wanted
        });
        (found, looked.get())
    };
    for place in [0, 700, LONG - 1] {
        let (found, looked) = find(place, place);
        assert!(found == Some(place) && looked <= 2, "{place}: {looked}");
    }
    let (found, looked) = find(50_000, 49_980);
    assert!(found == Some(49_980) && looked < 50, "{looked}");
    assert_eq!(find(LONG + 5, 3).0, Some(3));
    assert_eq!(find(9, LONG).0, None);
    assert_eq!(timeline::nearest(0, 0, |_| true), None);
}

/// Neither Find nor Search may hold up the frame that someone types in.
#[test]
fn a_long_conversation_is_searched_beside_the_frames() {
    let (mut v, s) = long_shell(LONG);
    press(
        &mut v,
        if cfg!(target_os = "macos") {
            "cmd-f"
        } else {
            "ctrl-f"
        },
    );
    let ask = |v: &mut VisualTestContext, phrase: &'static str| {
        v.update(|w, cx| {
            s.update(cx, |s, cx| {
                let field = s.views.finds[&DESIGN].field.clone();
                field.update(cx, |f, cx| f.restore(phrase.into(), cx));
                s.refresh_find(DESIGN, w, cx);
                let find = &s.views.finds[&DESIGN];
                assert!(find.searching() && find.found().is_none(), "{phrase}");
                // Pressed before there is anything to go to.
                s.repeat_find(true, w, cx);
            })
        });
    };
    let answer = |v: &mut VisualTestContext, phrase: &str| {
        v.run_until_parked();
        v.update(|_, cx| {
            let s = s.read(cx);
            let find = &s.views.finds[&DESIGN];
            assert!(!find.searching());
            let expected = s.message_matches(DESIGN, phrase).unwrap();
            let found = find.found().unwrap();
            assert_eq!(found.rows(), expected.rows());
            // From the newest match, the next one is the first.
            assert_eq!(found.position(), 1);
        });
    };
    // The second phrase replaces the first before that has an answer.
    ask(&mut v, "spare batteries");
    ask(&mut v, "loop");
    answer(&mut v, "loop");
    // A new message doesn't lose the place.
    v.update(|w, cx| {
        s.update(cx, |s, cx| {
            s.reader_message(true, cx);
            s.refresh_find(DESIGN, w, cx);
            let find = &s.views.finds[&DESIGN];
            assert!(find.searching() && find.found().is_some());
        })
    });
    answer(&mut v, "loop");
}

#[test]
fn enter_waits_for_the_results_of_a_long_search() {
    let (mut v, s) = long_shell(LONG);
    press(
        &mut v,
        if cfg!(target_os = "macos") {
            "shift-cmd-f"
        } else {
            "ctrl-shift-f"
        },
    );
    v.update(|w, cx| {
        s.update(cx, |s, cx| {
            s.search
                .update(cx, |f, cx| f.restore("elevation comparison".into(), cx));
            s.refresh_lookup(w, cx);
            assert!(s.lookup.searching());
            assert!(s.lookup_key("enter", Modifiers::default(), w, cx));
            assert!(s.lookup.searching(), "nothing to open yet");
        })
    });
    v.run_until_parked();
    v.update(|_, cx| {
        let s = s.read(cx);
        assert!(!s.lookup.searching());
        // It opened the conversation with the phrase in Find.
        let tab = s.workspace.current().active();
        assert_eq!(s.views.routes[&tab], DESIGN);
        assert_eq!(s.find_query(tab), Some("elevation comparison"));
    });
}

#[test]
fn the_keyboard_reaches_both_ends_of_a_long_conversation() {
    let (mut v, s) = long_shell(LONG);
    v.update(|w, cx| {
        let row = s.read(cx).views.timelines[&DESIGN].rows[LONG - 1]
            .focus
            .clone();
        w.focus(&row, cx)
    });
    let at = |v: &mut VisualTestContext| {
        v.update(|w, cx| {
            let rows = &s.read(cx).views.timelines[&DESIGN].rows;
            rows.iter().position(|row| row.focus.is_focused(w))
        })
    };
    press(&mut v, "home");
    assert_eq!(at(&mut v), Some(0));
    press(&mut v, "down");
    assert_eq!(at(&mut v), Some(1));
    press(&mut v, "end");
    assert_eq!(at(&mut v), Some(LONG - 1));
    // The rows above have no height yet, so focus waits for the frames that
    // measure them, and then moves once.
    press(&mut v, "pageup");
    let mut frames = 0;
    let up = loop {
        match at(&mut v).unwrap() {
            up if up < LONG - 1 => break up,
            _ => frames += 1,
        }
        assert!(frames < 10, "focus never moved");
        v.update(|w, cx| w.simulate_next_frame(cx));
        frame(&mut v, &s);
    };
    assert!(up > LONG - 40, "{up}");
}

#[test]
fn a_prepended_page_keeps_the_message_being_read_in_place() {
    let (mut v, s) = long_shell(LONG);
    let list = v.update(|_, cx| s.read(cx).views.timelines[&DESIGN].list.clone());
    list.scroll_to(ListOffset {
        item_ix: 500,
        offset_in_item: px(7.),
    });
    frame(&mut v, &s);
    let top = list.bounds_for_item(500).unwrap().top();
    v.update(|_, cx| s.update(cx, |s, cx| s.reader_message(false, cx)));
    frame(&mut v, &s);
    assert_eq!(list.logical_scroll_top().item_ix, 501);
    assert_eq!(list.bounds_for_item(501).unwrap().top(), top);
}
