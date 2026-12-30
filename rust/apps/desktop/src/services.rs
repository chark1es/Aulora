//! Connected accounts and GitHub in a whole window, with the keyboard alone.
use crate::{chat::tests::Stage, desktop::tests::type_in};
use aulora_account::fixtures;
use aulora_api::{
    Code, Failure, Id, Server,
    access::{Permission, Permissions},
};
use gpui::TestAppContext;
use serde_json::{Value, json};

const HERE: &str = "chat.example.org";

fn connection(state: &str) -> Value {
    let there = state == "active";
    json!([{
        "service": "github", "state": state, "id": there.then_some("c1"),
        "account": there.then(|| json!({"id": "7", "name": "mira"})),
        "access": there.then_some("write"), "lost": null, "connectedAt": null,
        "restingUntil": null,
    }])
}

#[gpui::test]
fn an_account_is_connected_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.go("connections", cx);
    stage.answer("connections.list", &connection("notConnected"), cx);
    let page = stage.page(cx);
    assert!(page.contains("Not connected"));
    // What they agree to can be read, and not only seen.
    assert!(page.contains("Aulora sees only the repositories"), "{page}");
    stage.tab_to("Connect", cx);
    stage.press("enter", cx);
    let page = json!({"url": format!("https://{HERE}/v2/connections/go?k=1")});
    stage.answer("connections/start", &page, cx);
    assert!(stage.page(cx).contains("Go on in your browser"));
    // They would rather not.
    stage.tab_to("Cancel", cx);
    stage.press("enter", cx);
    assert!(!stage.page(cx).contains("Go on in your browser"));
}

#[gpui::test]
fn a_comment_is_written_and_sent_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.answer("connections.list", &connection("active"), cx);
    stage.go("github/pull/ridgeline~maps~7", cx);
    let detail = json!({
        "item": {
            "repository": "ridgeline/maps", "number": 7, "kind": "pull", "title": "Faster maps",
            "state": "open", "draft": false, "url": "https://github.com/ridgeline/maps/pull/7",
            "author": "eli", "labels": [], "updatedAt": "2027-01-15T08:00:00Z",
        },
        "body": "Tiles load in half the time.", "createdAt": "2027-01-15T08:00:00Z",
        "assignees": [], "comments": 0, "pull": null,
    });
    stage.answer("github/item", &detail, cx);
    let nothing = json!({"items": [], "more": false});
    stage.answer("github/comments", &nothing, cx);
    let page = stage.page(cx);
    assert!(page.contains("Faster maps #7"), "{page}");
    assert!(page.contains("Tiles load in half the time."), "{page}");
    assert!(
        page.contains("Everyone who can see this on GitHub"),
        "{page}"
    );
    stage.tab_to("Write a comment", cx);
    type_in(stage.window, "Looks good", cx);
    stage.tab_to("Comment", cx);
    stage.press("enter", cx);
    stage.wait("the comment", cx, |this, _| {
        this.left("github.comment").len() == 1
    });
    assert_eq!(
        stage.left("github.comment")[0]["args"]["body"],
        "Looks good"
    );
    // The server doesn't have it yet, and the page says so.
    assert!(stage.page(cx).contains("Not sent yet"));

    // GitHub refuses it later. Then the words are only here, so they can be copied.
    done(&stage, "github.comment", json!("m1"), cx);
    let refused = json!({"state": "failed", "message": "This conversation is locked."});
    stage.answer("github.sent", &refused, cx);
    let page = stage.page(cx);
    assert!(page.contains("This conversation is locked."), "{page}");
    stage.tab_to("Copy", cx);
    stage.press("enter", cx);
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("Looks good"));
    // Its page can be closed, and whoever comes back finds it.
    stage.go("github", cx);
    let page = stage.page(cx);
    assert!(page.contains("Comments that didn’t arrive"), "{page}");
    assert!(page.contains("This conversation is locked."), "{page}");
}

