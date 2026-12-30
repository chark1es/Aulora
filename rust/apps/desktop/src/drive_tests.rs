//! The files of an account in a whole window, with nothing but the keyboard. The test plays the
//! server, as in the tests of the chat.
use crate::{
    chat::tests::Stage,
    desktop::tests::{compose, type_in},
    settings_tests::refuse,
};
use aulora_account::{Bytes, Event, fixtures::id};
use aulora_api::{
    Code, Failure, Server,
    attachments::PART,
    documents::{
        Block, CellContent, CellFormat, Content, Edits, Paragraph, SheetEdit, Text, TextEdit,
        TextFormat, TextKind, Word, WordEdit,
    },
    files::File,
};
use aulora_storage::DraftSave;
use aulora_ui_gpui::kit;
use gpui::{
    Bounds, ClipboardItem, Modifiers, MouseButton, Pixels, Point, ScrollDelta, ScrollEvent,
    TestAppContext, VisualTestContext, point, px,
};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, time::Duration};

const PLACE: &[u8] = b"the boat house";

const FIND: &str = if cfg!(target_os = "macos") {
    "cmd-f"
} else {
    "ctrl-f"
};

/// What the slides, the shapes and the buttons for a shape are called. Each of these is one stop for
/// Tab, and the arrow keys go through it.
const WALKS: [&str; 8] = [
    "Slide ",
    "Shape: ",
    "Text: ",
    "Picture: ",
    "Left",
    "Narrower",
    "Fill: ",
    "Line: ",
];

/// Goes on with Tab until something has the keyboard whose name begins like this, and with the arrow
/// keys through what is one stop.
fn tab_until(stage: &Stage, beginning: &str, cx: &mut TestAppContext) {
    let mut passed = vec![];
    for _ in 0..100 {
        let mut here = stage.focused(cx);
        if here.starts_with(beginning) {
            return;
        }
        // The canvas is called after its slide, and moves a shape by the same keys.
        let walks = WALKS.iter().any(|own| here.starts_with(own)) && !here.contains(" with ");
        if walks {
            stage.press("home", cx);
            loop {
                let next = stage.focused(cx);
                if next.starts_with(beginning) {
                    return;
                }
                stage.press("down", cx);
                here = stage.focused(cx);
                if here == next {
                    break;
                }
            }
        }
        passed.push(here);
        stage.press("tab", cx);
    }
    panic!("Tab never came to {beginning}, only to {passed:?}");
}

fn press_on(stage: &Stage, name: &str, cx: &mut TestAppContext) {
    tab_until(stage, name, cx);
    stage.press("enter", cx);
}

fn says(stage: &mut Stage, words: &'static str, cx: &mut TestAppContext) {
    stage.wait(words, cx, |this, cx| this.page(cx).contains(words));
}

fn file(revision: i64) -> Value {
    json!({
        "id": "lake", "name": "lake.txt", "format": "text",
        "place": {"kind": "channel", "id": "general"}, "owner": "mira", "people": [],
        "revision": revision, "size": 5, "savedBy": "mira", "savedAt": 100, "createdAt": 1,
        "canEdit": true, "canManage": true, "conflicts": 0, "lost": false, "deletedAt": null,
    })
}

/// The files of the channel `general`, where one text is.
fn open_channel(cx: &mut TestAppContext) -> Stage {
    let mut stage = Stage::new(cx);
    stage.go("drive/channel/general", cx);
    stage.wait("the list of files", cx, |this, _| {
        let own = |frame: &Value| frame["stream"] == "files:channel:general";
        this.frames.iter().any(own)
    });
    let page = json!({"files": [file(1)], "next": null});
    stage.snapshot("files:channel:general", 1, page, cx);
    says(&mut stage, "lake.txt", cx);
    stage
}

fn done(stage: &Stage, command: &str, output: Value, cx: &mut TestAppContext) {
    let frame = stage.left(command)[0].clone();
    let op = id(frame["op"].as_str().unwrap());
    stage.hear(Server::Done { op, output }, cx);
}

fn plain_picture() -> Vec<u8> {
    picture_of(3, 2)
}

fn picture_of(width: u32, height: u32) -> Vec<u8> {
    let mut plain = vec![];
    let picture = image::RgbaImage::from_pixel(width, height, image::Rgba([9, 8, 7, 255]));
    let to = &mut std::io::Cursor::new(&mut plain);
    picture.write_to(to, image::ImageFormat::Png).unwrap();
    plain
}

/// A picture whose camera wrote something into it.
fn photo() -> Vec<u8> {
    let plain = plain_picture();
    let notes = [b"MM\0*".as_slice(), PLACE].concat();
    // Behind the head, which ends at 33. Nobody here looks at the checksum.
    let mut photo = plain[..33].to_vec();
    photo.extend((notes.len() as u32).to_be_bytes());
    photo.extend(b"eXIf");
    photo.extend(notes);
    photo.extend([0; 4]);
    photo.extend(&plain[33..]);
    photo
}

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[gpui::test]
fn a_file_is_named_moved_and_changed_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let mut stage = open_channel(cx);
    press_on(&stage, "Options for lake.txt", cx);
    press_on(&stage, "Rename", cx);
    assert_eq!(stage.focused(cx), "New name");
    let all = if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    };
    stage.press(all, cx);
    type_in(stage.window, "shore.txt", cx);
    stage.press("enter", cx);
    stage.wait("the new name", cx, |this, _| {
        !this.left("files.rename").is_empty()
    });
    assert_eq!(
        stage.left("files.rename")[0]["args"]["name"],
        json!("shore.txt")
    );
    done(&stage, "files.rename", Value::Null, cx);

    // The form for another place has the keyboard, says who can read what is there, and goes
    // away without a change.
    press_on(&stage, "Move", cx);
    assert_eq!(stage.focused(cx), "Move to");
    let words = "In a channel, everybody who sees it can read the file.";
    assert!(stage.page(cx).contains(words));
    stage.press("escape", cx);
    assert!(!stage.page(cx).contains(words));
    assert!(stage.left("files.move").is_empty());

    press_on(&stage, "lake.txt, You", cx);
    let opened = json!({"file": file(1), "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": []});
    stage.answer("files.open", &opened, cx);
    stage.answer("files.conflicts", &json!([]), cx);
    let content = Content::Text(Text {
        kind: TextKind::Text,
        text: vec!["tiles".into()],
    });
    let part = json!({"revision": 1, "parts": 1, "content": content});
    stage.answer("files/view", &part, cx);
    says(&mut stage, "Text of the file", cx);
    tab_until(&stage, "Text of the file", cx);
    type_in(stage.window, "blue ", cx);
    says(&mut stage, "Saving…", cx);
    // Typing leaves after a pause.
    std::thread::sleep(Duration::from_millis(900));
    cx.executor().advance_clock(Duration::from_millis(900));
    let saved = json!({"is": "saved", "merged": false, "staleCharts": false,
        "saved": {"revision": 2, "head": 2, "conflict": null, "fork": null}});
    stage.answer("files/edit", &saved, cx);
    stage.wait("the end of saving", cx, |this, cx| {
        !this.page(cx).contains("Saving…")
    });
}

#[gpui::test]
fn a_picture_is_added_without_its_place_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let name = format!("aulora-drive-keys-{}", std::process::id());
    let folder = Folder(std::env::temp_dir().join(name));
    fs::create_dir_all(&folder.0).unwrap();
    let picture = folder.0.join("boat.png");
    fs::write(&picture, photo()).unwrap();

    let mut stage = open_channel(cx);
    press_on(&stage, "Add files", cx);
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(move |_| Some(vec![picture]));
    says(&mut stage, "This picture says where it was taken.", cx);
    // The question has the keyboard, and neither answer is chosen.
    assert_eq!(stage.focused(cx), "Question about the files");
    stage.press("enter", cx);
    assert!(stage.left("attachments.start").is_empty());
    press_on(&stage, "Add without the place", cx);
    stage.wait("the upload", cx, |this, _| {
        !this.left("attachments.start").is_empty()
    });
    assert!(!stage.page(cx).contains("says where it was taken"));
    let started = json!({"id": "a1", "partSize": 4 * 1024 * 1024, "parts": 1});
    done(&stage, "attachments.start", started, cx);
    stage.wait("the picture", cx, |this, _| !this.puts.is_empty());
    let (_, sent) = stage.puts.remove(0);
    assert!(sent.len() < photo().len() && sent.starts_with(b"\x89PNG"));
    assert!(!sent.windows(PLACE.len()).any(|part| part == PLACE));
}

#[gpui::test]
fn a_file_of_google_drive_is_linked_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let mut stage = open_channel(cx);
    let connection = json!([{"service": "googleDrive", "state": "active", "id": "c1",
        "account": {"id": "1", "name": "mira@example.org"}, "access": "write", "lost": null,
        "connectedAt": 1, "restingUntil": null}]);
    stage.answer("connections.list", &connection, cx);
    press_on(&stage, "Google documents", cx);
    stage.answer("files.google", &json!([]), cx);
    let picks = json!([{"connection": "c1", "driveFile": "d1", "until": 1_900_000_000_000_i64,
        "seen": {"name": "Plan.docx", "can": "link", "why": null}, "linked": null}]);
    stage.answer("drive/picked", &picks, cx);
    says(&mut stage, "Connected as mira@example.org.", cx);
    // Whoever looks for the channel here is told where the copy goes, and why.
    let page = stage.page(cx);
    assert!(page.contains("Copy to My files: Plan.docx"), "{page}");
    assert!(page.contains("and not into a channel yet"), "{page}");
    press_on(&stage, "Keep linked: Plan.docx", cx);
    assert_eq!(stage.focused(cx), "Link a file");
    let terms = json!({"text": ["Google keeps old versions for a while."], "id": "t1"});
    stage.answer("files.driveTerms", &terms, cx);
    says(&mut stage, "Google keeps old versions for a while.", cx);
    press_on(&stage, "Private", cx);
    // Without the numbers of Google's history nobody can agree.
    refuse(&mut stage, "drive/history", Code::Unavailable, cx);
    says(
        &mut stage,
        "can be linked once that is known. Not like this.",
        cx,
    );
    press_on(&stage, "Try again", cx);
    stage.answer("files.driveTerms", &terms, cx);
    let history = json!({"versions": 102, "pinned": 3, "unpinned": 99, "headroom": 177,
        "earlyPurge": false});
    stage.answer("drive/history", &history, cx);
    says(&mut stage, "Google Drive has at least 102 versions", cx);
    assert!(!stage.page(cx).contains("Try again"));
    press_on(&stage, "I have read this. Link the file", cx);
    stage.answer("drive/link", &json!("n1"), cx);
    says(&mut stage, "Linked. Both sides are kept the same", cx);
}

/// Somebody else's account keeps this file linked, and only they can agree to where it is now.
#[gpui::test]
fn an_editor_sees_whom_a_moved_file_waits_for(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    let opened = json!({"file": file(1), "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": ["l1"]});
    stage.answer("files.open", &opened, cx);
    let link = json!({"state": "stopped", "reasons": ["the Drive file moved"], "notices": [],
        "waitingSince": 1_799_999_000_000_i64, "audience": null, "holder": "theo", "revision": 1,
        "gaps": [], "copy": null});
    stage.answer("drive/status", &link, cx);
    says(&mut stage, "This file was moved in Google Drive", cx);
    let page = stage.page(cx);
    assert!(page.contains("can let the link follow it. Ask "), "{page}");
    assert!(page.contains("has waited since"), "{page}");
    assert!(!page.contains("Go on"), "the server would refuse it");
}

/// Before a link ends, somebody reads what that does and what is still open.
#[gpui::test]
fn a_link_to_google_drive_is_ended_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    let opened = |links: Value| {
        json!({"file": file(1), "way": "edit_original", "reason": null,
            "url": "/v2/files/content/a", "links": links})
    };
    stage.answer("files.open", &opened(json!(["l1"])), cx);
    let link = |ending: Value| {
        json!({"state": "active", "reasons": [], "notices": [], "audience": null, "revision": 1,
            "gaps": [], "copy": null, "ending": ending})
    };
    // Whoever may not end it finds no button.
    stage.answer("drive/status", &link(Value::Null), cx);
    says(&mut stage, "Both are kept the same", cx);
    assert!(!stage.page(cx).contains("End the link"));
    // The app has asked for Mira's own stream once more, before that of the file. Until its answer
    // is here, the connection takes no event of it.
    stage.wait("the file's stream", cx, |this, _| {
        this.frames
            .iter()
            .any(|frame| frame["stream"] == "file:lake")
    });
    let mira = aulora_account::fixtures::user(true, &[], false);
    stage.snapshot("user:mira", 2, mira, cx);
    let news = Server::Event {
        stream: "user:mira".into(),
        seq: 3,
        kind: "file_notice".into(),
        data: Some(json!({"id": "n1", "file": "lake"})),
    };
    stage.hear(news, cx);
    stage.answer("files.open", &opened(json!(["l1"])), cx);
    stage.answer("drive/status", &link(json!({})), cx);
    says(&mut stage, "End the link…", cx);

    press_on(&stage, "End the link…", cx);
    assert_eq!(stage.focused(cx), "End the link to Google Drive");
    says(&mut stage, "Both files stay as they are", cx);
    // Escape is no.
    stage.press("escape", cx);
    assert!(!stage.page(cx).contains("Both files stay as they are"));
    press_on(&stage, "End the link…", cx);
    // Somebody has saved meanwhile.
    let unsent = json!({"unsent": true, "uncertain": false, "missing": false, "conflict": false,
        "copy": false});
    stage.answer("drive/status", &link(unsent.clone()), cx);
    says(&mut stage, "isn’t in Google Drive yet", cx);
    says(&mut stage, "You can wait until that is done", cx);
    press_on(&stage, "End it all the same", cx);
    stage.wait("the decision", cx, |this, _| {
        this.question("drive/decide").is_some()
    });
    assert_eq!(
        stage.question("drive/decide"),
        Some(&json!({"link": "l1", "step": {"do": "end", "seen": unsent}}))
    );
    // The server didn't take it, so the question is still there.
    refuse(&mut stage, "drive/decide", Code::Invalid, cx);
    says(&mut stage, "Not like this.", cx);
    press_on(&stage, "End it all the same", cx);
    stage.answer("drive/decide", &Value::Null, cx);
    says(&mut stage, "The link to Google Drive has ended", cx);
    let news = Server::Event {
        stream: "user:mira".into(),
        seq: 4,
        kind: "file_notice".into(),
        data: Some(json!({"id": "n2", "file": "lake"})),
    };
    stage.hear(news, cx);
    stage.answer("files.open", &opened(json!([])), cx);
    stage.wait("no link", cx, |this, cx| {
        !this.page(cx).contains("End the link")
    });
}

fn lines_of(lines: &[&str]) -> Content {
    let block = |(index, text): (usize, &&str)| {
        Block::Paragraph(Paragraph {
            index,
            text: (*text).into(),
            locked: vec![],
            runs: vec![],
            links: vec![],
            style: None,
            align: None,
            list: None,
        })
    };
    Content::Word(Word {
        styles: vec![],
        blocks: lines.iter().enumerate().map(block).collect(),
    })
}

/// A Google Doc with one line.
fn open_document(cx: &mut TestAppContext) -> Stage {
    let mut stage = Stage::new(cx);
    stage.go("drive/google/plan", cx);
    let opened = json!({
        "file": {"id": "plan", "name": "Plan", "kind": "document", "modifiedAt": 1, "addedAt": 1,
            "connected": true},
        "trashed": false, "formats": ["docx", "pdf"], "copies": [],
    });
    stage.answer("google/open", &opened, cx);
    let tab = json!({"id": "t1", "title": "Tab 1", "level": 0});
    let read = json!({"revision": "r1", "canEdit": true, "tabs": [tab], "tab": "t1", "parts": 1,
        "content": lines_of(&["Tiles"])});
    stage.answer("google/read", &read, cx);
    says(&mut stage, "Change: Tiles", cx);
    stage
}

#[gpui::test]
fn all_of_a_google_document_is_shown_and_nothing_changed_in_it(cx: &mut TestAppContext) {
    let mut stage = open_document(cx);
    press_on(&stage, "Show all of it", cx);
    says(&mut stage, "Google is writing it…", cx);
    let all = json!({"modifiedAt": 1, "parts": 1, "content": lines_of(&["Tiles", "Harbour"])});
    stage.answer("google/view", &all, cx);
    says(&mut stage, "Harbour", cx);
    let page = stage.page(cx);
    assert!(page.contains("nothing can be changed in it"), "{page}");
    assert!(!page.contains("Change: "), "{page}");
    // The way back has the keyboard.
    assert_eq!(stage.focused(cx), "Back to the document");
    stage.press("enter", cx);
    says(&mut stage, "Change: Tiles", cx);
    assert!(!stage.page(cx).contains("Harbour"));
}

/// A workbook with one sheet and these cells.
fn costs(cells: &[(&str, &str)]) -> Value {
    let cell = |(at, text): &(&str, &str)| json!({"at": at, "holds": CellContent::Text((*text).into()), "result": null, "format": 0});
    json!({"kind": "workbook", "holds": {
        "sheets": [{"name": "Costs", "hidden": false, "cells": true, "columns": [], "rows": [],
            "merged": [], "frozen": [0, 0]}],
        "formats": [],
        "cells": [{"sheet": 0, "cells": cells.iter().map(cell).collect::<Vec<_>>()}]}})
}

/// What the cells say that are drawn, in their order.
fn cells(stage: &Stage, cx: &mut TestAppContext) -> Vec<String> {
    let page: Value = serde_json::from_str(&stage.page(cx)).unwrap();
    let nodes = page["nodes"].as_object().unwrap().values();
    let own = nodes.filter(|node| node["aria"]["role"] == "GridCell");
    own.map(|node| node["aria"]["label"].as_str().unwrap().to_owned())
        .collect()
}

