//! The pages of the Board, with real accounts and a store in memory. The test plays the
//! server, and nothing here ever reaches a network.

use std::path::PathBuf;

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
    assert!(page.contains("\"Card number 0\""), "it begins at the top");
    // To the last one and back, with the keyboard.
    tab_to(&stage, "Card number 0", cx);
    stage.press("end", cx);
    assert!(stage.focused(cx).starts_with("Card number 499"));
    assert!(!stage.page(cx).contains("\"Card number 0\""));
    // Whatever changes meanwhile, the keyboard stays where it is.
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
    // The key that saves a description replaces nothing while there is a question.
    let save = if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    };
    stage.press(save, cx);
    assert!(stage.left("board.update_card").is_empty());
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
fn a_card_gets_a_link_that_someone_chooses_from_github(cx: &mut TestAppContext) {
    let mut stage = stage("board/card/c1", cx);
    let mut workspace = fixtures::workspace(&[], &[fixtures::channel("general", "text", 0)]);
    workspace["workspace"]["addons"] = json!(["kanban", "github"]);
    let rights = [Permission::ViewKanban, Permission::EditKanban];
    workspace["access"]["me"]["permissions"] = json!(Permissions::of(&rights));
    stage.snapshot("workspace", 3, workspace, cx);
    follows(&mut stage, "card:c1", cx);
    stage.snapshot("card:c1", 1, whole(""), cx);
    follows(&mut stage, "board:b1", cx);
    stage.snapshot("board:b1", 1, board(&three()), cx);
    let account = json!([{
        "service": "github", "state": "active", "id": "k1",
        "account": {"id": "7", "name": "mira"}, "access": "write", "lost": null,
        "connectedAt": 1, "restingUntil": null,
    }]);
    stage.answer("connections.list", &account, cx);
    let url = "https://github.com/ridgeline/maps/pull/7";
    let item = json!({
        "repository": "ridgeline/maps", "number": 7, "kind": "pull", "title": "Faster maps",
        "state": "open", "draft": false, "url": url, "author": "theo", "labels": [],
        "updatedAt": "2027-01-10T08:00:00Z",
    });
    let queue = json!({"items": [{"reason": "reviewRequested", "item": item}], "syncedAt": 1});
    stage.answer("github.queue", &queue, cx);
    stage.page(cx);
    tab_to(&stage, "Choose from GitHub", cx);
    stage.press("enter", cx);
    stage.wait("the choice", cx, |this, cx| {
        this.page(cx).contains("What waits for you")
    });
    tab_to(&stage, "Link Pull request", cx);
    stage.press("enter", cx);
    let args = sent(&mut stage, "board.update_card", cx);
    assert_eq!(args["args"]["githubLinks"], json!([url]));
    let page = stage.page(cx);
    assert!(page.contains("ridgeline/maps pull request #7 on GitHub"));
    assert!(!page.contains("What waits for you"));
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
    // It stands there until the server has it, and the field is empty for the next one.
    let page = stage.page(cx);
    assert!(page.contains("Your comment. I have a ladder") && page.contains("Not sent yet."));
    done(&stage, &args, json!("k1"), cx);
    stage.wait("the end of sending", cx, |this, cx| {
        !this.page(cx).contains("I have a ladder")
    });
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
    assert!(page.contains("Oil the hinges"), "{page}");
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

#[gpui::test]
fn a_limit_that_someone_types_on_after_saving_it_stays(cx: &mut TestAppContext) {
    let mut stage = stage("board/settings/b1", cx);
    follows(&mut stage, "board:b1", cx);
    stage.snapshot("board:b1", 1, board(&three()), cx);
    tab_to(&stage, "Cards at most in In progress", cx);
    type_in(stage.window, "3", cx);
    stage.press("enter", cx);
    let first = sent(&mut stage, "board.update", cx);
    assert_eq!(first["args"]["columns"][1]["wipLimit"], 3);
    type_in(stage.window, "0", cx);
    done(&stage, &first, json!(2), cx);
    stage.press("enter", cx);
    stage.wait("the second limit", cx, |this, _| {
        this.left("board.update").len() == 2
    });
    let second = sent(&mut stage, "board.update", cx);
    assert_eq!(second["args"]["columns"][1]["wipLimit"], 30);
}

#[gpui::test]
fn a_limit_that_somebody_else_sets_meanwhile_is_seen_first(cx: &mut TestAppContext) {
    let mut stage = stage("board/settings/b1", cx);
    follows(&mut stage, "board:b1", cx);
    stage.snapshot("board:b1", 1, board(&three()), cx);
    tab_to(&stage, "Cards at most in In progress", cx);
    type_in(stage.window, "3", cx);
    let mut theirs = board(&three())["board"].clone();
    theirs["columns"][1]["wipLimit"] = json!(5);
    theirs["revision"] = json!(2);
    let event = Server::Event {
        stream: "board:b1".into(),
        seq: 2,
        kind: "board".into(),
        data: Some(theirs),
    };
    stage.hear(event, cx);
    reads(&stage, &["This was changed to 5 meanwhile."], cx);
    stage.press("enter", cx);
    let mine = sent(&mut stage, "board.update", cx);
    assert_eq!(mine["args"]["columns"][1]["wipLimit"], 3);
    assert_eq!(mine["args"]["revision"], 2);
}

#[gpui::test]
fn a_draft_for_a_column_that_is_gone_goes_into_another_one(cx: &mut TestAppContext) {
    let mut stage = on_board(&three(), cx);
    stage.page(cx);
    tab_to(&stage, "Add a card to Done", cx);
    stage.press("enter", cx);
    stage.page(cx);
    assert_eq!(stage.focused(cx), "New card in Done");
    type_in(stage.window, "Paint", cx);
    let mut theirs = board(&three())["board"].clone();
    theirs["columns"].as_array_mut().unwrap().remove(2);
    theirs["revision"] = json!(2);
    let event = Server::Event {
        stream: "board:b1".into(),
        seq: 2,
        kind: "board".into(),
        data: Some(theirs),
    };
    stage.hear(event, cx);
    let words = [
        "What didn’t get in",
        "Its column isn’t there any more.",
        "Paint",
    ];
    reads(&stage, &words, cx);
    tab_to(&stage, "Put into To do", cx);
    stage.press("enter", cx);
    let made = sent(&mut stage, "board.create_card", cx);
    assert_eq!(made["args"]["column"], "todo");
    assert_eq!(made["args"]["title"], "Paint");
    assert!(!stage.page(cx).contains("Its column isn’t there any more."));
}

/// Finds each of these where a screen reader does. Text without an ID isn't there.
fn reads(stage: &Stage, all: &[&str], cx: &mut TestAppContext) {
    let page = stage.page(cx);
    for words in all {
        assert!(page.contains(words), "nobody can read {words}: {page}");
    }
}

#[gpui::test]
fn the_list_of_boards_reads_out_what_is_not_there(cx: &mut TestAppContext) {
    let stage = stage("board", cx);
    reads(&stage, &["Looks through the titles and descriptions"], cx);
    stage.snapshot("boards", 2, json!([]), cx);
    reads(&stage, &["There is no board yet."], cx);
}

#[gpui::test]
fn a_board_reads_out_what_is_not_there(cx: &mut TestAppContext) {
    let stage = on_board(&three(), cx);
    reads(&stage, &["Done, 0 cards", "No cards here."], cx);
    tab_to(&stage, "Archived cards", cx);
    stage.press("enter", cx);
    reads(&stage, &["No card of this board is archived."], cx);
}

#[gpui::test]
fn a_link_in_a_description_opens_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let mut stage = stage("board/card/c1", cx);
    follows(&mut stage, "card:c1", cx);
    let notes = "Order it at https://roofs.test/tiles, please.";
    stage.snapshot("card:c1", 1, whole(notes), cx);
    follows(&mut stage, "board:b1", cx);
    stage.snapshot("board:b1", 1, board(&three()), cx);
    tab_to(
        &stage,
        "Open https://roofs.test/tiles from the description",
        cx,
    );
    stage.press("enter", cx);
    let opened = cx.opened_url();
    assert_eq!(opened.as_deref(), Some("https://roofs.test/tiles"));
}

