//! The pages about people, in a window and with the keyboard.
use crate::{
    chat::tests::{Stage, id, message},
    desktop::tests::type_in,
};
use aulora_account::{Bytes, Event, fixtures};
use aulora_api::{
    Server,
    access::{Permission, Permissions},
};
use aulora_ui_gpui::profile::Drawing;
use gpui::TestAppContext;
use serde_json::{Value, json};
use std::time::Duration;

fn page(people: &[Value]) -> Value {
    json!({"items": people, "next": null})
}

/// Whoever is shown is asked about a moment later, together with others. That moment passes on
/// the clock of the computer, and the timer for it on that of the test.
pub(crate) fn answer_later(
    stage: &mut Stage,
    query: &str,
    answer: &Value,
    cx: &mut TestAppContext,
) {
    stage.wait(query, cx, |this, cx| {
        cx.executor().advance_clock(Duration::from_millis(50));
        this.is_asked(query, answer)
    });
    stage.answer(query, answer, cx);
}

fn opens(stage: &Stage, stream: &str) -> bool {
    let mut frames = stage.frames.iter();
    frames.any(|frame| frame["type"] == "subscribe" && frame["stream"] == stream)
}

/// The server has started this conversation, and the list has it.
fn started(stage: &mut Stage, channel: &str, people: &[&str], cx: &mut TestAppContext) -> Value {
    stage.wait("the conversation", cx, |this, _| {
        !this.left("access.open_direct").is_empty()
    });
    let asked = stage.left("access.open_direct")[0].clone();
    let op = id(asked["op"].as_str().unwrap());
    let output = json!(channel);
    stage.hear(Server::Done { op, output }, cx);
    let event = Server::Event {
        stream: "user:mira".into(),
        seq: 2,
        kind: "direct".into(),
        data: Some(fixtures::direct(channel, people)),
    };
    stage.hear(event, cx);
    let stream = format!("chat:{channel}");
    stage.wait("its messages", cx, |this, cx| {
        // The tab goes there when it is drawn.
        this.page(cx);
        opens(this, &stream)
    });
    asked["args"].clone()
}

#[gpui::test]
fn a_group_begins_with_whoever_is_chosen(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    stage.tab_to("New conversation", cx);
    stage.press("enter", cx);
    let (theo, ana) = (
        fixtures::person("theo", "Theo Park", None),
        fixtures::person("ana", "Ana Holm", None),
    );
    let mut helper = fixtures::person("bot_b1", "Helper", None);
    helper["member"]["bot"] = true.into();
    let me = fixtures::person("mira", "Mira Lind", None);
    // The page finds its account once it has been drawn.
    stage.page(cx);
    stage.answer("people.directory", &page(&[theo, ana, helper, me]), cx);
    assert_eq!(stage.focused(cx), "Find people by name");
    let shown = stage.page(cx);
    assert!(shown.contains("Theo Park, Online"), "{shown}");
    // Neither a bot nor oneself.
    assert!(!shown.contains("Helper") && !shown.contains("Mira Lind"));

    // Enter takes whoever has that name, also before the server has looked for it.
    type_in(stage.window, "holm", cx);
    stage.press("enter", cx);
    assert!(stage.page(cx).contains("With Ana Holm"));
    assert_eq!(stage.focused(cx), "Find people by name");
    stage.tab_to("Theo Park, Online", cx);
    stage.press("enter", cx);
    assert!(stage.page(cx).contains("With Ana Holm, Theo Park"));
    stage.tab_to("Start a group of 3", cx);
    stage.press("enter", cx);
    let args = started(&mut stage, "d9", &["mira", "ana", "theo"], cx);
    assert_eq!(args, json!({"users": ["ana", "theo"], "group": true}));
    assert!(!stage.page(cx).contains("Start a group of 3"));
}