/// They connect another GitHub account before they send what they have begun.
#[gpui::test]
fn a_comment_goes_out_under_another_name_only_after_a_yes(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.answer("connections.list", &connection("active"), cx);
    stage.go("github/pull/ridgeline~maps~7", cx);
    let detail = json!({
        "item": {
            "repository": "ridgeline/maps", "number": 7, "kind": "pull", "title": "Faster maps",
            "state": "open", "draft": false, "url": "https://github.com/ridgeline/maps/pull/7",
            "author": "eli", "labels": [], "updatedAt": "2027-01-15T08:00:00Z",
        },
        "body": "", "createdAt": "2027-01-15T08:00:00Z", "assignees": [], "comments": 0,
        "pull": null,
    });
    stage.answer("github/item", &detail, cx);
    stage.answer("github/comments", &json!({"items": [], "more": false}), cx);
    assert!(stage.page(cx).contains("You write as mira."));
    stage.tab_to("Write a comment", cx);
    type_in(stage.window, "Looks good", cx);

    let mut other = connection("active");
    other[0]["id"] = json!("c2");
    other[0]["account"] = json!({"id": "8", "name": "mira-work"});
    let event = Server::Event {
        stream: "user:mira".into(),
        seq: 2,
        kind: "connection".into(),
        data: Some(json!({})),
    };
    stage.hear(event, cx);
    stage.answer("connections.list", &other, cx);
    // What the first account could see is gone, and the page is read again with this one.
    stage.answer("github/item", &detail, cx);
    let page = stage.page(cx);
    assert!(page.contains("You write as mira-work."), "{page}");
    stage.tab_to("Comment", cx);
    stage.press("enter", cx);
    let page = stage.page(cx);
    assert!(page.contains("Send it as mira-work?"), "{page}");
    assert!(stage.left("github.comment").is_empty());
    stage.tab_to("Send as mira-work", cx);
    stage.press("enter", cx);
    stage.wait("the comment", cx, |this, _| {
        this.left("github.comment").len() == 1
    });
    let args = stage.left("github.comment")[0]["args"].clone();
    assert_eq!(
        (&args["account"], &args["body"]),
        (&json!("8"), &json!("Looks good"))
    );
}

/// The page of a transcript with one line, and that line.
fn shows_transcript(stage: &mut Stage, cx: &mut TestAppContext) -> Value {
    stage.go("meetings/transcript/roof", cx);
    let transcript = json!({
        "id": "roof", "call": "c1", "channel": null, "meeting": null, "startedBy": "eli",
        "startedAt": 1_800_000_000_000_i64, "endedAt": 1_800_000_600_000_i64, "status": "ended",
        "title": "Roof repairs", "lines": 1, "summary": "none", "expiresAt": null,
        "canEdit": true,
    });
    let line = json!({
        "id": "l1", "speaker": "user:eli", "name": "Eli", "text": "We need new tyles",
        "startMs": 0, "endMs": 1_000, "confidence": null, "language": null, "edited": false,
    });
    let live = json!({"transcript": transcript, "lines": [line]});
    stage.snapshot("transcript:roof", 1, live, cx);
    let detail = json!({
        "transcript": transcript, "summary": null, "summaryModel": null, "summaryAt": null,
        "summaryEditedAt": null, "summaryError": null, "summariesGoTo": null,
    });
    stage.answer("transcripts.get", &detail, cx);
    let lines = json!({"lines": [line], "next": null});
    stage.answer("transcripts.lines", &lines, cx);
    // The device says whether somebody has begun a correction before.
    stage.rests(cx);
    line
}