#[gpui::test]
fn a_large_sheet_is_changed_at_its_far_end(cx: &mut TestAppContext) {
    let mut file = file(1);
    (file["name"], file["format"]) = (json!("costs.xlsx"), json!("xlsx"));
    let opened = json!({"file": file, "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": []});
    let content = costs(&[("A1", "first"), ("XEZ900000", "last")]);
    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    stage.answer("files.open", &opened, cx);
    let part = json!({"revision": 1, "parts": 1, "content": content});
    stage.answer("files/view", &part, cx);
    says(&mut stage, "A1: first", cx);

    // The wheel, and then the bars, go as far as there is something, and a little farther.
    let mut view = VisualTestContext::from_window(stage.window.into(), cx);
    let bounds = view.debug_bounds("grid").unwrap();
    let scroll = |view: &mut VisualTestContext, x: f32, y: f32| {
        view.simulate_event(ScrollEvent {
            position: bounds.center(),
            delta: ScrollDelta::Pixels(point(px(x), px(y))),
            ..ScrollEvent::default()
        });
    };
    let has = |all: &[String], name: &str| all.iter().any(|cell| cell == name);
    scroll(&mut view, -1e9, -1e9);
    let all = cells(&stage, cx);
    assert!(has(&all, "XFD900020: ") && !has(&all, "A1: first"));
    // Of all these cells only those in view are there.
    assert!(all.len() < 1_000, "{}", all.len());
    scroll(&mut view, 1e9, 1e9);
    assert!(has(&cells(&stage, cx), "A1: first"));
    let (left, plain) = (MouseButton::Left, Modifiers::default());
    let end = point(bounds.right() - px(6.), bounds.bottom() - px(18.));
    view.simulate_mouse_down(end, left, plain);
    view.simulate_mouse_up(end, left, plain);
    assert!(has(&cells(&stage, cx), "A900020: "));

    tab_until(&stage, "Table Costs", cx);
    // The last cell that holds something, and not the empty rows behind it.
    stage.press("ctrl-end", cx);
    assert!(has(&cells(&stage, cx), "XEZ900000: last"));
    stage.press("enter", cx);
    assert_eq!(stage.focused(cx), "Content of XEZ900000");
    let all = if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    };
    stage.press(all, cx);
    type_in(stage.window, "last of all", cx);
    stage.press("enter", cx);
    // The next cell is one key away.
    assert_eq!(stage.focused(cx), "Table Costs");
    settles(cx);
    stage.wait("an edit", cx, |this, _| {
        this.question("files/edit").is_some()
    });
    let step = &stage.question("files/edit").unwrap()["edits"]["steps"][0];
    assert_eq!(
        (&step["sheet"], &step["cell"]),
        (&json!("Costs"), &json!("XEZ900000"))
    );
    assert_eq!(step["seen"], json!(CellContent::Text("last".into())));
    assert_eq!(
        step["content"],
        json!(CellContent::Text("last of all".into()))
    );
}

#[gpui::test]
fn a_sheet_looks_as_its_file_says(cx: &mut TestAppContext) {
    let mut file = file(1);
    (file["name"], file["format"]) = (json!("costs.xlsx"), json!("xlsx"));
    let opened = json!({"file": file, "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": []});
    let mut content = costs(&[
        ("A1", "month"),
        ("B2", "all of May"),
        ("C3", "under it"),
        ("D2", "hidden"),
        ("A500", "end"),
    ]);
    let sheet = &mut content["holds"]["sheets"][0];
    sheet["frozen"] = json!([1, 1]);
    sheet["merged"] = json!(["B2:C3"]);
    sheet["columns"] = json!([{"first": 4, "last": 4, "width": null, "hidden": true}]);
    sheet["rows"] = json!([{"row": 5, "height": 45.0, "hidden": false}]);
    content["holds"]["cells"][0]["parted"] = json!(["B2"]);
    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    stage.answer("files.open", &opened, cx);
    let part = json!({"revision": 1, "parts": 1, "content": content});
    stage.answer("files/view", &part, cx);
    says(&mut stage, "A1: month", cx);

    let has = |all: &[String], name: &str| all.iter().any(|cell| cell == name);
    let all = cells(&stage, cx);
    assert!(has(&all, "B2 to C3: all of May"), "{all:?}");
    // What is under it isn't shown, and neither is the hidden column.
    let lost = |cell: &String| cell.contains("under it") || cell.contains("hidden");
    assert!(!all.iter().any(lost), "{all:?}");

    // The keyboard takes the cells that are shown as one in one step, and passes column D.
    tab_until(&stage, "Table Costs", cx);
    stage.press("down right right", cx);
    stage.press("enter", cx);
    assert_eq!(stage.focused(cx), "Content of E2");
    let warning = "all of it gets one look";
    assert!(!stage.page(cx).contains(warning));
    stage.press("escape", cx);
    assert_eq!(stage.focused(cx), "Table Costs");
    stage.press("left enter", cx);
    assert_eq!(stage.focused(cx), "Content of B2");
    assert!(stage.page(cx).contains(warning));
    stage.press("escape", cx);

    // The first row stays in sight at the other end, and no cell is there twice.
    stage.press("ctrl-end", cx);
    let mut all = cells(&stage, cx);
    assert!(has(&all, "A1: month") && has(&all, "A500: end"), "{all:?}");
    assert!(!has(&all, "A2: "));
    let count = all.len();
    all.sort();
    all.dedup();
    assert_eq!(all.len(), count);
}

#[gpui::test]
fn cells_get_a_format_and_become_one_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let mut file = file(1);
    (file["name"], file["format"]) = (json!("costs.xlsx"), json!("xlsx"));
    let opened = json!({"file": file, "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": []});
    let has = |revision: i64| {
        let content = costs(&[("A1", "month"), ("B2", "May"), ("C2", "June")]);
        json!({"revision": revision, "parts": 1, "content": content})
    };
    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    stage.answer("files.open", &opened, cx);
    stage.answer("files/view", &has(1), cx);
    says(&mut stage, "A1: month", cx);

    // Shift chooses more, and Escape goes back to the first of them.
    tab_until(&stage, "Table Costs", cx);
    stage.press("down right shift-right shift-down", cx);
    says(&mut stage, "B2 to C3: 4 cells are chosen.", cx);
    stage.press("escape", cx);
    assert!(!stage.page(cx).contains("cells are chosen"));
    stage.press("shift-right", cx);
    says(&mut stage, "B2 to C2: 2 cells are chosen.", cx);
    press_on(&stage, "Format", cx);
    press_on(&stage, "Number format", cx);
    press_on(&stage, "12%", cx);
    let steps = |edits: &Value| -> Vec<SheetEdit> {
        assert_eq!(edits["kind"], "workbook");
        serde_json::from_value(edits["steps"].clone()).unwrap()
    };
    let number = SheetEdit::FormatCells {
        sheet: "Costs".into(),
        range: "B2:C2".into(),
        format: CellFormat {
            number: Some("0%".into()),
            ..CellFormat::default()
        },
    };
    assert_eq!(steps(&saves(&mut stage, &has(2), cx)), [number]);

    // They are still chosen. What would go is said before it goes.
    says(&mut stage, "B2 to C2: 2 cells are chosen.", cx);
    press_on(&stage, "Show them as one cell", cx);
    says(
        &mut stage,
        "One other cell holds something, and that goes.",
        cx,
    );
    press_on(&stage, "Leave them", cx);
    settles(cx);
    assert!(!stage.page(cx).contains("One other cell"));
    assert!(stage.question("files/edit").is_none());
    press_on(&stage, "Show them as one cell", cx);
    press_on(&stage, "Empty them and show all as one", cx);
    let mut now = has(3);
    now["content"]["holds"]["sheets"][0]["merged"] = json!(["B2:C2"]);
    now["content"]["holds"]["cells"][0]["cells"][2]["holds"] = json!(CellContent::Empty);
    let wanted = [
        SheetEdit::Set {
            sheet: "Costs".into(),
            cell: "C2".into(),
            seen: CellContent::Text("June".into()),
            content: CellContent::Empty,
            number: None,
        },
        SheetEdit::MergeCells {
            sheet: "Costs".into(),
            range: "B2:C2".into(),
        },
    ];
    assert_eq!(steps(&saves(&mut stage, &now, cx)), wanted);
    says(&mut stage, "B2 to C2: May", cx);
    press_on(&stage, "Split the cells", cx);
    let apart = SheetEdit::UnmergeCells {
        sheet: "Costs".into(),
        range: "B2:C2".into(),
    };
    assert_eq!(steps(&saves(&mut stage, &has(4), cx)), [apart]);
}

#[gpui::test]
fn a_percentage_that_is_typed_is_a_number_unless_somebody_wants_a_text(cx: &mut TestAppContext) {
    let first = costs(&[("A1", "share")]);
    let mut stage = open_as("costs.xlsx", "xlsx", &first, cx);
    says(&mut stage, "A1: share", cx);
    tab_until(&stage, "Table Costs", cx);
    stage.press("down enter", cx);
    assert_eq!(stage.focused(cx), "Content of A2");
    type_in(stage.window, "25%", cx);
    stage.press("enter", cx);
    says(
        &mut stage,
        "A2: “25%” was read as 25%, which is the number 0.25.",
        cx,
    );
    let set = |seen, content| SheetEdit::Set {
        sheet: "Costs".into(),
        cell: "A2".into(),
        seen,
        content,
        number: None,
    };
    let format = |number: &str| SheetEdit::FormatCells {
        sheet: "Costs".into(),
        range: "A2".into(),
        format: CellFormat {
            number: Some(number.into()),
            ..CellFormat::default()
        },
    };
    let quarter = CellContent::Number(0.25);
    let both = costs(&[("A1", "share"), ("A2", "25%")]);
    let mut now = json!({"revision": 2, "parts": 1, "content": both});
    now["content"]["holds"]["formats"] = json!([{}, {"number": "0%"}]);
    now["content"]["holds"]["cells"][0]["cells"][1] =
        json!({"at": "A2", "holds": quarter, "result": null, "format": 1});
    let edits = saves(&mut stage, &now, cx);
    let steps = [set(CellContent::Empty, quarter.clone()), format("0%")];
    assert_eq!(edits["steps"], json!(steps));

    // It still says so once that is saved.
    press_on(&stage, "Keep it as text", cx);
    let text = CellContent::Text("25%".into());
    now["revision"] = json!(3);
    now["content"]["holds"]["cells"][0]["cells"][1] =
        json!({"at": "A2", "holds": text, "result": null, "format": 0});
    let edits = saves(&mut stage, &now, cx);
    assert_eq!(
        edits["steps"],
        json!([set(quarter, text), format("General")])
    );
    assert!(!stage.page(cx).contains("was read as"));
}

#[gpui::test]
fn cells_are_chosen_with_the_pointer(cx: &mut TestAppContext) {
    let mut stage = open_costs([30, 9], &[], cx);
    let mut view = VisualTestContext::from_window(stage.window.into(), cx);
    // Rows have two digits here. A frame of two pixels is around everything.
    let grid = view.debug_bounds("grid").unwrap();
    let there = |row: u16, column: u16| {
        let (x, y) = (
            kit::space(8 + 30 * column + 15),
            kit::space(7 + 8 * row + 4),
        );
        grid.origin + point(x + px(2.), y + px(2.))
    };
    let (left, plain) = (MouseButton::Left, Modifiers::default());
    view.simulate_mouse_down(there(2, 2), left, plain);
    view.simulate_mouse_move(there(1, 1), left, plain);
    view.simulate_mouse_move(there(0, 1), left, plain);
    view.simulate_mouse_up(there(0, 1), left, plain);
    says(&mut stage, "B1 to C3: 6 cells are chosen.", cx);
    // It has let go, so nothing more is chosen on the way.
    view.simulate_mouse_move(there(4, 0), None::<MouseButton>, plain);
    says(&mut stage, "B1 to C3: 6 cells are chosen.", cx);
    view.simulate_click(there(0, 0), plain);
    says(&mut stage, "A1: first", cx);
    assert!(!stage.page(cx).contains("cells are chosen"));
    view.simulate_click(there(3, 1), Modifiers::shift());
    says(&mut stage, "A1 to B4: 8 cells are chosen.", cx);
}

#[gpui::test]
fn what_was_typed_while_others_were_faster_is_taken_change_by_change(cx: &mut TestAppContext) {
    let read = |revision: &str, lines: &[&str]| {
        json!({"revision": revision, "canEdit": true, "tab": "t1", "parts": 1,
            "tabs": [{"id": "t1", "title": "Tab 1", "level": 0}], "content": lines_of(lines)})
    };
    let moved = json!({"is": "moved", "revision": null, "why": "Somebody else was faster."});
    let step = |stage: &mut Stage, revision: &str, cx: &mut TestAppContext| {
        stage.wait("what was chosen", cx, |this, _| {
            this.question("google/edit").is_some()
        });
        let sent = stage.question("google/edit").unwrap().clone();
        assert_eq!(sent["revision"], json!(revision), "{sent}");
        sent["change"]["edits"]["steps"].clone()
    };
    let mut stage = open_document(cx);
    press_on(&stage, "Change: Tiles", cx);
    type_in(stage.window, " and slate", cx);
    stage.press("enter", cx);
    std::thread::sleep(Duration::from_millis(1_600));
    cx.executor().advance_clock(Duration::from_millis(1_600));
    stage.answer("google/edit", &moved, cx);
    // Until it is known how the document reads now, there is nothing to compare.
    says(&mut stage, "Your change isn’t in the document.", cx);
    assert!(!stage.page(cx).contains("Yours beside how it is now"));
    let now = read("r2", &["Plan", "Tiles or wood"]);
    stage.answer("google/read", &now, cx);
    // Somebody has put a line above it and changed it, so nobody can say that it is still the same one.
    says(&mut stage, "Change 1 of 1, Paragraph 2, after “Plan”.", cx);
    let page = stage.page(cx);
    assert!(page.contains("This can be another place by now. Choose one."));
    assert!(page.contains("Now: “ or wood”. Yours: “ and slate”. Nothing is chosen yet."));
    assert!(page.contains("One change has no choice yet."));
    assert!(page.contains("Copy what I typed"));

    tab_until(&stage, "Yours beside how it is now", cx);
    stage.press("right", cx);
    says(&mut stage, "Everything is chosen.", cx);
    press_on(&stage, "Save what is chosen", cx);
    let own = json!([{"change": "type", "paragraph": 1, "seen": "Tiles or wood", "start": 6,
        "end": 13, "new": "and slate"}]);
    assert_eq!(step(&mut stage, "r2", cx), own);

    // Somebody is faster once more. It is still at its place, and that alone says nothing.
    stage.answer("google/edit", &moved, cx);
    let now = read("r3", &["Plan", "Tiles or stone"]);
    stage.answer("google/read", &now, cx);
    says(&mut stage, "Change 1 of 2, Paragraph 2, after “Plan”.", cx);
    assert!(stage.page(cx).contains("2 changes have no choice yet."));
    tab_until(&stage, "Yours beside how it is now", cx);
    stage.press("right", cx);
    says(&mut stage, "Yours is taken.", cx);
    stage.press("down", cx);
    says(&mut stage, "Change 2 of 2, Paragraph 2, after “Plan”.", cx);
    stage.press("left", cx);
    says(&mut stage, "It stays as it is now.", cx);
    stage.press("up", cx);
    says(&mut stage, "Change 1 of 2, Paragraph 2, after “Plan”.", cx);
    assert!(
        stage
            .page(cx)
            .contains("Now: “or”. Yours: “and”. Yours is taken.")
    );
    press_on(&stage, "Save what is chosen", cx);
    let own = json!([{"change": "type", "paragraph": 1, "seen": "Tiles or stone", "start": 6,
        "end": 8, "new": "and"}]);
    assert_eq!(step(&mut stage, "r3", cx), own);
    let saved = json!({"is": "saved", "revision": "r4", "merged": false, "checked": true,
        "review": []});
    stage.answer("google/edit", &saved, cx);
    let now = read("r4", &["Plan", "Tiles and stone"]);
    stage.answer("google/read", &now, cx);
    says(&mut stage, "Change: Tiles and stone", cx);
    assert!(!stage.page(cx).contains("Yours beside how it is now"));
}

#[gpui::test]
fn cells_of_a_google_sheet_come_once_somebody_is_there(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.go("drive/google/plan", cx);
    let opened = json!({
        "file": {"id": "plan", "name": "Plan", "kind": "spreadsheet", "modifiedAt": 1,
            "addedAt": 1, "connected": true},
        "trashed": false, "formats": [], "copies": [],
    });
    stage.answer("google/open", &opened, cx);
    let read = |cells: &[(&str, &str)]| {
        json!({"revision": "r1", "canEdit": true, "tab": "Costs", "parts": 1,
            "tabs": [{"id": "Costs", "title": "Costs", "level": 0, "size": [1_000, 40]}],
            "content": costs(cells)})
    };
    stage.answer("google/read", &read(&[("A1", "first")]), cx);
    says(&mut stage, "A1: first", cx);

    tab_until(&stage, "Table Costs", cx);
    stage.press("ctrl-end", cx);
    // Nobody types over something that they don't see yet.
    assert!(
        stage
            .page(cx)
            .contains("AN1000: These cells aren’t here yet.")
    );
    stage.press("enter", cx);
    assert_eq!(stage.focused(cx), "Table Costs");
    cx.executor().advance_clock(Duration::from_millis(200));
    stage.wait("the last cells", cx, |this, _| {
        this.question("google/read").is_some()
    });
    let range = stage.question("google/read").unwrap()["range"].clone();
    assert!(range.as_str().unwrap().ends_with(":AN1000"), "{range}");
    stage.answer("google/read", &read(&[("AN1000", "end")]), cx);
    says(&mut stage, "AN1000: end", cx);
    stage.press("enter", cx);
    assert_eq!(stage.focused(cx), "Content of AN1000");
}

