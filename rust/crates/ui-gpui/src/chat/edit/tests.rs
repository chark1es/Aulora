use super::*;
use crate::tests::{focused, press, shell, tree, type_text};
use core::prelude::v1::test;

fn put(field: &Entity<input::TextInput>, text: &str, cx: &mut App) {
    field.update(cx, |f, cx| f.restore(text.to_owned().into(), cx));
}

/// Sends a reply in the active tab, then leaves a draft and another reply.
fn sent(s: &mut Shell, cx: &mut Context<Shell>) -> (Tab, drafts::DraftKey, usize) {
    let tab = s.workspace.current().active();
    let key = s.views.editors[&tab].draft;
    put(&s.editor(tab).clone(), "Sent here", cx);
    s.set_reply(tab, Some("> Theo Park: Maps\n".into()), cx);
    s.send_message(tab, cx);
    put(&s.editor(tab).clone(), "Draft", cx);
    s.set_reply(tab, Some("> Liv Chen: Next\n".into()), cx);
    (tab, key, s.views.local_history[&key].messages().len() - 1)
}

/// Where focus goes when an edit of the last message closes.
fn closed_focus(s: &Shell, tab: Tab) -> String {
    if s.views.routes[&tab] == DESIGN {
        s.views.timelines[&tab]
            .rows
            .last()
            .unwrap()
            .base
            .to_string()
    } else {
        view_id(tab, "local-history").to_string()
    }
}

fn body(s: &Shell, key: drafts::DraftKey, index: usize) -> &str {
    &s.views.local_history[&key].messages()[index].body
}

#[test]
fn every_conversation_edits_its_sent_message_from_the_keyboard() {
    let routes: Vec<_> = [THEO, GENERAL, DESIGN]
        .into_iter()
        .chain((11..=17).map(Tab))
        .collect();
    assert_eq!(routes.len(), aulora_chat::DIRECTORY.len());
    let (mut v, shell) = shell();
    for route in routes {
        let (tab, key, index) = v.update(|w, cx| {
            shell.update(cx, |s, cx| {
                s.navigate(route, w, cx);
                sent(s, cx)
            })
        });
        v.run_until_parked();
        // Back over Cancel reply, Copy message and Reply.
        for _ in 0..4 {
            v.simulate_keystrokes("shift-tab");
        }
        assert!(focused(&mut v).ends_with(".Edit message"), "{route:?}");
        press(&mut v, "enter");
        assert_eq!(focused(&mut v), view_id(tab, "composer.edit").to_string());
        type_text(&mut v, "x");
        // A held Enter repeats without a release. X11 reports each repeat as
        // a new press. Then it is pressed again.
        v.simulate_keystrokes("enter enter enter");
        press(&mut v, "enter");
        press(&mut v, "enter");
        let target = v.update(|_, cx| closed_focus(shell.read(cx), tab));
        assert_eq!(focused(&mut v), target);
        v.update(|_, cx| {
            let s = shell.read(cx);
            assert_eq!(s.views.local_history[&key].messages().len(), index + 1);
            assert_eq!(body(s, key, index), "> Theo Park: Maps\nSent herex");
            assert!(s.views.edits.is_empty());
            assert_eq!(s.editor(tab).read(cx).content, "Draft");
            assert_eq!(s.views.replies[&key], "> Liv Chen: Next\n");
            assert!(s.message_matches(route, "herex").is_some());
            // Sample rows never offer Edit, whoever wrote them.
            let samples = if route == DESIGN { 0 } else { index };
            for row in 0..samples {
                let weak = shell.downgrade();
                assert!(s.edit_action(tab, row, weak, "row".into()).is_none());
            }
        });
    }
}

#[test]
fn a_design_edit_updates_its_row_and_leaves_the_samples_alone() {
    let (mut v, shell) = shell();
    v.update(|w, cx| {
        shell.update(cx, |s, cx| {
            let (tab, key, index) = sent(s, cx);
            let row = s.messages.len() + index;
            // Eli's own sample row is not a sent message.
            assert_eq!(PEOPLE[s.design_message(998).unwrap().author].1, "Eli Rowan");
            s.start_edit(tab, key, 998, w, cx);
            assert!(s.views.edits.is_empty());
            // An older row above doesn't move the edit to another message.
            s.start_edit(tab, key, index, w, cx);
            s.reader_message(false, cx);
            let fields: Vec<_> = s.edit_fields(tab).cloned().collect();
            assert_eq!(fields[0].read(cx).content, "> Theo Park: Maps");
            put(&fields[0], "", cx);
            put(&fields[1], "Switchbacks", cx);
            s.save_edit(tab, key, w, cx);
            assert_eq!(s.design_message(row + 1).unwrap().body, "Switchbacks");
            let timeline = &s.views.timelines[&tab];
            assert!(timeline.rows[row + 1].label.ends_with("Switchbacks"));
            assert_eq!(timeline.list.item_count(), s.design_len());
        })
    });
}