/// The transcript has a summary now, which was corrected then.
fn has_summary(stage: &mut Stage, seq: i64, edited_at: Option<i64>, cx: &mut TestAppContext) {
    let transcript = json!({
        "id": "roof", "call": "c1", "channel": null, "meeting": null, "startedBy": "eli",
        "startedAt": 1_800_000_000_000_i64, "endedAt": 1_800_000_600_000_i64, "status": "ended",
        "title": "Roof repairs", "lines": 1, "summary": "ready", "expiresAt": null,
        "canEdit": true,
    });
    let frame = Server::Event {
        stream: "transcript:roof".into(),
        seq,
        kind: "transcript".into(),
        data: Some(transcript.clone()),
    };
    stage.hear(frame, cx);
    let detail = json!({
        "transcript": transcript, "summary": {"overview": "The roof leaks."},
        "summaryModel": null, "summaryAt": 1, "summaryEditedAt": edited_at, "summaryError": null,
        "summariesGoTo": "summaries.example",
    });
    stage.answer("transcripts.get", &detail, cx);
}

#[gpui::test]
fn a_new_summary_waits_when_somebody_corrects_the_old_one(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    shows_transcript(&mut stage, cx);
    has_summary(&mut stage, 2, None, cx);
    stage.tab_to("Write a new summary", cx);
    stage.press("enter", cx);
    assert!(stage.page(cx).contains("summaries.example"));
    has_summary(&mut stage, 3, Some(5), cx);
    stage.tab_to("Send it", cx);
    stage.press("enter", cx);
    let page = stage.page(cx);
    assert!(page.contains("corrected the summary meanwhile"), "{page}");
    assert!(page.contains("corrections are lost"), "{page}");
    assert!(stage.left("transcripts.summarize").is_empty());
    stage.tab_to("Send it", cx);
    stage.press("enter", cx);
    stage.wait("the wish", cx, |this, _| {
        this.left("transcripts.summarize").len() == 1
    });
    let sent = stage.left("transcripts.summarize")[0].clone();
    assert_eq!(sent["args"]["editedAt"], 5);
}

#[gpui::test]
fn a_transcript_is_read_and_corrected_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let line = shows_transcript(&mut stage, cx);
    let page = stage.page(cx);
    assert!(page.contains("Roof repairs"), "{page}");
    assert!(page.contains("We need new tyles"), "{page}");
    // Whoever reads this has to know whose voices are missing.
    assert!(page.contains("Whoever joined with a phone app"), "{page}");

    stage.tab_to("Correct what Eli said at 0:00", cx);
    stage.press("enter", cx);
    assert_eq!(stage.focused(cx), "Part 1");
    type_in(stage.window, " today", cx);
    stage.tab_to("Save", cx);
    stage.press("enter", cx);
    stage.wait("the correction", cx, |this, _| {
        this.left("transcripts.edit_line").len() == 1
    });
    let sent = stage.left("transcripts.edit_line")[0].clone();
    assert_eq!(sent["args"]["line"], "l1");
    assert!(sent["args"]["text"].as_str().unwrap().contains("today"));
    assert!(stage.page(cx).contains("Not saved yet"));

    // It is refused, so the words stay in their field.
    let error = Failure {
        code: Code::Denied,
        message: "You can’t correct this any more.".into(),
        retry_after_ms: None,
    };
    let op = Id::new(sent["op"].as_str().unwrap()).unwrap();
    stage.hear(Server::Failed { op, error }, cx);
    let page = stage.page(cx);
    assert!(page.contains("You can’t correct this any more."), "{page}");
    assert!(page.contains("today"), "{page}");

    // Somebody else corrects the same. That is said before anything is sent, and then the
    // server hears which text this goes over.
    assert_eq!(sent["args"]["before"], "We need new tyles");
    let mut theirs = line.clone();
    theirs["text"] = json!("We need new tiles");
    let frame = Server::Event {
        stream: "transcript:roof".into(),
        seq: 2,
        kind: "line".into(),
        data: Some(theirs),
    };
    stage.hear(frame, cx);
    stage.tab_to("Save", cx);
    stage.press("enter", cx);
    let page = stage.page(cx);
    assert!(page.contains("It says “We need new tiles” now"), "{page}");
    assert_eq!(stage.left("transcripts.edit_line").len(), 1);
    stage.tab_to("Save", cx);
    stage.press("enter", cx);
    stage.wait("the second correction", cx, |this, _| {
        this.left("transcripts.edit_line").len() == 2
    });
    let args = &stage.left("transcripts.edit_line")[1]["args"];
    assert_eq!(args["before"], "We need new tiles");
    assert!(args["text"].as_str().unwrap().contains("today"));
}