/// Somebody adds a row while Mira types. Her cells are empty again, and others by now.
#[gpui::test]
fn a_formula_goes_into_no_other_row_by_itself(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.go("drive/google/plan", cx);
    let opened = json!({
        "file": {"id": "plan", "name": "Plan", "kind": "spreadsheet", "modifiedAt": 1,
            "addedAt": 1, "connected": true},
        "trashed": false, "formats": [], "copies": [],
    });
    stage.answer("google/open", &opened, cx);
    let read = |revision: &str, cells: &[(&str, &str)]| {
        json!({"revision": revision, "canEdit": true, "tab": "Costs", "parts": 1,
            "tabs": [{"id": "Costs", "title": "Costs", "level": 0, "size": [1_000, 40]}],
            "content": costs(cells)})
    };
    stage.answer("google/read", &read("r1", &[("A1", "first")]), cx);
    says(&mut stage, "A1: first", cx);
    tab_until(&stage, "Table Costs", cx);
    for formula in ["=B6*2", "=B7*2"] {
        stage.press("down", cx);
        stage.press("enter", cx);
        assert!(stage.focused(cx).starts_with("Content of A"));
        type_in(stage.window, formula, cx);
        stage.press("enter", cx);
        assert_eq!(stage.focused(cx), "Table Costs");
    }
    std::thread::sleep(Duration::from_millis(1_600));
    cx.executor().advance_clock(Duration::from_millis(1_600));
    let why = "somebody added or removed rows or columns there";
    let moved = json!({"is": "moved", "revision": null, "why": why});
    stage.answer("google/edit", &moved, cx);
    let now = read("r2", &[("A1", "new")]);
    stage.answer("google/read", &now, cx);
    says(&mut stage, "Change 1 of 2, Costs, A", cx);
    let page = stage.page(cx);
    assert!(page.contains("Nothing is chosen yet."), "{page}");
    assert!(page.contains("2 changes have no choice yet."), "{page}");
    assert!(stage.question("google/edit").is_none());

    press_on(&stage, "Take yours wherever a cell reads as before", cx);
    says(&mut stage, "Everything is chosen.", cx);
    press_on(&stage, "Save what is chosen", cx);
    stage.wait("what was chosen", cx, |this, _| {
        this.question("google/edit").is_some()
    });
    let sent = stage.question("google/edit").unwrap();
    assert_eq!(sent["revision"], json!("r2"), "{sent}");
    let steps = sent["change"]["edits"]["steps"].as_array().unwrap();
    let formulas: Vec<_> = steps.iter().map(|step| step["content"].clone()).collect();
    let wanted = ["B6*2", "B7*2"].map(|own| json!(CellContent::Formula(own.into())));
    assert_eq!(formulas, wanted);
}

/// Somebody saves a formula and has the next cell open while the sheet is read again. Then this is
/// how it reads, with so many rows.
fn types_while_it_is_read_again(size: u32, now: &[(&str, &str)], cx: &mut TestAppContext) -> Stage {
    let mut stage = Stage::new(cx);
    stage.go("drive/google/plan", cx);
    let opened = json!({
        "file": {"id": "plan", "name": "Plan", "kind": "spreadsheet", "modifiedAt": 1,
            "addedAt": 1, "connected": true},
        "trashed": false, "formats": [], "copies": [],
    });
    stage.answer("google/open", &opened, cx);
    let read = |revision: &str, size: u32, content: Value| {
        json!({"revision": revision, "canEdit": true, "tab": "Costs", "parts": 1,
            "tabs": [{"id": "Costs", "title": "Costs", "level": 0, "size": [size, 40]}],
            "content": content})
    };
    let first = read("r1", 1_000, costs(&[("A1", "first")]));
    stage.answer("google/read", &first, cx);
    says(&mut stage, "A1: first", cx);
    tab_until(&stage, "Table Costs", cx);
    stage.press("down", cx);
    stage.press("enter", cx);
    type_in(stage.window, "=B6*2", cx);
    stage.press("enter", cx);
    settles(cx);
    let saved = json!({"is": "saved", "revision": "r2+", "merged": false, "checked": true,
        "review": []});
    stage.answer("google/edit", &saved, cx);
    stage.press("down", cx);
    stage.press("enter", cx);
    assert!(stage.focused(cx).starts_with("Content of A"));
    type_in(stage.window, "=B7*2", cx);
    let mut content = costs(now);
    let cells = content["holds"]["cells"][0]["cells"]
        .as_array_mut()
        .unwrap();
    // The formula from before stands in the last of them.
    cells.last_mut().unwrap()["holds"] = json!(CellContent::Formula("B6*2".into()));
    let now = read("r2", size, content);
    stage.answer("google/read", &now, cx);
    // The letters stay, whatever has come.
    assert!(stage.focused(cx).starts_with("Content of A"));
    stage.press("enter", cx);
    settles(cx);
    assert!(stage.question("google/edit").is_none());
    stage.answer("google/read", &now, cx);
    stage
}

#[gpui::test]
fn a_formula_from_an_open_cell_is_saved_without_a_question(cx: &mut TestAppContext) {
    let now = [("A1", "first"), ("A2", "")];
    let mut stage = types_while_it_is_read_again(1_000, &now, cx);
    stage.wait("the second formula", cx, |this, _| {
        this.question("google/edit").is_some()
    });
    let sent = stage.question("google/edit").unwrap();
    assert_eq!(sent["revision"], json!("r2"), "{sent}");
    let step = &sent["change"]["edits"]["steps"][0];
    assert_eq!(step["content"], json!(CellContent::Formula("B7*2".into())));
    assert!(!stage.page(cx).contains("Yours beside how it is now"));
}

#[gpui::test]
fn a_formula_from_an_open_cell_is_asked_about_after_a_new_row(cx: &mut TestAppContext) {
    let now = [("A1", "new"), ("A2", "first"), ("A3", "")];
    let mut stage = types_while_it_is_read_again(1_001, &now, cx);
    says(&mut stage, "Change 1 of 1, Costs, A", cx);
    let page = stage.page(cx);
    assert!(page.contains("Yours: “=B7*2”"), "{page}");
    assert!(stage.question("google/edit").is_none());
}

/// The rows that Jump or the window's search offers, and whether each is chosen.
fn offers(stage: &Stage, cx: &mut TestAppContext) -> Vec<(String, bool)> {
    let page: Value = serde_json::from_str(&stage.page(cx)).unwrap();
    let nodes = page["nodes"].as_object().unwrap().values();
    let offers = nodes.map(|node| &node["aria"]);
    let offers = offers.filter(|aria| aria["role"] == "ListBoxOption");
    let of = |aria: &Value| {
        let label = aria["label"].as_str().unwrap_or_default();
        (label.to_owned(), aria["selected"] == true)
    };
    offers.map(of).collect()
}

#[gpui::test]
fn jump_opens_a_recent_file_before_anybody_has_opened_drive(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let mac = cfg!(target_os = "macos");
    stage.press(if mac { "cmd-k" } else { "ctrl-k" }, cx);
    type_in(stage.window, "lake", cx);
    stage.page(cx);
    let page = json!({"files": [file(1)], "next": null});
    stage.answer("files.list", &page, cx);
    stage.wait("the file in Jump", cx, |this, cx| {
        offers(this, cx).iter().any(|(name, _)| name == "lake.txt")
    });
    stage.press("enter", cx);
    stage.wait("the open file", cx, |this, _| {
        this.is_asked("files.open", &Value::Null)
    });
}

#[gpui::test]
fn files_are_found_with_the_window_s_own_search(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let mac = cfg!(target_os = "macos");
    let find = if mac { "cmd-shift-f" } else { "ctrl-shift-f" };
    stage.press(find, cx);
    type_in(stage.window, "lake shore", cx);
    let chosen = |stage: &Stage, cx: &mut TestAppContext| {
        let mut offers = offers(stage, cx).into_iter();
        offers.any(|(name, chosen)| chosen && name.starts_with("Search files"))
    };
    for _ in 0..10 {
        if chosen(&stage, cx) {
            break;
        }
        stage.press("down", cx);
    }
    assert!(chosen(&stage, cx), "{:?}", offers(&stage, cx));
    stage.press("enter", cx);
    let mut found = file(1);
    found["name"] = json!("lake shore.txt");
    let page = json!({"files": [found], "next": null});
    stage.answer("files.search", &page, cx);
    says(&mut stage, "1 found", cx);
    let page = stage.page(cx);
    assert!(page.contains("lake shore.txt"), "{page}");
    // What was looked for stands in the field, and can be typed over.
    assert_eq!(stage.focused(cx), "Search files by name");
    tab_until(&stage, "lake shore.txt", cx);
    stage.press(FIND, cx);
    assert_eq!(stage.focused(cx), "Search files by name");
    type_in(stage.window, "boat", cx);
    stage.press("enter", cx);
    let nothing = json!({"files": [], "next": null});
    stage.answer("files.search", &nothing, cx);
    says(&mut stage, "Files with “boat”", cx);
}

#[gpui::test]
fn what_this_computer_cannot_keep_can_still_be_copied(cx: &mut TestAppContext) {
    let mut stage = open_document(cx);
    // Nothing can be written down from here on.
    let server = stage.server(cx);
    let access = cx.update(|cx| aulora_feature::account(&server, cx).unwrap());
    let ends = |store: &mut aulora_storage::Store| drop(store.deny());
    cx.update(|cx| access.store(ends, cx)).detach();
    press_on(&stage, "Change: Tiles", cx);
    type_in(stage.window, " and slate", cx);
    stage.press("enter", cx);
    says(&mut stage, "This isn’t saved yet:", cx);
    assert!(
        stage
            .page(cx)
            .contains("This computer can’t keep your changes")
    );
    press_on(&stage, "Copy what I typed", cx);
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert!(copied.is_some_and(|text| text.contains("slate")));
    std::thread::sleep(Duration::from_millis(1_600));
    cx.executor().advance_clock(Duration::from_millis(1_600));
    cx.run_until_parked();
    assert!(!stage.is_asked("google/edit", &Value::Null));
}

/// The server says how this version of the picture is, and sends its bytes.
fn load_picture(stage: &mut Stage, revision: i64, cx: &mut TestAppContext) {
    let general = json!({"kind": "channel", "id": "general"});
    load_picture_of(stage, revision, &general, plain_picture(), cx);
}

fn picture_file(revision: i64, place: &Value, bytes: &[u8]) -> Value {
    let mut file = file(revision);
    (file["name"], file["format"]) = (json!("lake.png"), json!("png"));
    file["size"] = json!(bytes.len());
    file["place"] = place.clone();
    file
}

fn load_picture_of(
    stage: &mut Stage,
    revision: i64,
    place: &Value,
    bytes: Vec<u8>,
    cx: &mut TestAppContext,
) {
    let file = picture_file(revision, place, &bytes);
    let opened = json!({"file": file, "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": []});
    stage.answer("files.open", &opened, cx);
    fetch_picture(stage, bytes, cx);
}

fn fetch_picture(stage: &mut Stage, bytes: Vec<u8>, cx: &mut TestAppContext) {
    stage.answer("files.content", &json!("/v2/files/content/a"), cx);
    stage.wait("the picture", cx, |this, _| !this.fetches.is_empty());
    let ticket = stage.fetches.remove(0);
    let fetched = Event::Fetched {
        ticket,
        status: 206,
        bytes: Some(Bytes(bytes)),
    };
    stage.happens(fetched, cx);
    says(stage, "Picture lake.png", cx);
}

/// Where the picture is, and the room that it has.
fn picture_there(stage: &Stage, cx: &mut TestAppContext) -> [Bounds<Pixels>; 2] {
    stage.page(cx);
    let mut view = VisualTestContext::from_window(stage.window.into(), cx);
    ["picture-itself", "picture"].map(|name| view.debug_bounds(name).unwrap())
}

#[gpui::test]
fn a_picture_is_made_larger_and_scrolled_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let near = |one: Pixels, other: Pixels| (one - other).abs() < px(1.5);
    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    let general = json!({"kind": "channel", "id": "general"});
    load_picture_of(&mut stage, 1, &general, picture_of(1_600, 1_200), cx);
    // It fits, with 16 pixels around it.
    let fits = |stage: &Stage, cx: &mut TestAppContext| {
        let [own, room] = picture_there(stage, cx);
        near(own.size.width, room.size.width - px(32.))
            && near(own.size.height, room.size.height - px(32.))
    };
    assert!(fits(&stage, cx));
    press_on(&stage, "Larger", cx);
    let [first, _] = picture_there(&stage, cx);
    assert!(near(first.size.width * 0.75_f32, first.size.height));
    for _ in 0..3 {
        stage.press("=", cx);
    }
    // More of it than the window has room for, and what was in the middle is still there.
    let [large, room] = picture_there(&stage, cx);
    assert!(large.size.width > first.size.width);
    assert!(large.size.width > room.size.width && large.size.height > room.size.height);
    let (own, middle) = (large.center(), room.center());
    assert!(
        near(own.x, middle.x) && near(own.y, middle.y),
        "{large:?} in {room:?}"
    );
    stage.press("right down down", cx);
    let [moved, _] = picture_there(&stage, cx);
    assert!(near(moved.left(), large.left() - px(60.)));
    assert!(near(moved.top(), large.top() - px(120.)));
    // It ends at its edge, with the same room beside it as before.
    for _ in 0..100 {
        stage.press("up", cx);
    }
    let [top, _] = picture_there(&stage, cx);
    assert!(near(top.top(), room.top() + px(16.)), "{top:?} in {room:?}");
    stage.press("-", cx);
    let [smaller, _] = picture_there(&stage, cx);
    assert!(smaller.size.width < large.size.width);
    stage.press("0", cx);
    assert!(fits(&stage, cx));

    // Another version is seen as a whole first.
    stage.press("=", cx);
    assert!(!fits(&stage, cx));
    let bytes = picture_of(1_600, 1_200);
    let news = json!({"file": picture_file(2, &general, &bytes), "conflicts": []});
    stage.snapshot("file:lake", 2, news, cx);
    fetch_picture(&mut stage, bytes, cx);
    assert!(fits(&stage, cx));
}

#[gpui::test]
fn a_picture_is_turned_and_nothing_is_lost_if_somebody_was_faster(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    load_picture(&mut stage, 1, cx);
    press_on(&stage, "Turn or crop", cx);
    let about = json!({"revision": 1, "parts": 1,
        "content": {"kind": "picture", "holds": {"width": 3, "height": 2, "lossy": false}}});
    stage.answer("files/view", &about, cx);
    says(&mut stage, "All of the picture, 3 by 2 pixels", cx);
    // Before anything is saved, it says who can still see what is cut away.
    assert!(
        stage
            .page(cx)
            .contains("Earlier versions stay in the history.")
    );
    press_on(&stage, "Turn right", cx);
    says(&mut stage, "All of the picture, 2 by 3 pixels", cx);
    // The frame gets smaller with Shift and an arrow key.
    tab_until(&stage, "Picture lake.png", cx);
    stage.press("shift-up", cx);
    says(&mut stage, "Keeps 2 by 2 pixels", cx);
    press_on(&stage, "Keep all of it", cx);
    press_on(&stage, "Save picture", cx);

    std::thread::sleep(Duration::from_millis(900));
    cx.executor().advance_clock(Duration::from_millis(900));
    let moved = json!({"is": "moved", "head": 2,
        "why": "That doesn’t fit any more: somebody changed the picture."});
    stage.answer("files/edit", &moved, cx);
    load_picture(&mut stage, 2, cx);
    let page = stage.page(cx);
    assert!(
        page.contains("You turned the picture to the right"),
        "{page}"
    );
    assert!(page.contains("Save mine beside it") && page.contains("Drop mine"));
    let edits = |stage: &Stage| {
        let edits = stage.asked.iter();
        edits
            .filter(|(_, path)| path.ends_with("/files/edit"))
            .count()
    };
    assert_eq!(edits(&stage), 0, "nothing leaves before somebody decides");
    press_on(&stage, "Do it on this version", cx);
    stage.wait("the turn", cx, |this, _| {
        let mut asked = this.asked.iter();
        asked.any(|(_, path)| path.ends_with("/files/edit"))
    });
}

#[gpui::test]
fn a_picture_that_is_here_goes_to_others_only_after_an_answer(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    let place = json!({"kind": "private"});
    load_picture_of(&mut stage, 1, &place, plain_picture(), cx);
    stage.tab_to("Options", cx);
    stage.press("enter", cx);
    // Who has it already is said before somebody gives it to others.
    says(&mut stage, "These can use it now: ", cx);
    stage.tab_to("Move", cx);
    stage.press("enter", cx);
    assert_eq!(stage.focused(cx), "Move to");
    stage.tab_to("general", cx);
    stage.press("enter", cx);
    says(&mut stage, "Looking at the file first", cx);
    let told = json!({"revision": 1, "versions": 2, "current": {}, "older": {"place": true}});
    stage.answer("files/tells", &told, cx);
    says(
        &mut stage,
        "An older version of this picture says where",
        cx,
    );
    // The question has the keyboard, and neither answer is chosen.
    assert_eq!(stage.focused(cx), "Question about the files");
    stage.press("enter", cx);
    assert!(stage.left("files.move").is_empty());
    // Escape means no.
    stage.press("escape", cx);
    says(&mut stage, "Nothing was shared.", cx);

    stage.tab_to("Move", cx);
    stage.press("enter", cx);
    stage.tab_to("general", cx);
    stage.press("enter", cx);
    stage.answer("files/tells", &told, cx);
    press_on(&stage, "Share a copy without the place", cx);
    let saved = json!({"revision": 1, "head": 1, "conflict": null, "fork": null});
    stage.answer("files/copy-clean", &saved, cx);
    says(&mut stage, "Your own file stays as it is", cx);
    assert!(stage.left("files.move").is_empty());
}

