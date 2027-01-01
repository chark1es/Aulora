//! The settings as whole screens, with real accounts. The test plays the server, and nothing
//! here ever reaches a network.
use crate::{
    chat::tests::{ELSEWHERE, HOME, Stage, hold_the_disk, kept},
    desktop::tests::{close, type_in},
    people::id_of,
    people_tests::answer_later,
};
use aulora_account::{Event, Kept, Lapse, Lapsed, fixtures};
use aulora_api::{
    Code, Config, Failure, Server, SessionOver,
    access::{Permission, Permissions},
};
use aulora_api_client::{Gate, Reply};
use aulora_conversation::{Shelf, Slot};
use aulora_storage::Store;
use aulora_ui_gpui::{AccountRequest, Shell};
use gpui::{Context, TestAppContext, Window};
use serde_json::{Value, json};
use std::time::Duration;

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
pub(crate) fn refuse(stage: &mut Stage, path: &str, code: Code, cx: &mut TestAppContext) {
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
    assert!(stage.reads(note, cx), "{page}");
    let note = "Those whose address is on the list can join without one.";
    assert!(page.contains(note), "{page}");
    let note = "Shared texts with folders, tags and all earlier versions.";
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
    // Whoever leaves the page or quits doesn't lose them either.
    stage.go("administration/page/channels", cx);
    stage.wait("her words", cx, |_, cx| cx.has_pending_prompt());
    let (_, detail) = cx.pending_prompt().unwrap();
    assert!(detail.contains("Ridgeline Ltd"), "{detail}");
    cx.simulate_prompt_answer("Discard");
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    stage.go("administration/page/workspace", cx);
    let page = stage.page(cx);
    assert!(page.contains("Your roles don’t allow this."), "{page}");
    assert!(!page.contains("Email domains"), "{page}");
}

/// Mira gives the workspace another name, and may not do that any more before it is saved.
fn loses_her_right(stage: &mut Stage, cx: &mut TestAppContext) {
    let manager = [Permission::ManageWorkspace];
    stage.snapshot("workspace", 2, workspace(false, &manager), cx);
    stage.go("administration/page/workspace", cx);
    stage.answer("access.settings", &settings(), cx);
    stage.page(cx);
    stage.tab_to("Name", cx);
    type_in(stage.window, " Ltd", cx);
    let gone = Server::Event {
        stream: "workspace".into(),
        seq: 3,
        kind: "access".into(),
        data: Some(workspace(false, &[])["access"].clone()),
    };
    stage.hear(gone, cx);
}

/// A question that shows her words doesn't stay on the screen of whoever comes next.
#[gpui::test]
fn her_words_leave_the_screen_when_her_session_ends(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    // As in the app. The system's own dialogs can't be taken back.
    cx.update(aulora_ui_gpui::use_own_dialogs);
    loses_her_right(&mut stage, cx);
    let asks = |stage: &Stage, cx: &mut TestAppContext| {
        let asks = |_: &mut Shell, w: &mut Window, _: &mut Context<Shell>| w.has_active_prompt();
        stage.window.update(cx, asks).unwrap()
    };
    stage.wait("the question", cx, asks);
    ends(&stage, Some(SessionOver::PasswordChanged), cx);
    stage.wait("nothing", cx, |stage, cx| !asks(stage, cx));
}

/// They stay hers: nobody reads them while her session is over, and they go with her.
#[gpui::test]
fn words_without_a_place_belong_to_whoever_wrote_them(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    loses_her_right(&mut stage, cx);
    let is_offered = |_: &Stage, cx: &mut TestAppContext| {
        let asks = cx.pending_prompt();
        asks.is_some_and(|(_, detail)| detail.contains("Ridgeline Ltd"))
    };
    stage.wait("her words", cx, is_offered);
    cx.simulate_prompt_answer("Not now");
    cx.run_until_parked();

    // Like a new window, which asks about what was put off.
    let looks = |stage: &Stage, cx: &mut TestAppContext| {
        cx.update(|cx| stage.desktop.opened(cx));
        cx.run_until_parked();
    };
    ends(&stage, Some(SessionOver::PasswordChanged), cx);
    looks(&stage, cx);
    assert!(!cx.has_pending_prompt(), "nobody may read them now");
    // Quitting says that something is lost, and not what.
    cx.update(|cx| stage.desktop.request_quit(cx));
    stage.wait("the question", cx, |_, cx| cx.has_pending_prompt());
    let (question, detail) = cx.pending_prompt().unwrap();
    assert_eq!(question, "Quit Aulora without saving your changes?");
    assert!(!detail.contains("Ridgeline"), "{detail}");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();

    let socket = stage.socket;
    signs_in_as("mira", &mut stage, cx);
    stage.wait("her words again", cx, is_offered);
    cx.simulate_prompt_answer("Not now");
    stage.wait("the new connection", cx, |this, _| this.socket != socket);
    stage.arrives("s2", cx);
    let asks = |_: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
        cx.emit(AccountRequest::SignOut);
    };
    stage.window.update(cx, asks).unwrap();
    stage.wait("the question", cx, |_, cx| cx.has_pending_prompt());
    let (question, detail) = cx.pending_prompt().unwrap();
    assert!(question.starts_with("Sign out of "), "{question}");
    let lost = "Unfinished forms and message edits will be lost.";
    assert!(detail.starts_with(lost), "{detail}");
    cx.simulate_prompt_answer("Sign out");
    stage.wait("the way out", cx, |stage, cx| !is_signed_in(stage, cx));
    looks(&stage, cx);
    assert!(!cx.has_pending_prompt(), "they are gone with her");
}

/// Revision 1 of this bot runs, and an AI client has written the second one.
fn bot() -> Value {
    json!({
        "id": "b1", "user": "bot-user", "name": "Weather", "description": null,
        "language": "python", "enabled": true, "grants": "0", "limitedTo": null,
        "tokenHint": null, "createdBy": "mira", "createdAt": 1, "revision": 2, "deployed": 1,
        "status": "running", "statusMessage": null, "statusAt": 1,
    })
}

fn revision(number: i64) -> Value {
    json!({"revision": number, "language": "python", "by": "mira", "mcp": number == 2, "at": 1})
}

#[gpui::test]
fn whoever_deploys_a_bot_reads_first_what_is_different(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let manager = [Permission::ManageBots];
    stage.snapshot("workspace", 2, workspace(false, &manager), cx);
    stage.go("administration/bot/b1", cx);
    let source = |number: i64| {
        // Nobody would see the last letter of the new one.
        let hides = if number == 2 { "\u{202e}" } else { "" };
        let code = format!("import aulora\nprint({number}){hides}");
        json!({
            "revision": revision(number), "env": [],
            "files": [{"path": "main.py", "content": code}],
        })
    };
    stage.answer("bots.list", &json!([bot()]), cx);
    let runner = json!({"hosting": true, "online": true, "seenAt": 1});
    stage.answer("bots.runner", &runner, cx);
    stage.answer("bots.revisions", &json!([revision(2), revision(1)]), cx);
    stage.answer("bots.source", &source(2), cx);
    stage.page(cx);
    stage.tab_to("Look at it: Revision 2", cx);
    stage.press("enter", cx);
    let ours = |(_, to): &(u64, String)| to.ends_with("/bots.source");
    stage.wait("both revisions", cx, |this, _| {
        this.asked.iter().filter(|one| ours(one)).count() == 2
    });
    let page = stage.page(cx);
    assert!(!page.contains("Deploy this revision"), "{page}");
    let asked: Vec<u64> = stage
        .asked
        .iter()
        .filter(|one| ours(one))
        .map(|one| one.0)
        .collect();
    stage.asked.retain(|one| !ours(one));
    // They are asked in this order.
    for (ticket, number) in asked.into_iter().zip([1, 2]) {
        let reply = Reply {
            status: 200,
            body: source(number).to_string(),
        };
        let replied = Event::Replied {
            ticket,
            reply: Some(reply),
            refused: None,
        };
        stage.happens(replied, cx);
    }
    let page = stage.page(cx);
    for words in [
        "Compared with revision 1, which runs now.",
        "main.py, changed",
        "Removed: print(1)",
        "Added: print(2)[U+202E]",
        "There are letters in here that nobody sees",
        "This bot has no rights yet.",
    ] {
        assert!(page.contains(words), "{words}: {page}");
    }
    stage.tab_to("Deploy this revision", cx);
    stage.press("enter", cx);
    stage.wait("the command", cx, |this, _| {
        !this.left("bots.deploy").is_empty()
    });
    let command = stage.left("bots.deploy")[0];
    assert_eq!(command["args"], json!({"bot": "b1", "revision": 2}));
}

/// Mira wants to delete her account, and has said yes. The operation.
pub(crate) fn deletes(stage: &mut Stage, cx: &mut TestAppContext) -> aulora_api::Id {
    // The one channel is open, and its field has the keyboard.
    stage.has(vec![], 0, cx);
    type_in(stage.window, "Half a thought", cx);
    stage.go("account/page/security", cx);
    stage.answer("identity.me", &me(), cx);
    stage.page(cx);
    stage.tab_to("Delete account…", cx);
    stage.press("enter", cx);
    // The conversation isn't open any more, so the store is asked first.
    stage.wait("the question", cx, |_, cx| cx.has_pending_prompt());
    let (question, detail) = cx.pending_prompt().unwrap();
    assert!(
        question.starts_with("Delete your account in "),
        "{question}"
    );
    // Asked now, because nobody asks once it is gone.
    let lost = "Unsent messages will be lost.";
    assert!(detail.starts_with(lost), "{detail}");
    cx.simulate_prompt_answer("Delete account");
    let name = "identity.delete_account";
    stage.wait("the wish", cx, |this, _| !this.left(name).is_empty());
    fixtures::id(stage.left(name)[0]["op"].as_str().unwrap())
}

