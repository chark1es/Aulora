use super::*;
use crate::tests::{press, shell};
use core::prelude::v1::test;

const CLOSE: &str = if cfg!(target_os = "macos") {
    "cmd-w"
} else {
    "ctrl-w"
};

/// The field for a new card, entry or appointment.
fn field(s: &Shell, tab: Tab) -> Entity<input::TextInput> {
    match s.views.routes[&tab] {
        BOARD => s.views.boards[&tab].fields()[1].clone(),
        NOTES => s.views.notes[&tab].fields()[1].clone(),
        _ => s.views.schedules[&tab].fields()[1].clone(),
    }
}
fn put(field: &Entity<input::TextInput>, text: &'static str, cx: &mut App) {
    field.update(cx, |f, cx| f.restore(text.into(), cx));
}
fn answer(v: &mut VisualTestContext, button: &str) {
    v.simulate_prompt_answer(button);
    v.run_until_parked();
    assert!(!v.has_pending_prompt(), "asked more than once");
}
fn is_open(v: &mut VisualTestContext, s: &Entity<Shell>, tab: Tab) -> bool {
    v.update(|_, cx| s.read(cx).workspace.root().owner(tab).is_some())
}

/// Closes the active tab, which has unsaved work, in both ways.
fn check_close(v: &mut VisualTestContext, s: &Entity<Shell>, tab: Tab) {
    v.update(|_, cx| assert!(s.read(cx).unsaved(cx)));
    press(v, CLOSE);
    assert!(v.has_pending_prompt());
    press(v, CLOSE);
    answer(v, "Keep editing");
    assert!(is_open(v, s, tab));
    press(v, CLOSE);
    answer(v, "Discard");
    assert!(!is_open(v, s, tab));
    v.update(|_, cx| assert!(!s.read(cx).unsaved(cx)));
}

#[test]
fn a_tab_with_an_unfinished_form_asks_before_it_closes() {
    for route in [BOARD, NOTES, CALENDAR] {
        let (mut v, s) = shell();
        let tab = v.update(|w, cx| {
            s.update(cx, |s, cx| {
                s.visit(route, false, false, false, w, cx);
                let tab = s.workspace.current().active();
                if route == BOARD {
                    // A filter is no work.
                    put(&s.views.boards[&tab].fields()[0].clone(), "maps", cx);
                }
                assert!(!s.unsaved(cx));
                put(&field(s, tab), "Bring a lamp", cx);
                tab
            })
        });
        v.run_until_parked();
        check_close(&mut v, &s, tab);
    }
}

/// An answer to something else than what is in the tab by then.
#[test]
fn a_tab_that_changed_while_it_asked_asks_again() {
    let (mut v, s) = shell();
    let write = |v: &mut VisualTestContext, text: &'static str| {
        v.update(|_, cx| s.update(cx, |s, cx| put(&field(s, BOARD), text, cx)));
        v.run_until_parked();
    };
    v.update(|w, cx| s.update(cx, |s, cx| s.command(Command::Activate(BOARD), w, cx)));
    v.run_until_parked();
    write(&mut v, "Bring a lamp");
    press(&mut v, CLOSE);
    // Such as from a change that arrives, since the keyboard is in the question.
    write(&mut v, "Bring two lamps");
    v.simulate_prompt_answer("Discard");
    v.run_until_parked();
    assert!(is_open(&mut v, &s, BOARD) && v.has_pending_prompt());
    answer(&mut v, "Keep editing");
    // With nothing left to lose, the answer is enough.
    press(&mut v, CLOSE);
    write(&mut v, "");
    answer(&mut v, "Discard");
    assert!(!is_open(&mut v, &s, BOARD));
}

#[test]
fn a_message_edit_counts_also_after_its_tab_has_moved_on() {
    let (mut v, s) = shell();
    v.update(|w, cx| {
        s.update(cx, |s, cx| {
            s.navigate(GENERAL, w, cx);
            put(&s.editor(DESIGN).clone(), "Sent", cx);
            s.send_message(DESIGN, cx);
            let key = (0, GENERAL);
            let index = s.views.local_history[&key].messages().len() - 1;
            s.start_edit(DESIGN, key, index, w, cx);
            assert!(!s.unsaved(cx), "nothing has changed yet");
            let text = s.edit_fields(DESIGN).last().unwrap().clone();
            put(&text, "Sent twice", cx);
            // A draft belongs to its conversation, which outlives the tab.
            put(&s.editor(DESIGN).clone(), "Later", cx);
        })
    });
    v.run_until_parked();
    v.update(|w, cx| s.update(cx, |s, cx| s.navigate(THEO, w, cx)));
    v.run_until_parked();
    check_close(&mut v, &s, DESIGN);
    // Quitting would lose the draft, though.
    v.update(|w, cx| {
        assert!(s.read(cx).unsent());
        s.update(cx, |s, cx| s.visit(GENERAL, false, false, false, w, cx));
    });
    // A new field reports its changes from the next update on.
    v.run_until_parked();
    v.update(|_, cx| {
        let shell = s.read(cx);
        let field = shell.editor(shell.workspace.current().active()).clone();
        assert_eq!(field.read(cx).content, "Later");
        put(&field, "", cx);
    });
    v.run_until_parked();
    v.update(|_, cx| assert!(!s.read(cx).unsent()));
}

#[test]
fn a_window_from_the_tray_goes_on_where_the_last_one_left_off() {
    let (mut v, parked) = shell();
    let find = |s: &Shell, wanted: (usize, Tab)| {
        let tabs = s.open_tabs().into_iter();
        let mut tabs = tabs.filter(|(on, tab)| (*on, s.views.routes[tab]) == wanted);
        tabs.next().unwrap().1
    };
    v.update(|w, cx| {
        parked.update(cx, |s, cx| {
            s.join_desktop(None, cx);
            put(&field(s, BOARD), "Bring a lamp", cx);
            s.switch_server(1, w, cx);
            s.visit(NOTES, false, false, false, w, cx);
            put(&field(s, find(s, (1, NOTES))), "Tent pegs", cx);
            s.switch_server(0, w, cx);
            s.command(Command::Close(THEO), w, cx);
            s.call_key(true, cx);
        })
    });
    v.run_until_parked();
    let window = v.cx.open_window(size(px(1440.), px(900.)), Shell::new);
    window
        .update(&mut v.cx, |s, w, cx| {
            s.join_desktop(Some(&parked), cx);
            assert_eq!(s.take_over(&parked, w, cx), [""; 0]);
            let routes = |s: &Shell| -> Vec<_> {
                let tabs = s.open_tabs().into_iter();
                tabs.map(|(on, tab)| (on, s.views.routes[&tab])).collect()
            };
            assert_eq!(routes(s), routes(parked.read(cx)));
            for (at, text) in [((0, BOARD), "Bring a lamp"), ((1, NOTES), "Tent pegs")] {
                let field = field(s, find(s, at));
                assert_eq!(field.read(cx).content, text);
            }
            assert!(s.unsaved(cx) && s.call_state(cx).muted);
            s.reopen_tab(w, cx);
            let tab = s.workspace.current().active();
            assert_eq!(s.views.routes[&tab], THEO);
        })
        .unwrap();
}