#[gpui::test]
fn slides_and_paragraphs_are_added_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let slide = |text: &str| {
        json!({"hidden": false, "layout": 0, "notes": false, "shapes": [{
            "id": 2, "name": "Title", "kind": "shape", "placeholder": "title",
            "geometry": null, "inherited": true, "grouped": false, "fill": null,
            "line": {"paint": null, "width": null}, "text": 0,
            "paragraphs": [{"text": text, "locked": [], "runs": [], "align": null, "level": 0,
                "list": null}],
        }]})
    };
    let deck = |revision: i64, slides: Vec<Value>| {
        json!({"revision": revision, "parts": 1, "content": {"kind": "deck", "holds": {
            "width": 9_144_000, "height": 6_858_000, "layouts": [{"name": "Title"}],
            "slides": slides}}})
    };
    let opened = |revision: i64| {
        let mut file = file(revision);
        (file["name"], file["format"]) = (json!("walk.pptx"), json!("pptx"));
        json!({"file": file, "way": "edit_original", "reason": null,
            "url": "/v2/files/content/a", "links": []})
    };
    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    stage.answer("files.open", &opened(1), cx);
    stage.answer("files/view", &deck(1, vec![slide("The lake")]), cx);
    press_on(&stage, "Options for Slide 1", cx);
    // The only slide can't be deleted, so nobody is offered that.
    assert!(!stage.page(cx).contains("Delete this slide"));
    press_on(&stage, "Add a slide after this one", cx);
    std::thread::sleep(Duration::from_millis(900));
    cx.executor().advance_clock(Duration::from_millis(900));
    let saved = json!({"is": "saved", "merged": false, "staleCharts": false,
        "saved": {"revision": 2, "head": 2, "conflict": null, "fork": null}});
    stage.answer("files/edit", &saved, cx);
    let both = deck(2, vec![slide("The lake"), slide("")]);
    stage.answer("files/view", &both, cx);
    says(&mut stage, "Slide 2", cx);
    press_on(&stage, "Slide 2", cx);
    press_on(&stage, "Options for Slide 2", cx);
    assert!(stage.page(cx).contains("Delete this slide"));
    press_on(&stage, "Slide 1: The lake", cx);
    // A paragraph has its own ones as soon as somebody changes it.
    press_on(&stage, "Change: The lake", cx);
    assert_eq!(stage.focused(cx), "Text of this line");
    assert!(stage.page(cx).contains("Add a paragraph below"));
    // The line stays open while it gets bold, for whatever comes next.
    press_on(&stage, "Bold", cx);
    std::thread::sleep(Duration::from_millis(900));
    cx.executor().advance_clock(Duration::from_millis(900));
    let saved = json!({"is": "saved", "merged": false, "staleCharts": false,
        "saved": {"revision": 3, "head": 3, "conflict": null, "fork": null}});
    stage.answer("files/edit", &saved, cx);
    let mut bold = slide("The lake");
    bold["shapes"][0]["paragraphs"][0]["runs"] =
        json!([{"start": 0, "end": 8, "format": {"bold": true}}]);
    stage.answer("files/view", &deck(3, vec![bold, slide("")]), cx);
    says(&mut stage, "Text of this line", cx);
    tab_until(&stage, "Text of this line", cx);
    // Whoever has typed something finishes that first, so that it isn't lost.
    type_in(stage.window, "x", cx);
    press_on(&stage, "Add a paragraph below", cx);
    says(
        &mut stage,
        "Finish the line that you are changing first.",
        cx,
    );
}

#[gpui::test]
fn a_text_from_windows_is_typed_into_and_keeps_its_line_ends(cx: &mut TestAppContext) {
    let opened = json!({"file": file(1), "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": []});
    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    stage.answer("files.open", &opened, cx);
    let content = json!({"kind": "text", "holds": {"kind": "text", "text": ["one\r\ntwo\r\n"]}});
    let part = json!({"revision": 1, "parts": 1, "content": content});
    stage.answer("files/view", &part, cx);
    says(&mut stage, "Text of the file", cx);
    tab_until(&stage, "Text of the file", cx);
    // Behind the first line, all before anything is saved.
    let top = if cfg!(target_os = "macos") {
        "cmd-up"
    } else {
        "ctrl-home"
    };
    stage.press(top, cx);
    stage.press("end enter", cx);
    type_in(stage.window, "xy", cx);
    settles(cx);
    stage.wait("an edit", cx, |this, _| {
        this.question("files/edit").is_some()
    });
    let edits = &stage.question("files/edit").unwrap()["edits"];
    let mut text = "one\r\ntwo\r\n".to_owned();
    for step in edits["steps"].as_array().unwrap() {
        let place = |name: &str| step[name].as_u64().unwrap() as usize;
        let (start, end) = (place("start"), place("end"));
        assert_eq!(&text[start..end], step["seen"].as_str().unwrap());
        text.replace_range(start..end, step["new"].as_str().unwrap());
    }
    assert_eq!(text, "one\r\nxy\r\ntwo\r\n", "{edits}");
}

/// The store is still busy with something else when the server says already what is in the file.
#[gpui::test]
fn a_draft_that_is_read_late_still_comes_into_the_text(cx: &mut TestAppContext) {
    use aulora_client_files::session::{Session, Target};
    let mut session = Session::new(Target::File {
        file: id("lake"),
        base: 1,
    });
    let typed = Edits::Text(vec![TextEdit {
        start: 0,
        end: 0,
        seen: String::new(),
        new: "dark ".into(),
    }]);
    assert!(session.push(typed));
    let draft = serde_json::to_string(session.draft().unwrap()).unwrap();

    let mut stage = Stage::new(cx);
    let server = stage.server(cx);
    let access = cx.update(|cx| aulora_feature::account(&server, cx).unwrap());
    let (go_on, waits) = std::sync::mpsc::channel::<()>();
    let busy = move |store: &mut aulora_storage::Store| {
        let saved = store.save_draft("file:lake", "drive/edits", 0, &draft);
        assert!(matches!(saved, Ok(DraftSave::Saved(_))));
        let _ = waits.recv();
    };
    cx.update(|cx| access.store(busy, cx)).detach();
    stage.go("drive/file/lake", cx);
    let opened = json!({"file": file(1), "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": []});
    stage.answer("files.open", &opened, cx);
    let content = json!({"kind": "text", "holds": {"kind": "text", "text": ["blue tiles"]}});
    let part = json!({"revision": 1, "parts": 1, "content": content});
    stage.answer("files/view", &part, cx);
    says(&mut stage, "blue tiles", cx);
    // Nobody can type into it before that is known.
    assert!(!stage.page(cx).contains("Text of the file"));
    go_on.send(()).unwrap();
    says(&mut stage, "Text of the file", cx);
    // It is the same version as before, and has the words from before the restart.
    says(&mut stage, "dark blue tiles", cx);
}

/// A text in a field, as in the app.
fn open_text(words: &'static str, stage: &mut Stage, cx: &mut TestAppContext) {
    stage.go("drive/file/lake", cx);
    let opened = json!({"file": file(1), "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": []});
    stage.answer("files.open", &opened, cx);
    let content = json!({"kind": "text", "holds": {"kind": "text", "text": [words]}});
    let part = json!({"revision": 1, "parts": 1, "content": content});
    stage.answer("files/view", &part, cx);
    says(stage, words, cx);
}

#[gpui::test]
fn an_unreadable_draft_goes_only_once_somebody_starts_without_it(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let server = stage.server(cx);
    let access = cx.update(|cx| aulora_feature::account(&server, cx).unwrap());
    let odd = |store: &mut aulora_storage::Store| {
        let saved = store.save_draft("file:lake", "drive/edits", 0, "{later");
        assert!(matches!(saved, Ok(DraftSave::Saved(_))));
    };
    cx.update(|cx| access.store(odd, cx)).detach();
    open_text("blue tiles", &mut stage, cx);
    says(&mut stage, "can’t read what you may have typed here", cx);
    assert!(!stage.page(cx).contains("Text of the file"));
    press_on(&stage, "Start without the earlier draft", cx);
    says(&mut stage, "Text of the file", cx);
    let words = "Start without the earlier draft";
    assert!(!stage.page(cx).contains(words));
}

/// Somebody else saves the same line first, and it is their text that is on screen then.
#[gpui::test]
fn my_text_is_still_there_to_be_put_over_another_one(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    open_text("red", &mut stage, cx);
    says(&mut stage, "Text of the file", cx);
    tab_until(&stage, "Text of the file", cx);
    type_in(stage.window, "blue", cx);
    settles(cx);
    let moved = json!({"is": "moved", "head": 2, "why": "Theo has changed the same line."});
    stage.answer("files/edit", &moved, cx);
    let opened = json!({"file": file(2), "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": []});
    stage.answer("files.open", &opened, cx);
    let content = json!({"kind": "text", "holds": {"kind": "text", "text": ["green"]}});
    let part = json!({"revision": 2, "parts": 1, "content": content});
    stage.answer("files/view", &part, cx);
    says(&mut stage, "Put my text over it", cx);
    // Nobody types into theirs before that is decided.
    assert!(!stage.page(cx).contains("Text of the file"));
    press_on(&stage, "Put my text over it", cx);
    says(&mut stage, "Text of the file", cx);
    settles(cx);
    stage.wait("an edit", cx, |this, _| {
        this.question("files/edit").is_some()
    });
    let edit = stage.question("files/edit").unwrap();
    assert_eq!(edit["base"], 2);
    let edits: Edits = serde_json::from_value(edit["edits"].clone()).unwrap();
    let made = aulora_client_edit::look::with_steps("green", &edits).unwrap();
    assert!(made.contains("blue") && !made.contains("green"), "{made}");
}

/// The pointer goes down on the button, and the file is another one before it goes up.
#[gpui::test]
fn a_click_counts_only_for_the_version_that_was_shown(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    open_text("red", &mut stage, cx);
    says(&mut stage, "Text of the file", cx);
    tab_until(&stage, "Text of the file", cx);
    type_in(stage.window, "blue", cx);
    settles(cx);
    let moved = json!({"is": "moved", "head": 2, "why": "Theo has changed the same line."});
    stage.answer("files/edit", &moved, cx);
    let reads = |stage: &mut Stage, revision: i64, words: &'static str, cx: &mut TestAppContext| {
        let opened = json!({"file": file(revision), "way": "edit_original", "reason": null,
            "url": "/v2/files/content/a", "links": []});
        stage.answer("files.open", &opened, cx);
        let content = json!({"kind": "text", "holds": {"kind": "text", "text": [words]}});
        let part = json!({"revision": revision, "parts": 1, "content": content});
        stage.answer("files/view", &part, cx);
        says(stage, words, cx);
    };
    reads(&mut stage, 2, "green", cx);
    says(&mut stage, "Put my text over it", cx);
    let mut view = VisualTestContext::from_window(stage.window.into(), cx);
    let there = view.debug_bounds("put-mine").unwrap().center();
    let (left, plain) = (MouseButton::Left, Modifiers::default());
    view.simulate_mouse_down(there, left, plain);
    let news = json!({"file": file(3), "conflicts": []});
    stage.snapshot("file:lake", 2, news, cx);
    reads(&mut stage, 3, "yellow", cx);
    says(&mut stage, "Put my text over it", cx);
    view.simulate_mouse_up(there, left, plain);
    settles(cx);
    assert!(stage.question("files/edit").is_none());
    assert!(stage.page(cx).contains("Put my text over it"));
    // Whoever has seen it clicks once more.
    let there = view.debug_bounds("put-mine").unwrap().center();
    view.simulate_click(there, plain);
    stage.wait("an edit", cx, |this, _| {
        this.question("files/edit").is_some()
    });
    assert_eq!(stage.question("files/edit").unwrap()["base"], 3);
}

/// Nobody has read the version that somebody has just typed here.
#[gpui::test]
fn a_text_is_there_again_after_a_look_at_an_older_version(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    open_text("tiles", &mut stage, cx);
    says(&mut stage, "Text of the file", cx);
    tab_until(&stage, "Text of the file", cx);
    type_in(stage.window, "blue", cx);
    settles(cx);
    let saved = json!({"is": "saved", "merged": false, "staleCharts": false,
        "saved": {"revision": 2, "head": 2, "conflict": null, "fork": null}});
    stage.answer("files/edit", &saved, cx);
    let text = |revision: i64, words: &str| {
        let content = json!({"kind": "text", "holds": {"kind": "text", "text": [words]}});
        json!({"revision": revision, "parts": 1, "content": content})
    };
    press_on(&stage, "Versions", cx);
    let version = |revision: i64| {
        json!({"revision": revision, "parents": [], "author": "mira", "at": 1, "size": 5,
            "kept": true, "lost": false})
    };
    stage.answer("files.history", &json!([version(1), version(2)]), cx);
    says(&mut stage, "Look, version 1", cx);
    press_on(&stage, "Look, version 1", cx);
    stage.answer("files/view", &text(1, "old tiles"), cx);
    says(&mut stage, "old tiles", cx);
    press_on(&stage, "Back to the current version", cx);
    stage.answer("files/view", &text(2, "new tiles"), cx);
    says(&mut stage, "Text of the file", cx);
    says(&mut stage, "new tiles", cx);
}

/// Somebody types while the disk still writes what they typed before, and quits at once.
#[gpui::test]
fn the_newest_words_are_on_the_disk_before_the_app_ends(cx: &mut TestAppContext) {
    use aulora_client_files::session::{Draft, Session};
    let mut stage = Stage::new(cx);
    open_text("tiles", &mut stage, cx);
    says(&mut stage, "Text of the file", cx);
    tab_until(&stage, "Text of the file", cx);
    let server = stage.server(cx);
    let access = cx.update(|cx| aulora_feature::account(&server, cx).unwrap());
    // From here on the disk takes its time.
    let (go_on, waits) = std::sync::mpsc::channel::<()>();
    let busy = move |_: &mut aulora_storage::Store| {
        let _ = waits.recv();
    };
    cx.update(|cx| access.store(busy, cx)).detach();
    type_in(stage.window, "blue", cx);
    type_in(stage.window, "dark", cx);
    let desktop = stage.desktop.clone();
    cx.update(|cx| desktop.request_quit(cx));
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt() && !crate::session::has_agreed());
    // This comes behind all that the app waits for now. Whatever it gives the store later comes
    // after this, and would be lost.
    let (tell, told) = std::sync::mpsc::channel();
    let look = move |store: &mut aulora_storage::Store| {
        let kept = store.draft("file:lake", "drive/edits");
        let _ = tell.send(kept.unwrap().text);
    };
    cx.update(|cx| access.store(look, cx)).detach();
    go_on.send(()).unwrap();
    stage.wait("the end", cx, |_, _| crate::session::has_agreed());
    let kept = told.recv_timeout(Duration::from_secs(20)).unwrap();
    let draft: Draft = serde_json::from_str(&kept).unwrap();
    let words = aulora_drive::typed(&Session::restore(draft).unsaved().unwrap());
    // Each letter can be a step of its own.
    let words = words.replace('\n', "");
    assert!(words.contains("bluedark"), "{words}");
}

#[gpui::test]
fn two_versions_are_decided_between_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let opened = json!({"file": file(3), "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": []});
    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    stage.answer("files.open", &opened, cx);
    let waits = json!([{"id": 7, "base": 1, "tip": 2, "fromDrive": false}]);
    stage.answer("files.conflicts", &waits, cx);
    let part = |revision: i64, words: &str| {
        let content = json!({"kind": "text", "holds": {"kind": "text", "text": [words]}});
        json!({"revision": revision, "parts": 1, "content": content})
    };
    stage.answer("files/view", &part(3, "blue tiles"), cx);
    says(&mut stage, "Decide between versions (1)", cx);
    press_on(&stage, "Decide between versions (1)", cx);
    says(&mut stage, "Version 2 waits beside version 3", cx);
    // Somebody can read the other one first.
    press_on(&stage, "Look at it", cx);
    stage.answer("files/view", &part(2, "green tiles"), cx);
    says(&mut stage, "green tiles", cx);
    press_on(&stage, "Keep the other one", cx);
    stage.wait("the decision", cx, |this, _| {
        this.question("files/resolve").is_some()
    });
    let decided = stage.question("files/resolve").unwrap();
    // It counts for these two versions, and for no later ones.
    let seen = (&decided["conflict"], &decided["head"], &decided["tip"]);
    assert_eq!(seen, (&json!(7), &json!(3), &json!(2)));
    assert_eq!(
        decided["decision"],
        json!({"kind": "keep", "side": "other"})
    );
}

/// How wide and how high the slides of these tests are.
const SLIDE: (i64, i64) = (9_144_000, 6_858_000);

fn placed(x: i64, y: i64, width: i64, height: i64) -> Value {
    json!({"x": x, "y": y, "width": width, "height": height, "rotation": 0,
        "flipHorizontal": false, "flipVertical": false})
}

/// A presentation with one slide, where a boat lies on a lake.
fn boats(revision: i64, boat: &Value, fill: &Value) -> Value {
    let shape = |id: u32, name: &str, geometry: &Value, fill: &Value| {
        json!({"id": id, "name": name, "kind": "shape", "placeholder": null,
            "geometry": geometry, "inherited": false, "grouped": false, "fill": fill,
            "line": {"paint": null, "width": null}, "text": null, "paragraphs": []})
    };
    let lake = shape(
        2,
        "Lake",
        &placed(0, 5_000_000, SLIDE.0, 1_000_000),
        &Value::Null,
    );
    json!({"revision": revision, "parts": 1, "content": {"kind": "deck", "holds": {
        "width": SLIDE.0, "height": SLIDE.1, "layouts": [{"name": "Title"}],
        "slides": [{"hidden": false, "layout": 0, "notes": false,
            "shapes": [lake, shape(3, "Boat", boat, fill)]}]}}})
}

fn open_boats(boat: &Value, cx: &mut TestAppContext) -> Stage {
    let mut file = file(1);
    (file["name"], file["format"]) = (json!("boats.pptx"), json!("pptx"));
    let opened = json!({"file": file, "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": []});
    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    stage.answer("files.open", &opened, cx);
    stage.answer("files/view", &boats(1, boat, &Value::Null), cx);
    says(&mut stage, "Slide 1 with 2 shapes", cx);
    stage
}

/// Long enough for a shape to settle, and then for the edit to leave.
fn settles(cx: &TestAppContext) {
    for _ in 0..2 {
        std::thread::sleep(Duration::from_millis(900));
        cx.executor().advance_clock(Duration::from_millis(900));
        cx.run_until_parked();
    }
}

