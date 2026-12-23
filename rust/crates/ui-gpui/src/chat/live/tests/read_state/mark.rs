//! "Mark unread" from a row's "More actions" menu or an Alt+click. The
//! history has rows from others at even sequences and the reader's own at
//! odd ones.
use super::*;
use crate::chat::live::jump;
use core::prelude::v1::test;

/// The reader at the end of the history, with every row read.
pub(super) fn at_end() -> Rig {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.paint();
    rig.paint();
    assert!(rig.unread().is_empty());
    rig
}

impl Rig {
    pub(super) fn index(&mut self, seq: i64) -> usize {
        self.read(|s| s.live.as_ref().unwrap().index_of(seq).unwrap())
    }

    pub(super) fn message_id(&mut self, seq: i64) -> usize {
        let index = self.index(seq);
        self.read(|s| s.messages[index].id)
    }

    /// Opens the menu from the keyboard, on the row at `index` of a view.
    pub(super) fn open_menu_at(&mut self, tab: Tab, index: usize) {
        self.shell.update_in(&mut self.cx, |s, w, cx| {
            w.focus(&s.views.timelines[&tab].rows[index].more.focus, cx)
        });
        self.paint();
        self.press("enter");
        self.paint();
    }

    /// Chooses "Mark unread" from the menu of the row at `seq`.
    pub(super) fn mark(&mut self, seq: i64) {
        let index = self.index(seq);
        self.open_menu_at(DESIGN, index);
        assert_eq!(self.focused().0, "menu.0");
        self.press("enter");
        self.paint();
    }

    /// A point on the message text of the row at `seq`, left of its actions.
    pub(super) fn text_of(&mut self, seq: i64) -> Point<Pixels> {
        let more = self.more_button(seq);
        point(more.right() - px(500.), more.top() + px(45.))
    }

    fn list_bottom(&mut self) -> Pixels {
        self.read(|s| {
            let list = &s.views.timelines[&DESIGN].list;
            list.viewport_bounds().bottom()
        })
    }

    pub(super) fn row_bounds(&mut self, index: usize) -> Bounds<Pixels> {
        self.read(|s| {
            s.views.timelines[&DESIGN]
                .list
                .bounds_for_item(index)
                .unwrap()
        })
    }

    /// Alt+clicks the message text of the row at `seq`.
    pub(super) fn alt_click(&mut self, seq: i64) {
        let text = self.text_of(seq);
        self.cx.simulate_click(text, Modifiers::alt());
        self.cx.run_until_parked();
    }

    /// Where the "More actions" button of the row at `seq` painted.
    pub(super) fn more_button(&mut self, seq: i64) -> Bounds<Pixels> {
        let index = self.index(seq);
        self.read(|s| s.views.timelines[&DESIGN].rows[index].more.at.get())
    }

    pub(super) fn menu_open(&mut self) -> bool {
        self.read(|s| s.menu().is_some())
    }

    pub(super) fn first_new(&mut self) -> Option<usize> {
        self.read(|s| s.reading().unwrap().first)
    }

    pub(super) fn spoken(&mut self) -> String {
        self.read(|s| s.live.as_ref().unwrap().arrivals.spoken.clone())
    }

    /// An arrival from another person, painted at the end of a focused view.
    pub(super) fn painted_arrival(&mut self, seq: i64) {
        self.push(Update::Insert(row(seq, "theo", "After the mark")));
        self.paint();
        self.paint();
    }
}

/// The keyboard route: "More actions" keeps its place in the tab order.
pub(super) fn replay() -> String {
    let mut rig = at_end();
    let mut replay =
        String::from("# Shift+Tab from the composer, then Mark unread on the newest message.\n");
    for key in ["shift-tab", "enter", "enter"] {
        rig.press(key);
        rig.paint();
        replay.push_str(&format!("{key} · {}\n", rig.focused().1));
    }
    assert_eq!(rig.unread(), [24]);
    replay
}

