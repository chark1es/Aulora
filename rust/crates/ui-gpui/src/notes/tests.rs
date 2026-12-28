use super::*;
use crate::tests::focused;
use core::prelude::v1::test;

const TAB: Tab = NOTES;

fn open() -> (VisualTestContext, Entity<Shell>) {
    let (mut view, shell) = crate::tests::shell();
    view.update(|w, cx| shell.update(cx, |shell, cx| shell.command(Command::Activate(TAB), w, cx)));
    settle(&mut view);
    (view, shell)
}
fn settle(view: &mut VisualTestContext) {
    // A deferred focus move or scroll needs a second frame.
    for _ in 0..2 {
        view.run_until_parked();
        view.update(|w, cx| w.draw(cx).clear(cx));
    }
}
fn press(view: &mut VisualTestContext, keys: &str) {
    for key in keys.split(' ') {
        view.simulate_keystrokes(key);
        view.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse_with_os(key, view.read(|cx| cx.platform_info().os))
                .unwrap(),
        });
        settle(view);
    }
}
fn text_id(entry: EntryId) -> String {
    entry_id(TAB, entry, "text").to_string()
}
fn texts(view: &VisualTestContext, shell: &Entity<Shell>, section: Section) -> Vec<String> {
    view.read(|cx| {
        shell.read(cx).notes.read(cx)[0]
            .entries(section)
            .iter()
            .map(|entry| entry.text().to_owned())
            .collect()
    })
}
fn entry(view: &VisualTestContext, shell: &Entity<Shell>, section: Section, at: usize) -> EntryId {
    view.read(|cx| shell.read(cx).notes.read(cx)[0].entries(section)[at].id())
}
fn focus(
    view: &mut VisualTestContext,
    shell: &Entity<Shell>,
    pick: impl FnOnce(&View, &App) -> FocusHandle,
) {
    view.update(|w, cx| {
        let handle = pick(&shell.read(cx).views.notes[&TAB], cx);
        w.focus(&handle, cx)
    });
    settle(view);
}

#[test]
fn an_entry_is_edited_in_place_and_escape_restores_it() {
    let (mut view, shell) = open();
    assert_eq!(focused(&mut view), "preview.3");
    let item = entry(&view, &shell, Section::Packing, 1);
    focus(&mut view, &shell, |v, cx| v.handles(item, cx).text);
    press(&mut view, "enter");
    assert_eq!(focused(&mut view), "notes.3.edit");
    press(&mut view, "!");
    // The note already has the change, before anything is confirmed.
    assert_eq!(
        texts(&view, &shell, Section::Packing)[1],
        "Spare batteries!"
    );
    press(&mut view, "enter");
    assert_eq!(focused(&mut view), text_id(item));

    press(&mut view, "enter ? escape");
    assert_eq!(
        texts(&view, &shell, Section::Packing)[1],
        "Spare batteries!"
    );
    assert_eq!(focused(&mut view), text_id(item));
}

#[test]
fn a_peer_edit_replaces_a_pending_deletion_and_becomes_the_escape_baseline() {
    let (mut view, shell) = open();
    let item = entry(&view, &shell, Section::Packing, 1);
    focus(&mut view, &shell, |v, cx| v.handles(item, cx).text);
    for (text, keys) in [
        ("Spare batteries AA", "enter"),
        ("Spare batteries AAA", "! escape"),
    ] {
        press(&mut view, "enter ctrl-a backspace");
        view.update(|_, cx| {
            let notes = shell.read(cx).notes.clone();
            notes.update(cx, |notes, cx| {
                assert!(notes[0].edit(item, text));
                cx.notify()
            });
        });
        settle(&mut view);
        press(&mut view, keys);
        assert_eq!(texts(&view, &shell, Section::Packing)[1], text);
    }
}

#[test]
fn clearing_a_field_removes_an_entry_only_on_enter() {
    let (mut view, shell) = open();
    let before = texts(&view, &shell, Section::Itinerary);
    let first = entry(&view, &shell, Section::Itinerary, 0);
    let second = entry(&view, &shell, Section::Itinerary, 1);
    focus(&mut view, &shell, |v, cx| v.handles(first, cx).text);
    press(&mut view, "enter ctrl-a backspace");
    // Tab goes to Remove, then on to the next entry.
    press(&mut view, "tab");
    assert_eq!(focused(&mut view), "notes.3.remove");
    press(&mut view, "tab");
    assert_eq!(focused(&mut view), text_id(second));
    assert_eq!(texts(&view, &shell, Section::Itinerary), before);

    focus(&mut view, &shell, |v, cx| v.handles(first, cx).text);
    press(&mut view, "enter ctrl-a backspace enter");
    assert_eq!(texts(&view, &shell, Section::Itinerary), before[1..]);
    assert_eq!(focused(&mut view), text_id(second));

    press(&mut view, "enter tab enter");
    assert_eq!(texts(&view, &shell, Section::Itinerary), before[2..]);
}

