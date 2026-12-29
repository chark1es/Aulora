//! The list of conversations, in a window and with the keyboard.
use crate::{
    chat::tests::{Stage, id, message},
    desktop::tests::type_in,
};
use aulora_account::fixtures;
use aulora_api::{
    Code, Failure, Server,
    access::{Permission, Permissions},
};
use aulora_calls::fixtures::call;
use aulora_storage::Store;
use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};
use serde_json::{Value, json};
use std::{sync::mpsc, time::Duration};

/// The operation has worked.
fn done(stage: &mut Stage, name: &str, cx: &mut TestAppContext) -> Value {
    stage.wait(name, cx, |this, _| !this.left(name).is_empty());
    let left = stage.left(name)[0].clone();
    let op = id(left["op"].as_str().unwrap());
    let output = Value::Null;
    stage.hear(Server::Done { op, output }, cx);
    left["args"].clone()
}

/// The server says what Mira has chosen for her notices.
fn choices(stage: &mut Stage, cx: &mut TestAppContext) {
    let choices = json!({"workspace": {}, "dnd": "broadcasts", "noReviews": false,
        "noConnections": false, "channels": [], "next": null});
    stage.answer("notifications.preferences", &choices, cx);
    let status = json!({"choice": "automatic",
        "presence": {"user": "mira", "status": "online", "text": null, "version": 1}});
    stage.answer("people.status", &status, cx);
}

/// Goes on with Tab to the row of the channel. The tab of the window has its name too.
fn to_row(stage: &Stage, name: &str, cx: &mut TestAppContext) {
    for _ in 0..80 {
        let page: Value = serde_json::from_str(&stage.page(cx)).unwrap();
        let focus = page["gpui_focus"].as_str().unwrap_or_default();
        let here = &page["nodes"][focus]["aria"];
        if here["label"] == name && here["role"] == "Button" {
            return;
        }
        stage.press("tab", cx);
    }
    panic!("Tab never came to the row {name}");
}

#[gpui::test]
fn a_row_has_a_menu_for_the_keyboard(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![message(1, "theo", "Hello")], 1, cx);
    choices(&mut stage, cx);
    to_row(&stage, "general", cx);
    stage.press("shift-f10", cx);
    assert_eq!(stage.focused(cx), "Open in new tab");
    let page = stage.page(cx);
    // She may not change it.
    assert!(page.contains("Hide from list") && !page.contains("Edit channel…"));
    // A letter goes to what begins with it, and then the keyboard is back at the row.
    stage.press("c", cx);
    assert_eq!(stage.focused(cx), "Copy link");
    stage.press("enter", cx);
    assert_eq!(stage.focused(cx), "general");
    assert!(!stage.page(cx).contains("Copy link"));
    let copied = cx.read_from_clipboard().and_then(|it| it.text()).unwrap();
    assert!(copied.ends_with("/chat/channel/general"), "{copied}");

    // Escape does nothing.
    stage.press("menu up escape", cx);
    assert_eq!(stage.focused(cx), "general");
    stage.press("menu", cx);
    stage.press("m", cx);
    assert_eq!(stage.focused(cx), "Mute");
    stage.press("enter", cx);
    // The row says so at once, also before the server has it.
    assert_eq!(stage.focused(cx), "general, muted");
    stage.press("menu h enter", cx);
    let args = done(&mut stage, "access.hide_channel", cx);
    assert_eq!(args, json!({"channel": "general", "hidden": true}));
}

/// What `work` finds in Mira's store, which does everything in its order.
fn in_store<R: Send + 'static>(
    stage: &Stage,
    work: impl FnOnce(&mut Store) -> R + Send + 'static,
    cx: &mut TestAppContext,
) -> R {
    let (tell, found) = mpsc::channel();
    let work = move |store: &mut Store| tell.send(work(store)).unwrap();
    cx.update(|cx| {
        let number = stage.people.read(cx).accounts().all()[0].number;
        let access = aulora_feature::numbered(number, cx).unwrap();
        access.store(work, cx).detach();
    });
    found.recv_timeout(Duration::from_secs(20)).unwrap()
}