#[test]
fn marked_rows_stay_unread_while_they_are_painted_on_screen() {
    let mut rig = at_end();
    let top = rig.top();
    rig.mark(20);
    rig.paint();
    rig.paint();
    assert_eq!(rig.unread(), [20, 22, 24]);
    let id = rig.message_id(20);
    assert_eq!(rig.first_new(), Some(id));
    assert_eq!(rig.new_line().unwrap()["tooltip"], format!("row.{id}.new"));
    assert_eq!(rig.top(), top);
    // Losing window focus is not leaving.
    rig.focus_window(false);
    rig.focus_window(true);
    rig.paint();
    assert_eq!(rig.unread(), [20, 22, 24]);
}

#[test]
fn later_arrivals_join_the_marked_run() {
    let mut rig = at_end();
    rig.mark(20);
    rig.painted_arrival(25);
    rig.push(Update::Insert(row(26, "mira", "From another device")));
    assert!(rig.unread().is_empty(), "an own post reads the run");
    let mut rig = at_end();
    rig.mark(20);
    rig.painted_arrival(25);
    rig.painted_arrival(26);
    assert_eq!(rig.unread(), [20, 22, 24, 25, 26]);
}

#[test]
fn leaving_and_returning_ends_the_mark() {
    let mut rig = at_end();
    rig.mark(20);
    assert!(!rig.read(Shell::live_unread), "the view displays it");
    rig.go(GENERAL);
    assert!(rig.read(Shell::live_unread));
    rig.go(DESIGN);
    rig.paint();
    assert!(rig.unread().is_empty());
    rig.painted_arrival(25);
    assert!(rig.unread().is_empty(), "painting reads again");
}

#[test]
fn escape_ends_the_mark() {
    let mut rig = at_end();
    rig.mark(20);
    rig.press("escape");
    rig.paint();
    assert!(rig.unread().is_empty());
    assert_eq!(rig.first_new(), None);
    rig.painted_arrival(25);
    assert!(rig.unread().is_empty());
}

#[test]
fn an_own_send_ends_a_mark_at_or_below_the_read_watermark() {
    let mut rig = at_end();
    // Offline, so the head and the watermark are both 24 from here on.
    rig.send("First");
    rig.paint();
    assert!(rig.unread().is_empty());
    rig.mark(20);
    assert_eq!(rig.unread(), [20, 22, 24]);
    rig.send("Second");
    assert!(rig.unread().is_empty());
    assert_eq!(rig.first_new(), None);
    rig.painted_arrival(25);
    assert!(rig.unread().is_empty());
}

#[test]
fn a_reconnect_replaying_an_earlier_post_keeps_the_mark() {
    let mut rig = Rig::new();
    let gap: Vec<_> = history().into_iter().filter(|r| r.seq != 23).collect();
    rig.push(Update::Reset(gap));
    rig.paint();
    rig.mark(20);
    rig.push(Update::Online(false));
    rig.push(Update::Online(true));
    // Sequence 23 is the reader's post from before the mark.
    rig.push(Update::Reset(history()));
    rig.paint();
    assert_eq!(rig.unread(), [20, 22, 24]);
    // A newer one from another device reads the run.
    rig.push(Update::Insert(row(25, "mira", "Phone")));
    assert!(rig.unread().is_empty());
}

#[test]
fn marking_again_restarts_the_run_at_the_chosen_row() {
    let mut rig = at_end();
    rig.mark(22);
    // Earlier than the last mark, then later.
    for (seq, run) in [(20, vec![20, 22, 24]), (24, vec![24])] {
        rig.mark(seq);
        assert_eq!(rig.unread(), run);
        let id = rig.message_id(seq);
        assert_eq!(rig.first_new(), Some(id));
        assert_eq!(rig.new_line().unwrap()["tooltip"], format!("row.{id}.new"));
    }
}

fn menu_item(rig: &mut Rig) -> serde_json::Value {
    let tree = crate::tests::tree(&mut rig.cx);
    let nodes = tree["nodes"].as_object().unwrap().values();
    let mut items = nodes.filter(|n| n["aria"]["tooltip"] == "menu.0");
    items.next().unwrap()["aria"].clone()
}

