//! The 200 decisions that 1.x made on Identity-100, asked again after a move of
//! the same accounts. `rust/m0c/identity.ts` is where the roles and overrides
//! come from, and `rust/evidence/m0c` has the accounts and the answers.
use crate::{
    content::{self, overwrite},
    export::{Export, Root},
    support::KEY,
    world::{World, rehearsal},
};
use aulora_api::{
    Id, Query,
    access::{Explain, Explanation, Permission, Scope},
};
use aulora_backend::{Env, query};
use serde_json::{Value, json};

const EVIDENCE: &str = include_str!("../../../evidence/m0c/diagnostic/runs.json");
const ISSUER: &str = "https://oidc.example.test";
const ADMINISTRATOR: i64 = 1 << 22;
const VIEW: i64 = 1;
const SEND: i64 = 4096;

fn name(number: u64) -> String {
    format!("user{number:03}")
}

fn accounts(export: &mut Export, accounts: &[Value]) {
    for account in accounts {
        let id = account["id"].as_str().unwrap();
        let state = account["factorState"].as_str().unwrap();
        let email = account["email"].as_str().unwrap();
        let enabled = json!({"twoFactorEnabled": state == "verified"});
        content::user(export, id, email, enabled);
        let login = format!("login-{id}");
        match account["subject"].as_str() {
            Some(subject) => content::account(export, &login, id, "oidc", subject),
            None => content::account(export, &login, id, "credential", id),
        }
        if state != "disabled" {
            // An old row has no flag, which counts as confirmed.
            let verified = if account["source_legacy"] == true {
                Value::Null
            } else {
                json!(state == "verified")
            };
            let extra = json!({
                "verified": verified, "failedVerificationCount": account["failures"],
                "lockedUntil": account["lockedUntil"],
            });
            content::factor(export, &format!("factor-{id}"), id, extra);
        }
        if account["member"] == true {
            let roles = account["roles"].as_array().unwrap();
            let roles: Vec<&str> = roles.iter().filter_map(Value::as_str).collect();
            content::member(export, &format!("member-{id}"), id, &roles);
        }
        for (number, ban) in account["bans"].as_array().unwrap().iter().enumerate() {
            let mut row = json!({"userId": id, "actorId": "user001", "at": ban["at"]});
            for field in ["reason", "expiresAt"] {
                if !ban[field].is_null() {
                    row[field] = ban[field].clone();
                }
            }
            export.row("bans", &format!("ban-{id}-{number}"), row);
        }
    }
}

