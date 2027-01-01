use super::*;

fn note(body: Option<&str>) -> Value {
    json!({"about": "theo", "body": body, "updatedAt": START})
}

impl App {
    fn open_note(&mut self) {
        self.call(|people, accounts, now| people.open_note(accounts, &id("theo"), now));
    }

    fn save_note(&mut self) {
        self.call(|people, accounts, now| people.save_note(accounts, &id("theo"), now));
    }

    fn write(&mut self, text: &str) {
        self.people.write_note(&id("theo"), text.into());
    }

    fn note(&self) -> Noted {
        self.people.note(&id("theo"))
    }
}

/// Mira looks at her note about Theo.
fn opened(body: Option<&str>) -> App {
    let mut app = App::new();
    app.open_note();
    assert!(app.note().loading);
    let found = body.map_or(Value::Null, |body| note(Some(body)));
    app.answer("people.note", 200, &found);
    assert_eq!(app.note().text, body.unwrap_or_default());
    app
}

#[test]
fn a_note_is_written_saved_and_removed() {
    let mut app = opened(None);
    app.write("Knows the huts");
    assert!(app.note().changed);
    app.save_note();
    app.save_note();
    assert_eq!(app.sent.len(), 1);
    let (_, args) = app.last("people.write_note");
    let new = json!({"about": "theo", "body": "Knows the huts", "seen": null});
    assert_eq!(args, new);
    assert!(app.note().saving);
    app.done("people.write_note", json!(START + 1));
    assert_eq!(app.said(), [Say::Saved(id("theo"))]);
    let saved = app.note();
    assert!(!saved.changed && !saved.saving);
    assert_eq!(saved.text, "Knows the huts");

    app.write("  ");
    app.save_note();
    let (_, args) = app.last("people.write_note");
    assert_eq!(
        (&args["body"], &args["seen"]),
        (&json!(""), &json!(START + 1))
    );
    app.done("people.write_note", Value::Null);
    assert!(!app.note().changed);
}

#[test]
fn words_that_are_typed_while_it_is_saved_stay_unsaved() {
    let mut app = opened(None);
    app.write("one");
    app.save_note();
    app.write("one two");
    app.done("people.write_note", json!(START + 1));
    let still = app.note();
    assert_eq!((still.text.as_str(), still.changed), ("one two", true));
    assert_eq!(still.meanwhile, None);
    app.save_note();
    assert_eq!(app.last("people.write_note").1["seen"], START + 1);
}

/// What they save is about to be what the server has, so the text from before it is a change.
#[test]
fn going_back_to_the_old_words_while_it_is_saved_is_a_change_too() {
    let backs: [fn(&mut App); 2] = [|app| app.write(""), |app| app.people.undo_note(&id("theo"))];
    for back in backs {
        let mut app = opened(None);
        app.write("one");
        app.save_note();
        back(&mut app);
        // The server says once more what it had before.
        app.event("user:mira", "note", json!({"id": "theo"}));
        app.answer("people.note", 200, &Value::Null);
        app.done("people.write_note", json!(START + 1));
        let still = app.note();
        assert_eq!((still.text.as_str(), still.changed), ("", true));
        assert_eq!(still.meanwhile, None);
        app.save_note();
        let (_, args) = app.last("people.write_note");
        assert_eq!(
            (&args["body"], &args["seen"]),
            (&json!(""), &json!(START + 1))
        );
        app.done("people.write_note", Value::Null);
        assert!(!app.note().changed);
    }
}

/// The server took nothing, so the old words are no change.
#[test]
fn going_back_from_words_that_are_refused_leaves_nothing_to_save() {
    let mut app = opened(None);
    app.write("one");
    app.save_note();
    app.write("");
    app.fail("people.write_note", Code::Conflict);
    app.answer("people.note", 200, &Value::Null);
    assert!(!app.note().changed);
    assert_eq!(app.people.keep(), None);
}

/// The other device was faster, and nobody has heard of it here yet.
#[test]
fn a_save_that_the_server_refuses_shows_the_other_words() {
    let mut app = opened(Some("old"));
    app.write("mine");
    app.save_note();
    assert_eq!(app.last("people.write_note").1["seen"], START);
    app.fail("people.write_note", Code::Conflict);
    assert_eq!(app.asked(), ["people.note"]);
    let theirs = json!({"about": "theo", "body": "theirs", "updatedAt": START + 5});
    app.answer("people.note", 200, &theirs);
    let seen = app.note();
    assert_eq!((seen.text.as_str(), seen.changed), ("mine", true));
    assert_eq!(seen.meanwhile.as_deref(), Some("theirs"));
    // Now they know what they replace.
    app.people.insist_note(&id("theo"));
    app.save_note();
    assert_eq!(app.last("people.write_note").1["seen"], START + 5);
    app.done("people.write_note", json!(START + 6));
    assert!(!app.note().changed);
}

