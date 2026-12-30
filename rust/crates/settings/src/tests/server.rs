//! Administration of the server, bots and webhooks.

use aulora_api::{
    administration::{GetEnvironment, Storage, path as administration},
    bots::{Language, Template},
    identity::path as identity,
    transcripts::path as transcription,
};

use super::*;
use crate::words::{RIGHTS, bytes, parse_bytes, right};

fn overview(quota: i64, largest: i64) -> Value {
    let count = json!({"value": 1, "exact": true});
    json!({
        "version": "2.0.0", "apiVersion": 2, "minClientVersion": "2.0.0",
        "recommendedClientVersion": null, "databaseVersion": "17", "schema": 1,
        "counts": {"members": count, "channels": count, "devices": null, "files": null},
        "storage": {"usedBytes": count, "deletedBytes": null, "quotaBytes": quota,
            "maxUploadBytes": largest},
        "backups": {"nightly": true, "last": null, "lastGoodAt": null, "lastCheckedAt": null},
        "jobs": {"queued": 0, "running": 0, "dead": 0},
        "license": {"state": "unlicensed", "tier": null, "licensee": null, "issuedAt": null,
            "expiresAt": null, "note": "", "licenseId": null, "billingModel": null,
            "maskedKey": null, "tags": [], "checkedAt": null, "problem": null},
        "keys": [], "resealing": null, "checks": [], "checkedAt": null,
    })
}

fn updates(phase: &str) -> Value {
    json!({
        "provider": "host", "currentVersion": "2.0.0", "latestVersion": null, "notes": null,
        "phase": phase, "step": null, "error": null, "automatic": false, "checkedAt": null,
        "connected": true, "held": null,
    })
}

#[test]
fn limits_are_read_as_people_write_them() {
    let mut app = App::owner();
    // More than any server takes.
    let overview = overview(0, 1 << 50);
    app.server.insert("administration.overview", overview);
    let page = Page::Storage;
    app.open(&page);
    assert!(app.streams.iter().any(|stream| stream == "administration"));
    assert_eq!(app.field(&page, &Field::LargestUpload).text, "16 GiB");
    app.write(&page, Field::Quota, "plenty");
    app.save(&page);
    assert_eq!(app.count("administration.set_storage"), 0);
    assert!(app.settings.problem(&page).unwrap().contains("25 MB"));

    app.write(&page, Field::Quota, "1.5 TiB");
    assert_eq!(app.settings.problem(&page), None);
    app.save(&page);
    let (_, args) = app.last("administration.set_storage");
    let wanted = json!({"quotaBytes": 3_i64 << 39, "maxUploadBytes": 16_i64 << 30});
    assert_eq!(*args, wanted);
    app.close(&page);
}

#[test]
fn a_size_reads_back_as_it_was() {
    for size in [0, 1, 1023, 1024, 25 << 20, 25_000_000, 16 << 30, i64::MAX] {
        assert_eq!(parse_bytes(&bytes(size)), Some(size), "{size}");
    }
    assert_eq!(parse_bytes(" 25mb "), Some(25_000_000));
    assert_eq!(parse_bytes("0.5 GiB"), Some(512 << 20));
    for bad in ["", "-1", "1 xb", "1.2.3 MB", "99999999999 TB", "."] {
        assert_eq!(parse_bytes(bad), None, "{bad}");
    }
    assert_eq!(bytes(Storage::LARGEST_UPLOAD), "16 GiB");
}

#[test]
fn every_right_that_can_be_given_has_words() {
    let listed = RIGHTS.iter().flat_map(|(_, rights)| rights.iter());
    let listed: Vec<Permission> = listed.map(|(right, _)| *right).collect();
    let mut all = 0;
    for permission in Permission::ALL {
        let retired = Permissions::RETIRED.contains(*permission);
        let times = listed.iter().filter(|one| *one == permission).count();
        assert_eq!(times, usize::from(!retired), "{permission:?}");
        all += times;
    }
    assert_eq!(all, listed.len());
    assert!(!right(Permission::ManageEmoji).is_empty());
}