/// What the question before signing out says.
fn before_signing_out(stage: &mut Stage, cx: &mut TestAppContext) -> String {
    stage.go("account/page/profile", cx);
    stage.answer("identity.me", &me(), cx);
    stage.page(cx);
    stage.tab_to("Sign out", cx);
    stage.press("enter", cx);
    stage.wait("the question", cx, |_, cx| cx.has_pending_prompt());
    let (question, detail) = cx.pending_prompt().unwrap();
    assert!(question.starts_with("Sign out of "), "{question}");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(is_signed_in(stage, cx));
    detail
}

/// Either tab can be closed, because the other one still has the change. Not both.
#[gpui::test]
fn two_tabs_with_settings_hide_no_change_from_each_other(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.snapshot("workspace", 2, workspace(true, &[]), cx);
    stage.go("administration/page/workspace", cx);
    stage.answer("access.settings", &settings(), cx);
    stage.page(cx);
    stage.tab_to("Name", cx);
    type_in(stage.window, " Ltd", cx);
    let lost = "Unfinished forms and message edits will be lost.";
    let quits = |cx: &mut TestAppContext| {
        cx.update(|cx| stage.desktop.request_quit(cx));
        cx.run_until_parked();
        let (question, detail) = cx.pending_prompt().unwrap();
        assert_eq!(question, "Quit Aulora without saving your changes?");
        assert_eq!(detail, lost);
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
    };
    quits(cx);
    stage.go("account/page/profile", cx);
    cx.run_until_parked();
    let tabs = |cx: &mut TestAppContext| {
        let shell = stage.window.root(cx).unwrap();
        cx.update(|cx| {
            let shell = shell.read(cx);
            assert!(!shell.unsaved(cx), "one of them can go");
            shell.shared_work(None, cx).len()
        })
    };
    assert_eq!(tabs(cx), 2);
    quits(cx);
    let detail = before_signing_out(&mut stage, cx);
    assert!(detail.starts_with(lost), "{detail}");
}

#[gpui::test]
fn signing_out_names_a_message_that_is_half_written(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    type_in(stage.window, "Half a thought", cx);
    let detail = before_signing_out(&mut stage, cx);
    let lost = "Unsent messages will be lost.";
    assert!(detail.starts_with(lost), "{detail}");
}

#[gpui::test]
fn signing_out_warns_of_nothing_that_is_not_there(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    let detail = before_signing_out(&mut stage, cx);
    assert!(detail.starts_with("What Aulora has kept of "), "{detail}");
}

const NOTES: &str = "What isn’t saved yet in notes will be lost.";

/// Mira begins a note about Theo, and leaves his page without saving it.
fn note_about_theo(stage: &mut Stage, cx: &mut TestAppContext) {
    stage.go("people/person/theo", cx);
    stage.page(cx);
    let theo = fixtures::person("theo", "Theo Park", None);
    let profile = json!({"person": theo, "bio": "", "lastOnlineAt": null});
    stage.answer("people.profile", &profile, cx);
    stage.answer("people.note", &Value::Null, cx);
    stage.tab_to("Private note", cx);
    type_in(stage.window, "Knows the boat house", cx);
    assert!(stage.page(cx).contains("Not saved yet."));
}

#[gpui::test]
fn signing_out_names_a_note_that_no_tab_shows(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    note_about_theo(&mut stage, cx);
    let detail = before_signing_out(&mut stage, cx);
    assert!(!stage.page(cx).contains("Not saved yet."));
    assert!(detail.starts_with(NOTES), "{detail}");
}

/// The disk doesn't answer, so nobody gives the store anything, and it can't know what would be lost.
fn without_a_store(cx: &mut TestAppContext) -> Stage {
    let stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    cx.update(|cx| {
        let number = stage.people.read(cx).accounts().all()[0].number;
        let access = aulora_feature::numbered(number, cx).unwrap();
        let stops = |store: &mut Store| {
            let _ = store.deny();
        };
        access.store(stops, cx).detach();
    });
    stage
}

fn quits_without_a_store(cx: &mut TestAppContext, writes: fn(&mut Stage, &mut TestAppContext)) {
    let mut stage = without_a_store(cx);
    writes(&mut stage, cx);
    cx.update(|cx| stage.desktop.request_quit(cx));
    stage.wait("the question", cx, |_, cx| cx.has_pending_prompt());
    assert!(!crate::session::has_agreed());
    let (question, _) = cx.pending_prompt().unwrap();
    assert_eq!(question, "Quit Aulora without saving your changes?");
    // Nobody is asked about the same words twice.
    cx.simulate_prompt_answer("Discard and quit");
    stage.wait("the end", cx, |_, _| crate::session::has_agreed());
}

#[gpui::test]
fn quitting_asks_about_a_message_that_no_store_was_given(cx: &mut TestAppContext) {
    quits_without_a_store(cx, |stage, cx| type_in(stage.window, "Half a thought", cx));
}

#[gpui::test]
fn quitting_asks_about_a_note_that_no_store_was_given(cx: &mut TestAppContext) {
    quits_without_a_store(cx, note_about_theo);
}

/// Her password is changed elsewhere, and no store has what she wrote. The page says that it is there
/// again once she signs in.
fn lapses_without_a_store(
    cx: &mut TestAppContext,
    writes: fn(&mut Stage, &mut TestAppContext),
    words: &str,
) {
    let mut stage = without_a_store(cx);
    writes(&mut stage, cx);
    stage.rests(cx);
    ends(&stage, Some(SessionOver::PasswordChanged), cx);
    stage.rests(cx);
    assert!(!cx.has_pending_prompt(), "nobody may read it now");
    assert!(!stage.page(cx).contains(words));
    signs_in_as("mira", &mut stage, cx);
    stage.wait("what she wrote", cx, |_, cx| cx.has_pending_prompt());
    let (_, detail) = cx.pending_prompt().unwrap();
    assert!(detail.contains(words), "{detail}");
}

#[gpui::test]
fn a_message_that_no_store_took_is_there_after_the_next_sign_in(cx: &mut TestAppContext) {
    let writes = |stage: &mut Stage, cx: &mut TestAppContext| {
        type_in(stage.window, "Half a thought", cx);
    };
    lapses_without_a_store(cx, writes, "Half a thought");
}

#[gpui::test]
fn a_note_that_no_store_took_is_there_after_the_next_sign_in(cx: &mut TestAppContext) {
    lapses_without_a_store(cx, note_about_theo, "Knows the boat house");
}

/// Mira begins a note about Theo that the disk doesn't take, and her session ends. It has this draft
/// instead. Whether her note is offered once she is there again.
fn offers_her_note_beside(slot: &'static str, text: &'static str, cx: &mut TestAppContext) -> bool {
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    stage.rests(cx);
    let goes_on = hold_the_disk(&stage, cx);
    note_about_theo(&mut stage, cx);
    cx.update(|cx| {
        let number = stage.people.read(cx).accounts().all()[0].number;
        let access = aulora_feature::numbered(number, cx).unwrap();
        // As if none of her letters had arrived there.
        let has = move |store: &mut Store| {
            for (slot, text) in [("people.notes", ""), (slot, text)] {
                store.save_long_draft("user:mira", slot, text).unwrap();
            }
        };
        access.store(has, cx).detach();
    });
    ends(&stage, Some(SessionOver::PasswordChanged), cx);
    drop(goes_on);
    stage.rests(cx);
    assert!(!cx.has_pending_prompt(), "nobody may read it now");
    signs_in_as("mira", &mut stage, cx);
    stage.rests(cx);
    let asks = cx.pending_prompt();
    asks.is_some_and(|(_, detail)| detail.contains("Knows the boat house"))
}

#[gpui::test]
fn a_form_with_the_same_words_does_not_stand_for_a_note(cx: &mut TestAppContext) {
    let event = r#"{"form":{"location":"Knows the boat house"}}"#;
    assert!(offers_her_note_beside("connections.draft.event", event, cx));
}

#[gpui::test]
fn a_note_with_the_same_words_about_somebody_else_is_another_one(cx: &mut TestAppContext) {
    let notes = r#"{"kai":{"base":null,"text":"Knows the boat house"}}"#;
    assert!(offers_her_note_beside("people.notes", notes, cx));
}

#[gpui::test]
fn a_note_that_the_store_has_got_after_all_is_not_offered(cx: &mut TestAppContext) {
    let notes = r#"{"theo":{"base":"","text":"Knows the boat house"}}"#;
    assert!(!offers_her_note_beside("people.notes", notes, cx));
}

