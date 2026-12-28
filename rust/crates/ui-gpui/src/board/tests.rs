use super::*;
use crate::tests::{focused, press, type_text};
use core::prelude::v1::test;

fn open() -> (VisualTestContext, Entity<Shell>) {
    let (mut v, shell) = crate::tests::shell();
    v.update(|w, cx| shell.update(cx, |s, cx| s.command(Command::Activate(BOARD), w, cx)));
    v.run_until_parked();
    (v, shell)
}
fn label(v: &mut VisualTestContext, id: &str) -> Option<String> {
    let tree = crate::tests::tree(v);
    let mut nodes = tree["nodes"].as_object().unwrap().values();
    let node = nodes.find(|node| node["aria"]["tooltip"] == id)?;
    Some(node["aria"]["label"].as_str().unwrap().to_owned())
}
fn focus_move(v: &mut VisualTestContext, shell: &Entity<Shell>, card: usize, forward: bool) {
    v.update(|w, cx| {
        let handles = shell.read(cx).views.boards[&BOARD].handles(CardId(card), cx);
        w.focus(&handles[usize::from(forward)], cx);
    });
    v.run_until_parked();
}
fn column(v: &mut VisualTestContext, shell: &Entity<Shell>, card: usize) -> Column {
    v.update(|_, cx| {
        let boards = shell.read(cx).boards.read(cx);
        boards[0].card(CardId(card)).unwrap().column
    })
}

#[test]
fn cards_are_added_one_after_another_from_the_keyboard() {
    let (mut v, shell) = open();
    assert_eq!(focused(&mut v), "preview.1");
    v.update(|w, cx| w.focus(&shell.read(cx).views.boards[&BOARD].openers[0].clone(), cx));
    v.run_until_parked();
    press(&mut v, "enter");
    assert_eq!(focused(&mut v), "board.1.title");
    assert_eq!(
        label(&mut v, "board.1.title").as_deref(),
        Some("New card in To do")
    );
    // Nothing typed, nothing added.
    press(&mut v, "enter");
    for title in ["pack", "print"] {
        type_text(&mut v, title);
        press(&mut v, "enter");
        assert_eq!(focused(&mut v), "board.1.title");
    }
    v.update(|_, cx| {
        let shell = shell.read(cx);
        let titles: Vec<_> = shell.boards.read(cx)[0].cards()[..3]
            .iter()
            .map(|card| card.title.as_str())
            .collect();
        assert_eq!(titles[..2], ["print", "pack"]);
        assert_eq!(shell.boards.read(cx)[0].cards().len(), 9);
        assert!(shell.views.boards[&BOARD].title.read(cx).content.is_empty());
    });
    press(&mut v, "escape");
    assert_eq!(focused(&mut v), "board.1.todo.add");
    assert_eq!(label(&mut v, "board.1.title"), None);
}

#[test]
fn focus_follows_a_card_to_the_last_column_and_back() {
    let (mut v, shell) = open();
    focus_move(&mut v, &shell, 0, true);
    assert_eq!(focused(&mut v), "board.1.card.0.forward");
    for (at, focus) in [
        (Column::Doing, "board.1.card.0.forward"),
        (Column::Done, "board.1.card.0.back"),
        (Column::Doing, "board.1.card.0.back"),
        (Column::Todo, "board.1.card.0.forward"),
    ] {
        press(&mut v, "space");
        assert_eq!(column(&mut v, &shell, 0), at);
        assert_eq!(focused(&mut v), focus);
    }
}

#[test]
fn focus_survives_a_move_made_in_another_view() {
    let (mut v, shell) = open();
    focus_move(&mut v, &shell, 3, true);
    v.update(|_, cx| {
        let boards = shell.read(cx).boards.clone();
        boards.update(cx, |boards, cx| {
            assert!(boards[0].move_to(CardId(3), Column::Done));
            cx.notify()
        })
    });
    v.run_until_parked();
    assert_eq!(focused(&mut v), "board.1.card.3.back");
}

#[test]
fn the_filter_counts_matches_and_never_hides_a_new_card() {
    let (mut v, shell) = open();
    let find = if cfg!(target_os = "macos") {
        "cmd-f"
    } else {
        "ctrl-f"
    };
    press(&mut v, find);
    assert_eq!(focused(&mut v), "board.1.filter");
    type_text(&mut v, "theo");
    let status = |v: &mut VisualTestContext| label(v, "board.1.status").unwrap();
    assert_eq!(status(&mut v), "2 of 7 cards");
    assert_eq!(
        label(&mut v, "board.1.todo").as_deref(),
        Some("To do, 1 of 3 cards")
    );
    assert!(label(&mut v, "board.1.card.0").is_some());
    assert_eq!(label(&mut v, "board.1.card.1"), None);
    press(&mut v, "escape");
    assert_eq!(status(&mut v), "This session only");
    assert_eq!(focused(&mut v), "board.1.filter");

    type_text(&mut v, "theo");
    v.update(|w, cx| shell.update(cx, |s, cx| s.toggle_card_form(BOARD, Column::Done, w, cx)));
    type_text(&mut v, "pack");
    press(&mut v, "enter");
    assert_eq!(status(&mut v), "This session only");
    assert_eq!(label(&mut v, "board.1.card.7").as_deref(), Some("pack"));
}

#[test]
fn dragging_a_card_onto_a_column_moves_it() {
    let (mut v, shell) = open();
    let start = v.debug_bounds("board.1.card.0").unwrap().origin + point(px(20.), px(12.));
    let end = v.debug_bounds("column.done").unwrap().center();
    v.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    for at in [start + point(px(20.), px(0.)), end] {
        v.simulate_mouse_move(at, MouseButton::Left, Modifiers::default());
    }
    v.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    v.run_until_parked();
    assert_eq!(column(&mut v, &shell, 0), Column::Done);
}

#[test]
fn escape_leaves_a_dragged_card_where_it_was() {
    let (mut v, shell) = open();
    let before = column(&mut v, &shell, 0);
    let start = v.debug_bounds("board.1.card.0").unwrap().origin + point(px(20.), px(12.));
    let end = v.debug_bounds("column.done").unwrap().center();
    v.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    for at in [start + point(px(20.), px(0.)), end] {
        v.simulate_mouse_move(at, MouseButton::Left, Modifiers::default());
    }
    v.update(|_, cx| assert!(cx.has_active_drag()));
    press(&mut v, "escape");
    v.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
    v.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    v.run_until_parked();
    assert_ne!(before, Column::Done);
    assert_eq!(column(&mut v, &shell, 0), before);
}

#[test]
fn a_narrow_pane_stacks_the_columns_and_scrolls_to_the_focused_card() {
    let (mut v, shell) = open();
    v.simulate_resize(size(px(560.), px(400.)));
    v.run_until_parked();
    let todo = v.debug_bounds("column.todo").unwrap();
    let done = v.debug_bounds("column.done").unwrap();
    assert_eq!(todo.left(), done.left());
    assert!(done.top() >= todo.bottom());
    // Only keyboard focus scrolls. A press must not move its own target.
    press(&mut v, "tab");
    focus_move(&mut v, &shell, 6, false);
    let card = v.debug_bounds("board.1.card.6").unwrap();
    let page = v.update(|_, cx| shell.read(cx).views.boards[&BOARD].page.bounds());
    assert!(
        page.top() <= card.top() && card.bottom() <= page.bottom(),
        "{card:?} outside {page:?}"
    );
}
