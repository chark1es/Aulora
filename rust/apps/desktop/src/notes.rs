//! The pages of Notes in a real window. The test plays the server.
use crate::{
    chat::tests::Stage,
    desktop::tests::{compose, type_in},
};
use aulora_account::fixtures::{id, workspace};
use aulora_api::{
    Server,
    access::{Permission, Permissions},
    notes::{Note, NoteSummary, RevisionAction, RevisionEntry},
};
use gpui::TestAppContext;
use serde_json::{Value, json};

fn summary(name: &str, title: &str, revision: i64) -> NoteSummary {
    NoteSummary {
        id: id(name),
        folder: Some(id("trips")),
        title: title.into(),
        preview: "What to bring".into(),
        tags: vec![],
        creator: id("mira"),
        last_editor: id("mira"),
        created_at: 0,
        updated_at: revision,
        revision,
        archived: false,
        damaged: false,
    }
}

/// What the workspace is to Mira, with all rights to its notes or none.
fn place(stage: &Stage, head: i64, rights: &[Permission], cx: &mut TestAppContext) {
    let mut place = workspace(&[], &[]);
    place["workspace"]["addons"] = json!(["notes"]);
    place["access"]["me"]["permissions"] = json!(Permissions::of(rights));
    stage.snapshot("workspace", head, place, cx);
}

/// Mira's window shows the library of a workspace with these notes.
fn library(notes: &[NoteSummary], cx: &mut TestAppContext) -> Stage {
    let mut stage = Stage::new(cx);
    let all = [
        Permission::ViewNotes,
        Permission::CreateNotes,
        Permission::EditNotes,
        Permission::DeleteNotes,
    ];
    place(&stage, 2, &all, cx);
    stage.go("notes", cx);
    // Only now somebody needs it.
    stage.wait("the stream of the notes", cx, |this, _| {
        let own = |frame: &Value| frame["type"] == "subscribe" && frame["stream"] == "notes";
        this.frames.iter().any(own)
    });
    let folder = json!({"id": "trips", "parent": null, "name": "Trips", "position": 0});
    let library = json!({"folders": [folder], "tags": [], "notes": notes, "next": null});
    stage.snapshot("notes", 10, library, cx);
    stage.wait("the library", cx, |this, cx| {
        this.page(cx).contains("Folders and tags")
    });
    stage
}

/// Tells the server's answer to the last command with this name.
fn done(stage: &Stage, name: &str, output: Value, cx: &mut TestAppContext) {
    let op = stage.left(name).last().expect("a command")["op"].clone();
    let op = id(op.as_str().unwrap());
    stage.hear(Server::Done { op, output }, cx);
}

/// From the library into a note, writing in it, saving it, and back through its history.
#[gpui::test]
fn a_note_is_written_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let notes = [summary("a", "Autumn trip", 2), summary("b", "Accounts", 1)];
    let mut stage = library(&notes, cx);
    let page = stage.page(cx);
    for words in ["Autumn trip", "Accounts", "Trips, 2 notes", "Search notes"] {
        assert!(page.contains(words), "{words} in {page}");
    }
    // The first press shows where the list is, and the note that changed last is on top.
    stage.press("down enter", cx);
    let note = Note {
        summary: summary("a", "Autumn trip", 2),
        body: "maps\n\n- [ ] water".into(),
    };
    stage.answer("notes.note", &json!(note), cx);
    stage.wait("the text", cx, |this, cx| this.page(cx).contains("water"));
    stage.tab_to("Edit", cx);
    stage.press("enter", cx);
    type_in(stage.window, "rope, ", cx);
    let save = if cfg!(target_os = "macos") {
        "cmd-s"
    } else {
        "ctrl-s"
    };
    stage.press(save, cx);
    stage.wait("the save", cx, |this, _| {
        !this.left("notes.update").is_empty()
    });
    let sent = &stage.left("notes.update")[0]["args"];
    assert_eq!(sent["body"], "rope, maps\n\n- [ ] water");
    assert_eq!(sent["revision"], 2);
    done(&stage, "notes.update", json!(3), cx);
    assert!(stage.page(cx).contains("\"Saved\""));
    stage.tab_to("Done", cx);
    stage.press("enter", cx);
    let page = stage.page(cx);
    assert!(page.contains("rope, maps") && page.contains("CheckBox"));
    stage.tab_to("History", cx);
    stage.press("enter", cx);
    let entry = |number, action| RevisionEntry {
        number,
        actor: id("mira"),
        action,
        at: 0,
    };
    let entries = [
        entry(3, RevisionAction::Updated),
        entry(1, RevisionAction::Created),
    ];
    stage.answer("notes.history", &json!(entries), cx);
    let page = stage.page(cx);
    assert!(page.contains("Changed by ") && page.contains("Created by "));
    stage.press("escape", cx);
    assert!(!stage.page(cx).contains("Created by "));
}

