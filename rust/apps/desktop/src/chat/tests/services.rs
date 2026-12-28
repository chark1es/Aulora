//! Connected accounts and GitHub in a whole window, with the keyboard alone.
use super::*;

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

fn go(stage: &Stage, route: &str, cx: &mut TestAppContext) {
    let link = format!("aulora://open/{}/{route}", stage.server(cx));
    cx.update(|cx| stage.desktop.follow(&link, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn an_account_is_connected_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    go(&stage, "connections", cx);
    stage.answer("connections.list", &connection("notConnected"), cx);
    assert!(stage.page(cx).contains("Not connected"));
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
    go(&stage, "github/pull/ridgeline~maps~7", cx);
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
