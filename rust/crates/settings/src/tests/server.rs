//! Administration of the server, bots and webhooks.

use aulora_api::{
    administration::{GetEnvironment, Storage, path as administration},
    bots::{Language, Template},
    identity::path,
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
    app.reply(path::CONFIRM, 200, &Value::Null);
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
    app.server.insert("webhooks.list", json!([]));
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

fn bot(deployed: Option<i64>) -> Value {
    json!({
        "id": "b1", "user": "bot-user", "name": "Weather", "description": null,
        "language": "python", "enabled": true, "grants": "0", "channels": null,
        "tokenHint": null, "createdBy": "mira", "createdAt": START, "revision": 3,
        "deployed": deployed, "status": "running", "statusMessage": null, "statusAt": START,
    })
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