#[gpui::test]
fn the_list_is_sorted_with_the_keyboard_and_says_so(cx: &mut TestAppContext) {
    let notes = [summary("a", "Rope", 2), summary("b", "Accounts", 1)];
    let mut stage = library(&notes, cx);
    assert!(stage.page(cx).contains("Sort by"));
    stage.tab_to("Title (A–Z)", cx);
    stage.press("enter", cx);
    assert!(
        stage
            .page(cx)
            .contains("The notes are in the order of their titles.")
    );
    // The keyboard is still there, for whoever wants another one.
    assert_eq!(stage.focused(cx), "Title (A–Z)");
    stage.tab_to("All notes", cx);
    stage.press("down enter", cx);
    stage.wait("the first note", cx, |this, _| {
        this.question("notes.note").is_some()
    });
    assert_eq!(stage.question("notes.note").unwrap()["note"], "b");
    // One note has no order.
    stage.go("notes", cx);
    let gone = json!({"id": "a", "note": null});
    let event = Server::Event {
        stream: "notes".into(),
        seq: 11,
        kind: "note".into(),
        data: Some(gone),
    };
    stage.hear(event, cx);
    assert!(!stage.page(cx).contains("Sort by"));
}

/// Two thousand notes, of which only those in view are in the page.
#[gpui::test]
fn a_long_library_draws_only_what_is_in_view(cx: &mut TestAppContext) {
    let notes: Vec<_> = (0..2000)
        .map(|at| summary(&format!("n{at}"), &format!("Note {at}."), at + 1))
        .collect();
    let stage = library(&notes, cx);
    let page = stage.page(cx);
    assert!(page.contains("Note 1999.") && !page.contains("Note 1000."));
    stage.press("end", cx);
    let page = stage.page(cx);
    assert!(page.contains("Note 0.") && !page.contains("Note 1999."));
}

#[gpui::test]
fn whoever_listens_to_the_library_hears_why_it_shows_nothing(cx: &mut TestAppContext) {
    let stage = library(&[], cx);
    assert!(stage.reads("There is no note here.", cx));
    place(&stage, 3, &[], cx);
    assert!(stage.reads("You can’t see any notes here.", cx));
    assert!(!stage.reads("There is no note here.", cx));
}