#[test]
fn own_delivered_and_pending_rows_offer_a_disabled_item() {
    let mut rig = at_end();
    rig.send("Still pending");
    rig.paint();
    for index in [rig.index(23), 24] {
        rig.open_menu_at(DESIGN, index);
        crate::tests::manifest::check_live(&crate::tests::tree(&mut rig.cx), "liveMessageMenuOwn");
        for key in ["enter", "space"] {
            rig.press(key);
            assert!(rig.menu_open(), "{key}");
        }
        let item = menu_item(&mut rig);
        rig.cx.simulate_keystrokes("escape");
        assert_eq!(item["role_description"], "disabled");
        assert!(rig.unread().is_empty());
    }
    rig.paint();
    rig.alt_click(23);
    rig.paint();
    assert!(rig.unread().is_empty());
    assert_eq!(rig.spoken(), "");
}

#[test]
fn alt_click_marks_a_row_from_another_person() {
    let mut rig = at_end();
    rig.alt_click(20);
    assert!(!rig.menu_open());
    rig.paint();
    assert_eq!(rig.unread(), [20, 22, 24]);
    // Focus goes where a row click puts it.
    let id = rig.message_id(20);
    assert_eq!(rig.focused().0, format!("row.{id}"));
    assert_eq!(rig.spoken(), "Marked as unread");
}

#[test]
fn alt_click_on_a_control_keeps_that_control() {
    let mut rig = at_end();
    let more = rig.more_button(20);
    // React sits two 28 px buttons to the left of "More actions".
    let react = more.center() - point(px(56.), px(0.));
    rig.cx.simulate_mouse_move(react, None, Modifiers::alt());
    rig.paint();
    rig.cx.simulate_click(react, Modifiers::alt());
    rig.paint();
    let id = rig.message_id(20);
    assert_eq!(rig.focused().0, format!("row.{id}.React"));
    assert!(rig.unread().is_empty() && !rig.menu_open());
    rig.cx.simulate_click(more.center(), Modifiers::alt());
    rig.paint();
    assert!(rig.menu_open());
    assert!(rig.unread().is_empty());
}

#[test]
fn a_plain_or_abandoned_click_marks_nothing() {
    let mut rig = at_end();
    let text = rig.text_of(20);
    rig.cx.simulate_click(text, Modifiers::default());
    // An Alt press released outside the row is not a click on it.
    rig.cx
        .simulate_mouse_down(text, MouseButton::Left, Modifiers::alt());
    let away = point(text.x, text.y - px(150.));
    rig.cx
        .simulate_mouse_up(away, MouseButton::Left, Modifiers::alt());
    rig.cx
        .simulate_mouse_up(text, MouseButton::Left, Modifiers::alt());
    rig.paint();
    assert!(rig.unread().is_empty());
}

#[test]
fn the_button_toggles_its_menu_and_arrows_open_it() {
    let mut rig = at_end();
    let more = rig.more_button(20).center();
    rig.cx.simulate_click(more, Modifiers::default());
    rig.paint();
    crate::tests::manifest::check_live(&crate::tests::tree(&mut rig.cx), "liveMessageMenu");
    rig.cx.simulate_click(more, Modifiers::default());
    rig.paint();
    assert!(!rig.menu_open());
    let id = rig.message_id(20);
    let button = format!("row.{id}.More actions");
    assert_eq!(rig.focused().0, button);
    for key in ["down", "up", "space"] {
        rig.press(key);
        rig.paint();
        assert_eq!(rig.focused().0, "menu.0", "{key}");
        rig.press("escape");
        rig.paint();
        assert_eq!(rig.focused().0, button, "{key}");
    }
    assert!(rig.unread().is_empty());
}

#[test]
fn a_second_click_closes_the_message_menu_as_it_does_every_menu() {
    let mut rig = at_end();
    let menu = Menu::Message(DESIGN, rig.message_id(20));
    crate::tests::openers::check_opener(&mut rig.cx, &rig.shell, menu, Menu::Account);
    assert!(rig.unread().is_empty());
}

#[test]
fn the_message_menu_sits_flush_with_its_button() {
    let mut rig = at_end();
    let index = rig.index(20);
    rig.open_menu_at(DESIGN, index);
    let outer = rig.read(|s| s.views.timelines[&DESIGN].rows[index].more.outer());
    let menu = rig.cx.debug_bounds("menu").unwrap();
    assert_eq!(menu.right(), outer.right());
    assert_eq!(menu.top(), outer.bottom() + px(4.));
    let item = rig.cx.debug_bounds("menu.0").unwrap();
    crate::tests::openers::assert_across(menu, item, 4.);
    assert_eq!(item.top(), menu.top() + px(5.));
    assert_eq!(item.bottom(), menu.bottom() - px(5.));
}