#[test]
fn a_secret_setting_goes_to_the_server_and_into_no_draft() {
    let mut app = App::owner();
    let secret = json!({"key": "TURN_SECRET", "group": "Calls", "help": "", "default": "",
        "secret": true, "place": "here", "source": "unset", "value": null, "updatedAt": null});
    let environment = json!({"locked": false, "variables": [secret]});
    app.server.insert("administration.environment", environment);
    let page = Page::Variables;
    app.open(&page);
    let value = Secret::new("made-up-made-up");
    app.call(|settings, accounts, now| {
        settings.set_secret(accounts, &page, "TURN_SECRET", &value, now)
    });
    assert!(
        app.body(administration::SETTINGS)
            .contains("made-up-made-up")
    );
    assert_eq!(app.settings.keep(&page), None);
    // An owner's change needs a proof, and goes out again after it.
    app.refuse(administration::SETTINGS, Code::ConfirmRequired);
    app.confirm("owner-owner");
    app.reply(identity::CONFIRM, 200, &Value::Null);
    assert!(
        app.body(administration::SETTINGS)
            .contains("made-up-made-up")
    );
    app.reply(administration::SETTINGS, 200, &Value::Null);
    assert_eq!(app.count("administration.environment"), 2);
    assert!(app.settings.answer(&GetEnvironment {}).value.is_some());
}

#[test]
fn an_update_is_watched_until_it_is_over() {
    let mut app = App::owner();
    app.server
        .insert("operations.updates", updates("downloading"));
    app.open(&Page::Updates);
    let asked = app.count("operations.updates");
    app.pass(5_000);
    assert_eq!(app.count("operations.updates"), asked + 1);
    app.server.insert("operations.updates", updates("ready"));
    app.pass(5_000);
    assert_eq!(app.count("operations.updates"), asked + 2);
    app.pass(60_000);
    assert_eq!(app.count("operations.updates"), asked + 2);
}

#[test]
fn an_owner_who_is_none_any_more_sees_nothing_of_the_server() {
    let mut app = App::owner();
    app.server
        .insert("administration.overview", overview(0, 1 << 30));
    let page = Page::Storage;
    app.open(&page);
    app.write(&page, Field::Quota, "2 GiB");
    let question = aulora_api::administration::GetOverview {};
    assert!(app.settings.answer(&question).value.is_some());
    // Before the workspace says so, the stream is closed.
    app.hear(Server::Closed {
        stream: "administration".into(),
        error: failure(Code::Denied),
    });
    assert!(matches!(&app.says[..], [Say::Lost { .. }]));
    app.allowed(&[]);
    assert!(app.settings.answer(&question).value.is_none());
}

#[test]
fn a_webhook_shows_its_whole_address_once() {
    let mut app = App::new();
    let mut channel = fixtures::channel("c", "text", 0);
    channel["permissions"] = rights(&[Permission::ManageWebhooks]);
    app.workspace = fixtures::workspace(&[], &[channel]);
    app.welcome();
    app.belongs();
    app.server
        .insert("webhooks.list", json!({"items": [], "next": null}));
    // The right comes from the channel, and not from the workspace.
    app.open(&Page::Webhooks);
    assert_eq!(app.count("webhooks.list"), 1);
    app.call(|settings, accounts, now| settings.create_webhook(accounts, id("c"), "Builds", now));
    let (_, args) = app.last("webhooks.create");
    let token = args["token"].as_str().unwrap().to_owned();
    assert!(aulora_api::bots::is_secret(&token, "awh_"));
    app.done("webhooks.create", json!("w1"));
    let shown = app.settings.revealed(&Page::Webhooks).unwrap();
    let address = format!("https://chat.example.org/api/webhooks/w1/{token}");
    assert_eq!(shown.texts, [Secret::new(address)]);
}