/// The first yes was about a form, and then the app finds a note that nobody can save. Whoever stays
/// because of that has agreed to nothing.
#[gpui::test]
fn whoever_gives_quitting_up_is_asked_about_the_same_form_again(cx: &mut TestAppContext) {
    if cfg!(target_os = "macos") {
        // The app goes on without a window there.
        return;
    }
    const FORM: &str = "Unfinished forms and message edits will be lost.";
    let mut stage = without_a_store(cx);
    note_about_theo(&mut stage, cx);
    // A page that always has something to lose.
    stage.go("editor", cx);
    cx.run_until_parked();
    assert!(!close(stage.window, cx));
    let (question, detail) = cx.pending_prompt().unwrap();
    assert_eq!(question, "Close Aulora without saving your changes?");
    assert!(detail.starts_with(FORM), "{detail}");
    cx.simulate_prompt_answer("Discard and close");
    stage.wait("the second question", cx, |_, cx| cx.has_pending_prompt());
    let (question, detail) = cx.pending_prompt().unwrap();
    assert_eq!(question, "Quit Aulora without saving your changes?");
    assert!(detail.starts_with(FORM) && detail != FORM, "{detail}");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(!crate::session::has_agreed());

    // The note is no problem any more, and nobody has touched the form.
    cx.update(|cx| {
        let number = stage.people.read(cx).accounts().all()[0].number;
        let access = aulora_feature::numbered(number, cx).unwrap();
        let model = aulora_desktop_people::Model::of(&access, cx);
        model.update(cx, |model, cx| {
            model.drive(cx, |people, accounts, now| {
                people.undo_note(&fixtures::id("theo"));
                people.tick(accounts, now)
            });
        });
    });
    for button in ["Cancel", "Discard and close"] {
        cx.run_until_parked();
        assert!(!close(stage.window, cx));
        let (_, detail) = cx.pending_prompt().expect("the form is still there");
        assert!(detail.starts_with(FORM), "{detail}");
        cx.simulate_prompt_answer(button);
    }
    stage.wait("the end", cx, |_, _| crate::session::has_agreed());
}

/// The disk still looks for the title that she gave a card before the last start, and she is quicker.
#[gpui::test]
fn the_title_of_a_card_waits_for_the_one_from_before(cx: &mut TestAppContext) {
    const URL: &str = "https://github.com/ridgeline/maps/pull/7";
    const TITLE: &str = "Title of the card";
    let mut stage = Stage::new(cx);
    let rights = [Permission::ViewKanban, Permission::EditKanban];
    let mut workspace = workspace(false, &rights);
    workspace["workspace"]["addons"] = json!(["github", "kanban"]);
    stage.snapshot("workspace", 2, workspace, cx);
    let github = json!([{
        "service": "github", "state": "active", "id": "c1",
        "account": {"id": "7", "name": "mira"}, "access": "write", "lost": null,
        "connectedAt": null, "restingUntil": null,
    }]);
    stage.answer("connections.list", &github, cx);
    stage.go("github/pull/ridgeline~maps~7", cx);
    let detail = json!({
        "item": {
            "repository": "ridgeline/maps", "number": 7, "kind": "pull", "title": "Faster maps",
            "state": "open", "draft": false, "url": URL, "author": "eli", "labels": [],
            "updatedAt": "2027-01-15T08:00:00Z",
        },
        "body": "", "createdAt": "2027-01-15T08:00:00Z", "assignees": [], "comments": 0,
        "pull": null,
    });
    stage.answer("github/item", &detail, cx);
    let server = stage.server(cx);
    let access = cx.update(|cx| aulora_feature::account(&server, cx).unwrap());
    let slot = format!("connections.draft.card.{URL}");
    let own = slot.clone();
    let writes = move |store: &mut Store| {
        let _ = store.save_draft("user:mira", &own, 0, "Lamps for print");
    };
    cx.update(|cx| access.store(writes, cx)).detach();
    stage.rests(cx);

    let goes_on = hold_the_disk(&stage, cx);
    stage.page(cx);
    stage.tab_to("Make a card", cx);
    stage.press("enter", cx);
    let page = stage.page(cx);
    assert!(
        page.contains("Looking for the title you wrote before"),
        "{page}"
    );
    assert!(!page.contains(TITLE), "{page}");
    type_in(stage.window, "Quick", cx);
    drop(goes_on);
    stage.wait("the title", cx, |this, cx| this.page(cx).contains(TITLE));
    let page = stage.page(cx);
    assert!(
        page.contains("Lamps for print") && !page.contains("Quick"),
        "{page}"
    );
    // The keyboard has waited for it.
    assert_eq!(stage.focused(cx), TITLE);
    type_in(stage.window, " and web", cx);
    assert!(stage.page(cx).contains("and web"));
    stage.rests(cx);
    let (sender, found) = std::sync::mpsc::channel();
    let look = move |store: &mut Store| {
        sender
            .send(store.draft("user:mira", &slot).unwrap().text)
            .unwrap();
    };
    cx.update(|cx| access.store(look, cx)).detach();
    let kept = found.recv_timeout(Duration::from_secs(20)).unwrap();
    assert!(
        kept.contains("Lamps for print") && kept.contains("and web"),
        "{kept}"
    );
}

/// The disk is slow and then full, and her session ends in between. Nobody knew that it had refused
/// anything when that happened.
#[gpui::test]
fn a_message_that_is_refused_after_the_session_ended_is_there_again(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    stage.rests(cx);
    let goes_on = hold_the_disk(&stage, cx);
    cx.update(|cx| {
        let number = stage.people.read(cx).accounts().all()[0].number;
        let access = aulora_feature::numbered(number, cx).unwrap();
        let stops = |store: &mut Store| {
            let _ = store.deny();
        };
        access.store(stops, cx).detach();
    });
    type_in(stage.window, "Half a thought", cx);
    ends(&stage, Some(SessionOver::PasswordChanged), cx);
    drop(goes_on);
    stage.rests(cx);
    assert!(!cx.has_pending_prompt(), "nobody may read it now");
    signs_in_as("mira", &mut stage, cx);
    stage.wait("what she wrote", cx, |_, cx| cx.has_pending_prompt());
    let (_, detail) = cx.pending_prompt().unwrap();
    assert!(detail.contains("Half a thought"), "{detail}");
}

/// From the yes on she writes nothing there any more, and nothing leaves, however long the app has to
/// look. So one look is enough.
#[gpui::test]
fn nothing_is_written_and_nothing_leaves_after_the_yes(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    stage.rests(cx);
    let number = cx.update(|cx| stage.people.read(cx).accounts().all()[0].number);
    let asks = |_: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
        cx.emit(AccountRequest::SignOut);
    };
    stage.window.update(cx, asks).unwrap();
    stage.wait("the question", cx, |_, cx| cx.has_pending_prompt());
    let goes_on = hold_the_disk(&stage, cx);
    cx.simulate_prompt_answer("Sign out");
    cx.run_until_parked();
    let page = stage.page(cx);
    assert!(page.contains("Aulora looks whether"), "{page}");
    type_in(stage.window, "Half a thought", cx);
    let draft = |stage: &Stage, cx: &mut TestAppContext| {
        cx.update(|cx| {
            let talk = stage.people.read(cx);
            let talk = talk.conversation(number, &fixtures::id("general"));
            talk.map(|talk| talk.draft(&Slot::Channel).to_owned())
        })
    };
    assert!(draft(&stage, cx).is_none_or(|text| text.is_empty()));
    // Work that was due already.
    cx.update(|cx| {
        stage.people.update(cx, |people, cx| {
            let session = fixtures::id("s9");
            people.run(
                |accounts, now| accounts.end_session(number, session, now),
                cx,
            );
        });
    });
    drop(goes_on);
    stage.wait("the way out", cx, |stage, cx| !is_signed_in(stage, cx));
    assert!(!cx.has_pending_prompt(), "one yes is enough");
    assert!(stage.left("identity.revoke_session").is_empty());
}

/// The store is busy, so it can't know yet what she wrote after the question. The tab is closed again.
#[gpui::test]
fn signing_out_waits_for_what_is_on_its_way_to_the_store(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    stage.rests(cx);
    let asks = |_: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
        cx.emit(AccountRequest::SignOut);
    };
    stage.window.update(cx, asks).unwrap();
    stage.wait("the question", cx, |_, cx| cx.has_pending_prompt());
    let (_, detail) = cx.pending_prompt().unwrap();
    assert!(!detail.contains("Unsent messages"), "{detail}");
    let (go_on, waits) = std::sync::mpsc::channel::<()>();
    let busy = move |_: &mut Store| {
        let _ = waits.recv();
    };
    cx.update(|cx| {
        let number = stage.people.read(cx).accounts().all()[0].number;
        let access = aulora_feature::numbered(number, cx).unwrap();
        access.store(busy, cx).detach();
    });
    type_in(stage.window, "Half a thought", cx);
    stage.go("account/page/profile", cx);
    cx.run_until_parked();
    cx.simulate_prompt_answer("Sign out");
    cx.run_until_parked();
    assert!(is_signed_in(&stage, cx) && !cx.has_pending_prompt());
    drop(go_on);
    stage.wait("the question again", cx, |_, cx| cx.has_pending_prompt());
    assert!(is_signed_in(&stage, cx));
    let (_, detail) = cx.pending_prompt().unwrap();
    let lost = "Unsent messages will be lost.";
    assert!(detail.starts_with(lost), "{detail}");
}