/// The only step that is saved now, of a presentation. The server takes it, and has this then.
fn takes(stage: &mut Stage, now: &Value, cx: &mut TestAppContext) -> Value {
    let edits = saves(stage, now, cx);
    assert_eq!(edits["kind"], "deck");
    assert_eq!(edits["steps"].as_array().unwrap().len(), 1, "{edits}");
    edits["steps"][0].clone()
}

/// What is saved now. The server takes it, and has this then.
fn saves(stage: &mut Stage, now: &Value, cx: &mut TestAppContext) -> Value {
    settles(cx);
    let revision = now["revision"].clone();
    let saved = json!({"is": "saved", "merged": false, "staleCharts": false,
        "saved": {"revision": revision, "head": revision, "conflict": null, "fork": null}});
    stage.wait("an edit", cx, |this, _| this.is_asked("files/edit", &saved));
    let edits = stage.question("files/edit").unwrap()["edits"].clone();
    stage.answer("files/edit", &saved, cx);
    stage.answer("files/view", now, cx);
    edits
}

/// Nobody has to pass every shape and every colour to get further.
#[gpui::test]
fn slides_shapes_and_buttons_are_one_stop_each(cx: &mut TestAppContext) {
    let boat = placed(2_000_000, 2_000_000, 3_000_000, 1_500_000);
    let mut deck = boats(1, &boat, &Value::Null);
    let slides = &mut deck["content"]["holds"]["slides"];
    let one = slides[0].clone();
    *slides = json!([one, one, one]);
    let mut stage = open_as("boats.pptx", "pptx", &deck["content"], cx);
    says(&mut stage, "Slide 1 with 2 shapes", cx);
    let goes = |stage: &Stage, keys, name: &str, cx: &mut TestAppContext| {
        stage.press(keys, cx);
        let here = stage.focused(cx);
        assert!(
            here.starts_with(name),
            "{keys} goes to {here}, not to {name}"
        );
    };
    press_on(&stage, "Slide 2", cx);
    says(&mut stage, "Slide 2 with 2 shapes", cx);
    goes(&stage, "end", "Slide 3", cx);
    // There is nothing behind the last one.
    goes(&stage, "down", "Slide 3", cx);
    goes(&stage, "home", "Slide 1", cx);
    let page: Value = serde_json::from_str(&stage.page(cx)).unwrap();
    let focus = page["gpui_focus"].as_str().unwrap();
    let said = page["nodes"][focus]["aria"].to_string();
    assert!(
        said.contains("\"position_in_set\":1") && said.contains("\"size_of_set\":3"),
        "{said}"
    );

    goes(&stage, "tab", "Slide 2 with 2 shapes", cx);
    // In both directions the shown slide is next, wherever somebody was in the list.
    goes(&stage, "shift-tab", "Slide 2", cx);
    goes(&stage, "tab", "Slide 2 with 2 shapes", cx);
    goes(&stage, "tab", "Options for Slide 2", cx);
    goes(&stage, "tab", "Shape: Lake", cx);
    goes(&stage, "down", "Shape: Boat", cx);
    stage.press("enter", cx);
    // Now there are two lines of buttons for it, and the list is entered where it is.
    assert_eq!(stage.focused(cx), "Slide 2 with 2 shapes");
    goes(&stage, "tab", "Left", cx);
    goes(&stage, "right", "Right", cx);
    goes(&stage, "tab", "Fill: none", cx);
    goes(&stage, "end", "Line: ", cx);
    goes(&stage, "tab", "Options for Slide 2", cx);
    goes(&stage, "tab", "Shape: Boat", cx);
    goes(&stage, "shift-tab", "Options for Slide 2", cx);
    goes(&stage, "shift-tab", "Line: ", cx);
    goes(&stage, "shift-tab", "Right", cx);
    goes(&stage, "shift-tab", "Slide 2 with 2 shapes", cx);
}

#[gpui::test]
fn a_shape_is_moved_resized_and_painted_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let first = placed(2_000_000, 2_000_000, 3_000_000, 1_500_000);
    let mut stage = open_boats(&first, cx);
    press_on(&stage, "Shape: Boat", cx);
    // The canvas has the keyboard then, and the place is read out.
    assert_eq!(stage.focused(cx), "Slide 1 with 2 shapes");
    let page = stage.page(cx);
    assert!(page.contains("5.6 cm from the left, 5.6 cm from the top, 8.3 by 4.2 cm"));

    // Three presses are one step, and nothing leaves before the last.
    stage.press("right right down", cx);
    assert!(
        stage
            .page(cx)
            .contains("6.1 cm from the left, 5.8 cm from the top")
    );
    assert!(stage.question("files/edit").is_none());
    let second = placed(2_180_000, 2_090_000, 3_000_000, 1_500_000);
    let step = takes(&mut stage, &boats(2, &second, &Value::Null), cx);
    let (seen, geometry) = (&step["seen"], &step["geometry"]);
    assert_eq!(
        (&step["change"], &step["shape"]),
        (&json!("place_shape"), &json!(3))
    );
    assert_eq!((seen, geometry), (&first, &second));

    // Escape leaves it where it was, and nothing is saved.
    stage.tab_to("Slide 1 with 2 shapes", cx);
    stage.press("left", cx);
    assert!(stage.page(cx).contains("5.8 cm from the left"));
    stage.press("escape", cx);
    settles(cx);
    assert!(stage.page(cx).contains("6.1 cm from the left"));
    assert!(stage.question("files/edit").is_none());

    // It is still chosen, and grows from its upper left corner.
    stage.press("ctrl-right ctrl-down", cx);
    let third = placed(2_180_000, 2_090_000, 3_090_000, 1_590_000);
    let step = takes(&mut stage, &boats(3, &third, &Value::Null), cx);
    assert_eq!((&step["seen"], &step["geometry"]), (&second, &third));

    press_on(&stage, "Fill: blue", cx);
    let blue = json!({"paint": "solid", "color": "1a73e8"});
    let step = takes(&mut stage, &boats(4, &third, &blue), cx);
    assert_eq!(
        (&step["change"], &step["shape"]),
        (&json!("style_shape"), &json!(3))
    );
    assert_eq!((&step["fill"], &step["line"]), (&blue, &Value::Null));
}

#[gpui::test]
fn a_change_is_taken_back_and_nothing_of_others_with_it(cx: &mut TestAppContext) {
    let first = placed(2_000_000, 2_000_000, 3_000_000, 1_500_000);
    let second = placed(2_090_000, 2_000_000, 3_000_000, 1_500_000);
    let mac = cfg!(target_os = "macos");
    let undo = if mac { "cmd-z" } else { "ctrl-z" };
    let mut stage = open_boats(&first, cx);
    press_on(&stage, "Shape: Boat", cx);
    stage.press("right", cx);
    takes(&mut stage, &boats(2, &second, &Value::Null), cx);
    says(&mut stage, "5.8 cm from the left", cx);

    // The keys work from the slide, and the version from before becomes a new one.
    tab_until(&stage, "Slide 1 with 2 shapes", cx);
    stage.press(undo, cx);
    let brought = |stage: &mut Stage, cx: &mut TestAppContext| {
        stage.wait("a version", cx, |this, _| {
            this.question("files/restore").is_some()
        });
        let own = stage.question("files/restore").unwrap();
        (own["revision"].clone(), own["base"].clone())
    };
    assert_eq!(brought(&mut stage, cx), (json!(1), json!(2)));
    let saved = json!({"revision": 3, "head": 3, "conflict": null, "fork": null});
    stage.answer("files/restore", &saved, cx);
    let opened = |revision: i64| {
        let mut file = file(revision);
        (file["name"], file["format"]) = (json!("boats.pptx"), json!("pptx"));
        json!({"file": file, "way": "edit_original", "reason": null,
            "url": "/v2/files/content/a", "links": []})
    };
    stage.answer("files.open", &opened(3), cx);
    stage.answer("files/view", &boats(3, &first, &Value::Null), cx);
    says(&mut stage, "5.6 cm from the left", cx);

    // Another change, and then somebody else saves too.
    press_on(&stage, "Shape: Boat", cx);
    stage.press("right", cx);
    takes(&mut stage, &boats(4, &second, &Value::Null), cx);
    stage.wait("the file's stream", cx, |this, _| {
        let own = |frame: &Value| frame["stream"] == "file:lake";
        this.frames.iter().any(own)
    });
    let now = json!({"file": opened(5)["file"], "conflicts": []});
    stage.snapshot("file:lake", 5, now, cx);
    std::thread::sleep(Duration::from_millis(1_100));
    cx.executor().advance_clock(Duration::from_millis(1_100));
    stage.answer("files.open", &opened(5), cx);
    stage.answer("files/view", &boats(5, &second, &Value::Null), cx);
    press_on(&stage, "Undo", cx);
    says(&mut stage, "Going back would take away what they did", cx);
    assert!(stage.question("files/restore").is_none());
    press_on(&stage, "Put it beside the current one", cx);
    // Over the version that was one's own, so it can't become the current one.
    assert_eq!(brought(&mut stage, cx), (json!(1), json!(4)));
}

#[gpui::test]
fn a_shape_is_pulled_with_the_pointer(cx: &mut TestAppContext) {
    let first = placed(2_000_000, 2_000_000, 3_000_000, 1_500_000);
    let mut stage = open_boats(&first, cx);
    let mut view = VisualTestContext::from_window(stage.window.into(), cx);
    // Where a place of the slide is. What stands above the canvas can have grown meanwhile. The
    // slide is as large as it fits, with 28 pixels around it and 2 for the frame.
    let there = |x: i64, y: i64, view: &mut VisualTestContext| {
        let bounds = view.debug_bounds("slide-canvas").unwrap();
        let room = |own: Pixels| f64::from(own.as_f32()) - 60.;
        let (wide, high) = (room(bounds.size.width), room(bounds.size.height));
        let scale = (wide / SLIDE.0 as f64).min(high / SLIDE.1 as f64);
        let off = |own: i64, size: i64| px(((own - size / 2) as f64 * scale) as f32);
        (
            bounds.center() + point(off(x, SLIDE.0), off(y, SLIDE.1)),
            scale,
        )
    };
    let scale = there(0, 0, &mut view).1;
    let mut pull = |from: (i64, i64), to: (i64, i64)| {
        let (from, to): (Point<Pixels>, Point<Pixels>) = (
            there(from.0, from.1, &mut view).0,
            there(to.0, to.1, &mut view).0,
        );
        let (left, plain) = (MouseButton::Left, Modifiers::default());
        view.simulate_mouse_down(from, left, plain);
        let half = from + (to - from) * 0.5_f32;
        view.simulate_mouse_move(half, left, plain);
        view.simulate_mouse_move(to, left, plain);
        view.simulate_mouse_up(to, left, plain);
    };
    let close = |own: &Value, to: i64| {
        let own = own.as_i64().unwrap();
        // A pixel or two.
        assert!((own - to).abs() as f64 * scale < 2.5, "{own} is not {to}");
    };

    // From its middle, to the right and down.
    pull((3_500_000, 2_750_000), (4_500_000, 3_250_000));
    let second = placed(3_000_000, 2_500_000, 3_000_000, 1_500_000);
    let step = takes(&mut stage, &boats(2, &second, &Value::Null), cx);
    assert_eq!(
        (&step["change"], &step["shape"]),
        (&json!("place_shape"), &json!(3))
    );
    close(&step["geometry"]["x"], 3_000_000);
    close(&step["geometry"]["y"], 2_500_000);
    assert_eq!(step["geometry"]["width"], 3_000_000);

    // Its lower right corner. The upper left one stays.
    pull((6_000_000, 4_000_000), (7_000_000, 4_500_000));
    let third = placed(3_000_000, 2_500_000, 4_000_000, 2_000_000);
    let step = takes(&mut stage, &boats(3, &third, &Value::Null), cx);
    let now = &step["geometry"];
    close(&now["width"], 4_000_000);
    close(&now["height"], 2_000_000);
    close(&now["x"], 3_000_000);
    close(&now["y"], 2_500_000);

    // Beside everything, which lets go of it. Nothing is saved by that.
    pull((500_000, 500_000), (900_000, 900_000));
    assert!(!stage.page(cx).contains("Fill: blue"));
    settles(cx);
    assert!(stage.question("files/edit").is_none());
}

/// A text of which two versions wait for a decision, with the current one on screen.
fn open_conflict(cx: &mut TestAppContext) -> Stage {
    open_conflict_of("blue tiles", cx)
}

fn open_conflict_of(current: &str, cx: &mut TestAppContext) -> Stage {
    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    let opened = json!({"file": file(3), "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": []});
    stage.answer("files.open", &opened, cx);
    stage.answer("files.conflicts", &waiting(), cx);
    stage.answer("files/view", &version(3, current), cx);
    press_on(&stage, "Decide between versions (1)", cx);
    says(&mut stage, "Version 2 waits beside version 3", cx);
    stage
}

fn waiting() -> Value {
    json!([{"id": 7, "base": 1, "tip": 2, "fromDrive": false}])
}

fn version(revision: i64, text: &str) -> Value {
    let content = Content::Text(Text {
        kind: TextKind::Text,
        text: vec![text.into()],
    });
    json!({"revision": revision, "parts": 1, "content": content})
}

#[gpui::test]
fn nobody_decides_over_a_version_that_they_have_not_seen(cx: &mut TestAppContext) {
    let mut stage = open_conflict(cx);
    press_on(&stage, "Look at it", cx);
    stage.answer("files/view", &version(2, "red tiles"), cx);
    says(&mut stage, "red tiles", cx);
    // Somebody else saves while they think about it.
    let news = json!({"file": file(4), "conflicts": waiting()});
    stage.snapshot("file:lake", 2, news, cx);
    says(&mut stage, "Somebody has saved since you opened this.", cx);
    assert!(stage.page(cx).contains("Version 2 waits beside version 3"));
    // The buttons are off, so Tab passes them by.
    press_on(&stage, "Decide between the newest ones", cx);
    says(&mut stage, "Version 2 waits beside version 4", cx);
    assert!(stage.question("files/resolve").is_none());
    press_on(&stage, "Keep the other one", cx);
    stage.wait("the decision", cx, |this, _| {
        this.question("files/resolve").is_some()
    });
    let sent = stage.question("files/resolve").unwrap().clone();
    assert_eq!(
        (&sent["conflict"], &sent["head"], &sent["tip"]),
        (&json!(7), &json!(4), &json!(2))
    );
    assert_eq!(sent["decision"]["side"], json!("other"), "{sent}");
    let saved = json!({"revision": 5, "head": 5, "conflict": null, "fork": null});
    stage.answer("files/resolve", &saved, cx);
    says(&mut stage, "Done.", cx);
    assert!(!stage.page(cx).contains("waits beside version"));
}

/// Two versions of this file wait for a decision, and one of them is on screen.
fn open_waiting(file: &Value, cx: &mut TestAppContext) -> Stage {
    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    let opened = json!({"file": file, "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": []});
    stage.answer("files.open", &opened, cx);
    stage.answer("files.conflicts", &waiting(), cx);
    stage
}

fn send_picture(stage: &mut Stage, revision: i64, bytes: Vec<u8>, cx: &mut TestAppContext) {
    stage.wait("the question for a picture", cx, |this, _| {
        this.question("files.content").is_some()
    });
    let asked = stage.question("files.content").unwrap();
    assert_eq!(asked["revision"], json!(revision));
    stage.answer("files.content", &json!("/v2/files/content/a"), cx);
    stage.wait("the picture", cx, |this, _| !this.fetches.is_empty());
    let ticket = stage.fetches.remove(0);
    let fetched = Event::Fetched {
        ticket,
        status: 206,
        bytes: Some(Bytes(bytes)),
    };
    stage.happens(fetched, cx);
}

#[gpui::test]
fn two_versions_of_a_picture_are_seen_side_by_side(cx: &mut TestAppContext) {
    let general = json!({"kind": "channel", "id": "general"});
    let (current, other) = (plain_picture(), picture_of(40, 30));
    assert_ne!(current.len(), other.len());
    let mut stage = open_waiting(&picture_file(3, &general, &current), cx);
    send_picture(&mut stage, 3, current.clone(), cx);
    says(&mut stage, "Picture lake.png", cx);
    press_on(&stage, "Decide between versions (1)", cx);
    press_on(&stage, "Compare both side by side", cx);
    assert_eq!(stage.focused(cx), "Both versions side by side");
    send_picture(&mut stage, 3, current, cx);
    says(&mut stage, "Picture, Version 3, the current one", cx);
    assert!(!stage.page(cx).contains("Picture, Version 2"));

    // The other one has another size, and only the history says which.
    let version = |kept: bool| {
        json!([{"revision": 2, "parents": [1], "author": "mira", "at": 1, "size": other.len(),
            "kept": kept, "lost": false}])
    };
    stage.wait("the question for its size", cx, |this, _| {
        this.question("files.history").is_some()
    });
    assert_eq!(
        *stage.question("files.history").unwrap(),
        json!({"file": "lake", "after": 1})
    );
    stage.answer("files.history", &version(true), cx);
    send_picture(&mut stage, 2, other.clone(), cx);
    says(&mut stage, "Picture, Version 2, the other one", cx);

    // Escape leads back to the one that was there before.
    stage.press("escape", cx);
    says(&mut stage, "Picture lake.png", cx);
    assert!(!stage.page(cx).contains("Both versions side by side"));

    // Meanwhile the server has let go of the other one.
    press_on(&stage, "Compare both side by side", cx);
    stage.answer("files.history", &version(false), cx);
    says(&mut stage, "A version couldn’t be loaded.", cx);
    press_on(&stage, "Back", cx);
    assert!(!stage.page(cx).contains("Both versions side by side"));
}

