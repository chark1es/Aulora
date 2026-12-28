//! The files of an account in a whole window, with nothing but the keyboard. The test plays the
//! server, as in the tests of the chat.
use crate::{chat::tests::Stage, desktop::tests::type_in};
use aulora_account::fixtures::id;
use aulora_api::{
    Server,
    documents::{Content, Text, TextKind},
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

/// A picture whose camera wrote something into it.
fn photo() -> Vec<u8> {
    let mut plain = vec![];
    let picture = image::RgbaImage::from_pixel(3, 2, image::Rgba([9, 8, 7, 255]));
    let to = &mut std::io::Cursor::new(&mut plain);
    picture.write_to(to, image::ImageFormat::Png).unwrap();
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