#[test]
fn another_device_never_loses_its_words_unasked() {
    let mut app = opened(Some("old"));
    app.write("mine");
    app.event("user:mira", "note", json!({"id": "theo"}));
    app.answer("people.note", 200, &note(Some("theirs")));
    assert_eq!(app.note().meanwhile.as_deref(), Some("theirs"));
    app.save_note();
    assert!(app.sent.is_empty());
    assert!(app.note().problem.unwrap().contains("Choose"));

    app.people.insist_note(&id("theo"));
    app.save_note();
    assert_eq!(app.last("people.write_note").1["body"], "mine");
    app.fail("people.write_note", Code::Expired);
    // It may have worked, so the server is asked, and the words stay.
    assert!(app.note().problem.unwrap().contains("may have worked"));
    assert_eq!(app.asked(), ["people.note"]);
    assert!(app.note().changed);

    app.people.undo_note(&id("theo"));
    assert_eq!(app.note().text, "theirs");
}

#[test]
fn words_survive_a_restart_and_no_connection() {
    let mut app = opened(Some("old"));
    app.write("Moves in May");
    app.cut();
    app.save_note();
    assert!(app.sent.is_empty());
    assert!(app.note().problem.unwrap().contains("offline"));
    let kept = app.people.keep().unwrap();
    app.people.close_note(&id("theo"));
    assert_eq!(app.note().text, "Moves in May");

    let mut app = App::new();
    app.people.restore(&kept);
    assert_eq!(app.note().text, "Moves in May");
    // It isn't known yet what it would replace.
    app.save_note();
    assert!(app.sent.is_empty());
    app.open_note();
    app.answer("people.note", 200, &note(Some("old")));
    assert_eq!(app.note().meanwhile, None);
    app.save_note();
    app.done("people.write_note", Value::Null);
    assert_eq!(app.people.keep(), None);
}

/// The device couldn't read what was left, because it was offline for too long.
#[test]
fn words_that_come_back_late_stand_beside_the_new_ones() {
    let mut app = opened(Some("old"));
    app.write("old, moves in May");
    let kept = app.people.keep().unwrap();

    let mut app = App::new();
    app.write("Has a boat");
    app.people.restore(&kept);
    let text = app.note().text;
    assert!(text.contains("moves in May") && text.contains("Has a boat"));
    app.open_note();
    app.answer("people.note", 200, &note(Some("old")));
    assert_eq!(app.note().meanwhile, None);
}

#[test]
fn what_is_kept_says_whose_note_it_is() {
    let mut app = opened(None);
    app.write("Knows the huts");
    let notes: Vec<_> = app.people.unsaved_notes().collect();
    let [(about, text)] = notes[..] else {
        panic!("{notes:?}")
    };
    let kept = app.people.keep().unwrap();
    assert!(crate::keeps_note(&kept, about, text));
    assert!(!crate::keeps_note(&kept, &id("nobody"), text));
    assert!(!crate::keeps_note(&kept, about, "Knows"));
    assert!(!crate::keeps_note("", about, text));
}

#[test]
fn a_note_that_cant_be_opened_isnt_an_empty_one() {
    let mut app = App::new();
    app.open_note();
    app.answer("people.note", 200, &note(None));
    assert!(app.note().damaged);
    app.write("again");
    app.save_note();
    app.done("people.write_note", Value::Null);
    assert!(!app.note().damaged);
}

#[test]
fn whoever_is_taken_out_of_the_workspace_gets_their_words() {
    let mut app = opened(None);
    app.write("Knows the huts");
    app.leave();
    assert_eq!(app.said(), [Say::Lost(vec!["Knows the huts".into()])]);
    assert!(app.note().text.is_empty() && !app.note().changed);
    assert_eq!(app.people.keep(), None);
}

#[test]
fn a_note_that_is_too_long_isnt_sent() {
    let mut app = opened(None);
    app.write(&"ä".repeat(10_001));
    app.save_note();
    assert!(app.sent.is_empty());
    assert!(app.note().problem.unwrap().contains("10000"));
}