#[test]
fn whoever_tries_again_without_an_answer_gets_one_webhook() {
    let mut app = App::new();
    let mut channel = fixtures::channel("c", "text", 0);
    channel["permissions"] = rights(&[Permission::ManageWebhooks]);
    app.workspace = fixtures::workspace(&[], &[channel]);
    app.welcome();
    app.belongs();
    app.server
        .insert("webhooks.list", json!({"items": [], "next": null}));
    app.open(&Page::Webhooks);
    let make = |app: &mut App| {
        app.call(|settings, accounts, now| {
            settings.create_webhook(accounts, id("c"), "Builds", now)
        });
        let (op, args) = app.last("webhooks.create");
        (op.to_owned(), args.clone())
    };
    let first = make(&mut app);
    for _ in 0..6 {
        app.fail("webhooks.create", Code::Unavailable);
    }
    let problem = app.settings.problem(&Page::Webhooks).unwrap();
    assert!(problem.contains("may have worked"));
    // The same address too, or the server would take it for another one.
    assert_eq!(make(&mut app), first);
    app.done("webhooks.create", json!("w1"));
    assert!(app.settings.revealed(&Page::Webhooks).is_some());
    let (op, args) = make(&mut app);
    assert!(op != first.0 && args["token"] != first.1["token"]);
}

fn bot(deployed: Option<i64>) -> Value {
    json!({
        "id": "b1", "user": "bot-user", "name": "Weather", "description": null,
        "language": "python", "enabled": true, "grants": "0", "limitedTo": null,
        "tokenHint": null, "createdBy": "mira", "createdAt": START, "revision": 3,
        "deployed": deployed, "status": "running", "statusMessage": null, "statusAt": START,
    })
}

/// Whoever takes over what runs has to read all of it, and not what is different about it.
#[test]
fn the_revision_that_runs_stands_alone() {
    let mut app = App::member(false, &[Permission::ManageBots]);
    let runner = json!({"hosting": true, "online": true, "seenAt": START});
    app.server.insert("bots.runner", runner);
    app.server.insert("bots.list", json!([bot(Some(1))]));
    app.open(&Page::Revision(id("b1"), 1));
    assert!(app.settings.comparison(&id("b1"), 1).is_none());
    has_code(&mut app, 1);
    let found = app.settings.comparison(&id("b1"), 1).unwrap();
    assert!(found.next.revision.revision == 1 && found.runs.is_none());
}

/// The server answers a question about the code of this revision.
fn has_code(app: &mut App, revision: i64) {
    let wanted = format!("\"revision\":{revision}");
    let mut waiting = app.waiting.iter();
    let own = waiting.position(|(_, name, body)| name == "bots.source" && body.contains(&wanted));
    let (ticket, ..) = app.waiting.remove(own.unwrap());
    let source = json!({
        "revision": {
            "revision": revision, "language": "python", "by": "mira", "mcp": true, "at": START,
        },
        "files": [{"path": "main.py", "content": format!("print({revision})")}],
        "env": [],
    });
    app.replied(ticket, 200, source.to_string());
    app.settle();
}

#[test]
fn nobody_approves_code_beside_something_that_does_not_run() {
    let mut app = App::member(false, &[Permission::ManageBots]);
    let runner = json!({"hosting": true, "online": true, "seenAt": START});
    app.server.insert("bots.runner", runner);
    app.server.insert("bots.list", json!([bot(Some(1))]));
    app.open(&Page::Revision(id("b1"), 2));
    let compared = |app: &App| {
        let found = app.settings.comparison(&id("b1"), 2)?;
        let runs = found.runs.map(|runs| runs.revision.revision);
        Some((found.next.revision.revision, runs))
    };
    // Half of it is nothing.
    has_code(&mut app, 2);
    assert_eq!(compared(&app), None);
    has_code(&mut app, 1);
    assert_eq!(compared(&app), Some((2, Some(1))));

    // Somebody else deploys another one meanwhile.
    app.server.insert("bots.list", json!([bot(Some(3))]));
    app.hear(Server::Snapshot {
        stream: "bots".into(),
        head: 1,
        data: json!({"bots": [], "runner": {"hosting": true, "online": true, "seenAt": null}}),
    });
    assert_eq!(compared(&app), None);
    has_code(&mut app, 3);
    assert_eq!(compared(&app), Some((2, Some(3))));

    app.allowed(&[]);
    assert_eq!(compared(&app), None);
}

