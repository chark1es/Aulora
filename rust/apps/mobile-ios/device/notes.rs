//! Notes with the real server. Theo may only read them there, so each check first has Mira
//! give the rights that it needs. It works on a note of its own, so that none finds what
//! another one has left.

use std::{
    env, fs,
    thread::sleep,
    time::{Duration, Instant},
};

use crate::{
    check::{given, open},
    phone::{App, Element, Kind},
    server::{does, leaves_out, lists, once},
};

/// The field with the text of a note.
const TEXT: &str = "Text, with Markdown";
/// See, make, change and delete notes: bits of `Permission` in `aulora-api`.
const RIGHTS: u64 = 0b1111 << 34;
/// From `sections.mjs`: 500 paragraphs.
const LONG: &str = "The whole tour";

/// Theo may do everything with notes, also if an earlier check has taken that away.
fn allow() {
    let args = format!(r#"{{"role": "@notes", "permissions": "{RIGHTS}"}}"#);
    does("mira", "access.set_role_permissions", &args);
    let args = r#"{"user": "@theo", "role": "@notes"}"#;
    does("mira", "access.assign_role", args);
}

/// The app with this note open, to read. `place` is a row of the library that leads to it.
fn read(place: &str, title: &str) -> App {
    let app = lists();
    app.begins(Kind::Row, "Notes").tap();
    app.begins(Kind::Row, place).tap();
    app.begins(Kind::Row, title).tap();
    app
}

/// A new note of Mira's, with the app in its fields. Returns its ID as JSON.
fn write(name: &str, body: &str) -> (App, String) {
    allow();
    let title = once(name);
    let args = format!(r#"{{"title": "{title}", "body": "{body}"}}"#);
    let note = does("mira", "notes.create", &args);
    // It was changed last, so it is at the top.
    let app = read("All notes", &title);
    app.element(Kind::Row, body).wait();
    begin(&app);
    (app, note)
}

/// Nobody taps on the text: the keyboard has to open by itself, with the cursor at the end.
fn begin(app: &App) {
    app.element(Kind::Button, "Edit").tap();
    app.element(Kind::Area, TEXT).wait();
    app.element(Kind::Key, "a").wait();
}

/// Waits until the field has this text.
fn holds(field: &Element, wanted: &str) {
    let begun = Instant::now();
    loop {
        let text = field.text();
        if text == wanted {
            return;
        }
        assert!(
            begun.elapsed() < Duration::from_secs(20),
            "the field holds “{text}”, not “{wanted}”"
        );
        sleep(Duration::from_millis(200));
    }
}

/// Somebody else saves this text over the note with this revision. A new one has 0.
fn changes(note: &str, revision: u32, body: &str) {
    let args = format!(r#"{{"note": {note}, "revision": {revision}, "body": "{body}"}}"#);
    does("mira", "notes.update", &args);
}

/// Theo reads a note, writes in it with a button for Markdown, takes that back, and reads the
/// result.
pub fn writes() {
    let (app, _) = write("Plan", "Bring maps");
    let field = app.element(Kind::Area, TEXT);
    if !leaves_out("type") {
        app.types(" and ropes ");
    }
    let before = field.text();
    app.element(Kind::Button, "Bold").tap();
    holds(&field, &format!("{before}****"));
    app.element(Kind::Button, "Undo").tap();
    holds(&field, &before);
    app.element(Kind::Button, "Bold").tap();
    // Between the marks.
    app.types("now");
    holds(&field, "Bring maps and ropes **now**");
    app.shows("Saved");
    app.element(Kind::Button, "Done").tap();
    app.element(Kind::Row, "Bring maps and ropes now").wait();
}

/// Somebody else writes behind Theo's cursor, which stays where it is. Then both change the
/// same words, and Theo decides.
pub fn two_write() {
    let (app, note) = write("Path", "the lake");
    let field = app.element(Kind::Area, TEXT);
    changes(&note, 0, "the lake is cold");
    holds(&field, "the lake is cold");
    app.types(" path");
    holds(&field, "the lake path is cold");
    app.shows("Saved");

    app.types(" now");
    // Before the pause after which Theo's text is saved. Each of them has saved once so far.
    changes(&note, 2, "the sea");
    let compare = app.element(Kind::Button, "Compare the versions");
    compare.wait();
    assert_eq!(
        field.text(),
        "the lake path now is cold",
        "the field was changed under Theo's hands"
    );
    compare.tap();
    app.begins(Kind::Row, "Added: the sea").wait();
    app.begins(Kind::Row, "Keep mine").tap();
    holds(&field, "the lake path now is cold");
    app.shows("Saved");
}

/// The app is ended while Theo writes. It opens in the same fields, with every word.
pub fn stays() {
    let (app, _) = write("Draft", "one");
    if !leaves_out("type") {
        app.types(" two");
    }
    // The phone writes a text down a moment after the last letter: `WRITE_MS` in
    // `crates/notebook`. The runner can end the app sooner than that, and nobody promises what
    // was typed right before a crash.
    sleep(Duration::from_secs(1));
    let app = open();
    holds(&app.element(Kind::Area, TEXT), "one two");
}

/// The app was ended in the fields of a note, and opens there again. iOS looks for what is on the
/// page before the text has come from the disk, and has to find it all the same. That goes wrong
/// only now and then if both are left to themselves, so the first start holds the disk.
pub fn opens_late() {
    let (app, _) = write("Late", "one");
    if leaves_out("edit") {
        app.element(Kind::Button, "Done").tap();
        app.element(Kind::Row, "one").wait();
    }
    let hold = env::temp_dir().join(once("aulora-hold").replace(' ', "-"));
    fs::write(&hold, "").expect("the runner has a folder of its own");
    let app = App::open_held(&given("AULORA_APP"), &hold.to_string_lossy());
    // The page itself, which has this title with its text and without it.
    app.shows("Edit note");
    let field = app.element(Kind::Area, TEXT);
    let is_early = field.is_there();
    fs::remove_file(&hold).expect("the file is still there");
    assert!(
        !is_early,
        "the text came before anybody had looked, so this shows nothing"
    );
    holds(&field, "one");
    // Now without any help. The app trusts a page after ten seconds, `SETTLED` in
    // `crates/screens`. If it ends sooner, it opens the lists the next time.
    sleep(Duration::from_secs(12));
    holds(&open().element(Kind::Area, TEXT), "one");
}

/// A text grows so long that it scrolls by itself, while Theo types. The focus and the cursor
/// stay, without another tap.
pub fn grows() {
    allow();
    let title = once("Way");
    let body = "along the ridge ".repeat(124);
    let args = format!(r#"{{"title": "{title}", "body": "{body}"}}"#);
    does("mira", "notes.create", &args);
    let app = read("All notes", &title);
    begin(&app);
    if !leaves_out("type") {
        // The border is at 2,000.
        app.types("and down to the lake");
    }
    app.types(" and back");
    let field = app.element(Kind::Area, TEXT);
    holds(&field, &format!("{body}and down to the lake and back"));
    let saved = app.element(Kind::Text, "Saved");
    saved.wait();
    assert!(
        saved.is_in_view(),
        "nobody sees whether a long text is saved"
    );
}

/// Somebody takes the right to see notes away while Theo writes. Only Theo's own words are
/// left, and nothing says that there are notes.
pub fn loses_them() {
    const OWN: &str = "Ask Nora first";
    let (app, _) = write("Hut", "their words");
    app.types(&format!("\n{OWN}"));
    let args = r#"{"user": "@theo", "role": "@notes"}"#;
    does("mira", "access.unassign_role", args);
    app.contains(Kind::Text, OWN).wait();
    let theirs = app.contains(Kind::Text, "their words");
    assert!(!theirs.is_there(), "somebody else's words are still there");
    app.element(Kind::Button, "Copy").wait();
    app.element(Kind::Button, "Discard").tap();
    app.begins(Kind::Row, "lake-path").wait();
    let notes = app.begins(Kind::Row, "Notes");
    assert!(!notes.is_there(), "the workspace still offers notes");
}

/// How much longer a letter may take in a long note than in a short one: one frame at 60
/// pictures a second.
const FRAME: f64 = 1000. / 60.;

/// Prints how much longer a letter takes in a note of 500 paragraphs than in a short one, and
/// fails if that is more than a frame. The time of the test runner itself is in both.
pub fn typing() {
    let per_letter = |app: &App| {
        let words = "along the ridge and down ".repeat(4);
        let begun = Instant::now();
        app.types(&words);
        begun.elapsed().as_secs_f64() * 1000. / words.len() as f64
    };
    let (app, _) = write("Short", "one");
    let short = per_letter(&app);
    let app = read("Trips", LONG);
    begin(&app);
    let long = per_letter(&app);
    println!(
        "measured: a letter takes {long:.0} ms in 500 paragraphs, and {short:.0} ms in one, \
         with the test runner"
    );
    let more = long - short;
    assert!(
        more < FRAME,
        "a letter takes {more:.0} ms more in a long note"
    );
}
