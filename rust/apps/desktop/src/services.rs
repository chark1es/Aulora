//! Connected accounts and GitHub in a whole window, with the keyboard alone.
use crate::{chat::tests::Stage, desktop::tests::type_in};
use aulora_api::{Code, Failure, Id, Server};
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
}

#[gpui::test]
fn a_transcript_is_read_and_corrected_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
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
}