/// The composer keeps a real row's button off the window's bottom edge, so
/// the recorded box is moved there for the one frame that places the menu.
#[test]
fn the_message_menu_flips_above_a_button_at_the_bottom_edge() {
    let mut rig = at_end();
    let index = rig.index(20);
    rig.open_menu_at(DESIGN, index);
    let low = rig.cx.update(|w, _| w.viewport_size().height) - px(30.);
    let shell = rig.shell.clone();
    let outer = rig.cx.update(|w, cx| {
        let outer = shell.update(cx, |s, _| {
            let more = &s.views.timelines[&DESIGN].rows[index].more;
            let inner = Bounds::new(point(px(600.), low), size(px(26.), px(26.)));
            more.at.set(inner);
            more.outer()
        });
        w.refresh();
        w.draw(cx).clear(cx);
        outer
    });
    let menu = rig.cx.debug_bounds("menu").unwrap();
    assert_eq!(menu.right(), outer.right());
    assert_eq!(menu.bottom(), outer.top() - px(4.));
}

pub(super) fn live_arrivals(rig: &mut Rig) -> (String, String) {
    let tree = crate::tests::tree(&mut rig.cx);
    let focus = tree["nodes"][tree["gpui_focus"].as_str().unwrap()]["aria"]["tooltip"].clone();
    let label = crate::tests::reader::live_label(&tree, Some("live-arrivals"));
    (
        focus.as_str().unwrap_or_default().to_owned(),
        label.to_owned(),
    )
}

#[test]
fn the_confirmation_is_spoken_once_after_the_focus_move() {
    let mut rig = at_end();
    let index = rig.index(20);
    rig.open_menu_at(DESIGN, index);
    rig.press("enter");
    let button = format!("row.{}.More actions", rig.message_id(20));
    assert_eq!(live_arrivals(&mut rig), (button.clone(), String::new()));
    rig.cx.update(|w, cx| w.draw(cx).clear(cx));
    let said = (button, "Marked as unread".to_owned());
    assert_eq!(live_arrivals(&mut rig), said);
    for _ in 0..3 {
        rig.cx.update(|w, cx| w.draw(cx).clear(cx));
        assert_eq!(live_arrivals(&mut rig), said);
    }
}

#[test]
fn a_pending_arrival_batch_speaks_after_the_confirmation() {
    let mut rig = at_end();
    rig.push(Update::Insert(row(25, "theo", "Just arrived")));
    let id = rig.message_id(20);
    // The mark, then the batch timer, both before a frame is drawn.
    rig.shell.update(&mut rig.cx, |s, cx| {
        s.mark_unread(DESIGN, id, cx);
        let generation = s.live.as_ref().unwrap().arrivals.generation;
        s.end_batch(generation, cx);
    });
    let mut heard = vec![];
    for _ in 0..4 {
        let text = live_arrivals(&mut rig).1;
        if !text.is_empty() && heard.last() != Some(&text) {
            heard.push(text);
        }
        rig.cx.update(|w, cx| w.draw(cx).clear(cx));
    }
    assert_eq!(heard, ["Marked as unread", "1 new message"]);
}

#[test]
fn duplicate_tabs_share_the_mark() {
    let mut rig = at_end();
    rig.shell
        .update_in(&mut rig.cx, |s, w, cx| s.show_other(CHAT, w, cx));
    rig.paint();
    let other = rig.read(|s| s.workspace.current().active());
    assert_ne!(other, DESIGN);
    let id = rig.message_id(20);
    let index = rig.index(20);
    rig.open_menu_at(other, index);
    rig.press("enter");
    rig.paint();
    rig.paint();
    assert_eq!(rig.unread(), [20, 22, 24]);
    let tree = crate::tests::tree(&mut rig.cx);
    for line in [
        format!("row.{id}.new"),
        format!("view.{}.row.{id}.new", other.0),
    ] {
        let nodes = tree["nodes"].as_object().unwrap();
        assert!(
            nodes.values().any(|n| n["aria"]["tooltip"] == line),
            "{line}"
        );
    }
    assert!(!rig.read(Shell::live_unread));
    // One view still displays it, so the mark holds.
    rig.go(GENERAL);
    assert!(!rig.read(Shell::live_unread));
    rig.paint();
    assert_eq!(rig.unread(), [20, 22, 24]);
}

