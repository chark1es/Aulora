//! What readers hear and see: the New line's role, the first unseen row's
//! name and the sidebar's unread marker.
use super::*;
use core::prelude::v1::test;

#[test]
fn new_line_is_a_named_separator_without_actions() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    assert!(rig.new_line().is_none());
    rig.scroll(DESIGN, 3);
    rig.push(Update::Insert(row(25, "theo", "Unread")));
    rig.scroll_to_end();
    let line = rig.new_line().unwrap();
    assert_eq!(line["tooltip"], "row.2024.new");
    assert_eq!(line["role"], "Splitter");
    assert_eq!(line["label"], "New messages");
    assert!(line["on_action"].is_null() && line["numeric_value"].is_null());
}

#[test]
fn first_unseen_row_name_starts_with_new_messages() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 3);
    rig.push(Update::Insert(row(25, "theo", "First unseen")));
    rig.push(Update::Insert(row(26, "theo", "Second unseen")));
    rig.scroll_to_end();
    assert_eq!(
        rig.label("row.2024"),
        "New messages. Theo Park. First unseen"
    );
    assert_eq!(rig.label("row.2025"), "Theo Park. Second unseen");
    // Focus speaks the row's name, so it carries the New line too.
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        w.focus(&s.views.timelines[&DESIGN].rows[24].focus, cx)
    });
    rig.cx.update(|w, cx| w.draw(cx).clear(cx));
    let tree = crate::tests::tree(&mut rig.cx);
    let focused = &tree["nodes"][tree["gpui_focus"].as_str().unwrap()];
    assert_eq!(
        focused["aria"]["label"],
        "New messages. Theo Park. First unseen"
    );
    // Leaving removes the line and the prefix.
    rig.go(GENERAL);
    rig.go(DESIGN);
    assert_eq!(rig.label("row.2024"), "Theo Park. First unseen");
}

#[test]
fn sidebar_marks_the_live_conversation_unread_while_away() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.paint();
    let item = |rig: &mut Rig| rig.label("design-review");
    assert_eq!(item(&mut rig), "design-review, call in progress");
    rig.go(GENERAL);
    rig.push(Update::Insert(row(25, "theo", "While away")));
    assert_eq!(item(&mut rig), "design-review, call in progress, unread");
    assert!(rig.read(|s| s.live_unread()));
    rig.shell.update(&mut rig.cx, |s, cx| {
        s.change_call(|call| call.active = false, cx);
        cx.notify();
    });
    assert_eq!(item(&mut rig), "design-review, unread");
    // Reading the message clears it.
    rig.go(DESIGN);
    rig.scroll_to_end();
    assert_eq!(item(&mut rig), "design-review");
}

#[test]
fn new_line_role_description_is_macos_only() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 3);
    rig.push(Update::Insert(row(25, "theo", "Unread")));
    rig.scroll_to_end();
    let line = rig.new_line().unwrap();
    assert_eq!(line["role"], "Splitter");
    assert_eq!(line["label"], "New messages");
    // VoiceOver needs the description. AT-SPI would turn any description
    // into an Extended role, and UIA already reports Separator.
    let expected = cfg!(target_os = "macos").then_some("separator");
    assert_eq!(line["role_description"].as_str(), expected);
}

#[test]
fn sidebar_marks_the_conversation_unread_only_while_no_view_displays_it() {
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.scroll(DESIGN, 3);
    rig.arrivals(25..=26);
    assert_eq!(rig.unread(), [25, 26]);
    // The open conversation shows its unread rows in place.
    assert_eq!(
        rig.label("design-review"),
        "design-review, call in progress"
    );
    assert!(!rig.read(|s| s.live_unread()));
    rig.go(GENERAL);
    assert_eq!(
        rig.label("design-review"),
        "design-review, call in progress, unread"
    );
    rig.go(DESIGN);
    assert_eq!(rig.unread(), [25, 26]);
    assert_eq!(
        rig.label("design-review"),
        "design-review, call in progress"
    );
    // The unfocused pane of a collapsed split does not display it.
    let mut rig = Rig::new();
    rig.push(Update::Reset(history()));
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        s.show_other(CHAT, w, cx);
        s.command(Command::Activate(DESIGN), w, cx);
    });
    rig.cx.simulate_resize(size(px(560.), px(900.)));
    rig.scroll(DESIGN, 3);
    rig.arrivals(25..=25);
    rig.paint();
    assert!(!rig.read(|s| s.live_unread()));
    rig.go(GENERAL);
    assert_eq!(rig.unread(), [25]);
    assert!(rig.read(|s| s.live_unread()));
}