#[gpui::test]
fn a_correction_outlasts_its_tab_and_an_earlier_save(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let line = shows_transcript(&mut stage, cx);
    stage.tab_to("Correct what Eli said at 0:00", cx);
    stage.press("enter", cx);
    type_in(stage.window, " today", cx);
    stage.rests(cx);
    // The window keeps what was in its last tab, so there has to be another one.
    stage.go("for-you", cx);
    cx.run_until_parked();
    let close = match cfg!(target_os = "macos") {
        true => "cmd-w",
        false => "ctrl-w",
    };
    stage.go("meetings/transcript/roof", cx);
    stage.page(cx);
    stage.press(close, cx);
    assert!(!stage.page(cx).contains("What was said"));

    shows_transcript(&mut stage, cx);
    let page = stage.page(cx);
    assert!(
        page.contains("You began a correction here that isn’t saved."),
        "{page}"
    );
    stage.tab_to("Go on with it", cx);
    stage.press("enter", cx);
    assert_eq!(stage.focused(cx), "Part 1");
    assert!(stage.page(cx).contains("today"));
    stage.tab_to("Save", cx);
    stage.press("enter", cx);
    stage.wait("the correction", cx, |this, _| {
        this.left("transcripts.edit_line").len() == 1
    });
    let first = stage.left("transcripts.edit_line")[0]["args"]["text"].clone();

    // They go on while that is on its way, and it arrives.
    stage.tab_to("Part 1", cx);
    type_in(stage.window, " or so", cx);
    let mut now = line.clone();
    now["text"] = first.clone();
    let frame = Server::Event {
        stream: "transcript:roof".into(),
        seq: 2,
        kind: "line".into(),
        data: Some(now),
    };
    stage.hear(frame, cx);
    done(&stage, "transcripts.edit_line", Value::Null, cx);
    let page = stage.page(cx);
    assert!(page.contains("What you changed since then isn’t"), "{page}");
    assert!(page.contains("or so"), "{page}");
    stage.tab_to("Save", cx);
    stage.press("enter", cx);
    stage.wait("the second correction", cx, |this, _| {
        this.left("transcripts.edit_line").len() == 2
    });
    let args = stage.left("transcripts.edit_line")[1]["args"].clone();
    assert_eq!(args["before"], first);
    assert!(args["text"].as_str().unwrap().contains("or so"));
    done(&stage, "transcripts.edit_line", Value::Null, cx);
    let page = stage.page(cx);
    assert!(
        !page.contains("Part 1") && !page.contains("You began"),
        "{page}"
    );
}

/// Mira may do this in a workspace with these addons.
fn may(stage: &Stage, addons: &[&str], rights: &[Permission], cx: &mut TestAppContext) {
    let general = fixtures::channel("general", "text", 0);
    let mut workspace = fixtures::workspace(&[], &[general]);
    workspace["workspace"]["addons"] = json!(addons);
    workspace["access"]["me"]["permissions"] = json!(Permissions::of(rights));
    stage.snapshot("workspace", 2, workspace, cx);
}

fn follows(stage: &mut Stage, stream: &str, cx: &mut TestAppContext) {
    let own = |frame: &Value| frame["type"] == "subscribe" && frame["stream"] == *stream;
    stage.wait(stream, cx, |this, _| this.frames.iter().any(own));
}

/// The server does the last command with this name.
fn done(stage: &Stage, name: &str, output: Value, cx: &mut TestAppContext) {
    let sent = stage.left(name).last().map(|sent| sent["op"].clone());
    let op = Id::new(sent.unwrap().as_str().unwrap()).unwrap();
    stage.hear(Server::Done { op, output }, cx);
}