#[gpui::test]
fn whoever_listens_to_a_note_hears_what_is_said_about_it(cx: &mut TestAppContext) {
    let mut stage = library(&[summary("a", "Autumn trip", 2)], cx);
    stage.press("down enter", cx);
    let note = |revision, body: &str| Note {
        summary: summary("a", "Autumn trip", revision),
        body: body.into(),
    };
    stage.answer("notes.note", &json!(note(2, "")), cx);
    stage.wait("the note", cx, |this, cx| {
        this.reads("This note is empty.", cx)
    });
    assert!(stage.page(cx).contains("Trips · Last changed by "));
    stage.tab_to("Details", cx);
    stage.press("enter", cx);
    let readers = "Everyone in the workspace who may see notes can read this note.";
    assert!(stage.reads(readers, cx));
    stage.tab_to("History", cx);
    stage.press("enter", cx);
    assert!(stage.reads("The last 100 changes are kept.", cx));
    // Somebody else changes the text that Mira is changing.
    stage.press("escape", cx);
    stage.tab_to("Edit", cx);
    stage.press("enter", cx);
    type_in(stage.window, "mine", cx);
    let change = json!({"id": "a", "note": summary("a", "Autumn trip", 3)});
    let stream = "notes".into();
    let (seq, kind, data) = (11, "note".into(), Some(change));
    stage.hear(
        Server::Event {
            stream,
            seq,
            kind,
            data,
        },
        cx,
    );
    stage.answer("notes.note", &json!(note(3, "theirs")), cx);
    let page = stage.page(cx);
    for words in [
        "Someone else has changed this meanwhile.",
        "Not saved: someone else has changed the same text.",
        "Removed: mine",
        "Added: theirs",
    ] {
        assert!(page.contains(words), "{words} in {page}");
    }
    // Whoever takes their change back goes on with what the other one wrote.
    stage.press("backspace backspace backspace backspace", cx);
    assert!(!stage.page(cx).contains("Someone else has changed this"));
    type_in(stage.window, "!", cx);
    let save = if cfg!(target_os = "macos") {
        "cmd-s"
    } else {
        "ctrl-s"
    };
    stage.press(save, cx);
    stage.wait("the save", cx, |this, _| {
        !this.left("notes.update").is_empty()
    });
    let sent = &stage.left("notes.update")[0]["args"];
    let body = sent["body"].as_str().unwrap();
    assert!(body.contains("theirs") && body.contains('!'), "{body}");
    assert_eq!(sent["revision"], 3);
}

/// Whoever writes Japanese pauses while they choose a word.
#[gpui::test]
fn a_word_goes_to_everybody_only_once_it_is_chosen(cx: &mut TestAppContext) {
    let mut stage = library(&[summary("a", "Autumn trip", 2)], cx);
    stage.press("down enter", cx);
    let note = |revision, body: &str| Note {
        summary: summary("a", "Autumn trip", revision),
        body: body.into(),
    };
    stage.answer("notes.note", &json!(note(2, "maps")), cx);
    stage.wait("the text", cx, |this, cx| this.page(cx).contains("maps"));
    stage.tab_to("Edit", cx);
    stage.press("enter", cx);
    let pause = |cx: &mut TestAppContext| {
        // Longer than it takes until something is saved by itself.
        let time = std::time::Duration::from_millis(1_700);
        std::thread::sleep(time);
        cx.executor().advance_clock(time);
        cx.run_until_parked();
    };
    compose(stage.window, Some("ろーぷ"), cx);
    pause(cx);
    stage.wait("the store", cx, |_, _| true);
    assert!(stage.left("notes.update").is_empty());
    // Somebody else adds something meanwhile.
    let change = json!({"id": "a", "note": summary("a", "Autumn trip", 3)});
    let event = Server::Event {
        stream: "notes".into(),
        seq: 11,
        kind: "note".into(),
        data: Some(change),
    };
    stage.hear(event, cx);
    stage.answer("notes.note", &json!(note(3, "maps and water")), cx);
    compose(stage.window, Some("ロープ"), cx);
    pause(cx);
    stage.wait("the store", cx, |_, _| true);
    assert!(stage.left("notes.update").is_empty());
    compose(stage.window, None, cx);
    pause(cx);
    stage.wait("the save", cx, |this, _| {
        !this.left("notes.update").is_empty()
    });
    let sent = &stage.left("notes.update")[0]["args"];
    assert_eq!(sent["body"], "ロープmaps and water");
    assert_eq!(sent["revision"], 3);
}

