//! The pages of the Board, with real accounts and a store in memory. The test plays the
//! server, and nothing here ever reaches a network.

use std::time::{Duration, Instant};

use aulora_account::fixtures;
use aulora_api::{
    Code, Failure, Id, Server,
    access::{Permission, Permissions},
};
use gpui::TestAppContext;
use serde_json::{Value, json};

use crate::{chat::tests::Stage, desktop::tests::type_in};

fn id(text: &str) -> Id {
    fixtures::id(text)
}

fn summary(name: &str, column: &str, title: &str) -> Value {
    json!({
        "id": name, "column": column, "title": title, "priority": "none", "labels": [],
        "assignees": [], "startAt": null, "dueAt": null, "estimateMinutes": null,
        "hasNotes": false, "checklistDone": 0, "checklistTotal": 0, "links": 0, "files": 0,
        "timer": {"trackedMs": 0, "running": null}, "archived": false, "creator": "mira",
        "createdAt": 1, "updatedAt": 1, "revision": 1, "damaged": false,
    })
}

fn board(cards: &[Value]) -> Value {
    json!({
        "board": {
            "id": "b1", "name": "Trail", "description": "",
            "columns": [
                {"id": "todo", "name": "To do"},
                {"id": "doing", "name": "In progress"},
                {"id": "done", "name": "Done"},
            ],
            "labels": [{"id": "wood", "name": "Wood", "color": "#15803d"}],
            "private": false, "members": [], "creator": "mira", "archived": false,
            "createdAt": 1, "updatedAt": 1, "revision": 1, "damaged": false,
        },
        "cards": cards,
    })
}

fn whole(notes: &str) -> Value {
    json!({
        "card": {
            "board": "b1", "summary": summary("c1", "todo", "Mend the roof"), "notes": notes,
            "checklist": [], "githubLinks": [], "links": [], "files": [],
        },
        "comments": {"comments": [], "next": null},
        "activity": [],
    })
}

/// Mira may do everything on boards, and has this page open.
fn stage(route: &str, cx: &mut TestAppContext) -> Stage {
    let mut stage = Stage::new(cx);
    let rights = Permissions::of(&[
        Permission::ViewKanban,
        Permission::EditKanban,
        Permission::CommentKanban,
        Permission::ManageKanban,
        Permission::AttachFiles,
    ]);
    let general = fixtures::channel("general", "text", 0);
    let mut workspace = fixtures::workspace(&[], &[general]);
    workspace["access"]["me"]["permissions"] = json!(rights);
    stage.snapshot("workspace", 2, workspace, cx);
    let server = stage.server(cx);
    let link = format!("aulora://open/{server}/{route}");
    cx.update(|cx| stage.desktop.follow(&link, cx));
    let list = json!([
        {"id": "b1", "name": "Trail", "private": false, "archived": false, "updatedAt": 1},
        {"id": "b2", "name": "Huts", "private": true, "archived": false, "updatedAt": 1},
    ]);
    follows(&mut stage, "boards", cx);
    stage.snapshot("boards", 1, list, cx);
    stage
}

fn follows(stage: &mut Stage, stream: &str, cx: &mut TestAppContext) {
    let stream = stream.to_owned();
    stage.wait("the stream", cx, |this, _| {
        let own = |frame: &Value| frame["type"] == "subscribe" && frame["stream"] == *stream;
        this.frames.iter().any(own)
    });
}

fn on_board(cards: &[Value], cx: &mut TestAppContext) -> Stage {
    let mut stage = stage("board/board/b1", cx);
    follows(&mut stage, "board:b1", cx);
    stage.snapshot("board:b1", 1, board(cards), cx);
    stage
}

fn three() -> [Value; 3] {
    [
        summary("c1", "todo", "Mend the roof"),
        summary("c2", "todo", "Paint the door"),
        summary("c3", "doing", "Clear the path"),
    ]
}

/// Goes on with Tab until what has the keyboard begins like this.
fn tab_to(stage: &Stage, start: &str, cx: &mut TestAppContext) {
    let mut passed = vec![];
    for _ in 0..80 {
        let here = stage.focused(cx);
        if here.starts_with(start) {
            return;
        }
        passed.push(here);
        stage.press("tab", cx);
    }
    panic!("Tab never came to {start}, only to {passed:?}");
}

/// What left under this name, once it is there.
fn sent(stage: &mut Stage, name: &str, cx: &mut TestAppContext) -> Value {
    stage.wait(name, cx, |this, _| !this.left(name).is_empty());
    let sent = stage.left(name);
    (*sent.last().unwrap()).clone()
}

fn done(stage: &Stage, sent: &Value, output: Value, cx: &mut TestAppContext) {
    let op = id(sent["op"].as_str().unwrap());
    stage.hear(Server::Done { op, output }, cx);
}