#[gpui::test]
fn a_card_is_made_from_a_pull_request_after_reading_who_sees_it(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let rights = [Permission::ViewKanban, Permission::EditKanban];
    may(&stage, &["github", "kanban"], &rights, cx);
    stage.answer("connections.list", &connection("active"), cx);
    stage.go("github/pull/ridgeline~maps~7", cx);
    let url = "https://github.com/ridgeline/maps/pull/7";
    let detail = json!({
        "item": {
            "repository": "ridgeline/maps", "number": 7, "kind": "pull", "title": "Faster maps",
            "state": "open", "draft": false, "url": url, "author": "eli", "labels": [],
            "updatedAt": "2027-01-15T08:00:00Z",
        },
        "body": "", "createdAt": "2027-01-15T08:00:00Z", "assignees": [], "comments": 0,
        "pull": null,
    });
    stage.answer("github/item", &detail, cx);
    stage.page(cx);
    stage.tab_to("Make a card", cx);
    stage.press("enter", cx);
    let preview = json!({"id": "p1", "private": true, "shared": {
        "url": url, "title": "Faster maps", "kind": "pull", "state": "open",
    }});
    stage.answer("github/preview", &preview, cx);
    follows(&mut stage, "boards", cx);
    let boards = json!([
        {"id": "b1", "name": "Trail", "private": false, "archived": false, "updatedAt": 1},
    ]);
    stage.snapshot("boards", 1, boards, cx);
    follows(&mut stage, "board:b1", cx);
    let board = json!({
        "board": {
            "id": "b1", "name": "Trail", "description": "",
            "columns": [{"id": "todo", "name": "To do"}, {"id": "done", "name": "Finished"}],
            "labels": [], "private": false, "members": [], "creator": "mira", "archived": false,
            "createdAt": 1, "updatedAt": 1, "revision": 1, "damaged": false,
        },
        "cards": [],
    });
    stage.snapshot("board:b1", 1, board, cx);
    let page = stage.page(cx);
    assert!(
        page.contains("Everyone who can see the board will see"),
        "{page}"
    );
    assert!(
        page.contains("This comes from a private repository."),
        "{page}"
    );
    assert!(stage.left("board.create_card").is_empty());
    stage.tab_to("Finished", cx);
    stage.press("enter", cx);
    stage.page(cx);
    stage.tab_to("Make the card", cx);
    stage.press("enter", cx);
    stage.wait("the card", cx, |this, _| {
        !this.left("board.create_card").is_empty()
    });
    let args = json!({
        "board": "b1", "column": "done", "title": "Faster maps", "githubLink": url,
    });
    assert_eq!(stage.left("board.create_card")[0]["args"], args);
    done(&stage, "board.create_card", json!("c7"), cx);
    // Its page opens.
    follows(&mut stage, "card:c7", cx);
}

