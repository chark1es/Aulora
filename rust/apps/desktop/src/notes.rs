//! The pages of Notes in a real window. The test plays the server.
use crate::{chat::tests::Stage, desktop::tests::type_in};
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

/// Mira's window shows the library of a workspace with these notes.
fn library(notes: &[NoteSummary], cx: &mut TestAppContext) -> Stage {
    let mut stage = Stage::new(cx);
    let mut place = workspace(&[], &[]);
    place["workspace"]["addons"] = json!(["notes"]);
    place["access"]["me"]["permissions"] = json!(Permissions::of(&[
        Permission::ViewNotes,
        Permission::CreateNotes,
        Permission::EditNotes,
        Permission::DeleteNotes,
    ]));
    stage.snapshot("workspace", 2, place, cx);
    let server = stage.server(cx);
    let link = format!("aulora://open/{server}/notes");
    cx.update(|cx| stage.desktop.follow(&link, cx));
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