/// The store has said what it has, and gets something more before the question is on the screen. So
/// the question doesn't name that, and its answer isn't about it.
#[gpui::test]
fn an_answer_covers_nothing_that_came_right_before_the_question(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    stage.rests(cx);
    let asks = |_: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
        cx.emit(AccountRequest::SignOut);
    };
    stage.window.update(cx, asks).unwrap();
    let number = cx.update(|cx| stage.people.read(cx).accounts().all()[0].number);
    let typed = |cx: &mut TestAppContext| cx.update(|cx| stage.people.read(cx).typed(number));
    let before = typed(cx);
    cx.update(|cx| {
        let access = aulora_feature::numbered(number, cx).unwrap();
        let write = |store: &mut Store| {
            let _ = store.save_draft("user:mira", "people.notes", 0, "{\"theo\": {}}");
        };
        access.store(write, cx).detach();
    });
    // The interface doesn't get its turn until then.
    for _ in 0..2_000 {
        if typed(cx) != before {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_ne!(typed(cx), before);
    stage.wait("the question", cx, |_, cx| cx.has_pending_prompt());
    let (_, detail) = cx.pending_prompt().unwrap();
    assert!(!detail.contains(NOTES), "{detail}");
    cx.simulate_prompt_answer("Sign out");
    stage.wait("the question again", cx, |_, cx| cx.has_pending_prompt());
    assert!(is_signed_in(&stage, cx));
    let (_, detail) = cx.pending_prompt().unwrap();
    assert!(detail.starts_with(NOTES), "{detail}");
}

/// Mira answers the question, and has written something in another window since.
#[gpui::test]
fn an_answer_about_an_account_covers_nothing_that_was_written_after_it(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    // No tab shows the conversation any more.
    stage.go("account/page/profile", cx);
    stage.page(cx);
    let asks = |_: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
        cx.emit(AccountRequest::SignOut);
    };
    stage.window.update(cx, asks).unwrap();
    stage.wait("the question", cx, |_, cx| cx.has_pending_prompt());
    let (_, detail) = cx.pending_prompt().unwrap();
    assert!(!detail.contains("Unsent messages"), "{detail}");
    // Its last tab is closed again, so only the store has it.
    let (number, general) = (
        cx.update(|cx| stage.people.read(cx).accounts().all()[0].number),
        fixtures::id("general"),
    );
    cx.update(|cx| {
        stage.people.update(cx, |people, cx| {
            people.add_text(number, &general, Slot::Channel, "Half a thought".into(), cx);
        });
    });
    stage.wait("the store", cx, |stage, cx| {
        cx.update(|cx| !stage.people.read(cx).typed(number).is_empty())
    });
    cx.simulate_prompt_answer("Sign out");
    stage.wait("the question again", cx, |_, cx| cx.has_pending_prompt());
    assert!(is_signed_in(&stage, cx));
    let (_, detail) = cx.pending_prompt().unwrap();
    assert!(
        detail.starts_with("Unsent messages will be lost."),
        "{detail}"
    );
    cx.simulate_prompt_answer("Sign out");
    stage.wait("the way out", cx, |stage, cx| !is_signed_in(stage, cx));
}

/// The server wants to know first that it's really her, and she writes something meanwhile.
#[gpui::test]
fn whoever_confirms_a_deletion_is_asked_about_what_they_wrote_since(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let op = deletes(&mut stage, cx);
    let error = Failure {
        code: Code::ConfirmRequired,
        message: "Confirm that it’s you.".into(),
        retry_after_ms: None,
    };
    stage.hear(Server::Failed { op, error }, cx);
    stage.wait("the dialog", cx, |this, cx| {
        this.page(cx).contains("Confirm that it’s you")
    });
    stage.page(cx);
    assert_eq!(stage.focused(cx), "Password");
    let number = cx.update(|cx| stage.people.read(cx).accounts().all()[0].number);
    let typed = |stage: &Stage, cx: &mut TestAppContext| {
        cx.update(|cx| stage.people.read(cx).typed(number))
    };
    let before = typed(&stage, cx);
    cx.update(|cx| {
        stage.people.update(cx, |people, cx| {
            let general = fixtures::id("general");
            people.add_text(number, &general, Slot::Channel, "and more".into(), cx);
        });
    });
    stage.wait("the store", cx, |stage, cx| typed(stage, cx) != before);
    type_in(stage.window, "owner-owner", cx);
    stage.press("enter", cx);
    stage.answer("auth/confirm", &Value::Null, cx);
    stage.wait("the question again", cx, |_, cx| cx.has_pending_prompt());
    let (question, _) = cx.pending_prompt().unwrap();
    assert!(
        question.starts_with("Delete your account in "),
        "{question}"
    );
    let name = "identity.delete_account";
    assert_eq!(stage.left(name).len(), 1, "nothing goes by itself");
    cx.simulate_prompt_answer("Delete account");
    stage.wait("the wish", cx, |this, _| this.left(name).len() == 2);
}

#[gpui::test]
fn deleting_the_account_names_a_note_that_no_tab_shows(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    note_about_theo(&mut stage, cx);
    stage.go("account/page/security", cx);
    let ask = |_: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
        cx.emit(AccountRequest::Delete);
    };
    stage.window.update(cx, ask).unwrap();
    stage.wait("the question", cx, |_, cx| cx.has_pending_prompt());
    let (question, detail) = cx.pending_prompt().unwrap();
    assert!(
        question.starts_with("Delete your account in "),
        "{question}"
    );
    assert!(detail.starts_with(NOTES), "{detail}");
    cx.simulate_prompt_answer("Cancel");
}

/// An earlier start left it, and nobody has looked at any note since.
#[gpui::test]
fn a_note_that_only_the_store_has_is_named_too(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    let (tell, saved) = std::sync::mpsc::channel();
    let write = move |store: &mut Store| {
        let slot = "people.notes";
        let base = store.draft("user:mira", slot).unwrap().revision;
        let kept = store.save_draft("user:mira", slot, base, "{\"theo\": {}}");
        tell.send(kept.is_ok()).unwrap();
    };
    cx.update(|cx| {
        let number = stage.people.read(cx).accounts().all()[0].number;
        let access = aulora_feature::numbered(number, cx).unwrap();
        access.store(write, cx).detach();
    });
    let long = std::time::Duration::from_secs(20);
    assert!(saved.recv_timeout(long).unwrap());
    let detail = before_signing_out(&mut stage, cx);
    assert!(detail.starts_with(NOTES), "{detail}");
}

/// The rest of a long list of channels is still on its way.
fn has_half_a_list(stage: &Stage, cx: &mut TestAppContext) {
    let general = fixtures::channel("general", "text", 0);
    let mut half = fixtures::workspace(&[], &[general]);
    half["access"]["more"] = true.into();
    stage.snapshot("workspace", 2, half, cx);
}

#[gpui::test]
fn half_a_list_of_channels_is_not_proof_that_nothing_is_written(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    has_half_a_list(&stage, cx);
    let detail = before_signing_out(&mut stage, cx);
    let lost = "Whatever you haven’t sent or saved yet will be lost.";
    assert!(detail.starts_with(lost), "{detail}");
}

#[gpui::test]
fn what_is_found_in_half_a_list_is_said_clearly(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    type_in(stage.window, "Half a thought", cx);
    has_half_a_list(&stage, cx);
    let detail = before_signing_out(&mut stage, cx);
    let lost = "Unsent messages will be lost.";
    assert!(detail.starts_with(lost), "{detail}");
}

#[gpui::test]
fn signing_out_without_a_connection_says_what_nobody_can_know(cx: &mut TestAppContext) {
    let mut stage = Stage::offline(cx);
    // From the menu, since the page waits for the server.
    let asks = |_: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
        cx.emit(AccountRequest::SignOut);
    };
    stage.window.update(cx, asks).unwrap();
    stage.wait("the question", cx, |_, cx| cx.has_pending_prompt());
    let (question, detail) = cx.pending_prompt().unwrap();
    assert!(question.starts_with("Sign out of "), "{question}");
    let lost = "Whatever you haven’t sent or saved yet will be lost.";
    assert!(detail.starts_with(lost), "{detail}");
}

fn is_signed_in(stage: &Stage, cx: &mut TestAppContext) -> bool {
    cx.update(|cx| !stage.people.read(cx).accounts().all().is_empty())
}

/// The server ends Mira's session, and says this of it.
fn ends(stage: &Stage, reason: Option<SessionOver>, cx: &mut TestAppContext) {
    stage.hear(Server::SignInRequired { reason }, cx);
    cx.run_until_parked();
}

#[gpui::test]
fn whoever_has_to_sign_in_again_keeps_what_they_wrote(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    type_in(stage.window, "Half a thought", cx);
    let server = stage.server(cx);
    let access = cx.update(|cx| aulora_feature::account(&server, cx).unwrap());
    ends(&stage, Some(SessionOver::PasswordChanged), cx);
    assert!(is_signed_in(&stage, cx), "it waits for them");
    assert!(!cx.has_pending_prompt(), "the page says it");
    let page = stage.page(cx);
    for words in [
        "The password of this account was changed or removed.",
        "What you haven’t sent is still on this computer",
        "Sign in again",
        "Remove from this computer",
    ] {
        assert!(page.contains(words), "{words}: {page}");
    }
    // Nothing of the workspace is shown until then.
    assert!(!page.contains("Half a thought") && !page.contains("general"));
    // The store has it all the same.
    let (sender, found) = std::sync::mpsc::channel();
    let look = move |store: &mut Store| {
        let draft = Shelf::default().draft(store, &fixtures::id("general"), &Slot::Channel);
        sender.send(draft.unwrap()).unwrap();
    };
    cx.update(|cx| access.store(look, cx)).detach();
    let draft = std::cell::RefCell::new(None);
    stage.wait("the store", cx, |_, _| {
        *draft.borrow_mut() = found.try_recv().ok();
        draft.borrow().is_some()
    });
    assert_eq!(draft.take().as_deref(), Some("Half a thought"));

    // The page has the keyboard. It leads to the server that is known already.
    stage.tab_to("Sign in again", cx);
    stage.press("enter", cx);
    let enters = |stage: &Stage, cx: &mut TestAppContext| {
        cx.update(|cx| stage.people.read(cx).accounts().enter().is_some())
    };
    assert!(enters(&stage, cx) && !stage.page(cx).contains("Remove from this computer"));
}

