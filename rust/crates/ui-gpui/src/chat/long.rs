//! A conversation of 100,000 messages in the real shell (M1).
use super::*;
use crate::rows::Work;
use crate::tests::{press, shell, type_text};
use core::prelude::v1::test;

const LONG: usize = 100_000;

/// The sample conversation, repeated backwards to `count` messages, with the
/// same recent ones at the end.
fn history(count: usize) -> Vec<Message> {
    let recent = fixture();
    let before = count - recent.len();
    let mut messages: Vec<_> = (0..before)
        .map(|i| {
            let like = &recent[(i * 7 + i / 996) % 996];
            Message {
                // Above the IDs that the sample and the diagnostics use.
                id: 10_000 + i,
                author: like.author,
                time: like.time.clone(),
                body: like.body.clone(),
                attachment: like.attachment,
                reactions: like.reactions,
            }
        })
        .collect();
    messages.extend(recent);
    messages
}

fn long_shell(count: usize) -> (VisualTestContext, Entity<Shell>) {
    let (mut v, s) = shell();
    v.update(|_, cx| {
        s.update(cx, |s, cx| {
            s.messages = history(count);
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