#[gpui::test]
fn a_card_reads_out_its_comments_and_what_is_not_there(cx: &mut TestAppContext) {
    let mut stage = stage("board/card/c1", cx);
    follows(&mut stage, "card:c1", cx);
    stage.snapshot("card:c1", 1, whole(""), cx);
    follows(&mut stage, "board:b1", cx);
    stage.snapshot("board:b1", 1, board(&three()), cx);
    let nothing = [
        "No description yet.",
        "Nobody has this card.",
        "No files.",
        "No labels.",
        "No comments yet.",
        "0 min",
        "Everyone who sees this board sees the address.",
    ];
    reads(&stage, &nothing, cx);
    let comment = json!({
        "id": "k1", "author": "mira", "at": 5, "updatedAt": 5,
        "body": "The **long** ladder https://tools.test/ladder",
    });
    let event = Server::Event {
        stream: "card:c1".into(),
        seq: 2,
        kind: "comment".into(),
        data: Some(json!({"id": "k1", "comment": comment})),
    };
    stage.hear(event, cx);
    // Who wrote it and what, without the marks.
    reads(&stage, &["You, on ", ". The long ladder"], cx);
    let open = "Open https://tools.test/ladder from the comment of You";
    tab_to(&stage, open, cx);
    stage.press("enter", cx);
    let opened = cx.opened_url();
    assert_eq!(opened.as_deref(), Some("https://tools.test/ladder"));
}