#[gpui::test]
fn the_title_of_a_card_outlasts_its_tab(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let rights = [Permission::ViewKanban, Permission::EditKanban];
    may(&stage, &["github", "kanban"], &rights, cx);
    stage.answer("connections.list", &connection("active"), cx);
    // The window keeps what was in its last tab, so there has to be another one.
    stage.go("for-you", cx);
    cx.run_until_parked();
    stage.go("github/pull/ridgeline~maps~7", cx);
    let url = "https://github.com/ridgeline/maps/pull/7";
    let detail = json!({
        "item": {
            "repository": "ridgeline/maps", "number": 7, "kind": "pull", "title": "Faster maps",
            "state": "open", "draft": false, "url": url, "author": "eli", "labels": [],
            "updatedAt": "2027-01-15T08:00:00Z",
        },
        "body": "", "createdAt": "2027-01-15T08:00:00Z", "assignees": [], "comments": 0,
        "pull": null,
    });
    stage.answer("github/item", &detail, cx);
    stage.page(cx);
    stage.tab_to("Make a card", cx);
    stage.press("enter", cx);
    let preview = json!({"id": "p1", "private": true, "shared": {
        "url": url, "title": "Faster maps", "kind": "pull", "state": "open",
    }});
    stage.answer("github/preview", &preview, cx);
    stage.page(cx);
    stage.tab_to("Title of the card", cx);
    type_in(stage.window, " for print", cx);
    assert!(stage.page(cx).contains("for print"));
    stage.rests(cx);
    let close = match cfg!(target_os = "macos") {
        true => "cmd-w",
        false => "ctrl-w",
    };
    stage.press(close, cx);
    assert!(!stage.page(cx).contains("for print"));

    stage.go("github/pull/ridgeline~maps~7", cx);
    stage.page(cx);
    stage.tab_to("Make a card", cx);
    stage.press("enter", cx);
    stage.wait("the title", cx, |this, cx| {
        this.page(cx).contains("for print")
    });
    // Nobody wants it any more.
    stage.tab_to("Cancel", cx);
    stage.press("enter", cx);
    stage.page(cx);
    stage.tab_to("Make a card", cx);
    stage.press("enter", cx);
    let page = stage.page(cx);
    assert!(page.contains("Title of the card"), "{page}");
    assert!(!page.contains("for print"), "{page}");
}

#[gpui::test]
fn a_meeting_gets_a_note_after_reading_who_sees_it(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let rights = [
        Permission::ViewScheduledCalls,
        Permission::ViewNotes,
        Permission::CreateNotes,
    ];
    may(&stage, &["scheduledCalls", "notes"], &rights, cx);
    stage.go("meetings/meeting/m1", cx);
    follows(&mut stage, "meetings", cx);
    let start = 1_800_000_000_000_i64 + 3_600_000;
    let meeting = json!({
        "id": "m1", "title": "Trail review", "description": "", "startsAt": start,
        "durationMinutes": 30, "leadMinutes": 5, "opensAt": start - 300_000,
        "endsAt": start + 1_800_000, "channel": null, "inviteOnly": true, "people": ["mira"],
        "roles": [], "createdBy": "eli", "status": "scheduled", "locked": false, "call": null,
        "invited": true, "hosts": false, "early": false, "copied": false,
    });
    let all = json!({"meetings": [meeting], "own": [], "waiting": []});
    stage.snapshot("meetings", 1, all, cx);
    let page = stage.page(cx);
    assert!(page.contains("Trail review"), "{page}");
    assert!(
        page.contains("Everyone who may see notes can read it"),
        "{page}"
    );
    stage.tab_to("Make a note", cx);
    stage.press("enter", cx);
    stage.wait("the note", cx, |this, _| {
        !this.left("meetings.note").is_empty()
    });
    assert_eq!(
        stage.left("meetings.note")[0]["args"],
        json!({"meeting": "m1"})
    );
    done(&stage, "meetings.note", json!("n1"), cx);
    // Its page opens.
    stage.wait("the page of the note", cx, |this, _| {
        this.asked.iter().any(|(_, to)| to.ends_with("/notes.note"))
            || this.frames.iter().any(|frame| frame["stream"] == "notes")
    });
}