fn closed_groups(store: &Store) -> String {
    store.draft("user:mira", "chat.closed").unwrap().text
}

/// The server puts Mira out of the workspace.
fn is_out(stage: &Stage, cx: &mut TestAppContext) {
    let outside = fixtures::user(false, &[], false);
    stage.snapshot("user:mira", 2, outside, cx);
}

#[gpui::test]
fn whoever_is_out_of_the_workspace_leaves_none_of_its_groups_here(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    stage.tab_to("Channels", cx);
    stage.press("enter", cx);
    let kept = in_store(&stage, |store| closed_groups(store), cx);
    assert!(kept.contains("channels"), "{kept}");
    is_out(&stage, cx);
    assert_eq!(in_store(&stage, |store| closed_groups(store), cx), "");
}

#[gpui::test]
fn the_same_counts_if_it_happened_while_the_app_was_closed(cx: &mut TestAppContext) {
    let stage = Stage::offline(cx);
    let write = |store: &mut Store| {
        let text = r#"["category.c1","hidden"]"#;
        store
            .save_draft("user:mira", "chat.closed", 0, text)
            .is_ok()
    };
    assert!(in_store(&stage, write, cx));
    let welcome = Server::Welcome {
        epoch: 1_800_000_000_000,
        user: id("mira"),
        session: id("s1"),
    };
    stage.hear(welcome, cx);
    // Nobody has the list of channels open.
    is_out(&stage, cx);
    assert_eq!(in_store(&stage, |store| closed_groups(store), cx), "");
}