#[test]
fn items_are_packed_and_added_from_the_keyboard() {
    let (mut view, shell) = open();
    let item = entry(&view, &shell, Section::Packing, 2);
    focus(&mut view, &shell, |v, cx| v.handles(item, cx).packed);
    for packed in [true, false] {
        press(&mut view, "space");
        view.read(|cx| {
            let notes = &shell.read(cx).notes.read(cx)[0];
            assert_eq!(notes.get(item).unwrap().packed(), Some(packed));
        });
    }

    let count = texts(&view, &shell, Section::Packing).len();
    focus(&mut view, &shell, |v, cx| {
        v.add_field(Section::Packing).focus_handle(cx)
    });
    press(&mut view, "enter space enter");
    assert_eq!(texts(&view, &shell, Section::Packing).len(), count);
    // The field stays ready for the next item.
    press(&mut view, "backspace a enter b enter");
    assert_eq!(focused(&mut view), "notes.3.packing.add");
    assert_eq!(texts(&view, &shell, Section::Packing)[count..], ["a", "b"]);
}

#[test]
fn text_still_being_composed_is_not_saved_or_submitted() {
    let (mut view, shell) = open();
    let before = texts(&view, &shell, Section::Itinerary);
    focus(&mut view, &shell, |v, cx| {
        v.add_field(Section::Itinerary).focus_handle(cx)
    });
    view.update(|w, cx| {
        let field = shell.read(cx).views.notes[&TAB].adds[0].clone();
        field.update(cx, |f, cx| {
            f.replace_and_mark_text_in_range(None, "か", None, w, cx)
        })
    });
    view.update(|w, cx| shell.update(cx, |s, cx| s.add_note(TAB, Section::Itinerary, w, cx)));
    assert_eq!(texts(&view, &shell, Section::Itinerary), before);
    press(&mut view, "enter");
    assert_eq!(texts(&view, &shell, Section::Itinerary), before);
}

#[test]
fn text_composed_while_a_peer_edits_the_entry_joins_its_edit() {
    let (mut view, shell) = open();
    let item = entry(&view, &shell, Section::Packing, 0);
    focus(&mut view, &shell, |v, cx| v.handles(item, cx).text);
    press(&mut view, "enter");
    let old = texts(&view, &shell, Section::Packing)[0].clone();
    let compose = |view: &mut VisualTestContext, done: bool| {
        view.update(|w, cx| {
            let field = shell.read(cx).views.notes[&TAB].field.clone();
            field.update(cx, |f, cx| {
                if done {
                    f.unmark_text(w, cx);
                } else {
                    f.replace_and_mark_text_in_range(None, "地図", None, w, cx);
                }
            })
        });
        view.run_until_parked();
    };
    compose(&mut view, false);
    view.update(|_, cx| {
        let notes = shell.read(cx).notes.clone();
        notes.update(cx, |notes, cx| {
            assert!(notes[0].edit(item, &format!("Two: {old}")));
            cx.notify();
        })
    });
    view.run_until_parked();
    compose(&mut view, true);
    let joined = format!("Two: {old}地図");
    assert_eq!(texts(&view, &shell, Section::Packing)[0], joined);
    view.update(|_, cx| {
        let field = &shell.read(cx).views.notes[&TAB].field;
        assert_eq!(field.read(cx).content, joined);
    });
}

#[test]
fn focus_survives_an_entry_removed_in_another_window() {
    let (mut view, shell) = open();
    let item = entry(&view, &shell, Section::Packing, 0);
    for editing in [false, true] {
        let item = if editing {
            entry(&view, &shell, Section::Packing, 0)
        } else {
            item
        };
        focus(&mut view, &shell, |v, cx| v.handles(item, cx).text);
        if editing {
            press(&mut view, "enter");
        }
        view.update(|_, cx| {
            let notes = shell.read(cx).notes.clone();
            notes.update(cx, |notes, cx| {
                assert!(notes[0].remove(item));
                cx.notify()
            })
        });
        settle(&mut view);
        assert_eq!(focused(&mut view), "preview.3");
    }
}

#[test]
fn keyboard_focus_scrolls_into_a_short_pane() {
    let (mut view, shell) = open();
    view.simulate_resize(size(px(1440.), px(320.)));
    settle(&mut view);
    let offset = |view: &VisualTestContext| {
        view.read(|cx| shell.read(cx).views.notes[&TAB].scroll.offset().y)
    };
    assert_eq!(offset(&view), px(0.));
    press(&mut view, "end");
    let end = offset(&view);
    assert!(end < px(0.));
    press(&mut view, "home");
    assert_eq!(offset(&view), px(0.));
    // Itinerary entries, its field, then a checkbox and text for each item.
    let steps = 5 + 1 + 6 * 2 + 1;
    press(&mut view, &vec!["tab"; steps].join(" "));
    assert_eq!(focused(&mut view), "notes.3.packing.add");
    assert!(offset(&view) < px(0.));
}