/// Eli and Ana are invited. While somebody has the form open, Ana is taken out on another device.
#[gpui::test]
fn a_form_that_was_open_for_long_invites_nobody_again(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let rights = [Permission::ViewScheduledCalls, Permission::ScheduleCalls];
    may(&stage, &["scheduledCalls"], &rights, cx);
    stage.go("meetings/meeting/m1", cx);
    follows(&mut stage, "meetings", cx);
    let start = 1_800_000_000_000_i64 + 3_600_000;
    let mut meeting = json!({
        "id": "m1", "title": "Trail review", "description": "", "startsAt": start,
        "durationMinutes": 30, "leadMinutes": 5, "opensAt": start - 300_000,
        "endsAt": start + 1_800_000, "channel": null, "inviteOnly": true,
        "people": ["eli", "ana"], "roles": [], "createdBy": "mira", "status": "scheduled",
        "locked": false, "call": null, "invited": true, "hosts": true, "early": false,
        "copied": false,
    });
    let all = json!({"meetings": [meeting], "own": [], "waiting": []});
    stage.snapshot("meetings", 1, all, cx);
    stage.page(cx);
    stage.tab_to("Change", cx);
    stage.press("enter", cx);
    assert_eq!(stage.focused(cx), "Title");
    type_in(stage.window, "New ", cx);
    meeting["people"] = json!(["eli"]);
    meeting["leadMinutes"] = json!(10);
    let event = Server::Event {
        stream: "meetings".into(),
        seq: 2,
        kind: "meeting".into(),
        data: Some(json!({"id": "m1", "meeting": meeting})),
    };
    stage.hear(event, cx);
    stage.page(cx);
    stage.tab_to("Save", cx);
    stage.press("enter", cx);
    stage.wait("the change", cx, |this, _| {
        this.left("meetings.update").len() == 1
    });
    let args = stage.left("meetings.update")[0]["args"].clone();
    assert!(args["title"].as_str().unwrap().contains("New"), "{args}");
    let rest = ["people", "beforePeople", "leadMinutes"];
    assert!(rest.iter().all(|name| args[*name].is_null()), "{args}");
}

/// Google Calendar with one calendar, and these events in the days that are shown.
fn shows_calendar(stage: &mut Stage, events: &Value, cx: &mut TestAppContext) {
    let mut google = connection("active");
    google[0]["service"] = json!("googleCalendar");
    stage.answer("connections.list", &google, cx);
    stage.go("calendar/day/2027-01-18", cx);
    let work = json!([{
        "id": "work", "name": "Work", "color": null, "timeZone": "Etc/UTC", "role": "owner",
        "primary": true, "selected": true, "needsAccess": false, "syncedAt": 1, "limited": false,
    }]);
    stage.answer("calendar.list", &work, cx);
    let list = json!({"events": events, "more": false, "since": null});
    stage.answer("calendar.events", &list, cx);
}

#[gpui::test]
fn an_event_begins_at_a_half_hour_that_was_chosen_with_the_keyboard(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    shows_calendar(&mut stage, &json!([]), cx);
    let page = stage.page(cx);
    assert!(
        page.contains("New event on Monday, 18 January, 14:30"),
        "{page}"
    );
    let days = "Days and half hours. Left and right choose the day, up and down the time. Enter \
                begins an event there.";
    stage.tab_to(days, cx);
    stage.press("down down right", cx);
    let page = stage.page(cx);
    assert!(
        page.contains("Tuesday, 19 January, 10:00: nothing"),
        "{page}"
    );
    stage.press("enter", cx);
    assert_eq!(stage.focused(cx), "Title");
    type_in(stage.window, "Lunch", cx);
    stage.press("enter", cx);
    stage.wait("the event", cx, |this, _| {
        this.left("calendar.create").len() == 1
    });
    let draft = stage.left("calendar.create")[0]["args"]["draft"].clone();
    assert_eq!(draft["title"], "Lunch");
    let at = |end: &str| draft[end]["at"].as_i64().unwrap();
    assert_eq!(at("end") - at("start"), 3_600_000);

    // A month has days that say what they are.
    stage.tab_to("Month", cx);
    stage.press("enter", cx);
    let page = stage.page(cx);
    assert!(
        page.contains("Wednesday, 20 January, nothing planned"),
        "{page}"
    );
}