#[test]
fn blank_text_is_refused_and_escape_keeps_the_message() {
    let (mut v, shell) = shell();
    let (tab, key, index) = v.update(|w, cx| {
        shell.update(cx, |s, cx| {
            s.navigate(GENERAL, w, cx);
            let (tab, key, index) = sent(s, cx);
            s.start_edit(tab, key, index, w, cx);
            let text = s.edit_fields(tab).last().unwrap().clone();
            put(&text, "  ", cx);
            (tab, key, index)
        })
    });
    v.run_until_parked();
    press(&mut v, "enter");
    assert_eq!(focused(&mut v), view_id(tab, "composer.edit").to_string());
    let save = view_id(tab, "Save edit").to_string();
    let frame = tree(&mut v);
    let nodes = frame["nodes"].as_object().unwrap();
    let save = nodes
        .values()
        .find(|node| node["aria"]["tooltip"] == save.as_str())
        .unwrap();
    assert_eq!(save["aria"]["role_description"], "disabled");
    press(&mut v, "escape");
    let target = v.update(|_, cx| closed_focus(shell.read(cx), tab));
    assert_eq!(focused(&mut v), target);
    v.update(|_, cx| {
        let s = shell.read(cx);
        assert!(s.views.edits.is_empty());
        assert_eq!(body(s, key, index), "> Theo Park: Maps\nSent here");
    });
}

#[test]
fn saving_without_a_change_closes_silently() {
    for route in [GENERAL, DESIGN] {
        let (mut v, shell) = shell();
        let (tab, key, index) = v.update(|w, cx| {
            shell.update(cx, |s, cx| {
                s.navigate(route, w, cx);
                let (tab, key, index) = sent(s, cx);
                s.start_edit(tab, key, index, w, cx);
                (tab, key, index)
            })
        });
        v.run_until_parked();
        v.simulate_keystrokes("enter enter");
        press(&mut v, "enter");
        let target = v.update(|_, cx| closed_focus(shell.read(cx), tab));
        assert_eq!(focused(&mut v), target);
        v.update(|_, cx| {
            let s = shell.read(cx);
            assert!(s.views.edits.is_empty());
            // Still the send's announcement.
            assert_eq!(s.feedback.announcement, "Message added");
            let history = &s.views.local_history[&key];
            assert_eq!((history.edits(), history.messages().len()), (0, index + 1));
            assert_eq!(s.editor(tab).read(cx).content, "Draft");
            assert_eq!(s.views.replies[&key], "> Liv Chen: Next\n");
        });
    }
}

#[test]
fn an_edit_stays_with_its_conversation_and_server() {
    let (mut v, shell) = shell();
    v.update(|w, cx| {
        shell.update(cx, |s, cx| {
            s.navigate(GENERAL, w, cx);
            let (tab, key, index) = sent(s, cx);
            s.start_edit(tab, key, index, w, cx);
            put(&s.edit_fields(tab).last().unwrap().clone(), "Edited", cx);

            // Unsaved text is not dropped for another row.
            put(&s.editor(tab).clone(), "Second", cx);
            s.set_reply(tab, None, cx);
            s.send_message(tab, cx);
            s.start_edit(tab, key, index + 1, w, cx);
            assert_eq!(
                s.edit_fields(tab).last().unwrap().read(cx).content,
                "Edited"
            );

            s.navigate(THEO, w, cx);
            assert!(s.edit_panel(tab, w, cx).is_none());
            // A button drawn before the tab moved on does nothing.
            s.start_edit(tab, key, index + 1, w, cx);
            assert_eq!(s.views.edits.len(), 1);
            let theo = s.views.local_history[&(0, THEO)].messages().to_vec();

            s.switch_server(1, w, cx);
            s.navigate(GENERAL, w, cx);
            let other = s.views.local_history[&(1, GENERAL)].messages().to_vec();
            s.save_edit(tab, key, w, cx);
            assert_eq!(body(s, key, index), "> Theo Park: Maps\nEdited");
            assert_eq!(body(s, key, index + 1), "Second");
            assert_eq!(s.views.local_history[&(0, THEO)].messages(), theo);
            assert_eq!(s.views.local_history[&(1, GENERAL)].messages(), other);
        })
    });
}