#[gpui::test]
fn everybody_is_listed_and_has_a_page_with_a_note(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![message(1, "theo", "Hello")], 1, cx);
    stage.go("people", cx);
    stage.page(cx);
    assert_eq!(stage.focused(cx), "Find people by name");
    let online = json!({"type": "online"});
    let sections = json!([{"section": online, "count": 2}]);
    stage.answer("people.sections", &sections, cx);
    let (ana, theo) = (
        fixtures::person("ana", "Ana Holm", None),
        fixtures::person("theo", "Theo Park", None),
    );
    stage.answer("people.directory", &page(&[ana, theo.clone()]), cx);
    let shown = stage.page(cx);
    assert!(shown.contains("Online (2)"), "{shown}");
    assert!(shown.contains("Ana Holm, Online") && shown.contains("Theo Park, Online"));
    // Tab leads to the first of them, and Down to the next.
    stage.tab_to("Ana Holm, Online", cx);
    stage.press("down", cx);
    assert_eq!(stage.focused(cx), "Theo Park, Online");
    stage.press("enter", cx);
    stage.page(cx);
    let profile = json!({"person": theo, "bio": "Tiles and roofs", "lastOnlineAt": null});
    stage.answer("people.profile", &profile, cx);
    stage.answer("people.note", &Value::Null, cx);
    assert!(stage.reads("Tiles and roofs", cx));
    assert!(stage.reads("Only you can read this note.", cx));

    stage.tab_to("Private note", cx);
    type_in(stage.window, "Knows the boat house", cx);
    assert!(stage.page(cx).contains("Not saved yet."));
    stage.tab_to("Save note", cx);
    stage.press("enter", cx);
    stage.wait("the note", cx, |this, _| {
        !this.left("people.write_note").is_empty()
    });
    let left = stage.left("people.write_note")[0].clone();
    let note = json!({"about": "theo", "body": "Knows the boat house", "seen": null});
    assert_eq!(left["args"], note);
    let op = id(left["op"].as_str().unwrap());
    let output = json!(1_800_000_000_000_i64);
    stage.hear(Server::Done { op, output }, cx);
    assert!(!stage.page(cx).contains("Not saved yet."));

    // From here one can write to them.
    stage.press("shift-tab shift-tab", cx);
    for _ in 0..10 {
        if stage.focused(cx) == "Message Theo Park" {
            break;
        }
        stage.press("shift-tab", cx);
    }
    stage.press("enter", cx);
    let args = started(&mut stage, "d1", &["mira", "theo"], cx);
    assert_eq!(args["users"], json!(["theo"]));
}

#[gpui::test]
fn a_channel_can_be_found_and_joined(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let mut maps = fixtures::channel("maps", "text", 1);
    maps["joined"] = false.into();
    maps["topic"] = "Trails and huts".into();
    let general = fixtures::channel("general", "text", 0);
    let workspace = fixtures::workspace(&[], &[general, maps]);
    stage.snapshot("workspace", 2, workspace, cx);
    stage.go("people/channels/all", cx);
    stage.page(cx);
    let shown = stage.page(cx);
    assert!(shown.contains("Join maps"), "{shown}");
    assert!(!shown.contains("Join general"), "it is joined already");
    assert_eq!(stage.focused(cx), "Find channels");
    // It is found by what it is about, too.
    type_in(stage.window, "huts", cx);
    assert!(stage.page(cx).contains("Join maps"));
    type_in(stage.window, " and lakes", cx);
    assert!(stage.page(cx).contains("No channel that you could join"));
    for _ in 0..10 {
        stage.press("backspace", cx);
    }
    stage.tab_to("Join maps", cx);
    stage.press("enter", cx);
    stage.wait("the channel", cx, |this, _| {
        !this.left("access.join_channel").is_empty()
    });
    let args = &stage.left("access.join_channel")[0]["args"];
    assert_eq!(*args, json!({"channel": "maps"}));
}

#[gpui::test]
fn whoever_wrote_a_message_has_a_page(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![message(1, "theo", "Ready?")], 1, cx);
    stage.name_everyone(cx);
    stage.page(cx);
    let theo = json!([fixtures::person("theo", "Theo Park", None)]);
    answer_later(&mut stage, "people.by_id", &theo, cx);
    stage.press("shift-tab", cx);
    stage.tab_to("Open the profile of the author", cx);
    stage.press("enter", cx);
    stage.page(cx);
    stage.wait("the profile", cx, |this, _| {
        let mut asked = this.asked.iter();
        asked.any(|(_, to)| to.ends_with("/people.profile"))
    });
}