#[test]
fn a_new_bot_begins_as_someone_chose() {
    let mut app = App::owner();
    app.open(&Page::Bots);
    let new = NewBot {
        name: "Weather".into(),
        about: "  ".into(),
        language: Language::Python,
        template: Template::Blank,
    };
    app.call(|settings, accounts, now| settings.create_bot(accounts, new, now));
    let (_, args) = app.last("bots.create");
    let wanted = json!({
        "name": "Weather", "description": null, "language": "python", "template": "blank",
    });
    assert_eq!(*args, wanted);
    app.done("bots.create", json!("b1"));
    let page = Page::Bot(id("b1"));
    assert_eq!(app.says, [Say::Made { page }]);
}

fn transcripts(style: &str) -> Value {
    json!({
        "provider": "openai_compatible", "baseUrl": "https://llm.example.org/v1", "model": "small",
        "language": null, "style": style, "retentionDays": 30, "addressProblem": null,
        "hasKey": true,
        "service": {"installed": true, "ready": false, "model": "m", "modelStatus": "downloading",
            "progress": 10, "error": null},
    })
}

/// Whoever manages transcripts, on their page.
fn keeper() -> App {
    let mut app = App::member(false, &[Permission::ManageTranscription]);
    app.server.insert("transcripts.settings", transcripts(""));
    app.open(&Page::Transcripts);
    app
}

#[test]
fn a_key_for_summaries_goes_only_to_the_server() {
    let page = Page::Transcripts;
    let mut app = keeper();
    app.write(&page, Field::Style, "short");
    let key = Secret::new("made-up-made-up");
    app.call(|settings, accounts, now| settings.save_transcripts(accounts, Some(&key), now));
    let path = transcription::SETTINGS;
    let sent: Value = serde_json::from_str(app.body(path)).unwrap();
    // Nothing that nobody has touched.
    assert_eq!(
        (&sent["key"], &sent["style"]),
        (&json!("made-up-made-up"), &json!("short"))
    );
    assert!(sent["model"].is_null() && sent["retentionDays"].is_null());
    assert!(!app.settings.keep(&page).unwrap().contains("made-up"));
    // The server wants to know first that it's really them, and gets it again after that.
    app.refuse(path, Code::ConfirmRequired);
    app.confirm("owner-owner");
    app.reply(identity::CONFIRM, 200, &Value::Null);
    assert!(app.body(path).contains("made-up-made-up"));
    app.server
        .insert("transcripts.settings", transcripts("short"));
    app.reply(path, 200, &Value::Null);
    assert!(!app.settings.is_changed(&page));
    // Without a key and a change nothing goes out.
    app.call(|settings, accounts, now| settings.save_transcripts(accounts, None, now));
    assert_eq!(app.count(path), 2);
}

#[test]
fn the_service_is_tried_with_what_is_typed() {
    let page = Page::Transcripts;
    let mut app = keeper();
    app.write(&page, Field::Provider, "openrouter");
    app.write(&page, Field::Model, " large ");
    app.call(|settings, accounts, now| settings.test_transcripts(accounts, None, now));
    let sent: Value = serde_json::from_str(app.body(transcription::TEST)).unwrap();
    let wanted = json!({
        "provider": "openrouter", "baseUrl": "https://openrouter.ai/api/v1", "key": null,
        "model": "large",
    });
    assert_eq!(sent, wanted);
    app.reply(transcription::TEST, 200, &Value::Null);
    let text = "The service answers.".to_owned();
    assert!(app.says.contains(&Say::Tell {
        page: page.clone(),
        text
    }));
    // Trying saves nothing.
    assert!(app.settings.is_changed(&page));
    app.call(Settings::forget_transcripts_key);
    let sent: Value = serde_json::from_str(app.body(transcription::SETTINGS)).unwrap();
    assert_eq!(
        (&sent["key"], &sent["provider"]),
        (&json!(""), &Value::Null)
    );
}

