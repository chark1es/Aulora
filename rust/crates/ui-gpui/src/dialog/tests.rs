use super::*;
use crate::tests::{focused, press, shell, tree};
use core::prelude::v1::test;

/// Asks from the keyboard, as someone who closes a tab with a half-written
/// card does.
fn close(v: &mut VisualTestContext) {
    press(
        v,
        if cfg!(target_os = "macos") {
            "cmd-w"
        } else {
            "ctrl-w"
        },
    );
}

#[test]
fn a_question_is_answered_from_the_keyboard_alone() {
    let (mut v, s) = shell();
    v.update(|w, cx| {
        use_own_dialogs(cx);
        s.update(cx, |s, cx| {
            s.command(Command::Activate(BOARD), w, cx);
            let title = s.views.boards[&BOARD].fields()[1].clone();
            title.update(cx, |f, cx| f.restore("Bring a lamp".into(), cx));
        })
    });
    v.run_until_parked();
    let before = focused(&mut v);
    let open = |v: &mut VisualTestContext| {
        v.update(|w, cx| {
            let tab = s.read(cx).workspace.root().owner(BOARD);
            (tab.is_some(), w.has_active_prompt())
        })
    };

    close(&mut v);
    assert_eq!(open(&mut v), (true, true));
    let page = tree(&mut v);
    let nodes = crate::tests::manifest::controls(&page);
    assert_eq!(nodes["question"]["role"], "AlertDialog");
    assert_eq!(nodes["question"]["label"], "Discard your changes?");
    assert_eq!(nodes["answer.0"]["label"], "Keep editing");
    assert_eq!(nodes["answer.1"]["label"], "Discard");
    assert_eq!(nodes["background"]["role_description"], "hidden");
    // Tab stays inside, and the shell's own keys wait.
    assert_eq!(focused(&mut v), "answer.0");
    for (key, expected) in [
        ("tab", "answer.1"),
        ("tab", "answer.0"),
        ("shift-tab", "answer.1"),
        ("left", "answer.0"),
        ("f6", "answer.0"),
    ] {
        press(&mut v, key);
        assert_eq!(focused(&mut v), expected, "{key}");
    }
    close(&mut v);
    assert_eq!(open(&mut v), (true, true));
    for safe in ["escape", "enter"] {
        press(&mut v, safe);
        assert_eq!(open(&mut v), (true, false), "{safe}");
        assert_eq!(focused(&mut v), before);
        close(&mut v);
        assert_eq!(focused(&mut v), "answer.0");
    }
    press(&mut v, "tab");
    press(&mut v, "enter");
    assert_eq!(open(&mut v), (false, false));
}

#[test]
fn the_question_keeps_the_keyboard_when_the_shell_moves_focus() {
    let (mut v, s) = shell();
    v.update(|w, cx| {
        use_own_dialogs(cx);
        let answers = [PromptButton::cancel("Cancel"), PromptButton::new("Go")];
        let answer = w.prompt(PromptLevel::Warning, "Go?", None, &answers, cx);
        // Dropping the answer would withdraw the question.
        cx.spawn(async move |_| {
            let _ = answer.await;
        })
        .detach();
        w.focus(&s.read(cx).search.focus_handle(cx), cx);
    });
    v.run_until_parked();
    v.update(|w, cx| w.draw(cx).clear(cx));
    assert_eq!(focused(&mut v), "answer.0");
    // The menu bar isn't behind the question, but its commands wait as well.
    let tabs = |cx: &App| s.read(cx).open_tabs();
    let before = v.update(|_, cx| tabs(cx));
    v.update(|w, cx| s.update(cx, |s, cx| s.run_command("close-tab", w, cx)));
    v.run_until_parked();
    v.update(|_, cx| assert_eq!(tabs(cx), before));
    // Except for the microphone.
    v.update(|w, cx| s.update(cx, |s, cx| s.run_command("mute", w, cx)));
    v.update(|_, cx| assert!(s.read(cx).call_state(cx).muted));
}