#[gpui::test]
fn a_card_moves_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let mut stage = on_board(&three(), cx);
    let page = stage.page(cx);
    for words in ["To do, 2 cards", "In progress, 1 card", "Mend the roof"] {
        assert!(page.contains(words), "{words}: {page}");
    }
    tab_to(&stage, "Mend the roof", cx);
    stage.press("down", cx);
    assert!(stage.focused(cx).starts_with("Paint the door"));
    // To another column, at the same height as far as there are cards.
    stage.press("right", cx);
    assert!(stage.focused(cx).starts_with("Clear the path"));
    stage.press("left", cx);
    assert!(stage.focused(cx).starts_with("Mend the roof"));

    stage.press("space", cx);
    assert!(stage.focused(cx).contains("picked up"));
    stage.press("right", cx);
    let args = sent(&mut stage, "board.move_card", cx);
    let wanted = json!({"card": "c1", "column": "doing", "before": null});
    assert_eq!(args["args"], wanted);
    // The keyboard goes with the card, which says that it isn't saved yet.
    let here = stage.focused(cx);
    assert!(here.starts_with("Mend the roof") && here.contains("not saved yet"));
    assert!(
        stage
            .page(cx)
            .contains("Mend the roof: In progress, 2 of 2")
    );
    stage.press("space", cx);
    assert!(!stage.focused(cx).contains("picked up"));

    let op = id(args["op"].as_str().unwrap());
    let error = Failure {
        code: Code::Conflict,
        message: "That column is full.".into(),
        retry_after_ms: None,
    };
    stage.hear(Server::Failed { op, error }, cx);
    let page = stage.page(cx);
    assert!(page.contains("That column is full.") && page.contains("To do, 2 cards"));
}

#[gpui::test]
fn the_menu_of_a_card_does_what_dragging_does(cx: &mut TestAppContext) {
    let mut stage = on_board(&three(), cx);
    stage.page(cx);
    tab_to(&stage, "Mend the roof", cx);
    tab_to(&stage, "What to do with Mend the roof", cx);
    stage.press("enter", cx);
    tab_to(&stage, "Move to Done", cx);
    stage.press("enter", cx);
    let args = sent(&mut stage, "board.move_card", cx);
    assert_eq!(args["args"]["column"], "done");
    assert!(stage.focused(cx).starts_with("Mend the roof"));
}

#[gpui::test]
fn new_cards_are_typed_one_after_the_other(cx: &mut TestAppContext) {
    let mut stage = on_board(&three(), cx);
    stage.page(cx);
    tab_to(&stage, "Add a card to To do", cx);
    stage.press("enter", cx);
    stage.page(cx);
    assert_eq!(stage.focused(cx), "New card in To do");
    type_in(stage.window, "Oil the hinges", cx);
    stage.press("enter", cx);
    let args = sent(&mut stage, "board.create_card", cx);
    assert_eq!(args["args"]["title"], "Oil the hinges");
    assert_eq!(stage.focused(cx), "New card in To do", "for the next one");
    assert!(stage.page(cx).contains("Oil the hinges, Not saved yet"));
}

#[gpui::test]
fn a_full_board_draws_only_the_cards_in_view(cx: &mut TestAppContext) {
    let cards: Vec<Value> = (0..500)
        .map(|at| summary(&format!("c{at}"), "todo", &format!("Card number {at}")))
        .collect();
    let mut stage = on_board(&cards, cx);
    let page = stage.page(cx);
    assert!(page.contains("To do, 500 cards"));
    let drawn = page.matches("\"Card number ").count();
    assert!((1..120).contains(&drawn), "{drawn} rows");
    // To the last one and back, with the keyboard.
    tab_to(&stage, "Card number 0", cx);
    stage.press("end", cx);
    assert!(stage.focused(cx).starts_with("Card number 499"));
    assert!(!stage.page(cx).contains("\"Card number 0\""));
    // Many events in a row don't make anyone wait.
    let begun = Instant::now();
    for seq in 2..52 {
        let card = summary("c499", "todo", &format!("Card number 499, {seq}"));
        let event = Server::Event {
            stream: "board:b1".into(),
            seq,
            kind: "card".into(),
            data: Some(json!({"id": "c499", "card": card})),
        };
        stage.hear(event, cx);
    }
    assert!(stage.focused(cx).starts_with("Card number 499, 51"));
    assert!(begun.elapsed() < Duration::from_secs(20));
    stage.wait("nothing", cx, |_, _| true);
}