#[gpui::test]
fn two_versions_of_a_pdf_are_read_side_by_side(cx: &mut TestAppContext) {
    let mut file = file(3);
    (file["name"], file["format"]) = (json!("walk.pdf"), json!("pdf"));
    // The older one has two pages.
    let pages = |asked: &Value| {
        let revision = asked["of"]["revision"].as_i64().unwrap();
        let sizes = vec![[200.0, 100.0]; if revision == 2 { 2 } else { 1 }];
        json!({"sizes": sizes, "url": format!("/v2/files/pages/t{revision}")})
    };
    let text = |asked: &Value| {
        let words = match asked["of"]["revision"].as_i64() {
            Some(2) => "The old lake",
            _ => "The new lake",
        };
        let boxes = vec![[10.0, 20.0, 15.0, 30.0]; words.len()];
        json!({"text": words, "boxes": boxes, "complete": true, "missing": false})
    };
    let mut stage = open_waiting(&file, cx);
    stage.answer_each("files/pages", pages, cx);
    press_on(&stage, "Decide between versions (1)", cx);
    press_on(&stage, "Compare both side by side", cx);
    assert_eq!(stage.focused(cx), "Both versions side by side");
    stage.wait("both questions", cx, |this, _| {
        let asked = this.asked.iter();
        asked.filter(|(_, to)| to.ends_with("/files/pages")).count() == 2
    });
    stage.answer_each("files/pages", pages, cx);
    says(&mut stage, "Page 1 of 1.", cx);
    says(&mut stage, "Page 1 of 2.", cx);
    let page = stage.page(cx);
    assert!(page.contains("PDF walk.pdf, version 3"), "{page}");
    assert!(page.contains("PDF walk.pdf, version 2"), "{page}");
    // Whoever hears them gets the words of each.
    let whole = ["Page 1 of 1. The new lake", "Page 1 of 2. The old lake"];
    let reads = |stage: &Stage, cx: &mut TestAppContext| {
        let page = stage.page(cx);
        whole.iter().all(|words| page.contains(words))
    };
    while !reads(&stage, cx) {
        stage.wait("the words of both", cx, |this, cx| {
            this.question("files/page-text").is_some() || reads(this, cx)
        });
        if stage.question("files/page-text").is_some() {
            stage.answer_each("files/page-text", text, cx);
        }
    }
    // The keyboard comes to each of them, and leads back.
    tab_until(&stage, "PDF walk.pdf, version 3", cx);
    tab_until(&stage, "PDF walk.pdf, version 2", cx);
    stage.press("escape", cx);
    assert!(!stage.page(cx).contains("Both versions side by side"));
    assert!(!stage.page(cx).contains("walk.pdf, version 2"));
}

/// The versions of a text by their numbers.
fn versions<'a>(all: &'a [(i64, &'a str)]) -> impl Fn(&Value) -> Value + 'a {
    move |asked| {
        let own = all.iter().find(|(at, _)| asked["revision"] == *at);
        let (at, text) = own.unwrap_or_else(|| panic!("nobody has {asked}"));
        version(*at, text)
    }
}

/// Whoever writes Japanese pauses while they choose a word, and typing saves by itself.
#[gpui::test]
fn a_word_is_saved_in_a_file_only_once_it_is_chosen(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    let opened = json!({"file": file(1), "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": []});
    stage.answer("files.open", &opened, cx);
    stage.answer("files.conflicts", &json!([]), cx);
    stage.answer("files/view", &version(1, "tiles"), cx);
    says(&mut stage, "Text of the file", cx);
    tab_until(&stage, "Text of the file", cx);
    compose(stage.window, Some("あお"), cx);
    settles(cx);
    stage.wait("the store", cx, |_, _| true);
    assert!(stage.question("files/edit").is_none());
    // Somebody else saves meanwhile.
    stage.wait("the file's stream", cx, |this, _| {
        let own = |frame: &Value| frame["stream"] == "file:lake";
        this.frames.iter().any(own)
    });
    let news = json!({"file": file(2), "conflicts": []});
    stage.snapshot("file:lake", 2, news, cx);
    settles(cx);
    let opened = json!({"file": file(2), "way": "edit_original", "reason": null,
        "url": "/v2/files/content/b", "links": []});
    stage.answer("files.open", &opened, cx);
    stage.answer("files/view", &version(2, "tiles and slate"), cx);
    compose(stage.window, Some("青い"), cx);
    settles(cx);
    stage.wait("the store", cx, |_, _| true);
    assert!(stage.question("files/edit").is_none());
    compose(stage.window, None, cx);
    settles(cx);
    stage.wait("the edit", cx, |this, _| {
        this.question("files/edit").is_some()
    });
    let edits = stage.question("files/edit").unwrap()["edits"].clone();
    // The caret was behind "tiles" all the time, and there the word is.
    let step = json!({"start": 5, "end": 5, "seen": "", "new": "青い"});
    assert_eq!(edits, json!({"kind": "text", "steps": [step]}));
}

/// Mira has changed the first line, and somebody else the third and the end.
#[gpui::test]
fn one_version_is_made_of_two_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let mut stage = open_conflict_of("Blue tiles\nslate\nwood\nend", cx);
    press_on(&stage, "Compare both side by side", cx);
    assert_eq!(stage.focused(cx), "Both versions side by side");
    let all = [
        (1, "blue tiles\nslate\nwood\nend"),
        (2, "blue tiles\nslate\noak\nend\nnew"),
    ];
    stage.answer_each("files/view", versions(&all), cx);
    says(&mut stage, "Change 1 of 3, Line 1.", cx);
    let page = stage.page(cx);
    assert!(page.contains("Only the current version has changed this."));
    assert!(page.contains("Current: “Blue tiles”. Other: “blue tiles”. The current one is taken."));
    // Everybody's own changes are chosen already, so nothing is lost by just saving.
    assert!(page.contains("Everything is chosen. Both versions stay in the history."));
    stage.press("down", cx);
    says(&mut stage, "Change 2 of 3, Line 3.", cx);
    assert!(stage.page(cx).contains("The other one is taken."));
    stage.press("left", cx);
    says(&mut stage, "Other: “oak”. The current one is taken.", cx);
    stage.press("down down", cx);
    says(&mut stage, "Change 3 of 3, After line 4.", cx);
    press_on(&stage, "Save one version made of both", cx);
    stage.wait("the decision", cx, |this, _| {
        this.question("files/resolve").is_some()
    });
    let sent = stage.question("files/resolve").unwrap().clone();
    assert_eq!((&sent["head"], &sent["tip"]), (&json!(3), &json!(2)));
    let step = json!({"start": 25, "end": 25, "seen": "", "new": "\nnew"});
    assert_eq!(
        sent["decision"],
        json!({"kind": "edited", "side": "current",
            "edits": {"kind": "text", "steps": [step]}})
    );
    let saved = json!({"revision": 4, "head": 4, "conflict": null, "fork": null});
    stage.answer("files/resolve", &saved, cx);
    says(&mut stage, "Done.", cx);
    assert!(!stage.page(cx).contains("Both versions side by side"));
}

/// While somebody chooses, another version comes. It isn't written over, and what was chosen
/// stays where both still say the same.
#[gpui::test]
fn a_version_that_comes_meanwhile_is_compared_too(cx: &mut TestAppContext) {
    let mut stage = open_conflict_of("a\nblue\nz", cx);
    press_on(&stage, "Compare both side by side", cx);
    let all = [
        (1, "a\nred\nz"),
        (2, "a\ngreen\nz"),
        (4, "a\nblue\nz\nlast"),
    ];
    stage.answer_each("files/view", versions(&all), cx);
    says(
        &mut stage,
        "Both versions have changed this. Current: “blue”. Other: “green”. Nothing is chosen yet.",
        cx,
    );
    says(&mut stage, "One change has no choice yet.", cx);
    stage.press("right", cx);
    says(&mut stage, "The other one is taken.", cx);

    let news = json!({"file": file(4), "conflicts": waiting()});
    stage.snapshot("file:lake", 2, news, cx);
    says(&mut stage, "Somebody has saved since you opened this.", cx);
    // Saving is off, so Tab passes it by.
    press_on(&stage, "Compare the newest ones", cx);
    assert!(stage.question("files/resolve").is_none());
    stage.answer_each("files/view", versions(&all), cx);
    says(&mut stage, "Change 1 of 2, Line 2.", cx);
    assert!(
        stage
            .page(cx)
            .contains("Other: “green”. The other one is taken.")
    );
    press_on(&stage, "Save one version made of both", cx);
    stage.wait("the decision", cx, |this, _| {
        this.question("files/resolve").is_some()
    });
    let sent = stage.question("files/resolve").unwrap().clone();
    let step = json!({"start": 2, "end": 7, "seen": "blue\n", "new": "green\n"});
    assert_eq!(sent["head"], json!(4));
    assert_eq!(sent["decision"]["edits"]["steps"], json!([step]));

    // The server didn't take it. Nothing that was chosen is gone, and Escape leads back.
    refuse(&mut stage, "files/resolve", Code::Conflict, cx);
    says(&mut stage, "Not like this.", cx);
    assert!(
        stage
            .page(cx)
            .contains("Other: “green”. The other one is taken.")
    );
    tab_until(&stage, "Both versions side by side", cx);
    stage.press("escape", cx);
    assert!(!stage.page(cx).contains("Both versions side by side"));
}

/// Two cells read the same on both sides. Then somebody else makes one of them the same.
#[gpui::test]
fn a_choice_in_a_workbook_stays_with_its_cell(cx: &mut TestAppContext) {
    let costs_file = |revision| {
        let mut file = file(revision);
        (file["name"], file["format"]) = (json!("costs.xlsx"), json!("xlsx"));
        file
    };
    let part = |asked: &Value| {
        let (first, second) = match asked["revision"].as_i64() {
            Some(1) => ("zero", "zero"),
            Some(2) => ("two", "two"),
            Some(3) => ("one", "one"),
            Some(4) => ("two", "one"),
            _ => panic!("nobody has {asked}"),
        };
        let content = costs(&[("A1", first), ("B1", second)]);
        json!({"revision": asked["revision"], "parts": 1, "content": content})
    };
    let mut stage = open_waiting(&costs_file(3), cx);
    stage.answer_each("files/view", part, cx);
    says(&mut stage, "A1: one", cx);
    press_on(&stage, "Decide between versions (1)", cx);
    press_on(&stage, "Compare both side by side", cx);
    stage.answer_each("files/view", part, cx);
    says(&mut stage, "Change 1 of 2, Costs, A1.", cx);
    stage.press("right", cx);
    says(&mut stage, "The other one is taken.", cx);
    stage.press("down left", cx);
    says(&mut stage, "Change 2 of 2, Costs, B1.", cx);
    says(&mut stage, "The current one is taken.", cx);

    let news = json!({"file": costs_file(4), "conflicts": waiting()});
    stage.snapshot("file:lake", 2, news, cx);
    says(&mut stage, "Somebody has saved since you opened this.", cx);
    press_on(&stage, "Compare the newest ones", cx);
    stage.answer_each("files/view", part, cx);
    says(&mut stage, "Change 1 of 1, Costs, B1.", cx);
    let page = stage.page(cx);
    assert!(page.contains("The current one is taken."), "{page}");
}

#[gpui::test]
fn both_versions_are_kept_as_two_files(cx: &mut TestAppContext) {
    let mut stage = open_conflict(cx);
    press_on(&stage, "Keep both, as two files", cx);
    stage.wait("the decision", cx, |this, _| {
        this.question("files/resolve").is_some()
    });
    let sent = stage.question("files/resolve").unwrap()["decision"].clone();
    assert_eq!(sent["side"], json!("current"), "{sent}");
    assert_eq!(sent["name"], json!("lake (other version).txt"));
    assert_eq!(sent["place"], json!({"kind": "channel", "id": "general"}));
    let fork = sent["file"].as_str().unwrap().to_owned();
    let saved = json!({"revision": 4, "head": 4, "conflict": null, "fork": fork});
    stage.answer("files/resolve", &saved, cx);
    says(&mut stage, "Done.", cx);
}

#[gpui::test]
fn words_are_found_in_a_text_and_can_be_typed_over(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    let opened = json!({"file": file(1), "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": []});
    stage.answer("files.open", &opened, cx);
    stage.answer("files.conflicts", &json!([]), cx);
    let content = Content::Text(Text {
        kind: TextKind::Text,
        text: vec!["Blue tiles\nand more TILES".into()],
    });
    let part = json!({"revision": 1, "parts": 1, "content": content});
    stage.answer("files/view", &part, cx);
    says(&mut stage, "Text of the file", cx);
    stage.press(FIND, cx);
    assert_eq!(stage.focused(cx), "Find in this file");
    type_in(stage.window, "tiles", cx);
    says(&mut stage, "2 places.", cx);
    stage.press("enter", cx);
    says(&mut stage, "1 of 2.", cx);
    stage.press("enter", cx);
    says(&mut stage, "2 of 2.", cx);
    stage.press("shift-enter", cx);
    says(&mut stage, "1 of 2.", cx);
    // Whoever looks on isn't taken out of the field.
    assert_eq!(stage.focused(cx), "Find in this file");
    // What was found last stays selected, so it can be typed over.
    stage.press("escape", cx);
    assert_eq!(stage.focused(cx), "Text of the file");
    assert!(!stage.page(cx).contains("Previous place"));
    type_in(stage.window, "slate", cx);
    std::thread::sleep(Duration::from_millis(900));
    cx.executor().advance_clock(Duration::from_millis(900));
    stage.wait("the edit", cx, |this, _| {
        this.is_asked("files/edit", &Value::Null)
    });
}

#[gpui::test]
fn words_are_found_in_the_cells_of_a_table(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    let mut table = file(1);
    table["name"] = json!("lake.csv");
    let opened = json!({"file": table, "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": []});
    stage.answer("files.open", &opened, cx);
    stage.answer("files.conflicts", &json!([]), cx);
    let rows = json!([["Tiles", "12"], ["Slate", "old tiles"]]);
    let part = json!({"revision": 1, "parts": 1,
        "content": {"kind": "grid", "holds": {"rows": rows}}});
    stage.answer("files/view", &part, cx);
    says(&mut stage, "old tiles", cx);
    stage.press(FIND, cx);
    // The letters are for the field, and don't begin a change of a cell.
    type_in(stage.window, "tiles", cx);
    says(&mut stage, "2 places.", cx);
    assert_eq!(stage.focused(cx), "Find in this file");
    stage.press("enter enter", cx);
    says(&mut stage, "2 of 2.", cx);
    assert_eq!(stage.focused(cx), "Find in this file");
    stage.press("enter", cx);
    says(&mut stage, "1 of 2.", cx);
    stage.press("escape", cx);
    assert!(!stage.page(cx).contains("Previous place"));
}

/// Opens the cell, leaves it, and then changes one letter of it. Returns the step that is saved.
fn changes_a_letter(stage: &mut Stage, cell: &str, now: &Value, cx: &mut TestAppContext) -> Value {
    stage.press("enter", cx);
    assert_eq!(stage.focused(cx), format!("Content of {cell}"));
    // Whoever only looks at it changes nothing.
    stage.press("enter", cx);
    settles(cx);
    assert!(stage.question("files/edit").is_none());
    stage.press("enter", cx);
    type_in(stage.window, "!", cx);
    stage.press("enter", cx);
    let edits = saves(stage, now, cx);
    assert_eq!(edits["steps"].as_array().unwrap().len(), 1, "{edits}");
    edits["steps"][0].clone()
}

#[gpui::test]
fn a_cell_with_several_lines_keeps_them(cx: &mut TestAppContext) {
    let text = "First line\nSecond line";
    let has = |own: &str| costs(&[("A1", own)]);
    let mut stage = open_as("costs.xlsx", "xlsx", &has(text), cx);
    says(&mut stage, "Second line", cx);
    tab_until(&stage, "Table Costs", cx);
    let new = format!("{text}!");
    let now = json!({"revision": 2, "parts": 1, "content": has(&new)});
    let step = changes_a_letter(&mut stage, "A1", &now, cx);
    assert_eq!(step["seen"], json!(CellContent::Text(text.into())));
    assert_eq!(step["content"], json!(CellContent::Text(new)));
}

#[gpui::test]
fn a_field_of_a_csv_file_keeps_its_line_breaks(cx: &mut TestAppContext) {
    // A program on Windows has written it.
    let text = "First line\r\nSecond line";
    let has = |own: &str| json!({"kind": "grid", "holds": {"rows": [[own, "12"]]}});
    let mut stage = open_as("lake.csv", "text", &has(text), cx);
    says(&mut stage, "Second line", cx);
    tab_until(&stage, "Table", cx);
    let new = format!("{text}!");
    let now = json!({"revision": 2, "parts": 1, "content": has(&new)});
    let step = changes_a_letter(&mut stage, "A1", &now, cx);
    assert_eq!((&step["seen"], &step["value"]), (&json!(text), &json!(new)));
}

#[gpui::test]
fn a_line_far_down_in_a_word_file_comes_into_view(cx: &mut TestAppContext) {
    let mut lines: Vec<String> = (0..300).map(|at| format!("Line {at}")).collect();
    lines[250] = "The boat house".into();
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let content = serde_json::to_value(lines_of(&lines)).unwrap();
    let mut stage = open_as("walk.docx", "docx", &content, cx);
    says(&mut stage, "The boat house", cx);
    stage.press(FIND, cx);
    type_in(stage.window, "BOAT", cx);
    says(&mut stage, "1 place.", cx);
    stage.press("enter", cx);
    says(&mut stage, "1 of 1.", cx);
    // It is brought there as the next frame is drawn.
    stage.page(cx);
    let mut view = VisualTestContext::from_window(stage.window.into(), cx);
    let document = view.debug_bounds("document").unwrap();
    let line = view.debug_bounds("found-now").unwrap();
    assert!(
        document.contains(&line.center()),
        "{line:?} in {document:?}"
    );
    assert_eq!(stage.focused(cx), "Find in this file");
}

#[gpui::test]
fn a_part_of_a_line_is_changed_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let has = |revision: i64, runs: &Value| {
        let mut content = serde_json::to_value(lines_of(&["The boat house", "The lake"])).unwrap();
        content["holds"]["blocks"][0]["runs"] = runs.clone();
        json!({"revision": revision, "parts": 1, "content": content})
    };
    let first = has(1, &json!([]));
    let mut stage = open_as("walk.docx", "docx", &first["content"], cx);
    press_on(&stage, "Change: The boat house", cx);
    says(&mut stage, "These are for the whole line.", cx);
    // The word at its end.
    stage.press("shift-left shift-left shift-left shift-left shift-left", cx);
    says(&mut stage, "These are for the selected letters.", cx);
    let mac = cfg!(target_os = "macos");
    stage.press(if mac { "cmd-b" } else { "ctrl-b" }, cx);
    let step = |edits: &Value, format: TextFormat| {
        let steps: Vec<WordEdit> = serde_json::from_value(edits["steps"].clone()).unwrap();
        let wanted = WordEdit::FormatText {
            paragraph: 0,
            seen: "The boat house".into(),
            start: 9,
            end: 14,
            format,
            clear: false,
        };
        assert_eq!(steps, [wanted]);
    };
    let bold = json!([{"start": 0, "end": 9, "format": {}},
        {"start": 9, "end": 14, "format": {"bold": true}}]);
    let edits = saves(&mut stage, &has(2, &bold), cx);
    let format = TextFormat {
        bold: Some(true),
        ..TextFormat::default()
    };
    step(&edits, format);

    // The same letters are still selected, for whatever comes next.
    says(&mut stage, "These are for the selected letters.", cx);
    press_on(&stage, "Colours", cx);
    press_on(&stage, "Text: red", cx);
    let edits = saves(&mut stage, &has(3, &bold), cx);
    let format = TextFormat {
        color: Some("d93025".into()),
        ..TextFormat::default()
    };
    step(&edits, format);

    // An address without a kind is that of a page, and one that isn't an address says so.
    press_on(&stage, "Link", cx);
    assert_eq!(stage.focused(cx), "Where it leads to");
    type_in(stage.window, "the boat house", cx);
    stage.press("enter", cx);
    says(&mut stage, "A link leads to a page, such as", cx);
    assert_eq!(stage.focused(cx), "Where it leads to");
    stage.press(if mac { "cmd-a" } else { "ctrl-a" }, cx);
    type_in(stage.window, "example.org", cx);
    stage.press("enter", cx);
    let mut now = has(4, &bold);
    now["content"]["holds"]["blocks"][0]["links"] =
        json!([{"start": 9, "end": 14, "target": "https://example.org"}]);
    let link = |target: &str| {
        let wanted = WordEdit::Link {
            paragraph: 0,
            seen: "The boat house".into(),
            start: 9,
            end: 14,
            target: target.into(),
        };
        json!([wanted])
    };
    let edits = saves(&mut stage, &now, cx);
    assert_eq!(edits["steps"], link("https://example.org"));
    says(&mut stage, "It leads to https://example.org", cx);
    press_on(&stage, "Take the link away", cx);
    let edits = saves(&mut stage, &has(5, &bold), cx);
    assert_eq!(edits["steps"], link(""));
}