#[test]
fn a_snapshot_without_the_marked_row_keeps_the_rest_of_the_run() {
    let mut rig = at_end();
    rig.mark(20);
    rig.push(Update::Reset(history()[20..].to_vec()));
    rig.paint();
    rig.paint();
    assert_eq!(rig.unread(), [22, 24]);
    let id = rig.message_id(22);
    assert_eq!(rig.first_new(), Some(id));
}

#[test]
fn a_mark_whose_whole_run_is_dropped_ends() {
    let mut rig = at_end();
    rig.mark(20);
    // Only the reader's own row at 21 survives.
    rig.push(Update::Reset(history()[20..21].to_vec()));
    rig.paint();
    assert!(rig.unread().is_empty());
    assert_eq!(rig.first_new(), None);
    // Esc has nothing to clear, so it goes on to whatever else wants it.
    assert!(
        !rig.shell
            .update_in(&mut rig.cx, |s, w, cx| s.escape_marks_read(w, cx))
    );
    rig.painted_arrival(25);
    assert!(rig.unread().is_empty());
}

#[test]
fn an_open_menu_closes_when_its_row_goes() {
    for update in [Update::Reset(history()[20..].to_vec()), Update::Denied] {
        let mut rig = at_end();
        let index = rig.index(20);
        rig.open_menu_at(DESIGN, index);
        rig.push(update);
        rig.paint();
        assert!(!rig.menu_open());
        assert_eq!(rig.focused().0, "composer");
        assert!(rig.unread().is_empty());
    }
}

/// With nothing unread below, the same case points up to the line.
#[test]
fn a_partly_scrolled_mark_with_nothing_unread_below_is_offered_upward() {
    let mut rig = Rig::new();
    let mut rows = history();
    rows.extend((25..=44).map(|seq| row(seq, "mira", "My own notes")));
    rig.push(Update::Reset(rows));
    let index = rig.index(24);
    rig.shell.update(&mut rig.cx, |s, cx| {
        s.views.timelines[&DESIGN].list.scroll_to(ListOffset {
            item_ix: index,
            offset_in_item: px(20.),
        });
        cx.notify();
    });
    rig.paint();
    let id = rig.message_id(24);
    rig.shell
        .update(&mut rig.cx, |s, cx| s.mark_unread(DESIGN, id, cx));
    rig.paint();
    let jump = rig.read(|s| {
        let jump = s.jump_target(DESIGN).unwrap();
        (jump.direction, jump.target)
    });
    assert_eq!(jump, (jump::Direction::Up, index));
}

#[test]
fn marking_the_partly_scrolled_top_row_keeps_the_readers_place() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    let index = rig.index(4);
    rig.shell.update(&mut rig.cx, |s, cx| {
        s.views.timelines[&DESIGN].list.scroll_to(ListOffset {
            item_ix: index,
            offset_in_item: px(20.),
        });
        cx.notify();
    });
    rig.paint();
    let bottom = rig.row_bounds(index).bottom();
    let id = rig.message_id(4);
    rig.shell
        .update(&mut rig.cx, |s, cx| s.mark_unread(DESIGN, id, cx));
    rig.paint();
    assert_eq!(rig.row_bounds(index).bottom(), bottom);
    // The New line is now above the view, so the jump control is what shows.
    // Unread rows start below the view, so it points to the first of them.
    let jump = rig.read(|s| {
        let jump = s.jump_target(DESIGN).unwrap();
        (jump.direction, jump.target)
    });
    assert_eq!(jump.0, jump::Direction::Down);
    assert!(jump.1 > index && rig.row_bounds(jump.1 - 2).top() < rig.list_bottom());
    // Moving the line off the top row keeps the place too.
    let next = rig.row_bounds(index + 2).top();
    let later = rig.message_id(6);
    rig.shell
        .update(&mut rig.cx, |s, cx| s.mark_unread(DESIGN, later, cx));
    rig.paint();
    assert_eq!(rig.row_bounds(index).bottom(), bottom);
    assert_eq!(rig.row_bounds(index + 2).top(), next);
}