/// Goes from the page in the place of Mira's account to the server's ways to sign in. Nothing of
/// what she has there can be read on the way.
fn comes_to_the_ways(stage: &mut Stage, methods: &Value, cx: &mut TestAppContext) {
    // What was asked before is about something else.
    stage.wait("nothing", cx, |_, _| true);
    stage.checks.clear();
    shows_nothing(stage, cx);
    stage.tab_to("Sign in again", cx);
    stage.press("enter", cx);
    stage.wait("the server's version", cx, |this, _| {
        !this.checks.is_empty()
    });
    shows_nothing(stage, cx);
    let config = Config {
        api_version: 2,
        version: "2.0.0".into(),
        min_client_version: "2.0.0".into(),
        recommended_client_version: None,
        capabilities: vec![],
    };
    let open = Event::Checked {
        ticket: stage.checks.remove(0),
        gate: Gate::Open(Box::new(config)),
        refused: None,
    };
    stage.happens(open, cx);
    let setup = json!({"claimed": true, "complete": true});
    stage.answer("setup", &setup, cx);
    stage.answer("auth/methods", methods, cx);
    shows_nothing(stage, cx);
}

/// The same up to the press that sends the password.
fn sends_a_password(stage: &mut Stage, cx: &mut TestAppContext) {
    let methods = json!({"local": true, "register": false, "minPasswordLength": 12,
        "providers": []});
    comes_to_the_ways(stage, &methods, cx);
    stage.tab_to("Email", cx);
    type_in(stage.window, "someone@example.org", cx);
    stage.tab_to("Password", cx);
    type_in(stage.window, "not a real one", cx);
    stage.press("enter", cx);
}

/// The server takes it, for this person.
fn is_let_in(user: &str, stage: &mut Stage, cx: &mut TestAppContext) {
    let session = json!({"type": "session", "user": user, "session": "s2", "token": "newer"});
    stage.answer("auth/sign-in", &session, cx);
}

/// The same through the whole sign-in, as this person.
fn signs_in_as(user: &str, stage: &mut Stage, cx: &mut TestAppContext) {
    sends_a_password(stage, cx);
    is_let_in(user, stage, cx);
}

fn number_of(stage: &Stage, cx: &mut TestAppContext) -> u64 {
    cx.update(|cx| stage.people.read(cx).accounts().all()[0].number)
}

/// Her session is over. In one window she is signing in again, and in another one she is asked whether
/// the account goes from this computer.
fn comes_and_goes(stage: &mut Stage, cx: &mut TestAppContext) -> u64 {
    writes_and_is_signed_out(stage, cx);
    stage.rests(cx);
    sends_a_password(stage, cx);
    let asks = |_: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
        cx.emit(AccountRequest::SignOut);
    };
    stage.window.update(cx, asks).unwrap();
    stage.wait("the question", cx, |_, cx| cx.has_pending_prompt());
    let (question, _) = cx.pending_prompt().unwrap();
    assert!(
        question.starts_with("Remove your account in "),
        "{question}"
    );
    number_of(stage, cx)
}

/// The server lets her in only after the yes, while the app still looks what would be lost. Neither goes
/// on with what she has just given up.
#[gpui::test]
fn a_sign_in_during_the_last_look_brings_nothing_back(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let server = stage.server(cx);
    let access = cx.update(|cx| aulora_feature::account(&server, cx).unwrap());
    let number = comes_and_goes(&mut stage, cx);
    let (goes_on, waits) = std::sync::mpsc::channel::<()>();
    let busy = move |_: &mut Store| {
        let _ = waits.recv();
    };
    cx.update(|cx| access.store(busy, cx)).detach();
    cx.simulate_prompt_answer("Remove");
    cx.run_until_parked();
    let socket = stage.socket;
    is_let_in("mira", &mut stage, cx);
    stage.wait("nothing", cx, |_, _| true);
    assert_eq!(number_of(&stage, cx), number, "she has said yes already");
    assert_eq!(stage.socket, socket);

    drop(goes_on);
    stage.wait("the new connection", cx, |this, _| this.socket != socket);
    assert!(!cx.has_pending_prompt(), "one yes is enough");
    assert_ne!(number_of(&stage, cx), number);
    stage.frames.clear();
    stage.arrives("s2", cx);
    stage.rests(cx);
    for _ in 0..40 {
        cx.executor().advance_clock(Duration::from_millis(50));
        stage.wait("a moment", cx, |_, _| true);
    }
    assert!(stage.left("chat.send").is_empty(), "{:?}", stage.frames);
    let page = stage.page(cx);
    assert!(!page.contains("On my way") && !page.contains("Half a thought"));
}

/// The same, but something was written that she hasn't agreed to lose. So the account stays, with the new
/// sign-in, and the next question is about that one.
#[gpui::test]
fn a_sign_in_during_the_last_look_goes_on_if_the_account_stays(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let server = stage.server(cx);
    let access = cx.update(|cx| aulora_feature::account(&server, cx).unwrap());
    let number = comes_and_goes(&mut stage, cx);
    let (goes_on, waits) = std::sync::mpsc::channel::<()>();
    let writes = move |store: &mut Store| {
        let _ = waits.recv();
        let saved = store.save_long_draft("user:mira", "people.notes", "{\"theo\": {}}");
        saved.unwrap();
    };
    cx.update(|cx| access.store(writes, cx)).detach();
    cx.simulate_prompt_answer("Remove");
    cx.run_until_parked();
    is_let_in("mira", &mut stage, cx);
    assert_eq!(number_of(&stage, cx), number);
    drop(goes_on);
    stage.wait("the next question", cx, |_, cx| cx.has_pending_prompt());
    let (question, _) = cx.pending_prompt().unwrap();
    assert!(question.starts_with("Sign out of "), "{question}");
    assert_ne!(number_of(&stage, cx), number);
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(!stage.page(cx).contains("Remove from this computer"));
}

/// She is signed in again before she answers. The question was about the session before.
#[gpui::test]
fn an_answer_about_an_earlier_session_is_asked_for_again(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let number = comes_and_goes(&mut stage, cx);
    is_let_in("mira", &mut stage, cx);
    stage.wait("the new sign-in", cx, |stage, cx| {
        number_of(stage, cx) != number
    });
    cx.simulate_prompt_answer("Remove");
    stage.wait("the next question", cx, |_, cx| cx.has_pending_prompt());
    let (question, _) = cx.pending_prompt().unwrap();
    assert!(question.starts_with("Sign out of "), "{question}");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(is_signed_in(&stage, cx));
}

/// A tab with settings is open while her session ends, and she signs in again.
fn comes_back_to(stage: &mut Stage, cx: &mut TestAppContext) {
    ends(stage, Some(SessionOver::PasswordChanged), cx);
    let socket = stage.socket;
    signs_in_as("mira", stage, cx);
    stage.wait("the new connection", cx, |this, _| this.socket != socket);
    stage.arrives("s2", cx);
}

const NOBODY: &str = "Nobody is signed in here.";

#[gpui::test]
fn an_open_page_of_the_account_goes_on_after_the_next_sign_in(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.go("account/page/security", cx);
    stage.answer("identity.me", &me(), cx);
    stage.page(cx);
    stage.tab_to("Current password", cx);
    type_in(stage.window, "owner-owner", cx);
    comes_back_to(&mut stage, cx);
    stage.answer("identity.me", &me(), cx);
    let page = stage.page(cx);
    assert!(!page.contains(NOBODY), "{page}");
    assert!(!page.contains("owner-owner"));
    // And it does something again.
    stage.tab_to("Current password", cx);
    type_in(stage.window, "owner-owner", cx);
    stage.tab_to("New password", cx);
    type_in(stage.window, "newer-newer", cx);
    stage.press("enter", cx);
    stage.answer("auth/password", &Value::Null, cx);
    let page = stage.page(cx);
    assert!(page.contains("Your password is changed."), "{page}");
}

#[gpui::test]
fn an_open_page_of_the_administration_goes_on_after_the_next_sign_in(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.snapshot("workspace", 2, workspace(true, &[]), cx);
    stage.go("administration/page/workspace", cx);
    stage.answer("access.settings", &settings(), cx);
    stage.page(cx);
    stage.tab_to("Name", cx);
    type_in(stage.window, " Ltd", cx);
    comes_back_to(&mut stage, cx);
    // What wasn't saved is offered, and isn't in the field.
    stage.wait("her words", cx, |_, cx| cx.has_pending_prompt());
    let (_, detail) = cx.pending_prompt().unwrap();
    assert!(detail.contains("Ridgeline Ltd"), "{detail}");
    cx.simulate_prompt_answer("Discard");
    cx.run_until_parked();
    stage.snapshot("workspace", 2, workspace(true, &[]), cx);
    stage.answer("access.settings", &settings(), cx);
    let page = stage.page(cx);
    assert!(!page.contains(NOBODY), "{page}");
    assert!(!page.contains("Ridgeline Ltd"), "{page}");
    assert!(page.contains("Days that the audit log is kept"), "{page}");
    stage.tab_to("Name", cx);
    type_in(stage.window, " Inc", cx);
    stage.tab_to("Save", cx);
    stage.press("enter", cx);
    stage.wait("the new name", cx, |this, _| {
        !this.left("access.update_workspace").is_empty()
    });
    let sent = stage.left("access.update_workspace")[0];
    assert_eq!(sent["args"]["name"], "Ridgeline Inc");
}

