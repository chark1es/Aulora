//! The settings as whole screens, with real accounts. The test plays the server, and nothing
//! here ever reaches a network.
use crate::{chat::tests::Stage, desktop::tests::type_in};
use aulora_account::{Event, fixtures};
use aulora_api::{
    Code, Failure, Server,
    access::{Permission, Permissions},
};
use aulora_api_client::Reply;
use gpui::TestAppContext;
use serde_json::{Value, json};

/// Mira's workspace, with these rights in it.
fn workspace(owner: bool, rights: &[Permission]) -> Value {
    let mut workspace = fixtures::workspace(&[], &[]);
    let rights = if owner {
        Permissions::ALL
    } else {
        Permissions::of(rights)
    };
    let me = &mut workspace["access"]["me"];
    me["owner"] = owner.into();
    me["permissions"] = serde_json::to_value(rights).unwrap();
    workspace["roles"] = json!([{
        "id": "everyone", "name": "everyone", "color": null, "position": 0,
        "permissions": "0", "hoisted": false, "mentionable": false,
    }]);
    workspace
}

fn settings() -> Value {
    json!({
        "signupEnabled": true, "inviteOnly": true, "allowedEmailDomains": [],
        "voiceEnabled": true, "videoEnabled": true, "screenShareEnabled": true,
        "maxCallParticipants": 10, "auditDays": 180, "addons": [],
    })
}

fn me() -> Value {
    json!({
        "user": "mira", "email": "mira@example.org", "emailVerified": true, "name": "Mira",
        "hasPassword": true, "providers": [], "factor": false, "backupCodesLeft": 0,
    })
}

/// The server refuses the last request to this address.
fn refuse(stage: &mut Stage, path: &str, code: Code, cx: &mut TestAppContext) {
    stage.wait(path, cx, |this, _| {
        this.asked.iter().any(|(_, to)| to.ends_with(path))
    });
    let at = stage.asked.iter().rposition(|(_, to)| to.ends_with(path));
    let (ticket, _) = stage.asked.remove(at.unwrap());
    let failure = Failure {
        code,
        message: "Not like this.".into(),
        retry_after_ms: None,
    };
    let reply = Reply {
        status: 403,
        body: serde_json::to_string(&failure).unwrap(),
    };
    let replied = Event::Replied {
        ticket,
        reply: Some(reply),
        refused: None,
    };
    stage.happens(replied, cx);
}

#[gpui::test]
fn a_workspace_gets_another_name_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.snapshot("workspace", 2, workspace(true, &[]), cx);
    stage.go("administration/page/workspace", cx);
    stage.answer("access.settings", &settings(), cx);
    let page = stage.page(cx);
    // Everything that owners see is in the list, and says what it is.
    for name in ["Members", "Audit log", "Backups", "License"] {
        assert!(page.contains(name), "{name}");
    }
    // Plain sentences reach a screen reader too.
    let note = "Whoever sees one of these also needs the rights for it.";
    assert!(page.contains(note), "{page}");
    let note = "Those whose address is on the list can join without one.";
    assert!(page.contains(note), "{page}");
    stage.tab_to("Name", cx);
    type_in(stage.window, " Ltd", cx);
    let page = stage.page(cx);
    assert!(page.contains("This isn’t saved yet.") && page.contains("Workspace, not saved"));

    stage.tab_to("Save", cx);
    stage.press("enter", cx);
    let sent =
        |this: &Stage, _: &mut TestAppContext| !this.left("access.update_workspace").is_empty();
    stage.wait("the new name", cx, sent);
    let command = stage.left("access.update_workspace")[0].clone();
    assert_eq!(command["args"]["name"], "Ridgeline Ltd");
    // A description that nobody touched isn't sent.
    assert_eq!(command["args"]["description"], Value::Null);
    let op = fixtures::id(command["op"].as_str().unwrap());
    let output = Value::Null;
    stage.hear(Server::Done { op, output }, cx);
    assert!(!stage.page(cx).contains("This isn’t saved yet."));
}

#[gpui::test]
fn a_change_that_needs_a_proof_asks_for_it_and_goes_on(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.go("account/page/security", cx);
    stage.answer("identity.me", &me(), cx);
    stage.tab_to("Current password", cx);
    type_in(stage.window, "owner-owner", cx);
    stage.tab_to("New password", cx);
    type_in(stage.window, "newer-newer", cx);
    stage.press("enter", cx);
    refuse(&mut stage, "/v2/auth/password", Code::ConfirmRequired, cx);
    stage.wait("the dialog", cx, |this, cx| {
        this.page(cx).contains("Confirm that it’s you")
    });
    // The page is drawn once more with the field in it, and that has the keyboard.
    stage.page(cx);
    assert_eq!(stage.focused(cx), "Password");
    type_in(stage.window, "owner-owner", cx);
    stage.press("enter", cx);
    assert!(!stage.page(cx).contains("owner-owner"));
    stage.answer("auth/confirm", &Value::Null, cx);
    stage.answer("auth/password", &Value::Null, cx);
    let page = stage.page(cx);
    assert!(page.contains("Your password is changed."), "{page}");
    assert!(!page.contains("newer-newer"));
}

#[gpui::test]
fn whoever_loses_a_right_keeps_only_their_own_words(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let manager = [Permission::ManageWorkspace];
    stage.snapshot("workspace", 2, workspace(false, &manager), cx);
    stage.go("administration/page/workspace", cx);
    stage.answer("access.settings", &settings(), cx);
    // Only an owner decides on that, and the reason is there.
    assert!(stage.page(cx).contains("Days that the audit log is kept"));
    stage.tab_to("Name", cx);
    type_in(stage.window, " Ltd", cx);
    let access = workspace(false, &[])["access"].clone();
    let gone = Server::Event {
        stream: "workspace".into(),
        seq: 3,
        kind: "access".into(),
        data: Some(access),
    };
    stage.hear(gone, cx);
    let page = stage.page(cx);
    assert!(page.contains("Copy what you still need."), "{page}");
    assert!(page.contains("Ridgeline Ltd"), "{page}");
    assert!(page.contains("Your roles don’t allow this."), "{page}");
    assert!(!page.contains("Email domains"), "{page}");
}