#[test]
fn settings_of_transcripts_follow_the_server_while_someone_looks() {
    let page = Page::Transcripts;
    let mut app = keeper();
    app.write(&page, Field::KeptDays, "4000");
    app.save(&page);
    assert!(app.settings.problem(&page).unwrap().contains("0 to 3650"));
    app.write(&page, Field::Style, "short");
    let asked = app.count("transcripts.settings");
    app.server
        .insert("transcripts.settings", transcripts("long"));
    app.pass(5_000);
    assert_eq!(app.count("transcripts.settings"), asked + 1);
    let written = app.field(&page, &Field::Style);
    assert_eq!(
        (&*written.text, written.meanwhile.as_deref()),
        ("short", Some("long"))
    );
    app.write(&page, Field::KeptDays, "0");
    let key = Secret::new("made-up-made-up");
    app.call(|settings, accounts, now| settings.save_transcripts(accounts, Some(&key), now));
    assert_eq!(app.count(transcription::SETTINGS), 0);
    assert!(
        app.settings
            .problem(&page)
            .unwrap()
            .contains("Somebody else")
    );

    // The right is gone, and the words come back.
    app.allowed(&[]);
    let lost = app.says.iter().any(|say| match say {
        Say::Lost { words, .. } => words.iter().any(|one| one.text == "short"),
        _ => false,
    });
    assert!(lost, "{:?}", app.says);
    let question = aulora_api::transcripts::GetTranscriptionSettings {};
    assert!(app.settings.answer(&question).value.is_none());
}

/// What the server says about the newest code of the bot.
fn code_of(files: &[(&str, &str)]) -> Value {
    code_at(3, files)
}

fn code_at(revision: i64, files: &[(&str, &str)]) -> Value {
    let files: Vec<Value> = files
        .iter()
        .map(|(path, content)| json!({"path": path, "content": content}))
        .collect();
    json!({
        "revision": {
            "revision": revision, "language": "python", "by": "mira", "mcp": false, "at": START,
        },
        "files": files, "env": [],
    })
}

/// Somebody who has the page of a bot open, with one file.
fn coder(content: &str) -> (App, Page) {
    let mut app = App::member(false, &[Permission::ManageBots]);
    app.server.insert("bots.list", json!([bot(None)]));
    let runner = json!({"hosting": true, "online": true, "seenAt": START});
    app.server.insert("bots.runner", runner);
    app.server.insert("bots.revisions", json!([]));
    app.server.insert("bots.logs", json!([]));
    let code = code_of(&[("main.py", content)]);
    app.server.insert("bots.source", code);
    let page = Page::Bot(id("b1"));
    app.open(&page);
    (app, page)
}

#[test]
fn the_text_from_before_is_a_change_once_another_one_is_saved() {
    let (mut app, page) = coder("old");
    let file = Field::File("main.py".into());
    let sent = |app: &App| app.last("bots.save_files").1.clone();
    app.write(&page, file.clone(), "new");
    app.save(&page);
    assert_eq!(sent(&app)["base"], 3);
    // They take it back before the server has answered.
    app.write(&page, file.clone(), "old");
    app.server
        .insert("bots.source", code_at(4, &[("main.py", "new")]));
    app.done("bots.save_files", json!(4));
    let written = app.field(&page, &file);
    assert_eq!((&*written.text, written.changed), ("old", true));
    assert_eq!(written.meanwhile, None);
    app.save(&page);
    let args = sent(&app);
    assert_eq!(
        args["files"],
        json!([{"path": "main.py", "content": "old"}])
    );
    assert_eq!(args["base"], 4);
    app.server
        .insert("bots.source", code_at(5, &[("main.py", "old")]));
    app.done("bots.save_files", json!(5));
    assert!(!app.settings.is_changed(&page));

    // If the first one didn't work, nothing is left to save.
    app.write(&page, file.clone(), "new");
    app.save(&page);
    app.write(&page, file, "old");
    app.fail("bots.save_files", Code::Invalid);
    assert!(!app.settings.is_changed(&page));
}