#[gpui::test]
fn the_settings_read_out_what_a_choice_means(cx: &mut TestAppContext) {
    let mut stage = stage("board/settings/b1", cx);
    follows(&mut stage, "board:b1", cx);
    let mut private = board(&three());
    private["board"]["private"] = json!(true);
    private["board"]["members"] = json!(["mira"]);
    stage.snapshot("board:b1", 1, private, cx);
    let words = [
        "Members: You",
        "Whoever you take off here is also taken off",
        "An archived board can still be read.",
    ];
    reads(&stage, &words, cx);
}

/// A photo with notes in it that name a place.
fn photo() -> Vec<u8> {
    let mut plain = vec![];
    let picture = image::RgbImage::from_pixel(40, 30, image::Rgb([90, 120, 30]));
    let to = &mut std::io::Cursor::new(&mut plain);
    picture.write_to(to, image::ImageFormat::Jpeg).unwrap();
    let notes = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\0\0\0\0\0 the boat house";
    let length = u16::try_from(notes.len() + 2).unwrap().to_be_bytes();
    let mut photo = plain[..2].to_vec();
    photo.extend([0xff, 0xe1]);
    photo.extend(length);
    photo.extend(notes);
    photo.extend(&plain[2..]);
    photo
}

/// Puts this file on the card, with the dialog of the system.
fn add_file(stage: &mut Stage, name: &str, bytes: &[u8], cx: &mut TestAppContext) -> PathBuf {
    let folder = format!("aulora-card-{name}-{}", std::process::id());
    let folder = std::env::temp_dir().join(folder);
    std::fs::create_dir_all(&folder).unwrap();
    let source = folder.join(name);
    std::fs::write(&source, bytes).unwrap();
    follows(stage, "card:c1", cx);
    stage.snapshot("card:c1", 1, whole(""), cx);
    follows(stage, "board:b1", cx);
    stage.snapshot("board:b1", 1, board(&three()), cx);
    stage.page(cx);
    tab_to(stage, "Add files", cx);
    stage.press("enter", cx);
    cx.simulate_path_prompt_response(move |_| Some(vec![source]));
    folder
}

#[gpui::test]
fn a_photo_reaches_the_board_without_its_place(cx: &mut TestAppContext) {
    let mut stage = stage("board/card/c1", cx);
    let photo = photo();
    let folder = add_file(&mut stage, "lake.jpg", &photo, cx);
    let start = sent(&mut stage, "attachments.start", cx);
    let place = json!({"kind": "board", "id": "b1"});
    assert_eq!(start["args"]["place"], place);
    let size = start["args"]["size"].as_u64().unwrap();
    assert!(size < photo.len() as u64);
    let started = json!({"id": "u1", "partSize": 4 * 1024 * 1024, "parts": 1});
    done(&stage, &start, started, cx);
    stage.wait("the photo", cx, |this, _| {
        let mut parts = this.puts.iter();
        parts.any(|(_, bytes)| bytes.len() as u64 == size)
    });
    let words = b"the boat house";
    let says = |bytes: &[u8]| bytes.windows(words.len()).any(|some| some == words);
    assert!(says(&photo));
    for (_, bytes) in &stage.puts {
        assert!(!says(bytes), "the place left this computer");
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

#[gpui::test]
fn a_card_asks_before_a_place_can_leave(cx: &mut TestAppContext) {
    // What cameras store without developing it can't be cleaned.
    let mut raw = b"II*\0\x08\0\0\0".to_vec();
    raw.resize(64, 0);
    let mut stage = stage("board/card/c1", cx);
    let folder = add_file(&mut stage, "lake.tif", &raw, cx);
    stage.wait("the question", cx, |this, cx| {
        this.page(cx).contains("Send anyway lake.tif")
    });
    reads(&stage, &["Whoever gets it may see where it was taken."], cx);
    assert!(stage.left("attachments.start").is_empty());
    tab_to(&stage, "Remove lake.tif", cx);
    stage.press("enter", cx);
    let page = stage.page(cx);
    assert!(!page.contains("lake.tif") && stage.left("attachments.start").is_empty());

    tab_to(&stage, "Add files", cx);
    stage.press("enter", cx);
    let source = folder.join("lake.tif");
    cx.simulate_path_prompt_response(move |_| Some(vec![source]));
    stage.wait("the question again", cx, |this, cx| {
        this.page(cx).contains("Send anyway lake.tif")
    });
    tab_to(&stage, "Send anyway lake.tif", cx);
    stage.press("enter", cx);
    sent(&mut stage, "attachments.start", cx);
    std::fs::remove_dir_all(&folder).unwrap();
}