#[gpui::test]
fn the_note_for_an_answer_is_still_there_after_it_was_closed(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let day = 1_800_230_400_000_i64;
    let guest = |email: &str, own: bool| {
        json!({"email": email, "name": null, "answer": "needsAction", "note": null, "own": own,
            "organizer": !own})
    };
    let dinner = json!({
        "calendar": "work", "event": "dinner", "series": null, "title": "Dinner",
        "description": null, "location": null,
        "start": {"at": day + 43_200_000, "zone": "Etc/UTC"},
        "end": {"at": day + 46_800_000, "zone": "Etc/UTC"},
        "url": null, "guests": [guest("theo@example.com", false), guest("mira@example.com", true)],
        "tentative": false, "private": false, "version": "v1", "editable": false,
        "invited": true, "busy": false, "reaches": [], "incomplete": false, "meeting": null,
    });
    shows_calendar(&mut stage, &json!([dinner]), cx);
    let page = stage.page(cx);
    let label = page.split('"').find(|text| text.starts_with("Dinner"));
    let label = label.expect("the event is there").to_owned();
    stage.tab_to(&label, cx);
    stage.press("enter", cx);
    stage.page(cx);
    stage.tab_to("Yes", cx);
    stage.press("enter", cx);
    assert_eq!(stage.focused(cx), "Note for everyone, optional");
    type_in(stage.window, "I bring bread", cx);
    stage.press("escape", cx);
    assert!(!stage.page(cx).contains("Note for everyone"));

    stage.tab_to(&label, cx);
    stage.press("enter", cx);
    let page = stage.page(cx);
    assert!(page.contains("You wrote a note"), "{page}");
    stage.tab_to("Yes", cx);
    stage.press("enter", cx);
    stage.tab_to("Send the answer", cx);
    stage.press("enter", cx);
    stage.wait("the answer", cx, |this, _| {
        this.left("calendar.respond").len() == 1
    });
    let args = stage.left("calendar.respond")[0]["args"].clone();
    assert_eq!(args["note"], "I bring bread");
    assert!(!stage.page(cx).contains("You wrote a note"));
}

/// Somebody else changes the event while the question is open.
#[gpui::test]
fn a_yes_deletes_only_the_event_that_was_in_the_question(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let day = 1_800_230_400_000_i64;
    let mut dinner = json!({
        "calendar": "work", "event": "dinner", "series": null, "title": "Dinner",
        "description": null, "location": null,
        "start": {"at": day + 43_200_000, "zone": "Etc/UTC"},
        "end": {"at": day + 46_800_000, "zone": "Etc/UTC"},
        "url": null, "guests": [], "tentative": false, "private": false, "version": "v1",
        "editable": true, "invited": false, "busy": false, "reaches": [], "incomplete": false,
        "meeting": null,
    });
    shows_calendar(&mut stage, &json!([dinner]), cx);
    let page = stage.page(cx);
    let label = page.split('"').find(|text| text.starts_with("Dinner"));
    let label = label.expect("the event is there").to_owned();
    stage.tab_to(&label, cx);
    stage.press("enter", cx);
    stage.page(cx);
    stage.tab_to("Delete", cx);
    stage.press("enter", cx);
    assert!(stage.page(cx).contains("Keep it"));

    dinner["version"] = json!("v2");
    dinner["guests"] = json!([
        {"email": "theo@example.com", "name": null, "answer": "needsAction", "note": null,
            "own": false, "organizer": false},
    ]);
    let event = Server::Event {
        stream: "user:mira".into(),
        seq: 2,
        kind: "calendar".into(),
        data: Some(json!({})),
    };
    stage.hear(event, cx);
    let list = json!({"events": [dinner], "more": false, "since": null});
    stage.answer("calendar.events", &list, cx);
    let page = stage.page(cx);
    assert!(
        page.contains("Somebody has changed this event meanwhile"),
        "{page}"
    );
    assert!(!page.contains("Keep it"), "{page}");
    // The next question is about what is there now.
    stage.tab_to("Delete", cx);
    stage.press("enter", cx);
    stage.page(cx);
    stage.tab_to("Delete without a mail", cx);
    stage.press("enter", cx);
    stage.wait("the deletion", cx, |this, _| {
        this.left("calendar.delete").len() == 1
    });
    assert_eq!(stage.left("calendar.delete")[0]["args"]["version"], "v2");
}