/// `resources` in `identity.ts`, with the same arguments as `seed.py`.
fn resources(export: &mut Export) {
    content::role(export, "everyone1", Some("@everyone"), 0, VIEW);
    content::role(export, "moderator1", Some("moderator"), 1, 4);
    // Without a key, so its own ID is its name.
    content::role(export, "administrator", None, 2, ADMINISTRATOR);
    let denied: Vec<String> = (23..43).map(name).collect();
    let mut category = vec![
        overwrite("role", "moderator", ADMINISTRATOR | SEND, 0),
        overwrite("member", "user021", ADMINISTRATOR, 0),
        overwrite("role", "@everyone", 0, SEND),
    ];
    category.extend(denied.iter().map(|id| overwrite("member", id, SEND, 0)));
    let row = json!({"name": "Category", "position": 0.0, "overrides": category});
    export.row("categories", "category", row);
    let mut channel = vec![
        overwrite("member", "user003", 0, SEND),
        overwrite("member", "user004", 0, SEND),
        overwrite("member", "user060", SEND, 0),
        overwrite("member", "user022", ADMINISTRATOR, 0),
        overwrite("member", "user043", 0, VIEW),
    ];
    channel.extend(denied.iter().map(|id| overwrite("member", id, 0, SEND)));
    export.row(
        "channels",
        "channel",
        json!({
            "kind": "text", "categoryId": "category", "archived": false, "overrides": channel,
            "nameCiphertext": Root::key(KEY).seal("1", "channel.name", "", "channel"),
        }),
    );
    export.row(
        "channels",
        "restricted",
        json!({
            "kind": "text", "private": true, "categoryId": "deleted", "archived": false,
            "overrides": [
                overwrite("role", "moderator", ADMINISTRATOR, VIEW),
                overwrite("member", "user023", 0, VIEW),
            ],
        }),
    );
    for number in (3..24).filter(|n| *n != 20).chain([81]) {
        let row = json!({"channelId": "restricted", "userId": name(number), "joinedAt": 0.0});
        export.row("channelMembers", &format!("seat{number}"), row);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn all_200_decisions_survive_the_move() {
    let Some(mut world) = World::new().await else {
        return;
    };
    let evidence: Value = serde_json::from_str(EVIDENCE).unwrap();
    let run = &evidence[0];
    let mut answers = run["answers"].as_array().unwrap().clone();
    assert_eq!(answers.len(), 200);
    answers.sort_by_key(|answer| answer["source"].as_i64());

    let mut export = Export::empty();
    export.providers = json!([
        {"id": "oidc", "type": "oidc", "displayName": "Ridgeline", "issuer": ISSUER},
    ]);
    accounts(&mut export, run["target"]["accounts"].as_array().unwrap());
    resources(&mut export);
    content::server(&mut export, &["user001", "user002"]);
    content::keys(&mut export);
    let digest = export.write(&world.directory);
    world.at(answers[0]["source"].as_i64().unwrap());
    let recorded = content::fixtures();
    world.settings.env = Env::new([
        ("AULORA_ENCRYPTION_KEY", KEY),
        (
            "BETTER_AUTH_SECRET",
            recorded["factor"]["authSecret"].as_str().unwrap(),
        ),
        ("OIDC_ISSUER", ISSUER),
        (
            "OIDC_DISCOVERY_URL",
            "https://oidc.example.test/.well-known/openid-configuration",
        ),
        ("OIDC_CLIENT_ID", "synthetic"),
        ("OIDC_CLIENT_SECRET", "synthetic"),
        ("AULORA_OPEN_REHEARSAL", "1"),
    ]);

    world.import(&rehearsal(&digest)).await.unwrap();
    // The comparison with the second model of 1.x finds nothing either.
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    assert_eq!(report.rejected(), 0);
    assert_eq!(report.of_kind("changed").count(), 0);
    assert_eq!(report.of_kind("expected").count(), 0, "{report}");
    for (table, count) in [
        ("accounts", 100),
        ("accounts WHERE password_hash IS NOT NULL", 60),
        ("logins", 40),
        ("members", 77),
        ("members WHERE owner", 2),
        ("bans", 21),
        ("factors WHERE state = 'verified'", 10),
        ("factors WHERE state = 'pending'", 1),
        ("factors WHERE failures = 5 AND locked_until IS NOT NULL", 1),
        ("sessions", 0),
    ] {
        assert_eq!(world.count(table).await, count, "{table}");
    }

    // An administrator who is also in the private channel, so that they may
    // ask about everyone everywhere.
    let server = world.serve().await.unwrap();
    let administrator = server.caller("user003").await;
    for answer in &answers {
        world.at(answer["source"].as_i64().unwrap());
        let case = &answer["case"];
        let group = case["group"].as_str().unwrap();
        let channel = match group {
            "override" => Some("channel"),
            "private" => Some("restricted"),
            // The first 20 files are in the public channel.
            "attachment" if case["resource"].as_u64().unwrap() < 20 => Some("channel"),
            "attachment" => Some("restricted"),
            _ => None,
        };
        let question = Explain {
            user: Id::new(name(case["user"].as_u64().unwrap())),
            scope: match channel {
                Some(id) => Scope::Channel(Id::new(id).unwrap()),
                None => Scope::Workspace,
            },
        };
        let question = serde_json::to_value(question).unwrap();
        let told = query(&server.state, &administrator, Explain::NAME, question)
            .await
            .unwrap();
        let told: Explanation = serde_json::from_value(told).unwrap();
        let views = told.visible && told.permissions.has(Permission::ViewChannel);
        let allow = match group {
            "role" => told.permissions.has(Permission::ManageRoles),
            "override" => told.visible && told.permissions.has(Permission::SendMessages),
            "private" => views,
            "attachment" => views && !told.banned,
            "ban" => !told.banned,
            other => panic!("unknown group {other}"),
        };
        assert_eq!(answer["allow"], allow, "{case} {told:?}");
    }
    world.close().await;
}
