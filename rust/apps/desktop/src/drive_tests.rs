//! The files of an account in a whole window, with nothing but the keyboard. The test plays the
//! server, as in the tests of the chat.
use crate::{chat::tests::Stage, desktop::tests::type_in};
use aulora_account::{Bytes, Event, fixtures::id};
use aulora_api::{
    Server,
    documents::{Block, Content, Paragraph, Text, TextKind, Word},
};
use gpui::TestAppContext;
use serde_json::{Value, json};
use std::{fs, path::PathBuf, time::Duration};

const PLACE: &[u8] = b"the boat house";

/// Goes on with Tab until something has the keyboard whose name begins like this.
fn tab_until(stage: &Stage, beginning: &str, cx: &mut TestAppContext) {
    let mut passed = vec![];
    for _ in 0..100 {
        let here = stage.focused(cx);
        if here.starts_with(beginning) {
            return;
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
    let mut plain = vec![];
    let picture = image::RgbaImage::from_pixel(3, 2, image::Rgba([9, 8, 7, 255]));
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
    press_on(&stage, "I have read this. Link the file", cx);
    stage.answer("drive/link", &json!("n1"), cx);
    says(&mut stage, "Linked. Both sides are kept the same", cx);
}

fn lines_of(lines: &[&str]) -> Content {
    let block = |(index, text): (usize, &&str)| {
        Block::Paragraph(Paragraph {
            index,
            text: (*text).into(),
            locked: vec![],
            runs: vec![],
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
    stage.press(if mac { "cmd-f" } else { "ctrl-f" }, cx);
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
    load_picture_of(stage, revision, &general, cx);
}

fn load_picture_of(stage: &mut Stage, revision: i64, place: &Value, cx: &mut TestAppContext) {
    let bytes = plain_picture();
    let mut file = file(revision);
    (file["name"], file["format"]) = (json!("lake.png"), json!("png"));
    file["size"] = json!(bytes.len());
    file["place"] = place.clone();
    let opened = json!({"file": file, "way": "edit_original", "reason": null,
        "url": "/v2/files/content/a", "links": []});
    stage.answer("files.open", &opened, cx);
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
    load_picture_of(&mut stage, 1, &json!({"kind": "private"}), cx);
    stage.tab_to("Options", cx);
    stage.press("enter", cx);
    // Who has it already is said before somebody gives it to others.
    says(&mut stage, "These can use it now: ", cx);
    stage.tab_to("Move", cx);
    stage.press("enter", cx);
    assert_eq!(stage.focused(cx), "Move to");
    stage.tab_to("general", cx);
    stage.press("enter", cx);
    says(&mut stage, "Looking at the picture first", cx);
    let told = json!({"revision": 1, "current": {}, "older": {"place": true}});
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
    says(&mut stage, "Options for Slide 2", cx);
    press_on(&stage, "Options for Slide 2", cx);
    assert!(stage.page(cx).contains("Delete this slide"));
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
    let find = if cfg!(target_os = "macos") {
        "cmd-f"
    } else {
        "ctrl-f"
    };
    stage.press(find, cx);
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
fn a_pdf_is_marked_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let opened = |revision: i64| {
        let mut file = file(revision);
        (file["name"], file["format"]) = (json!("walk.pdf"), json!("pdf"));
        json!({"file": file, "way": "edit_original", "reason": null,
            "url": "/v2/files/content/a", "links": []})
    };
    // One page that lies on its side in the file.
    let about = |revision: i64, annotations: Value| {
        json!({"revision": revision, "parts": 1, "content": {"kind": "pdf", "holds": {"pages": [{
            "crop": {"left": 0.0, "bottom": 0.0, "right": 100.0, "top": 200.0},
            "rotate": 90, "userUnit": 1.0, "annotations": annotations}]}}})
    };
    let pages = json!({"sizes": [[200.0, 100.0]], "url": "/v2/files/pages/t1"});
    let words = "The lake";
    let boxes: Vec<[f32; 4]> = (0..words.chars().count())
        .map(|at| [10. + at as f32 * 5., 20., 15. + at as f32 * 5., 30.])
        .collect();
    let text = json!({"text": words, "boxes": boxes, "complete": true, "missing": false});

    let mut stage = Stage::new(cx);
    stage.go("drive/file/lake", cx);
    stage.answer("files.open", &opened(1), cx);
    stage.answer("files/pages", &pages, cx);
    stage.answer("files/view", &about(1, json!([])), cx);
    stage.page(cx);
    stage.answer("files/page-text", &text, cx);
    says(&mut stage, "Page 1 of 1. The lake", cx);
    // Nothing is selected, so there is nothing to highlight.
    let find = if cfg!(target_os = "macos") {
        "cmd-f"
    } else {
        "ctrl-f"
    };
    stage.press(find, cx);
    assert_eq!(stage.focused(cx), "Find in this PDF");
    // The buttons say what Enter does.
    type_in(stage.window, "e", cx);
    press_on(&stage, "Next place", cx);
    says(&mut stage, "1 of 2.", cx);
    press_on(&stage, "Next place", cx);
    says(&mut stage, "2 of 2.", cx);
    press_on(&stage, "Previous place", cx);
    says(&mut stage, "1 of 2.", cx);
    stage.press(find, cx);
    stage.press("escape", cx);
    stage.press(find, cx);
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
    stage.answer("files/view", &about(2, note), cx);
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
    stage.answer("files/view", &about(3, json!([])), cx);
    says(&mut stage, "Nobody has marked anything on these pages.", cx);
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