/// Somebody else puts something at the place where a word is still being composed. Nobody meant the
/// two together, so they aren't saved like that.
#[gpui::test]
fn a_word_where_somebody_else_has_written_is_a_question(cx: &mut TestAppContext) {
    let mut stage = library(&[summary("a", "Autumn trip", 2)], cx);
    stage.press("down enter", cx);
    let note = |revision, title: &str, body: &str| Note {
        summary: summary("a", title, revision),
        body: body.into(),
    };
    let first = note(2, "Autumn trip", "maps");
    stage.answer("notes.note", &json!(first), cx);
    stage.wait("the text", cx, |this, cx| this.page(cx).contains("maps"));
    stage.tab_to("Edit", cx);
    stage.press("enter", cx);
    compose(stage.window, Some("ロープ"), cx);
    let change = json!({"id": "a", "note": summary("a", "Autumn trip", 3)});
    let event = Server::Event {
        stream: "notes".into(),
        seq: 11,
        kind: "note".into(),
        data: Some(change),
    };
    stage.hear(event, cx);
    let second = note(3, "Autumn trip", "boots, maps");
    stage.answer("notes.note", &json!(second), cx);
    compose(stage.window, None, cx);
    let page = stage.page(cx);
    for words in [
        "Someone else has changed this meanwhile.",
        "Removed: ロープmaps",
        "Added: boots, maps",
    ] {
        assert!(page.contains(words), "{words} in {page}");
    }
    let time = std::time::Duration::from_millis(1_700);
    std::thread::sleep(time);
    cx.executor().advance_clock(time);
    cx.run_until_parked();
    stage.wait("the store", cx, |_, _| true);
    assert!(stage.left("notes.update").is_empty());
}

/// Two people rename one note, and its text is the same in both.
#[gpui::test]
fn whoever_chooses_between_two_titles_can_read_both(cx: &mut TestAppContext) {
    let mut stage = library(&[summary("a", "Room 10", 2)], cx);
    stage.press("down enter", cx);
    let note = |revision, title: &str| Note {
        summary: summary("a", title, revision),
        body: "maps".into(),
    };
    stage.answer("notes.note", &json!(note(2, "Room 10")), cx);
    stage.wait("the text", cx, |this, cx| this.page(cx).contains("maps"));
    stage.tab_to("Edit", cx);
    stage.press("enter", cx);
    stage.tab_to("Title", cx);
    type_in(stage.window, "Large ", cx);
    let change = json!({"id": "a", "note": summary("a", "Room 12", 3)});
    let event = Server::Event {
        stream: "notes".into(),
        seq: 11,
        kind: "note".into(),
        data: Some(change),
    };
    stage.hear(event, cx);
    stage.answer("notes.note", &json!(note(3, "Room 12")), cx);
    let page = stage.page(cx);
    assert!(page.contains("Take theirs"), "{page}");
    assert!(page.contains("“Room 12” in their version"), "{page}");
    // Nothing says that the text differs.
    assert!(!page.contains("Removed: ") && !page.contains("Added: "));
}

#[gpui::test]
fn a_note_that_someone_may_not_see_any_more_says_only_that(cx: &mut TestAppContext) {
    let mut stage = library(&[summary("a", "Autumn trip", 2)], cx);
    stage.press("down enter", cx);
    let note = Note {
        summary: summary("a", "Autumn trip", 2),
        body: "bring maps".into(),
    };
    stage.answer("notes.note", &json!(note), cx);
    stage.wait("the text", cx, |this, cx| {
        this.page(cx).contains("bring maps")
    });
    place(&stage, 3, &[], cx);
    assert!(stage.reads(
        "This note doesn’t exist, or you can’t open it any more.",
        cx
    ));
    let page = stage.page(cx);
    assert!(!page.contains("bring maps") && !page.contains("Autumn trip"));
}

