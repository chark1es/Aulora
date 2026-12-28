//! The pages about people, in a window and with the keyboard.
use crate::{
    chat::tests::{Stage, id, message},
    desktop::tests::type_in,
};
use aulora_account::fixtures;
use aulora_api::Server;
use gpui::TestAppContext;
use serde_json::{Value, json};
use std::time::Duration;

fn page(people: &[Value]) -> Value {
    json!({"items": people, "next": null})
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
    let note = json!({"about": "theo", "body": "Knows the boat house"});
    assert_eq!(left["args"], note);
    let op = id(left["op"].as_str().unwrap());
    let output = Value::Null;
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
    // Their picture is asked for a moment later, together with that of others.
    cx.executor().advance_clock(Duration::from_millis(200));
    stage.name_everyone(cx);
    stage.press("shift-tab", cx);
    stage.tab_to("Open the profile of the author", cx);
    stage.press("enter", cx);
    stage.page(cx);
    stage.wait("the profile", cx, |this, _| {
        let mut asked = this.asked.iter();
        asked.any(|(_, to)| to.ends_with("/people.profile"))
    });
}