/// What Mira's workspace has, and what she wrote there.
const HERS: [&str; 3] = ["general", "On my way", "Half a thought"];

fn shows_nothing(stage: &Stage, cx: &mut TestAppContext) {
    let page = stage.page(cx);
    for words in HERS {
        assert!(!page.contains(words), "{words}: {page}");
    }
}

/// Mira has sent one message that the server never answered, and is writing the next one. Returns
/// the ID of the operation.
fn writes_and_is_signed_out(stage: &mut Stage, cx: &mut TestAppContext) -> Value {
    stage.has(vec![], 0, cx);
    type_in(stage.window, "On my way", cx);
    stage.press("enter", cx);
    stage.wait("the message", cx, |this, _| {
        !this.left("chat.send").is_empty()
    });
    let op = stage.left("chat.send")[0]["op"].clone();
    type_in(stage.window, "Half a thought", cx);
    let page = stage.page(cx);
    for words in HERS {
        assert!(page.contains(words), "{words}: {page}");
    }
    ends(stage, Some(SessionOver::PasswordChanged), cx);
    op
}

/// The tabs of the window, and what is open in them.
fn layout(stage: &Stage, cx: &mut TestAppContext) -> String {
    let layout = stage.window.update(cx, |shell, _, cx| shell.snapshot(cx));
    layout.unwrap().expect("the window can be kept")
}

/// There is no field for the keyboard to begin in.
#[gpui::test]
fn a_server_with_providers_alone_begins_with_the_first_of_them(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    ends(&stage, Some(SessionOver::PasswordChanged), cx);
    let methods = json!({"local": false, "register": false, "minPasswordLength": 12,
        "providers": [{"id": "one", "name": "Harbour"}, {"id": "two", "name": "Lighthouse"}]});
    comes_to_the_ways(&mut stage, &methods, cx);
    assert_eq!(stage.focused(cx), "Sign in");
    stage.press("tab", cx);
    assert_eq!(stage.focused(cx), "Continue with Harbour");
    stage.press("tab", cx);
    assert_eq!(stage.focused(cx), "Continue with Lighthouse");
}

/// Both are called the same, wherever the app speaks of them.
#[gpui::test]
fn two_people_on_one_server_are_told_apart(cx: &mut TestAppContext) {
    let theo = Kept {
        lapsed: Some(Lapsed {
            why: Lapse::RanOut,
            name: "Ridgeline".into(),
        }),
        ..kept(HOME, "theo")
    };
    let mut stage = Stage::beside(vec![theo], cx);
    stage.has(vec![], 0, cx);
    let people = stage.people.clone();
    let names = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let profile = people.read(cx).profile();
            let names = profile.servers.iter().map(|it| it.name.to_string());
            names.collect::<Vec<_>>()
        })
    };
    // Nobody knows more of them than their ID yet.
    assert_eq!(names(cx), ["Ridgeline (mira)", "Ridgeline (theo)"]);
    stage.answer("identity.me", &me(), cx);
    assert_eq!(names(cx), ["Ridgeline (Mira)", "Ridgeline (theo)"]);
    let asks = |_: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
        cx.emit(AccountRequest::SignOut);
    };
    stage.window.update(cx, asks).unwrap();
    stage.wait("the question", cx, |_, cx| cx.has_pending_prompt());
    let (question, _) = cx.pending_prompt().unwrap();
    assert_eq!(question, "Sign out of Ridgeline (Mira)?");
}

#[gpui::test]
fn whoever_signs_in_again_goes_on_where_they_were(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let op = writes_and_is_signed_out(&mut stage, cx);
    let before = layout(&stage, cx);
    let socket = stage.socket;
    signs_in_as("mira", &mut stage, cx);
    stage.wait("the new connection", cx, |this, _| this.socket != socket);
    stage.frames.clear();
    stage.arrives("s2", cx);
    // Nobody opened anything: the tab is still there, and has its conversation again.
    stage.follows_general(cx);
    stage.has(vec![], 0, cx);
    stage.wait("what she wrote", cx, |this, cx| {
        let page = this.page(cx);
        HERS.iter().all(|words| page.contains(words))
    });
    assert_eq!(layout(&stage, cx), before);
    assert!(!stage.page(cx).contains("Remove from this computer"));
    // The message leaves by itself. It has just been sent over the old connection, so the outbox
    // waits a moment for an answer, on the clock of the test.
    stage.wait("the message", cx, |this, cx| {
        cx.executor().advance_clock(Duration::from_millis(50));
        !this.left("chat.send").is_empty()
    });
    let sent = stage.left("chat.send");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["args"]["body"], "On my way");
    // The server knows it by this, if it had taken it after all.
    assert_eq!(sent[0]["op"], op);
}

#[gpui::test]
fn somebody_else_who_signs_in_there_reads_nothing(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    writes_and_is_signed_out(&mut stage, cx);
    signs_in_as("theo", &mut stage, cx);
    let all = cx.update(|cx| stage.people.read(cx).accounts().all().len());
    assert_eq!(all, 2, "one of them still has to sign in");
    assert!(!stage.page(cx).contains("Remove from this computer"));
    shows_nothing(&stage, cx);
    // A link to her conversation leads to the page, and no further.
    stage.go("chat/channel/general", cx);
    cx.run_until_parked();
    assert!(stage.page(cx).contains("Remove from this computer"));
    shows_nothing(&stage, cx);
}

#[gpui::test]
fn another_account_goes_on_while_one_waits_for_its_password(cx: &mut TestAppContext) {
    let mut stage = Stage::beside(vec![kept(ELSEWHERE, "mira")], cx);
    stage.has(vec![], 0, cx);
    type_in(stage.window, "Half a thought", cx);
    let before = layout(&stage, cx);
    stage.ends_elsewhere(cx);
    // Its own page isn't on screen, so a notice says it.
    let (title, words) = cx.pending_prompt().unwrap();
    assert_eq!(title, "About your account");
    let why = "The password of this account was changed or removed.";
    assert!(words.contains(why), "{words}");
    cx.simulate_prompt_answer("Continue");
    cx.run_until_parked();
    assert_eq!(layout(&stage, cx), before);
    let shows = |stage: &Stage, at: usize, cx: &mut TestAppContext| {
        let server = cx.update(|cx| id_of(&stage.people.read(cx).accounts().all()[at]).unwrap());
        let shows = |shell: &mut Shell, w: &mut Window, cx: &mut Context<Shell>| {
            shell.show_server_of(&server, w, cx);
        };
        stage.window.update(cx, shows).unwrap();
        cx.run_until_parked();
    };
    let asks = "Remove from this computer";
    let page = stage.page(cx);
    assert!(page.contains("Half a thought") && !page.contains(asks));
    shows(&stage, 1, cx);
    let page = stage.page(cx);
    assert!(!page.contains("Half a thought") && page.contains(asks));
    shows(&stage, 0, cx);
    let page = stage.page(cx);
    assert!(page.contains("Half a thought") && !page.contains(asks));
}

#[gpui::test]
fn whoever_does_not_come_back_removes_the_account_from_this_computer(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    ends(&stage, None, cx);
    assert!(stage.page(cx).contains("Your session is over."));
    stage.tab_to("Remove from this computer", cx);
    stage.press("enter", cx);
    stage.wait("the question", cx, |_, cx| cx.has_pending_prompt());
    let (question, detail) = cx.pending_prompt().unwrap();
    assert!(
        question.starts_with("Remove your account in "),
        "{question}"
    );
    assert!(detail.contains("on this computer is deleted."), "{detail}");
    cx.simulate_prompt_answer("Remove");
    stage.wait("the way out", cx, |stage, cx| !is_signed_in(stage, cx));
    assert!(!stage.page(cx).contains("Your session is over."));
}

#[gpui::test]
fn a_device_that_is_signed_out_from_elsewhere_keeps_nothing(cx: &mut TestAppContext) {
    let stage = Stage::new(cx);
    stage.has(vec![], 0, cx);
    type_in(stage.window, "Half a thought", cx);
    ends(&stage, Some(SessionOver::Ended), cx);
    assert!(!is_signed_in(&stage, cx) && !cx.has_pending_prompt());
    let page = stage.page(cx);
    assert!(page.contains("You were signed out of "), "{page}");
    assert!(!page.contains("Half a thought") && !page.contains("Remove from this computer"));
}

#[gpui::test]
fn a_deleted_account_is_gone_from_the_window_too(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let op = deletes(&mut stage, cx);
    let output = Value::Null;
    stage.hear(Server::Done { op, output }, cx);
    assert!(!is_signed_in(&stage, cx) && !cx.has_pending_prompt());
    let page = stage.page(cx);
    assert!(page.contains("Your account in "), "{page}");
    assert!(page.contains(" is deleted."), "{page}");
    assert!(!page.contains("Half a thought"), "{page}");
}