/// The slide that is shown, as the list of slides names it.
fn slide_shown(stage: &Stage, cx: &mut TestAppContext) -> String {
    let page: Value = serde_json::from_str(&stage.page(cx)).unwrap();
    let nodes = page["nodes"].as_object().unwrap().values();
    let chosen = nodes.filter(|node| node["aria"]["selected"] == true);
    let mut names = chosen.filter_map(|node| node["aria"]["label"].as_str());
    let slide = names.find(|name| name.starts_with("Slide "));
    slide.unwrap_or_default().to_owned()
}

#[gpui::test]
fn the_slide_is_shown_that_has_the_words(cx: &mut TestAppContext) {
    let shape = |id: u32, kind: Option<&str>, text: &str| {
        json!({"id": id, "name": "Text", "kind": "shape", "placeholder": kind,
            "geometry": null, "inherited": true, "grouped": false, "fill": null,
            "line": {"paint": null, "width": null}, "text": id - 2,
            "paragraphs": [{"text": text, "locked": [], "runs": [], "align": null, "level": 0,
                "list": null}]})
    };
    let slide = |title: &str, text: &str| {
        json!({"hidden": false, "layout": 0, "notes": false,
            "shapes": [shape(2, Some("title"), title), shape(3, None, text)]})
    };
    let slides = [
        slide("The lake", "Nothing yet"),
        slide("The way", "Past the boat house"),
        slide("The harbour", "Every boat"),
    ];
    let content = json!({"kind": "deck", "holds": {"width": 9_144_000, "height": 6_858_000,
        "layouts": [{"name": "Title"}], "slides": slides}});
    let mut stage = open_as("walk.pptx", "pptx", &content, cx);
    says(&mut stage, "Slide 1: The lake", cx);
    assert_eq!(slide_shown(&stage, cx), "Slide 1: The lake");
    stage.press(FIND, cx);
    type_in(stage.window, "boat", cx);
    says(&mut stage, "2 places.", cx);
    stage.press("enter", cx);
    says(&mut stage, "1 of 2.", cx);
    assert_eq!(slide_shown(&stage, cx), "Slide 2: The way");
    stage.press("enter", cx);
    assert_eq!(slide_shown(&stage, cx), "Slide 3: The harbour");
    stage.press("shift-enter", cx);
    assert_eq!(slide_shown(&stage, cx), "Slide 2: The way");
    assert_eq!(stage.focused(cx), "Find in this file");
}

/// A Google Sheet with one filled cell, and so many rows and columns.
fn open_costs(size: [u32; 2], formats: &[&str], cx: &mut TestAppContext) -> Stage {
    let mut stage = Stage::new(cx);
    stage.go("drive/google/plan", cx);
    let opened = json!({
        "file": {"id": "plan", "name": "Plan", "kind": "spreadsheet", "modifiedAt": 1,
            "addedAt": 1, "connected": true},
        "trashed": false, "formats": formats, "copies": [],
    });
    stage.answer("google/open", &opened, cx);
    let read = json!({"revision": "r1", "canEdit": true, "tab": "Costs", "parts": 1,
        "tabs": [{"id": "Costs", "title": "Costs", "level": 0, "size": size}],
        "content": costs(&[("A1", "first")])});
    stage.answer("google/read", &read, cx);
    says(&mut stage, "A1: first", cx);
    stage
}

const SOME: &str = "Only the cells that were loaded are searched.";

#[gpui::test]
fn a_sheet_that_is_not_here_to_its_end_says_so_when_nothing_is_found(cx: &mut TestAppContext) {
    let mut stage = open_costs([1_000, 40], &["xlsx"], cx);
    stage.press(FIND, cx);
    type_in(stage.window, "last", cx);
    says(&mut stage, "Nothing found.", cx);
    let page = stage.page(cx);
    assert!(page.contains(SOME) && page.contains("“Show all of it” has the others"));
}

#[gpui::test]
fn a_sheet_that_is_here_as_a_whole_says_nothing_of_the_kind(cx: &mut TestAppContext) {
    let mut stage = open_costs([20, 5], &[], cx);
    stage.press(FIND, cx);
    type_in(stage.window, "last", cx);
    says(&mut stage, "Nothing found.", cx);
    assert!(!stage.page(cx).contains(SOME));
}

fn walk(revision: i64) -> Value {
    let mut file = file(revision);
    (file["name"], file["format"]) = (json!("walk.pdf"), json!("pdf"));
    json!({"file": file, "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": []})
}

/// It has one page, which lies on its side in the file.
fn walk_holds(revision: i64, annotations: &Value) -> Value {
    json!({"revision": revision, "parts": 1, "content": {"kind": "pdf", "holds": {"pages": [{
        "crop": {"left": 0.0, "bottom": 0.0, "right": 100.0, "top": 200.0},
        "rotate": 90, "userUnit": 1.0, "annotations": annotations}]}}})
}

fn walk_pages() -> Value {
    json!({"sizes": [[200.0, 100.0]], "url": "/v2/files/pages/t1"})
}

#[gpui::test]
fn a_pdf_is_marked_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let pages = walk_pages();
    let words = "The lake";
    let boxes: Vec<[f32; 4]> = (0..words.chars().count())
        .map(|at| [10. + at as f32 * 5., 20., 15. + at as f32 * 5., 30.])
        .collect();
    let text = json!({"text": words, "boxes": boxes, "complete": true, "missing": false});

    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    stage.answer("files.open", &walk(1), cx);
    stage.answer("files/pages", &pages, cx);
    stage.answer("files/view", &walk_holds(1, &json!([])), cx);
    stage.page(cx);
    stage.answer("files/page-text", &text, cx);
    says(&mut stage, "Page 1 of 1. The lake", cx);
    // Nothing is selected, so there is nothing to highlight.
    stage.press(FIND, cx);
    assert_eq!(stage.focused(cx), "Find in this PDF");
    // The buttons say what Enter does.
    type_in(stage.window, "e", cx);
    press_on(&stage, "Next place", cx);
    says(&mut stage, "1 of 2.", cx);
    press_on(&stage, "Next place", cx);
    says(&mut stage, "2 of 2.", cx);
    press_on(&stage, "Previous place", cx);
    says(&mut stage, "1 of 2.", cx);
    stage.press(FIND, cx);
    stage.press("escape", cx);
    stage.press(FIND, cx);
    type_in(stage.window, "lake", cx);
    stage.press("enter", cx);
    says(&mut stage, "1 of 1.", cx);
    press_on(&stage, "Highlight", cx);
    says(&mut stage, "One mark isn’t saved yet.", cx);
    // It says who will see it before it is saved.
    assert!(
        stage
            .page(cx)
            .contains("Whoever can open the file sees your marks")
    );
    // Without a selection there is a place at the top of the page.
    stage.tab_to("Comment", cx);
    stage.press("enter", cx);
    press_on(&stage, "At the top of page 1", cx);
    assert_eq!(stage.focused(cx), "Comment");
    type_in(stage.window, "Is it deep?", cx);
    stage.press("enter", cx);
    says(&mut stage, "2 marks aren’t saved yet.", cx);
    press_on(&stage, "Marks and comments", cx);
    says(&mut stage, "You, not saved yet, page 1", cx);

    press_on(&stage, "Save marks", cx);
    std::thread::sleep(Duration::from_millis(900));
    cx.executor().advance_clock(Duration::from_millis(900));
    let saved = json!({"is": "saved", "merged": false, "staleCharts": false,
        "saved": {"revision": 2, "head": 2, "conflict": null, "fork": null}});
    stage.answer("files/edit", &saved, cx);
    // The new version has them, and nothing is left to save.
    stage.answer("files/pages", &pages, cx);
    let note = json!([{"kind": "Text", "rect": null, "author": "Mira", "text": "Is it deep?",
        "name": "n1", "hidden": false}]);
    stage.answer("files/view", &walk_holds(2, &note), cx);
    says(&mut stage, "Mira, page 1", cx);
    assert!(!stage.page(cx).contains("saved yet"));

    // It was a mistake. Nothing leaves before they save, and until then it can stay.
    press_on(&stage, "Remove: Comment, page 1", cx);
    says(&mut stage, "It goes once you save your marks.", cx);
    assert!(
        stage
            .page(cx)
            .contains("earlier versions keep what you remove")
    );
    assert_eq!(stage.focused(cx), "Keep it: Comment, page 1");
    stage.press("enter", cx);
    assert!(!stage.page(cx).contains("It goes once"));
    press_on(&stage, "Remove: Comment, page 1", cx);
    press_on(&stage, "Save marks", cx);
    says(&mut stage, "It is being removed.", cx);
    std::thread::sleep(Duration::from_millis(900));
    cx.executor().advance_clock(Duration::from_millis(900));
    let saved = json!({"is": "saved", "merged": false, "staleCharts": false,
        "saved": {"revision": 3, "head": 3, "conflict": null, "fork": null}});
    stage.answer("files/edit", &saved, cx);
    stage.answer("files/pages", &pages, cx);
    stage.answer("files/view", &walk_holds(3, &json!([])), cx);
    says(&mut stage, "Nobody has marked anything on these pages.", cx);
    assert!(!stage.page(cx).contains("Make a copy with the marks"));
}

/// Somebody selects on the first page, jumps to the last, and goes on there with Shift.
#[gpui::test]
fn a_selection_over_pages_that_nobody_has_seen_waits_for_them(cx: &mut TestAppContext) {
    const PAGES: usize = 8;
    const COPY: &str = if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    };
    let text = |asked: &Value| {
        let words = format!("part {}", asked["page"]);
        let place = |at: usize| [10. + at as f32 * 5., 20., 15. + at as f32 * 5., 30.];
        let boxes: Vec<[f32; 4]> = (0..words.len()).map(place).collect();
        json!({"text": words, "boxes": boxes, "complete": true, "missing": false})
    };
    let sizes = vec![[600.0, 600.0]; PAGES];
    let mut holds = walk_holds(1, &json!([]));
    let one = holds["content"]["holds"]["pages"][0].clone();
    holds["content"]["holds"]["pages"] = json!(vec![one; PAGES]);

    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    stage.answer("files.open", &walk(1), cx);
    let pages = json!({"sizes": sizes, "url": "/v2/files/pages/t1"});
    stage.answer("files/pages", &pages, cx);
    stage.answer("files/view", &holds, cx);
    stage.page(cx);
    stage.answer_each("files/page-text", text, cx);
    says(&mut stage, "part 0", cx);

    let mut view = VisualTestContext::from_window(stage.window.into(), cx);
    let room = view.update(|w, _| w.viewport_size());
    let middle = point(room.width / 2., room.height / 2.);
    view.simulate_click(middle, Modifiers::default());
    stage.press("end", cx);
    stage.page(cx);
    stage.answer_each("files/page-text", text, cx);
    says(&mut stage, "part 7", cx);
    view.simulate_click(middle, Modifiers::shift());
    says(&mut stage, "of what you selected is still loading.", cx);
    // A part of it must not pass for all of it.
    cx.write_to_clipboard(ClipboardItem::new_string("from before".into()));
    stage.press(COPY, cx);
    let copied = |cx: &mut TestAppContext| {
        let item = cx.read_from_clipboard();
        item.and_then(|item| item.text()).unwrap()
    };
    assert_eq!(copied(cx), "from before");

    let waits = |stage: &Stage, cx: &mut TestAppContext| stage.page(cx).contains("still loading");
    while waits(&stage, cx) {
        stage.wait("the pages in between", cx, |this, cx| {
            this.question("files/page-text").is_some() || !waits(this, cx)
        });
        if stage.question("files/page-text").is_some() {
            stage.answer_each("files/page-text", text, cx);
        }
    }
    stage.press(COPY, cx);
    let all = copied(cx);
    for page in 1..PAGES - 1 {
        assert!(all.contains(&format!("part {page}")), "{page} in {all}");
    }
}

/// Nothing else would ask for it again, and nobody would notice that the end is missing.
#[gpui::test]
fn the_text_of_a_page_can_be_asked_for_again_and_says_when_it_is_cut(cx: &mut TestAppContext) {
    let words = "The lake";
    let boxes = vec![[10.0, 20.0, 15.0, 30.0]; words.len()];
    let text = json!({"text": words, "boxes": boxes, "complete": false, "missing": false});
    let asks = |stage: &mut Stage, cx: &mut TestAppContext| {
        stage.wait("the question for its text", cx, |this, cx| {
            this.page(cx);
            this.question("files/page-text").is_some()
        });
    };
    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    stage.answer("files.open", &walk(1), cx);
    stage.answer("files/pages", &walk_pages(), cx);
    stage.answer("files/view", &walk_holds(1, &json!([])), cx);
    asks(&mut stage, cx);
    refuse(&mut stage, "files/page-text", Code::Unavailable, cx);
    says(
        &mut stage,
        "Page 1 of 1. The text of this page couldn’t be read",
        cx,
    );
    press_on(&stage, "Try again", cx);
    asks(&mut stage, cx);
    stage.answer("files/page-text", &text, cx);
    says(
        &mut stage,
        "some of it can be missing in what you copy.",
        cx,
    );
    let page = stage.page(cx);
    assert!(page.contains("Page 1 of 1. The lake"), "{page}");
    assert!(!page.contains("Try again"), "{page}");
}

/// Somebody else has highlighted something, and a copy has that drawn into its pages.
#[gpui::test]
fn a_copy_of_a_pdf_has_its_marks_drawn_in(cx: &mut TestAppContext) {
    let pages = walk_pages();
    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    stage.answer("files.open", &walk(4), cx);
    stage.answer("files/pages", &pages, cx);
    let light = json!([{"kind": "Highlight", "rect": null, "author": "Theo", "text": null,
        "name": "h1", "hidden": false}]);
    stage.answer("files/view", &walk_holds(4, &light), cx);
    press_on(&stage, "Marks and comments", cx);
    press_on(&stage, "Make a copy with the marks drawn in", cx);
    stage.wait("the copy", cx, |this, _| {
        this.question("files/copy-drawn").is_some()
    });
    let asked = stage.question("files/copy-drawn").unwrap();
    assert_eq!(
        (&asked["file"], &asked["revision"]),
        (&json!("lake"), &json!(4))
    );
    assert_eq!(asked["name"], "walk (with marks).pdf");
    let saved = json!({"revision": 1, "head": 1, "conflict": null, "fork": null});
    stage.answer("files/copy-drawn", &saved, cx);
    says(&mut stage, "The copy is in My files.", cx);
    assert!(stage.page(cx).contains("Open the copy"));
}