#[gpui::test]
fn the_frame_has_the_logo_and_the_picture_of_the_account(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let server = stage.server(cx);
    let pictures = |stage: &Stage, cx: &mut TestAppContext| {
        let shown = stage
            .window
            .update(cx, |shell, _, cx| shell.pictures_of(&server, cx));
        shown.unwrap()
    };
    // Those that every app makes by itself are there at once.
    let first = pictures(&stage, cx);
    let (logo, face) = (first.logo.unwrap(), first.face.unwrap());
    assert!(matches!(logo, Drawing::Made(_)) && matches!(face, Drawing::Made(_)));
    assert_ne!(logo, face);

    let general = fixtures::channel("general", "text", 0);
    let mut workspace = fixtures::workspace(&[], &[general]);
    workspace["workspace"]["logo"] = "l1".into();
    stage.snapshot("workspace", 2, workspace, cx);
    let about = json!([{"id": "l1", "uploader": "theo", "size": 90, "name": "logo",
        "mime": "image/png", "dimensions": null, "blurhash": null, "createdAt": 0,
        "url": "/v2/l1", "thumbnailUrl": null}]);
    stage.answer("attachments.get", &about, cx);
    stage.wait("the logo", cx, |this, _| !this.fetches.is_empty());
    let mut bytes = vec![];
    let picture = image::RgbaImage::from_pixel(4, 4, image::Rgba([9, 8, 7, 255]));
    let to = &mut std::io::Cursor::new(&mut bytes);
    picture.write_to(to, image::ImageFormat::Png).unwrap();
    let fetched = Event::Fetched {
        ticket: stage.fetches.remove(0),
        status: 206,
        bytes: Some(Bytes(bytes)),
    };
    stage.happens(fetched, cx);
    stage.wait("the picture", cx, |this, cx| {
        matches!(pictures(this, cx).logo, Some(Drawing::Loaded(_)))
    });
    assert_eq!(pictures(&stage, cx).face, Some(face));
}

#[gpui::test]
fn a_conversation_of_two_says_whether_the_other_one_is_there(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let event = Server::Event {
        stream: "user:mira".into(),
        seq: 2,
        kind: "direct".into(),
        data: Some(fixtures::direct("d1", &["mira", "theo"])),
    };
    stage.hear(event, cx);
    stage.name_everyone(cx);
    stage.go("chat/channel/d1", cx);
    stage.page(cx);
    let mut theo = fixtures::person("theo", "Theo Park", None);
    theo["presence"]["text"] = json!({"text": "On the roof", "until": null});
    answer_later(&mut stage, "people.by_id", &json!([theo]), cx);
    assert!(stage.reads("Online · On the roof", cx));
}

#[gpui::test]
fn jump_finds_someone_without_a_conversation(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    let mac = cfg!(target_os = "macos");
    stage.press(if mac { "cmd-k" } else { "ctrl-k" }, cx);
    type_in(stage.window, "holm", cx);
    assert!(!stage.page(cx).contains("Ana Holm"));
    let ana = fixtures::person("ana", "Ana Holm", None);
    answer_later(&mut stage, "people.directory", &page(&[ana]), cx);
    let shown = stage.page(cx);
    assert!(shown.contains("Profile of Ana Holm"), "{shown}");
    stage.press("enter", cx);
    // Her page asks for everything about her.
    stage.wait("her profile", cx, |this, cx| {
        this.page(cx);
        let mut asked = this.asked.iter();
        asked.any(|(_, to)| to.ends_with("/people.profile"))
    });
}

#[gpui::test]
fn whoever_can_read_a_private_channel_is_listed_beside_it(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let mut general = fixtures::channel("general", "text", 0);
    let rights = [Permission::ViewChannel, Permission::ReadHistory];
    general["permissions"] = json!(Permissions::of(&rights));
    general["private"] = true.into();
    stage.snapshot("workspace", 2, fixtures::workspace(&[], &[general]), cx);
    stage.has(vec![], 0, cx);
    stage.tab_to("Members of this conversation", cx);
    stage.press("enter", cx);
    stage.page(cx);
    stage.answer("access.readers", &json!(["mira", "theo", "ana"]), cx);
    let mut ana = fixtures::person("ana", "Ana Holm", None);
    ana["presence"]["status"] = "offline".into();
    let all = json!([fixtures::person("theo", "Theo Park", None), ana]);
    answer_later(&mut stage, "people.by_id", &all, cx);
    let shown = stage.page(cx);
    assert!(
        shown.contains("Online (1)") && shown.contains("Offline (1)"),
        "{shown}"
    );
    assert!(shown.contains("Ana Holm, Offline"));
    assert_eq!(stage.focused(cx), "Find people by name");
    type_in(stage.window, "park", cx);
    let shown = stage.page(cx);
    assert!(shown.contains("Theo Park, Online") && !shown.contains("Ana Holm"));
    // Mira may only read here. So Escape leads to where the message field would be.
    stage.press("escape", cx);
    assert_eq!(stage.focused(cx), "You can't write here.");
    stage.press("shift-tab", cx);
    assert!(!stage.focused(cx).is_empty());
}