/// The same note beside itself. Both fields hold the whole text, so an older one in the
/// second pane would take the place of what was typed in the first.
#[gpui::test]
fn a_note_in_two_panes_keeps_what_is_typed_in_both(cx: &mut TestAppContext) {
    let mut stage = library(&[summary("a", "Autumn trip", 2)], cx);
    stage.press("down enter", cx);
    let note = Note {
        summary: summary("a", "Autumn trip", 2),
        body: "maps".into(),
    };
    stage.answer("notes.note", &json!(note), cx);
    stage.wait("the text", cx, |this, cx| this.page(cx).contains("maps"));
    stage.tab_to("Edit", cx);
    stage.press("enter", cx);
    let beside = if cfg!(target_os = "macos") {
        "cmd-\\"
    } else {
        "ctrl-\\"
    };
    stage.press(beside, cx);
    let field = "Text, with Markdown";
    let focus = |stage: &Stage, cx: &mut TestAppContext| {
        let page: Value = serde_json::from_str(&stage.page(cx)).unwrap();
        page["gpui_focus"].as_str().unwrap_or_default().to_owned()
    };
    stage.tab_to(field, cx);
    let second = focus(&stage, cx);
    // Now the other one has a view of its own, with the text as it was.
    stage.press("f6", cx);
    assert_eq!(stage.focused(cx), field);
    assert_ne!(focus(&stage, cx), second);
    type_in(stage.window, "rope, ", cx);
    stage.press("f6", cx);
    assert_eq!(focus(&stage, cx), second);
    type_in(stage.window, "boots, ", cx);
    stage.press("f6", cx);
    type_in(stage.window, "water, ", cx);
    let save = if cfg!(target_os = "macos") {
        "cmd-s"
    } else {
        "ctrl-s"
    };
    stage.press(save, cx);
    stage.wait("the save", cx, |this, _| {
        !this.left("notes.update").is_empty()
    });
    let sent = &stage.left("notes.update")[0]["args"]["body"];
    // Each caret stayed behind what was typed in front of it.
    assert_eq!(sent, "boots, rope, water, maps");
}

/// Two people rename one folder. The second one hears of the first before anything is sent.
#[gpui::test]
fn a_folder_that_somebody_else_renamed_is_asked_about(cx: &mut TestAppContext) {
    let mut stage = library(&[summary("a", "Autumn trip", 2)], cx);
    stage.tab_to("Trips, 1 note", cx);
    stage.press("enter", cx);
    stage.tab_to("Rename", cx);
    stage.press("enter", cx);
    type_in(stage.window, "Long ", cx);
    let folder = json!({
        "id": "trips", "parent": null, "name": "Walks", "position": 0, "revision": 1,
    });
    let event = Server::Event {
        stream: "notes".into(),
        seq: 11,
        kind: "folder".into(),
        data: Some(json!({"id": "trips", "folder": folder})),
    };
    stage.hear(event, cx);
    let words = "Someone else has renamed this folder to “Walks” meanwhile.";
    assert!(stage.page(cx).contains(words));
    stage.press("enter", cx);
    assert!(stage.left("notes.rename_folder").is_empty());
    stage.tab_to("Replace it with mine", cx);
    stage.press("enter", cx);
    stage.wait("the new name", cx, |this, _| {
        !this.left("notes.rename_folder").is_empty()
    });
    let sent = &stage.left("notes.rename_folder")[0]["args"];
    assert_eq!(sent["revision"], 1);
    let name = sent["name"].as_str().unwrap();
    assert!(name.contains("Long") && name.contains("Trips"), "{name}");
}

#[gpui::test]
fn a_tag_that_somebody_else_changed_is_asked_about(cx: &mut TestAppContext) {
    let mut stage = library(&[summary("a", "Autumn trip", 2)], cx);
    let tag = |seq: i64, name: &str, color: &str, revision: i64| Server::Event {
        stream: "notes".into(),
        seq,
        kind: "tag".into(),
        data: Some(json!({"id": "t", "tag": {
            "id": "t", "name": name, "color": color, "revision": revision,
        }})),
    };
    stage.hear(tag(11, "Soon", "#c2410c", 0), cx);
    stage.tab_to("Soon, 0 notes", cx);
    stage.press("enter", cx);
    stage.tab_to("Edit tag", cx);
    stage.press("enter", cx);
    type_in(stage.window, "Very ", cx);
    stage.hear(tag(12, "Later", "#1d4ed8", 1), cx);
    let words = "Its name is “Later” now, and its color is Blue.";
    assert!(stage.page(cx).contains(words));
    stage.tab_to("Replace it with mine", cx);
    stage.press("enter", cx);
    stage.wait("the change", cx, |this, _| {
        !this.left("notes.update_tag").is_empty()
    });
    let sent = &stage.left("notes.update_tag")[0]["args"];
    assert_eq!(sent["revision"], 1);
    assert!(sent["name"].as_str().unwrap().contains("Very"));
    // Mira didn't touch the color, so theirs stays.
    assert!(sent["color"].is_null());
}