#[gpui::test]
fn a_session_that_ends_during_the_deletion_is_not_an_ordinary_sign_out(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    deletes(&mut stage, cx);
    stage.hear(Server::SignInRequired { reason: None }, cx);
    assert!(!is_signed_in(&stage, cx) && !cx.has_pending_prompt());
    let page = stage.page(cx);
    let words = "while your account there was being deleted";
    assert!(page.contains(words), "{page}");
    assert!(!page.contains("Half a thought"), "{page}");
}

#[gpui::test]
fn a_refused_deletion_costs_nothing(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let op = deletes(&mut stage, cx);
    let error = Failure {
        code: Code::Conflict,
        message: "Make somebody else an owner first.".into(),
        retry_after_ms: None,
    };
    stage.hear(Server::Failed { op, error }, cx);
    assert!(is_signed_in(&stage, cx));
    let page = stage.page(cx);
    assert!(
        page.contains("Make somebody else an owner first."),
        "{page}"
    );
    stage.go("chat/channel/general", cx);
    let page = stage.page(cx);
    assert!(page.contains("Half a thought"), "{page}");
}

fn overview(nightly: bool, can_switch: bool) -> Value {
    let count = json!({"value": 1, "exact": true});
    json!({
        "version": "2.0.0", "apiVersion": 2, "minClientVersion": "2.0.0",
        "recommendedClientVersion": null, "databaseVersion": "17", "schema": 1,
        "counts": {"members": count, "channels": count, "devices": null, "files": null},
        "storage": {"usedBytes": count, "deletedBytes": null, "quotaBytes": 0,
            "maxUploadBytes": 1},
        "backups": {"nightly": nightly, "canSwitch": can_switch, "last": null,
            "lastGoodAt": null, "lastCheckedAt": null},
        "jobs": {"queued": 0, "running": 0, "dead": 0},
        "license": {"state": "unlicensed", "tier": null, "licensee": null, "issuedAt": null,
            "expiresAt": null, "note": "", "licenseId": null, "billingModel": null,
            "maskedKey": null, "tags": [], "checkedAt": null, "problem": null},
        "keys": [], "resealing": null, "checks": [], "checkedAt": null,
    })
}

#[gpui::test]
fn an_owner_turns_the_nightly_backups_off_with_the_keyboard(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.snapshot("workspace", 2, workspace(true, &[]), cx);
    stage.go("administration/page/backups", cx);
    stage.answer("administration.overview", &overview(true, true), cx);
    stage.answer("operations.backups", &json!([]), cx);
    let warning = "No backup is made at night on this server.";
    assert!(!stage.page(cx).contains(warning));
    stage.tab_to("A backup every night", cx);
    stage.press("enter", cx);
    let name = "operations.switch_nights";
    stage.wait("the wish", cx, |this, _| !this.left(name).is_empty());
    let command = stage.left(name)[0].clone();
    assert_eq!(command["args"], json!({"on": false}));
    let op = fixtures::id(command["op"].as_str().unwrap());
    let output = Value::Null;
    stage.hear(Server::Done { op, output }, cx);
    stage.answer("administration.overview", &overview(false, true), cx);
    assert!(stage.page(cx).contains(warning));
}

#[gpui::test]
fn nights_that_the_deployment_has_turned_off_say_who_can_change_that(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.snapshot("workspace", 2, workspace(true, &[]), cx);
    stage.go("administration/page/backups", cx);
    stage.answer("administration.overview", &overview(false, false), cx);
    stage.answer("operations.backups", &json!([]), cx);
    let page = stage.page(cx);
    assert!(
        page.contains("turned them off with BACKUP_ENABLED"),
        "{page}"
    );
    // The next one can be used all the same.
    stage.tab_to("Make a backup now", cx);
    assert!(stage.left("operations.switch_nights").is_empty());
}

#[gpui::test]
fn transcripts_are_set_up_with_the_keyboard(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let mut workspace = workspace(false, &[Permission::ManageTranscription]);
    workspace["workspace"]["addons"] = json!(["transcription"]);
    stage.snapshot("workspace", 2, workspace, cx);
    stage.go("administration/page/transcripts", cx);
    let found = json!({
        "provider": "openrouter", "baseUrl": "https://openrouter.ai/api/v1", "model": "",
        "language": null, "style": null, "retentionDays": 30, "addressProblem": null,
        "hasKey": false,
        "service": {"installed": true, "ready": false, "model": "m",
            "modelStatus": "notInstalled", "progress": null, "error": null},
    });
    stage.answer("transcripts.settings", &found, cx);
    let page = stage.page(cx);
    assert!(
        page.contains("The transcriber needs a speech model."),
        "{page}"
    );
    stage.tab_to("Download the speech model", cx);
    stage.press("enter", cx);
    let name = "transcripts.install_model";
    stage.wait("the wish", cx, |this, _| !this.left(name).is_empty());
    let model = aulora_api::transcripts::MODELS[0];
    assert_eq!(stage.left(name)[0]["args"], json!({"model": model}));

    // Enter in any field saves the key as well.
    stage.tab_to("Key", cx);
    type_in(stage.window, "made-up-made-up", cx);
    stage.press("enter", cx);
    stage.answer("transcription/settings", &Value::Null, cx);
    let page = stage.page(cx);
    assert!(!page.contains("made-up-made-up"), "{page}");
}

/// A made-up photo whose camera has written down where it was.
fn photo() -> Vec<u8> {
    let segment = |code: u8, body: &[u8]| {
        let length = u16::try_from(body.len() + 2).unwrap().to_be_bytes();
        [&[0xff, code][..], &length, body].concat()
    };
    [
        &[0xff, 0xd8][..],
        &segment(
            0xe1,
            b"Exif\0\0MM\0\x2a\0\0\0\x08\0\0\0\0\0\0 the boat house",
        ),
        &segment(0xc0, &[8, 0, 1, 0, 1, 1, 1, 0x11, 0]),
        &segment(0xda, &[1, 1, 0, 0, 63, 0]),
        &[1, 2, 3, 0xff, 0xd9],
    ]
    .concat()
}

fn says_where(bytes: &[u8]) -> bool {
    let words = b"the boat house";
    bytes.windows(words.len()).any(|some| some == words)
}