#[gpui::test]
fn what_someone_closed_is_kept(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    stage.tab_to("Channels", cx);
    stage.press("enter", cx);
    let rows = |stage: &Stage, cx: &mut TestAppContext| -> Vec<String> {
        let page: Value = serde_json::from_str(&stage.page(cx)).unwrap();
        let nodes = page["nodes"].as_object().unwrap().values();
        let labels = nodes.filter_map(|node| node["aria"]["label"].as_str());
        labels
            .filter(|label| *label == "general")
            .map(str::to_owned)
            .collect()
    };
    let closed = rows(&stage, cx).len();
    let kept = in_store(&stage, |store| closed_groups(store), cx);
    assert_eq!(kept, r#"["channels","hidden"]"#);
    // Another press opens it again.
    stage.press("enter", cx);
    assert_eq!(rows(&stage, cx).len(), closed + 1);
}

#[gpui::test]
fn whoever_is_in_a_voice_channel_is_below_it(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let channels = [
        fixtures::channel("general", "text", 0),
        fixtures::channel("voice", "voice", 1),
    ];
    stage.snapshot("workspace", 2, fixtures::workspace(&[], &channels), cx);
    stage.wait("the calls", cx, |this, _| {
        let own = |frame: &Value| frame["type"] == "subscribe" && frame["stream"] == "calls";
        this.frames.iter().any(own)
    });
    let calls = json!({"available": true, "calls": [call(1, &[("theo", 1)])]});
    stage.snapshot("calls", 1, calls, cx);
    let theo = json!([fixtures::person("theo", "Theo Park", None)]);
    // It is asked a moment later, on the clock of the test.
    stage.wait("the question", cx, |this, cx| {
        cx.executor().advance_clock(Duration::from_millis(50));
        this.is_asked("people.by_id", &theo)
    });
    stage.answer("people.by_id", &theo, cx);
    stage.tab_to("voice, Voice, 1 person in the call", cx);
    assert!(stage.page(cx).contains("\"Theo Park\""));
}

#[gpui::test]
fn an_invite_says_what_it_is_good_for_before_someone_joins(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let outside = fixtures::user(false, &[], false);
    stage.snapshot("user:mira", 2, outside, cx);
    stage.tab_to("Invite", cx);
    type_in(
        stage.window,
        "https://chat.example.org/invite/BOAT-HOUSE",
        cx,
    );
    let good = json!({"workspace": "Ridgeline", "status": "active", "expiresAt": null,
        "restrictedTo": null});
    stage.wait("the question", cx, |this, cx| {
        cx.executor().advance_clock(Duration::from_millis(100));
        this.is_asked("access.inspect_invite", &good)
    });
    stage.answer("access.inspect_invite", &good, cx);
    assert!(stage.page(cx).contains("This invite is for Ridgeline."));
    // What it said was about another one.
    type_in(stage.window, "2", cx);
    assert!(!stage.page(cx).contains("This invite is for"));
}

/// Mira may change the order of the channels `general` and `maps`, and of a category without any.
fn ordering(cx: &mut TestAppContext) -> Stage {
    let stage = Stage::new(cx);
    let category = json!({"id": "trails", "name": "Trails", "position": 0});
    let channels = [
        fixtures::channel("maps", "text", 0),
        fixtures::channel("general", "text", 1),
    ];
    let mut workspace = fixtures::workspace(&[category], &channels);
    let rights = Permissions::of(&[Permission::ViewChannel, Permission::ManageChannels]);
    workspace["access"]["me"]["permissions"] = json!(rights);
    stage.snapshot("workspace", 2, workspace, cx);
    stage
}

/// Presses on one place, and lets go on another one.
fn pull(stage: &Stage, from: &'static str, to: &'static str, cx: &mut TestAppContext) {
    stage.page(cx);
    let mut view = VisualTestContext::from_window(stage.window.into(), cx);
    let (from, to) = (
        view.debug_bounds(from).unwrap().center(),
        view.debug_bounds(to).unwrap().center(),
    );
    let (left, plain) = (MouseButton::Left, Modifiers::default());
    view.simulate_mouse_down(from, left, plain);
    view.simulate_mouse_move(from + point(px(20.), px(0.)), left, plain);
    view.simulate_mouse_move(to, left, plain);
    view.simulate_mouse_up(to, left, plain);
    view.run_until_parked();
}

#[gpui::test]
fn a_channel_goes_where_somebody_lets_go_of_it(cx: &mut TestAppContext) {
    let mut stage = ordering(cx);
    let name = "access.move_channel";
    pull(&stage, "moves.general", "moves.maps", cx);
    stage.wait(name, cx, |this, _| this.left(name).len() == 1);
    let args = json!({"channel": "general", "category": null, "before": "maps"});
    assert_eq!(stage.left(name)[0]["args"], args);
    pull(&stage, "moves.maps", "moves.category.trails", cx);
    stage.wait(name, cx, |this, _| this.left(name).len() == 2);
    let args = json!({"channel": "maps", "category": "trails", "before": null});
    assert_eq!(stage.left(name)[1]["args"], args);
    // Letting go where it was does nothing.
    pull(&stage, "moves.general", "moves.general", cx);
    stage.page(cx);
    assert_eq!(stage.left(name).len(), 2);
}

#[gpui::test]
fn a_channel_goes_into_a_category_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let mut stage = ordering(cx);
    // Nothing is in it yet, and something can go there.
    stage.tab_to("Trails", cx);
    to_row(&stage, "general", cx);
    stage.press("menu end", cx);
    assert_eq!(stage.focused(cx), "Move down");
    stage.press("enter", cx);
    let name = "access.move_channel";
    stage.wait(name, cx, |this, _| !this.left(name).is_empty());
    let left = stage.left(name)[0].clone();
    let args = json!({"channel": "general", "category": "trails", "before": null});
    assert_eq!(left["args"], args);
    // It is there at once. From here it can only go back up.
    to_row(&stage, "general", cx);
    stage.press("menu end", cx);
    assert_eq!(stage.focused(cx), "Move up");
    stage.press("escape", cx);
    let error = Failure {
        code: Code::Denied,
        message: "Not in this category.".into(),
        retry_after_ms: None,
    };
    let op = id(left["op"].as_str().unwrap());
    stage.hear(Server::Failed { op, error }, cx);
    assert!(stage.page(cx).contains("Not in this category."));
    to_row(&stage, "general", cx);
    stage.press("menu end", cx);
    assert_eq!(stage.focused(cx), "Move down", "it is back where it was");
}