#[test]
fn a_file_that_somebody_else_saved_first_is_not_lost() {
    let (mut app, page) = coder("old");
    let file = Field::File("main.py".into());
    app.write(&page, file.clone(), "mine");
    app.save(&page);
    // The next text waits until that one is there, or it would lose to it.
    app.write(&page, file.clone(), "mine too");
    app.save(&page);
    assert_eq!(app.count("bots.save_files"), 1);
    let problem = app.settings.problem(&page).unwrap();
    assert!(problem.contains("Wait until"), "{problem}");
    app.server
        .insert("bots.source", code_at(4, &[("main.py", "theirs")]));
    app.fail("bots.save_files", Code::Conflict);
    let written = app.field(&page, &file);
    assert_eq!(
        (&*written.text, written.meanwhile.as_deref()),
        ("mine too", Some("theirs"))
    );
    app.save(&page);
    assert_eq!(app.count("bots.save_files"), 1);
    let account = app.accounts.account(app.number).unwrap();
    app.settings.insist(account, &page, &file);
    app.save(&page);
    let (_, args) = app.last("bots.save_files");
    assert_eq!(args["base"], 4);
}

#[test]
fn a_file_gets_another_name_with_its_newest_text() {
    let mut app = App::member(false, &[Permission::ManageBots]);
    app.server.insert("bots.list", json!([bot(None)]));
    let runner = json!({"hosting": true, "online": true, "seenAt": START});
    app.server.insert("bots.runner", runner);
    app.server.insert("bots.revisions", json!([]));
    app.server.insert("bots.logs", json!([]));
    app.server
        .insert("bots.source", code_of(&[("main.py", "old"), ("b.py", "b")]));
    let page = Page::Bot(id("b1"));
    app.open(&page);
    let rename = |app: &mut App, from: &str, to: &str| {
        app.call(|settings, accounts, now| {
            settings.rename_file(accounts, &id("b1"), from, to, now)
        });
    };
    // Somebody else has saved it meanwhile. Their text isn't lost.
    app.server
        .insert("bots.source", code_of(&[("main.py", "new"), ("b.py", "b")]));
    rename(&mut app, "main.py", "lib/start.py");
    let (_, args) = app.last("bots.save_files");
    assert_eq!(
        args["files"],
        json!([{"path": "lib/start.py", "content": "new"}])
    );
    assert_eq!(args["delete"], json!(["main.py"]));
    app.done("bots.save_files", json!(4));

    for (from, to, why) in [
        ("main.py", "b.py", "there already"),
        ("gone.py", "c.py", "isn’t there any more"),
        ("main.py", "../up.py", "A path is relative"),
    ] {
        rename(&mut app, from, to);
        let problem = app.settings.problem(&page).unwrap();
        assert!(problem.contains(why), "{problem}");
    }
    // A new file never takes the place of one that is there.
    app.call(|settings, accounts, now| settings.add_file(accounts, &id("b1"), "b.py", now));
    let problem = app.settings.problem(&page).unwrap();
    assert!(problem.contains("there already"), "{problem}");
    // Words that aren't saved would stay behind.
    app.write(&page, Field::File("main.py".into()), "mine");
    rename(&mut app, "main.py", "c.py");
    let problem = app.settings.problem(&page).unwrap();
    assert!(problem.contains("Save your changes"), "{problem}");
    assert_eq!(app.count("bots.save_files"), 1);

    app.call(|settings, accounts, now| settings.add_file(accounts, &id("b1"), "c.py", now));
    let (_, args) = app.last("bots.save_files");
    assert_eq!(args["files"], json!([{"path": "c.py", "content": ""}]));
    assert_eq!(args["delete"], json!([]));
}