#[gpui::test]
fn a_picture_of_a_profile_never_says_where_it_was_taken(cx: &mut TestAppContext) {
    let folder = std::env::temp_dir().join(format!("aulora-portrait-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let mut stage = Stage::new(cx);
    stage.go("account/page/profile", cx);
    stage.answer("identity.me", &me(), cx);
    let profile = json!({
        "person": fixtures::person("mira", "Mira", None), "bio": "", "lastOnlineAt": null,
    });
    stage.answer("people.profile", &profile, cx);
    let choose = |stage: &Stage, name: &str, bytes: &[u8], cx: &mut TestAppContext| {
        let source = folder.join(name);
        std::fs::write(&source, bytes).unwrap();
        stage.page(cx);
        stage.tab_to("Choose…: Your picture", cx);
        stage.press("enter", cx);
        assert!(cx.did_prompt_for_paths());
        cx.simulate_path_prompt_response(move |_| Some(vec![source]));
    };

    // What a camera stores without developing it can't be cleaned. Nobody is asked whether it
    // should go anyway.
    let mut raw = b"II*\0\x08\0\0\0".to_vec();
    raw.resize(64, 0);
    choose(&stage, "me.jpg", &raw, cx);
    stage.wait("the reason", cx, |this, cx| {
        this.page(cx).contains("so it can’t be used")
    });
    let page = stage.page(cx);
    assert!(page.contains("PNG, JPEG, GIF, WebP or AVIF"), "{page}");
    assert!(!page.contains("Send anyway"), "{page}");
    assert!(stage.left("attachments.start").is_empty());

    let photo = photo();
    assert!(says_where(&photo));
    choose(&stage, "lake.jpg", &photo, cx);
    stage.wait("the upload", cx, |this, _| {
        !this.left("attachments.start").is_empty()
    });
    let start = stage.left("attachments.start")[0].clone();
    assert_eq!(start["args"]["place"], json!({"kind": "profile"}));
    let op = fixtures::id(start["op"].as_str().unwrap());
    let output = json!({"id": "a1", "partSize": 4 * 1024 * 1024, "parts": 1});
    stage.hear(Server::Done { op, output }, cx);
    stage.wait("the part", cx, |this, _| !this.puts.is_empty());
    let sent = &stage.puts[0].1;
    assert!(!says_where(sent) && sent.starts_with(&[0xff, 0xd8]));
    assert_eq!(start["args"]["size"], json!(sent.len()));
    // The file of whoever chose it stays as it was.
    assert_eq!(std::fs::read(folder.join("lake.jpg")).unwrap(), photo);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[gpui::test]
fn someone_is_let_into_a_channel_again_with_the_keyboard(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let mut general = fixtures::channel("general", "text", 0);
    let manages = Permissions::of(&[Permission::ManageChannels, Permission::ViewChannel]);
    general["permissions"] = serde_json::to_value(manages).unwrap();
    let mut workspace = workspace(false, &[Permission::ManageChannels]);
    workspace["access"]["channels"] = json!([general]);
    stage.snapshot("workspace", 2, workspace, cx);
    stage.go("administration/channel/general", cx);
    let sight = Permissions::of(&[Permission::ViewChannel]);
    let theo = json!([{"target": {"type": "member", "id": "theo"}, "allow": "0",
        "deny": serde_json::to_value(sight).unwrap()}]);
    stage.answer("access.overrides", &theo, cx);
    let people = json!([fixtures::person("theo", "Theo", None)]);
    stage.answer("people.by_id", &people, cx);
    let page = stage.page(cx);
    let words = "They can’t see this channel, whatever their roles allow.";
    assert!(page.contains(words), "{page}");
    stage.tab_to("Let them in again: Theo", cx);
    stage.press("enter", cx);
    let name = "access.block_users";
    stage.wait("the wish", cx, |this, _| !this.left(name).is_empty());
    let command = stage.left(name)[0].clone();
    assert_eq!(
        command["args"],
        json!({"channel": "general", "block": [], "unblock": ["theo"]})
    );
    let op = fixtures::id(command["op"].as_str().unwrap());
    let output = Value::Null;
    stage.hear(Server::Done { op, output }, cx);
    stage.answer("access.overrides", &json!([]), cx);
    let page = stage.page(cx);
    assert!(!page.contains("Let them in again"), "{page}");
}

#[gpui::test]
fn whoever_makes_a_channel_private_reads_before_who_stays_in_it(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let mut general = fixtures::channel("general", "text", 0);
    let manages = Permissions::of(&[Permission::ManageChannels, Permission::ViewChannel]);
    general["permissions"] = serde_json::to_value(manages).unwrap();
    let mut workspace = workspace(false, &[Permission::ManageChannels]);
    workspace["access"]["channels"] = json!([general]);
    stage.snapshot("workspace", 2, workspace, cx);
    stage.go("administration/channel/general", cx);
    let page = stage.page(cx);
    assert!(!page.contains("If you make this channel private"), "{page}");
    stage.answer("access.staying", &json!(["mira", "theo"]), cx);
    let people = json!([fixtures::person("theo", "Theo", None)]);
    stage.answer("people.by_id", &people, cx);
    let page = stage.page(cx);
    let words = "If you make this channel private: These people stay in it: You and Theo.";
    assert!(page.contains(words), "{page}");
}

const ALL: &str = if cfg!(target_os = "macos") {
    "cmd-a"
} else {
    "ctrl-a"
};

fn invite(name: &str, status: &str) -> Value {
    json!({
        "id": name, "kind": "link", "status": status, "createdBy": "mira", "createdAt": 1,
        "note": format!("note of {name}"), "hint": name, "email": null, "mail": null,
        "maxUses": 0, "uses": 0, "expiresAt": null, "redemptions": [],
    })
}

#[gpui::test]
fn an_invite_ends_on_the_day_that_someone_types(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.snapshot("workspace", 2, workspace(true, &[]), cx);
    stage.go("administration/page/invites", cx);
    let page = json!({
        "items": [invite("a1", "active"), invite("e1", "expired")], "next": null,
    });
    stage.answer("access.invites", &page, cx);
    let allowed = json!([{"id": "p1", "pattern": "@example.org", "note": "Our partner",
        "addedBy": "mira", "addedAt": 1}]);
    stage.answer("access.allowlist", &allowed, cx);

    let page = stage.page(cx);
    // Only those that still work, until someone wants to see the others.
    assert!(
        page.contains("note of a1") && !page.contains("note of e1"),
        "{page}"
    );
    assert!(page.contains("Our partner"), "{page}");

    stage.tab_to("Stops working: After a day that you choose", cx);
    stage.press("enter", cx);
    let name = "access.create_invite";
    let field = "The last day that it works, such as 2026-12-28";
    for (typed, why) in [
        ("soon", "Write the last day like 2026-12-28."),
        ("2001-01-01", "That day is over already."),
    ] {
        stage.tab_to(field, cx);
        stage.press(ALL, cx);
        type_in(stage.window, typed, cx);
        stage.press("enter", cx);
        let page = stage.page(cx);
        assert!(page.contains(why), "{page}");
        assert!(stage.left(name).is_empty());
    }
    stage.tab_to(field, cx);
    stage.press(ALL, cx);
    type_in(stage.window, "2199-12-31", cx);
    stage.press("enter", cx);
    stage.wait("the invite", cx, |this, _| !this.left(name).is_empty());
    let expires = &stage.left(name)[0]["args"]["expires"];
    assert_eq!(expires["type"], "at");
    // The end of that day, wherever this runs.
    let at = expires["at"].as_i64().unwrap();
    let next_day = 7_258_118_400_000_i64;
    assert!((at - next_day).abs() <= 14 * 3_600_000, "{at}");

    stage.tab_to("Which ones: Ended", cx);
    stage.press("enter", cx);
    let page = stage.page(cx);
    assert!(
        !page.contains("note of a1") && page.contains("note of e1"),
        "{page}"
    );
}

fn updates(provider: &str, automatic: bool) -> Value {
    json!({
        "provider": provider, "currentVersion": "2.0.0", "latestVersion": null, "notes": null,
        "phase": "idle", "step": null, "error": null, "automatic": automatic, "checkedAt": 1,
        "connected": true, "held": null,
    })
}

/// The whole page for an owner, with these updates.
fn about_updates(provider: &str, automatic: bool, cx: &mut TestAppContext) -> String {
    let mut stage = Stage::new(cx);
    stage.snapshot("workspace", 2, workspace(true, &[]), cx);
    stage.go("administration/page/updates", cx);
    stage.answer("operations.updates", &updates(provider, automatic), cx);
    let page = stage.page(cx);
    assert!(page.contains("Nobody has found a newer one"), "{page}");
    page
}

#[gpui::test]
fn automatic_updates_are_never_said_to_install_themselves(cx: &mut TestAppContext) {
    let page = about_updates("host", true, cx);
    let words = "only installed when an owner says so";
    assert!(page.contains(words), "{page}");
    assert!(page.contains("AULORA_AUTO_UPDATE"), "{page}");
    assert!(page.contains("Download it"), "{page}");
}

#[gpui::test]
fn updates_that_wait_for_an_owner_say_so(cx: &mut TestAppContext) {
    let page = about_updates("host", false, cx);
    let words = "only downloaded when an owner asks for it";
    assert!(page.contains(words), "{page}");
    assert!(page.contains("AULORA_AUTO_UPDATE"), "{page}");
}

#[gpui::test]
fn coolify_is_never_asked_for_what_it_always_refuses(cx: &mut TestAppContext) {
    let page = about_updates("coolify", false, cx);
    assert!(page.contains("Coolify downloads a new version"), "{page}");
    assert!(page.contains("Look for a new version"), "{page}");
    assert!(!page.contains("Download it"), "{page}");
}

#[gpui::test]
fn a_file_of_a_bot_gets_another_name_with_the_keyboard(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    let manager = [Permission::ManageBots];
    stage.snapshot("workspace", 2, workspace(false, &manager), cx);
    stage.go("administration/bot/b1", cx);
    stage.answer("bots.list", &json!([bot()]), cx);
    let runner = json!({"hosting": true, "online": true, "seenAt": 1});
    stage.answer("bots.runner", &runner, cx);
    stage.answer("bots.revisions", &json!([]), cx);
    let source = json!({
        "revision": revision(2), "env": [],
        "files": [{"path": "start.py", "content": "print(1)"}],
    });
    stage.answer("bots.source", &source, cx);
    let page = stage.page(cx);
    let words = "Whoever has a bot’s token or writes its code can do what the";
    assert!(page.contains(words), "{page}");
    // Before it is known where it may be, nobody reads that it is everywhere or nowhere.
    assert!(!page.contains("In every channel"), "{page}");
    let granted = json!({"grants": "0", "channels": null});
    stage.answer("bots.grants", &granted, cx);
    let page = stage.page(cx);
    assert!(page.contains("In every channel"), "{page}");
    // It can't run like this, and the page says so before anybody deploys it.
    let words = "It starts with main.py, and there is no such file.";
    assert!(page.contains(words), "{page}");
    stage.tab_to("Open: start.py", cx);
    stage.press("enter", cx);
    stage.tab_to("Another name for this file, such as lib/words.ts", cx);
    type_in(stage.window, "main.py", cx);
    stage.press("enter", cx);
    stage.answer("bots.source", &source, cx);
    let name = "bots.save_files";
    stage.wait("the wish", cx, |this, _| !this.left(name).is_empty());
    let args = stage.left(name)[0]["args"].clone();
    assert_eq!(
        args["files"],
        json!([{"path": "main.py", "content": "print(1)"}])
    );
    assert_eq!(args["delete"], json!(["start.py"]));
}

#[gpui::test]
fn whoever_is_in_a_list_is_there_with_their_picture(cx: &mut TestAppContext) {
    let mut stage = Stage::new(cx);
    stage.snapshot("workspace", 2, workspace(true, &[]), cx);
    stage.go("administration/page/members", cx);
    let mut theo = fixtures::person("theo", "Theo", None);
    theo["avatar"] = "f1".into();
    let found = json!({"items": [theo], "next": null});
    stage.answer("people.directory", &found, cx);
    // The name is there at once, for screen readers too. The picture has none of its own.
    assert!(stage.page(cx).contains("Theo. No role"));
    answer_later(&mut stage, "people.by_id", &json!([theo]), cx);
    let about = json!([{"id": "f1", "uploader": "theo", "size": 90, "name": "me",
        "mime": "image/png", "dimensions": null, "blurhash": null, "createdAt": 0,
        "url": "/v2/f1", "thumbnailUrl": null}]);
    stage.answer("attachments.get", &about, cx);
    stage.wait("the picture", cx, |this, _| !this.fetches.is_empty());
    assert!(stage.page(cx).contains("Theo. No role"));
}