#[gpui::test]
fn a_card_is_changed_and_two_people_have_to_decide(cx: &mut TestAppContext) {
    let mut stage = stage("board/card/c1", cx);
    follows(&mut stage, "card:c1", cx);
    stage.snapshot("card:c1", 1, whole("Bring nails"), cx);
    follows(&mut stage, "board:b1", cx);
    stage.snapshot("board:b1", 1, board(&three()), cx);
    let page = stage.page(cx);
    assert!(page.contains("Mend the roof") && page.contains("Bring nails"));
    tab_to(&stage, "Edit the description", cx);
    stage.press("enter", cx);
    stage.page(cx);
    assert_eq!(stage.focused(cx), "Description, with Markdown");
    type_in(stage.window, " and tar", cx);
    assert!(stage.page(cx).contains("Not saved yet."));

    // Somebody else is faster.
    let mut theirs = whole("Bring screws")["card"].clone();
    theirs["summary"]["revision"] = json!(2);
    let event = Server::Event {
        stream: "card:c1".into(),
        seq: 2,
        kind: "card".into(),
        data: Some(theirs),
    };
    stage.hear(event, cx);
    let page = stage.page(cx);
    assert!(page.contains("Someone else changed this description meanwhile"));
    assert!(page.contains("Bring screws") && page.contains("Bring nails and tar"));
    tab_to(&stage, "Replace it with mine", cx);
    stage.press("enter", cx);
    let args = sent(&mut stage, "board.update_card", cx);
    assert_eq!(args["args"]["notes"], "Bring nails and tar");
    assert_eq!(args["args"]["revision"], 2);
    done(&stage, &args, json!(3), cx);
    let page = stage.page(cx);
    assert!(!page.contains("Not saved yet.") && page.contains("Edit the description"));
}

#[gpui::test]
fn a_comment_is_sent_and_leaves_an_empty_field(cx: &mut TestAppContext) {
    let mut stage = stage("board/card/c1", cx);
    follows(&mut stage, "card:c1", cx);
    stage.snapshot("card:c1", 1, whole(""), cx);
    follows(&mut stage, "board:b1", cx);
    stage.snapshot("board:b1", 1, board(&three()), cx);
    stage.page(cx);
    tab_to(&stage, "Comment on this card", cx);
    type_in(stage.window, "I have a ladder", cx);
    stage.press("enter", cx);
    let args = sent(&mut stage, "board.add_comment", cx);
    assert_eq!(args["args"]["body"], "I have a ladder");
    assert!(stage.page(cx).contains("Saving…"));
    done(&stage, &args, json!("k1"), cx);
    assert!(!stage.page(cx).contains("I have a ladder"));
}

#[gpui::test]
fn lost_access_leaves_only_what_the_person_wrote(cx: &mut TestAppContext) {
    let mut stage = on_board(&three(), cx);
    stage.page(cx);
    tab_to(&stage, "Add a card to To do", cx);
    stage.press("enter", cx);
    stage.page(cx);
    type_in(stage.window, "Oil the hinges", cx);
    let error = Failure {
        code: Code::Denied,
        message: "No.".into(),
        retry_after_ms: None,
    };
    let stream = "board:b1".into();
    stage.hear(Server::Closed { stream, error }, cx);
    let page = stage.page(cx);
    assert!(!page.contains("Mend the roof") && !page.contains("Clear the path"));
    assert!(page.contains("This board isn’t here any more"));
    assert!(page.contains("These words couldn’t be saved"));
    tab_to(&stage, "Copy all", cx);
    stage.press("enter", cx);
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert!(copied.unwrap().contains("Oil the hinges"));
    tab_to(&stage, "I don’t need them", cx);
    stage.press("enter", cx);
    assert!(!stage.page(cx).contains("These words couldn’t be saved"));
    stage.wait("nothing", cx, |_, _| true);
}

#[gpui::test]
fn the_first_page_has_every_board_and_finds_cards(cx: &mut TestAppContext) {
    let mut stage = stage("board", cx);
    let page = stage.page(cx);
    assert!(page.contains("Trail") && page.contains("Huts, private"));
    tab_to(&stage, "Find cards on all boards", cx);
    type_in(stage.window, "roof", cx);
    stage.press("enter", cx);
    let hit = json!({"board": "b1", "card": summary("c1", "todo", "Mend the roof")});
    stage.answer("board.search", &json!({"hits": [hit], "next": null}), cx);
    let page = stage.page(cx);
    assert!(page.contains("Mend the roof, Trail") && page.contains("1 card"));
}

#[gpui::test]
fn settings_are_saved_one_by_one(cx: &mut TestAppContext) {
    let mut stage = stage("board/settings/b1", cx);
    follows(&mut stage, "board:b1", cx);
    stage.snapshot("board:b1", 1, board(&three()), cx);
    assert!(stage.page(cx).contains("Settings of Trail"));
    // A column with cards can't go, and the page says why.
    tab_to(&stage, "Remove the column To do", cx);
    stage.press("enter", cx);
    assert!(stage.page(cx).contains("That column still has cards"));
    assert!(stage.left("board.update").is_empty());
    tab_to(&stage, "New label", cx);
    type_in(stage.window, "Stone", cx);
    stage.press("enter", cx);
    let args = sent(&mut stage, "board.update", cx);
    let labels = args["args"]["labels"].as_array().unwrap();
    assert_eq!((labels.len(), &labels[1]["name"]), (2, &json!("Stone")));
}
