use super::*;
use crate::tests::{press, shell, tree};
use core::prelude::v1::test;

fn at(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

#[test]
fn the_log_stays_bounded_and_says_what_it_dropped() {
    let mut log = Log::new();
    for i in 0..MAX_ENTRIES + 7 {
        log.record(at(1), Level::Info, "sync", &format!("attempt number {i}"));
    }
    assert_eq!(log.entries.len(), MAX_ENTRIES);
    assert_eq!(log.dropped, 7);
    assert_eq!(log.entries[0].message, "attempt number 7");
    assert!(log.report("").contains("7 older entries dropped"));
    log.record(at(2), Level::Error, "sync", &"long words ".repeat(1000));
    assert!(log.entries.back().unwrap().message.chars().count() <= MAX_LENGTH);
    log.record(at(2), Level::Error, "sync", &"x".repeat(100_000));
    assert_eq!(
        log.entries.back().unwrap().message,
        "(one long word removed)"
    );
}

#[test]
fn repeats_are_counted_instead_of_filling_the_log() {
    let mut log = Log::new();
    for second in 0..90 {
        log.record(at(second), Level::Warning, "sync", "offline");
    }
    log.record(at(3700), Level::Warning, "storage", "offline");
    assert_eq!(log.entries.len(), 2);
    assert_eq!(
        log.entries[0].line(),
        "+00:01:29 warning sync: offline (×90)"
    );
    assert_eq!(log.entries[1].line(), "+01:01:40 warning storage: offline");
    log.clear();
    assert!(log.entries.is_empty());
}

#[test]
fn neither_the_log_nor_a_report_keeps_anything_private() {
    let mut log = Log::new();
    log.record(
        at(0),
        Level::Error,
        "sync",
        "GET https://chat.example.com/x: eli@example.com\nBearer abc.def /home/eli/a",
    );
    let stored = log.entries[0].message.clone();
    let report = log.report("Sync offline from chat.example.com");
    for text in [&stored, &report] {
        for private in ["example.com", "eli", "abc.def", "\nBearer"] {
            assert!(!text.contains(private), "{private} in {text}");
        }
    }
    assert!(report.contains("Sync offline from [host]"), "{report}");
}

#[test]
fn a_report_describes_the_panes_without_naming_what_is_open() {
    let (mut v, s) = shell();
    v.update(|w, cx| {
        s.update(cx, |s, cx| s.navigate(GENERAL, w, cx));
        let report = Log::new().report(&s.read(cx).diagnostic_state(w, cx));
        for part in [
            "Panes 2",
            "1, focused:",
            "showing chat/channel",
            "drive/file",
            "Sync sample",
        ] {
            assert!(report.contains(part), "{part} missing in {report}");
        }
        for title in ["general", "roadmap", "Ridgeline", "Eli"] {
            assert!(!report.contains(title), "{title} in {report}");
        }
    });
}

#[test]
fn the_screen_copies_what_it_shows_and_clears_it() {
    let (mut v, s) = shell();
    record(Level::Error, "test", "a distinct failure");
    v.update(|w, cx| s.update(cx, |s, cx| s.run_command("diagnostics", w, cx)));
    v.run_until_parked();
    let tab = v.update(|_, cx| s.read(cx).workspace.current().active());
    let id = |name: &str| format!("{name}.view.{}", tab.0);
    let page = tree(&mut v).to_string();
    assert!(page.contains("a distinct failure"));
    assert_eq!(crate::tests::focused(&mut v), id("diagnostics"));
    for _ in 0..3 {
        press(&mut v, "shift-tab");
    }
    assert_eq!(crate::tests::focused(&mut v), id("diagnostics.copy"));
    let copied = |v: &mut VisualTestContext| {
        press(v, "enter");
        let item = v.update(|_, cx| cx.read_from_clipboard());
        item.and_then(|it| it.text()).unwrap()
    };
    let report = copied(&mut v);
    assert!(report.contains("a distinct failure"), "{report}");
    // One that comes right before Copy has not been on screen yet.
    let report = v.update(|_, cx| {
        let screen = s.read(cx).views.screens[&tab].view();
        let view = screen.downcast::<view::DiagnosticsView>().unwrap();
        view.update(cx, |view, cx| {
            record(Level::Error, "test", "a later failure");
            view.copy(cx);
        });
        cx.read_from_clipboard().and_then(|it| it.text()).unwrap()
    });
    assert!(report.contains("a distinct failure"), "{report}");
    assert!(!report.contains("a later failure"), "{report}");
    v.update(|_, cx| assert_eq!(s.read(cx).feedback.announcement, "Diagnostics copied"));
    // The oldest entry of a full log is on screen as well as in the report.
    for i in 0..MAX_ENTRIES {
        record(Level::Info, "test", format!("filler {i}"));
    }
    v.executor().advance_clock(at(2));
    v.run_until_parked();
    v.update(|w, cx| w.draw(cx).clear(cx));
    let report = copied(&mut v);
    let page = tree(&mut v).to_string();
    let lines: Vec<_> = report.lines().filter(|it| it.contains("filler")).collect();
    assert!(lines.len() > MAX_ENTRIES / 2);
    for line in lines {
        assert!(page.contains(line), "{line} is only in the report");
    }
    press(&mut v, "tab");
    press(&mut v, "tab");
    press(&mut v, "enter");
    assert!(!tree(&mut v).to_string().contains("a distinct failure"));
}