/// An earlier start left it, and nobody has opened Drive since.
#[gpui::test]
fn files_of_whoever_was_removed_go_without_anybody_opening_drive(cx: &mut TestAppContext) {
    const LIST: (&str, &str) = ("files:user:mira", "drive/list");
    let mut stage = Stage::new(cx);
    let server = stage.server(cx);
    let access = cx.update(|cx| aulora_feature::account(&server, cx).unwrap());
    let (tell, told) = std::sync::mpsc::channel();
    let has = move |stage: &mut Stage, writes: bool, cx: &mut TestAppContext| {
        let tell = tell.clone();
        let look = move |store: &mut aulora_storage::Store| {
            if writes {
                let saved = store.save_draft(LIST.0, LIST.1, 0, "{}").unwrap();
                assert!(matches!(saved, DraftSave::Saved(_)), "{saved:?}");
            }
            let kept = store.draft(LIST.0, LIST.1);
            tell.send(kept.is_ok_and(|kept| !kept.text.is_empty()))
                .unwrap();
        };
        cx.update(|cx| access.store(look, cx)).detach();
        let found = std::cell::Cell::new(None);
        stage.wait("the store", cx, |_, _| {
            found.set(told.try_recv().ok());
            found.get().is_some()
        });
        found.get().unwrap()
    };
    assert!(has(&mut stage, true, cx));
    let outside = aulora_account::fixtures::user(false, &[], false);
    stage.snapshot("user:mira", 2, outside, cx);
    let is_gone = (0..200).any(|_| !has(&mut stage, false, cx));
    assert!(is_gone);
}

#[gpui::test]
fn nothing_of_an_account_stays_once_somebody_signs_out(cx: &mut TestAppContext) {
    let mut stage = open_channel(cx);
    assert!(stage.page(cx).contains("lake.txt"));
    cx.update(|cx| {
        stage.people.update(cx, |people, cx| {
            let number = people.accounts().all()[0].number;
            people.sign_out(number, cx);
        });
    });
    stage.wait("the end of the account", cx, |this, cx| {
        !this.page(cx).contains("lake.txt")
    });
}

/// Letters are shaped as in the app. Other tests do without, since it takes its time.
fn with_letters() -> TestAppContext {
    let letters = gpui_renderer_wgpu::CosmicTextSystem::new(aulora_tokens::BODY);
    let dispatcher = gpui::TestDispatcher::new(0);
    TestAppContext::build_with_text_system(dispatcher, None, std::sync::Arc::new(letters))
}

/// For the report of `rust-frames.yml`. A window of a test draws once for each change, and
/// `act` makes one. The graphics card isn't in it.
fn times(what: &str, count: usize, mut act: impl FnMut(usize)) {
    let all: Vec<String> = (0..count)
        .map(|at| {
            let start = std::time::Instant::now();
            act(at);
            start.elapsed().as_micros().to_string()
        })
        .collect();
    println!("frames: {what} | {}", all.join(" "));
}

fn open_as(name: &str, format: &str, content: &Value, cx: &mut TestAppContext) -> Stage {
    let mut file = file(1);
    (file["name"], file["format"]) = (json!(name), json!(format));
    // The app would take no notice of an answer that it can't read, and ask for nothing more.
    let file: File = serde_json::from_value(file).unwrap();
    let opened = json!({"file": file, "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": []});
    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    stage.answer("files.open", &opened, cx);
    let part = json!({"revision": 1, "parts": 1, "content": content});
    stage.answer("files/view", &part, cx);
    stage
}

/// Goes down and to the right through a table, and back.
fn scrolls(what: &str, stage: &mut Stage, cx: &mut TestAppContext) {
    const FRAMES: usize = 600;
    stage.wait("the cells", cx, |this, cx| !cells(this, cx).is_empty());
    let mut view = VisualTestContext::from_window(stage.window.into(), cx);
    // GPUI's own `debug_bounds` knows no places in a release build, and with its debug assertions
    // it would take longer than in the app.
    let position = aulora_drive_gpui::fixtures::room().unwrap().center();
    let mut step = |back: bool| {
        let way = if back { 1. } else { -1. };
        view.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(35. * way), px(900. * way))),
            ..ScrollEvent::default()
        });
    };
    // Or all of it would be the same picture.
    let first = cells(stage, cx);
    step(false);
    let next = cells(stage, cx);
    assert!(!next.is_empty() && first != next, "nothing moves");
    times(what, FRAMES, |at| step(at > FRAMES / 2));
}

/// Where the pointer takes hold of a shape, which is chosen then, from the middle of the slide.
fn on_a_shape(stage: &Stage, cx: &mut TestAppContext) -> Point<Pixels> {
    // The place and the size of every shape.
    let said = |cx: &mut TestAppContext| -> Vec<(String, String)> {
        let page = stage.page(cx);
        let all = page.lines();
        let all = all.filter_map(|line| line.split_once(" from the top, "));
        all.map(|(place, size)| (place.into(), size.into()))
            .collect()
    };
    let mut view = VisualTestContext::from_window(stage.window.into(), cx);
    let middle = aulora_drive_gpui::fixtures::room().unwrap().center();
    let (left, plain) = (MouseButton::Left, Modifiers::default());
    let beside = [0., 50., 100., 150., 200., -50., -100.];
    let places = (0..18).flat_map(|up| beside.map(|across| (across, up as f32 * -11.)));
    for (across, up) in places {
        let from = middle + point(px(across), px(up));
        // The slide can get another size once a shape is chosen.
        view.simulate_click(from, plain);
        view.simulate_mouse_down(from, left, plain);
        let before = said(cx);
        view.simulate_mouse_move(from + point(px(20.), px(10.)), left, plain);
        let after = said(cx);
        stage.press("escape", cx);
        view.simulate_mouse_up(from, left, plain);
        // At a corner it would grow.
        let pairs = before.iter().zip(&after);
        let mut moved = pairs.filter(|(was, now)| was.0 != now.0).peekable();
        if moved.peek().is_some() && moved.all(|(was, now)| was.1 == now.1) {
            return from;
        }
    }
    panic!("the pointer took hold of no shape");
}

#[gpui::test]
fn a_slide_shows_its_pictures_and_says_which_it_cannot(cx: &mut TestAppContext) {
    let boat = placed(2_000_000, 2_000_000, 3_000_000, 1_500_000);
    let mut deck = boats(1, &boat, &Value::Null);
    let slide = &mut deck["content"]["holds"]["slides"][0];
    let image = |name: &str, sum: u32| json!({"part": name, "sum": sum});
    slide["background"] = json!({"image": image("ppt/media/sky.png", 1)});
    slide["shapes"][1]["kind"] = json!("picture");
    slide["shapes"][1]["image"] = image("ppt/media/boat.png", 2);
    let mut stage = open_as("boats.pptx", "pptx", &deck["content"], cx);
    let boxed = "can’t be shown here. Open the presentation in another app";
    says(&mut stage, "Slide 1 with 2 shapes", cx);
    let url = json!({"url": "/v2/files/content/t/image"});
    stage.answer("files/images", &url, cx);
    stage.wait("both pictures", cx, |this, _| this.fetches.len() == 2);
    // One that is on its way isn't called missing.
    assert!(!stage.page(cx).contains(boxed));
    let comes = |stage: &mut Stage, bytes: Vec<u8>, cx: &mut TestAppContext| {
        let ticket = stage.fetches.remove(0);
        let fetched = Event::Fetched {
            ticket,
            status: 206,
            bytes: Some(Bytes(bytes)),
        };
        stage.happens(fetched, cx);
    };
    comes(&mut stage, plain_picture(), cx);
    comes(&mut stage, plain_picture(), cx);
    assert!(!stage.page(cx).contains(boxed));

    // The next version has the same sky. Only the boat is another one, and it is damaged.
    press_on(&stage, "Picture: Boat", cx);
    stage.press("right", cx);
    let moved = placed(2_090_000, 2_000_000, 3_000_000, 1_500_000);
    let mut next = boats(2, &moved, &Value::Null);
    let holds = deck["content"]["holds"]["slides"][0].clone();
    next["content"]["holds"]["slides"][0] = holds;
    let own = &mut next["content"]["holds"]["slides"][0]["shapes"][1];
    own["geometry"] = moved;
    own["image"] = image("ppt/media/boat.png", 3);
    takes(&mut stage, &next, cx);
    stage.answer("files/images", &url, cx);
    stage.wait("the other boat", cx, |this, _| !this.fetches.is_empty());
    assert_eq!(stage.fetches.len(), 1);
    comes(&mut stage, b"no picture".to_vec(), cx);
    says(&mut stage, boxed, cx);
}

/// How large the table is that the plan names.
const ROWS: usize = 10_000;
const COLUMNS: usize = 100;

// Each of these runs in a process of its own, since features are registered once in it.

/// A workbook that is full to the last cell is more than the server shows of one, so two of five
/// cells are filled.
#[test]
#[ignore = "a measurement"]
fn how_long_a_frame_takes_in_a_workbook() {
    let name = aulora_client_edit::look::name_of;
    let cell = |at: usize| {
        let (row, column) = (at / COLUMNS, at % COLUMNS);
        let holds = match (row, column) {
            (0, _) => json!({"type": "text", "value": format!("Tide {column}")}),
            (_, 0) => json!({"type": "text", "value": format!("Station {row}")}),
            (1..=100, 1) => json!({"type": "formula", "value": format!("A{row}*2")}),
            _ => json!({"type": "number", "value": at as f64 / 4.}),
        };
        json!({"at": name(row, column), "holds": holds, "result": null, "format": at % 2})
    };
    let filled = (0..ROWS * COLUMNS).filter(|at| at % 5 < 2 || at / COLUMNS == 0);
    let widths: Vec<Value> = (1..=COLUMNS)
        .step_by(3)
        .map(|at| json!({"first": at, "last": at, "width": 8 + at % 20, "hidden": false}))
        .collect();
    let mut book = costs(&[]);
    let holds = &mut book["holds"];
    holds["sheets"][0]["frozen"] = json!([1, 1]);
    holds["sheets"][0]["merged"] = json!(["D5:F8", "H20:J21"]);
    holds["sheets"][0]["columns"] = json!(widths);
    holds["formats"] = json!([{"bold": true}, {}]);
    holds["cells"][0]["cells"] = filled.map(cell).collect();
    let mut cx = with_letters();
    let mut stage = open_as("tides.xlsx", "xlsx", &book, &mut cx);
    drop(book);
    scrolls(
        "Workbook, 10,000 × 100 cells, frozen lines",
        &mut stage,
        &mut cx,
    );
}

#[test]
#[ignore = "a measurement"]
fn how_long_a_frame_takes_in_a_csv_file() {
    let row = |row: usize| (0..COLUMNS).map(|own| format!("{}", row * own)).collect();
    let rows: Vec<Vec<String>> = (0..ROWS).map(row).collect();
    let grid = json!({"kind": "grid", "holds": {"rows": rows}});
    let mut cx = with_letters();
    // To the server that is a text, and the name says which.
    let mut stage = open_as("tides.csv", "text", &grid, &mut cx);
    scrolls("CSV, 10,000 × 100 cells", &mut stage, &mut cx);
}

/// 20 slides with 100 shapes each.
#[test]
#[ignore = "a measurement"]
fn how_long_a_frame_takes_in_a_presentation() {
    let shape = |slide: usize, at: usize| {
        let place = placed(
            (at % 10) as i64 * 900_000,
            (at / 10) as i64 * 680_000,
            800_000,
            600_000,
        );
        let kind = ["shape", "shape", "picture"][at % 3];
        let text = at.is_multiple_of(3).then_some(at / 3);
        let words = json!([{"text": format!("Slide {slide}, tide {at}"), "locked": [], "runs": [],
            "align": null, "level": 0, "list": null}]);
        json!({"id": at + 2, "name": format!("Tide {at}"), "kind": kind, "placeholder": null,
            "geometry": place, "inherited": false, "grouped": false,
            "fill": {"paint": "solid", "color": "cfe2f3"},
            "line": {"paint": null, "width": null}, "text": text,
            "paragraphs": if text.is_some() { words } else { json!([]) }})
    };
    let slide = |slide: usize| {
        let shapes: Vec<Value> = (0..100).map(|at| shape(slide, at)).collect();
        json!({"hidden": false, "layout": 0, "notes": false, "shapes": shapes})
    };
    let slides: Vec<Value> = (1..=20).map(slide).collect();
    let deck = json!({"kind": "deck", "holds": {"width": SLIDE.0, "height": SLIDE.1,
        "layouts": [{"name": "Title"}], "slides": slides}});
    let mut cx = with_letters();
    let mut stage = open_as("tides.pptx", "pptx", &deck, &mut cx);
    says(&mut stage, "Slide 1 with 100 shapes", &mut cx);
    let mut view = VisualTestContext::from_window(stage.window.into(), &cx);
    let middle = on_a_shape(&stage, &mut cx);
    let (left, plain) = (MouseButton::Left, Modifiers::default());
    view.simulate_mouse_down(middle, left, plain);
    let what = "Presentation, a shape is moved among 100";
    times(what, 300, |at| {
        let to = middle + point(px((at % 60) as f32 + 1.), px((at % 40) as f32));
        view.simulate_mouse_move(to, left, plain);
    });
    view.simulate_event(gpui::KeyDownEvent {
        keystroke: gpui::Keystroke::parse("escape").unwrap(),
        is_held: false,
        prefer_character_input: false,
    });
    view.simulate_mouse_up(middle, left, plain);
    // The list of slides is right in front of the canvas, which has the keyboard.
    stage.press("shift-tab", &mut cx);
    let here = stage.focused(&mut cx);
    assert!(here.starts_with("Slide 1: "), "{here}");
    // Both the key and letting go of it, which is more than one frame.
    let what = "Presentation, another of 20 slides";
    let mut taken = vec![];
    for _ in 1..20 {
        stage.press("down", &mut cx);
        let start = std::time::Instant::now();
        stage.press("enter", &mut cx);
        taken.push(start.elapsed().as_micros().to_string());
    }
    println!("frames: {what} | {}", taken.join(" "));
    assert!(stage.page(&mut cx).contains("Slide 20 with 100 shapes"));
}

/// One part of a film. The app asks for the next one only once this one is written.
fn part_comes(stage: &mut Stage, bytes: &[u8], cx: &mut TestAppContext) {
    stage.wait("the question for a part", cx, |this, _| {
        !this.fetches.is_empty()
    });
    let fetched = Event::Fetched {
        ticket: stage.fetches.remove(0),
        status: 206,
        bytes: Some(Bytes(bytes.to_vec())),
    };
    stage.happens(fetched, cx);
}

/// It comes in three parts and describes itself at its end. The one between is loaded while it
/// plays.
#[gpui::test]
fn a_film_plays_while_it_loads_until_its_file_is_out_of_reach(cx: &mut TestAppContext) {
    use aulora_player::{Order, fixtures};
    // From here on no player of this computer is asked.
    assert!(fixtures::played().is_empty());
    let part = usize::try_from(PART).unwrap();
    let film = fixtures::samples::long_film(2 * part);
    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    let mut file = file(1);
    (file["name"], file["format"]) = (json!("lake.mp4"), json!("film"));
    file["size"] = json!(film.len());
    let opened = json!({"file": file, "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": []});
    stage.answer("files.open", &opened, cx);
    says(&mut stage, "Play lake.mp4", cx);
    // Nobody has asked for it yet.
    assert!(stage.question("files.content").is_none() && stage.fetches.is_empty());
    press_on(&stage, "Play lake.mp4", cx);
    assert_eq!(stage.focused(cx), "Stop loading lake.mp4");
    stage.answer("files.content", &json!("/v2/files/content/a"), cx);
    part_comes(&mut stage, &film[..part], cx);
    assert!(fixtures::played().is_empty());
    // Another part has another length, so it would be refused.
    part_comes(&mut stage, &film[2 * part..], cx);
    stage.wait("the player", cx, |_, _| !fixtures::played().is_empty());
    let player = fixtures::played().remove(0);
    assert_eq!(player.orders().last(), Some(&Order::Play));
    assert!(stage.page(cx).contains("Loading, "));
    assert_eq!(stage.focused(cx), "Pause lake.mp4");
    part_comes(&mut stage, &film[part..2 * part], cx);
    stage.wait("the rest of it", cx, |this, cx| {
        !this.page(cx).contains("Loading, ")
    });
    // It goes on as if nothing had happened.
    assert_eq!((fixtures::played().len(), player.is_open()), (1, true));
    assert!(player.orders().is_empty());
    // The whole copy has a name that says what is in it, in the same folder.
    let folder = player.path().parent().unwrap().to_owned();
    assert!(fs::read(folder.join("Aulora.mp4")).unwrap() == film);

    stage.wait("the file's stream", cx, |this, _| {
        let own = |frame: &Value| frame["stream"] == "file:lake";
        this.frames.iter().any(own)
    });
    let error = Failure {
        code: Code::Denied,
        message: "No.".into(),
        retry_after_ms: None,
    };
    let stream = "file:lake".into();
    stage.hear(Server::Closed { stream, error }, cx);
    stage.wait("the end of it", cx, |this, cx| {
        this.page(cx);
        !player.is_open()
    });
    assert!(!folder.exists(), "nothing of it stays on this computer");
}

/// Somebody closes the player, or stops the loading. The next Play begins anew.
#[gpui::test]
fn a_film_of_drive_is_stopped_with_the_keyboard_alone(cx: &mut TestAppContext) {
    use aulora_player::fixtures;
    assert!(fixtures::played().is_empty());
    let film = fixtures::samples::film(b"avc1", 1, false);
    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    let mut file = file(1);
    (file["name"], file["format"]) = (json!("lake.mp4"), json!("film"));
    file["size"] = json!(film.len());
    let opened = json!({"file": file, "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": []});
    stage.answer("files.open", &opened, cx);
    says(&mut stage, "Play lake.mp4", cx);
    press_on(&stage, "Play lake.mp4", cx);
    press_on(&stage, "Stop loading lake.mp4", cx);
    // The keyboard stays where the button was.
    assert_eq!(stage.focused(cx), "Play lake.mp4");
    assert!(fixtures::played().is_empty());

    stage.press("enter", cx);
    stage.answer("files.content", &json!("/v2/files/content/a"), cx);
    part_comes(&mut stage, &film, cx);
    stage.wait("the player", cx, |_, _| !fixtures::played().is_empty());
    let player = fixtures::played().remove(0);
    let copy = player.path();
    press_on(&stage, "Close the player lake.mp4", cx);
    assert_eq!(stage.focused(cx), "Play lake.mp4");
    cx.run_until_parked();
    assert!(!player.is_open() && !copy.exists());
}
