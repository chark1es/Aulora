//! What becomes of each row: stored, left behind with a reason, or rejected.
use crate::{
    content::{self, LOG, workspace},
    export::{ACCOUNT, Export, Root, TWO_FACTOR, USER},
    support::KEY,
    world::{World, real, rehearsal},
};
use aulora_backend::import::Report;
use serde_json::json;

fn reasons(report: &Report, kind: &str, table: &str) -> Vec<(String, String)> {
    report
        .of_kind(kind)
        .filter(|note| note.table == table)
        .map(|note| (note.id.clone(), note.message.clone()))
        .collect()
}

#[track_caller]
fn has(report: &Report, kind: &str, table: &str, id: &str, part: &str) {
    let found = reasons(report, kind, table);
    assert!(
        found
            .iter()
            .any(|(row, why)| row == id && why.contains(part)),
        "{kind} {table} {id}: {found:?}"
    );
}

async fn moved(world: &World, export: &Export) -> Report {
    let digest = export.write(&world.directory);
    world.import(&real(&digest)).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_whole_workspace_moves_and_every_row_is_accounted_for() {
    let Some(world) = World::new().await else {
        return;
    };
    let report = moved(&world, &workspace()).await;
    for table in &report.tables {
        let counted = table.stored + table.passed + table.left + table.rejected;
        assert_eq!(counted, table.rows, "{table:?}");
        assert_eq!(table.rejected, 0, "{table:?}");
    }
    let of = |feature: &str, name: &str| {
        let mut tables = report.tables.iter();
        let found = tables.find(|t| (t.feature.as_str(), t.table.as_str()) == (feature, name));
        found.unwrap().clone()
    };
    assert_eq!(of("access", "auditLog").stored, LOG as u64);
    assert_eq!(of("identity", USER).stored, 6);

    // Leftovers of a sign-up and a deletion that were cut short.
    has(&report, "left", ACCOUNT, "a6", "gone");
    has(&report, "left", "members", "m5", "gone");
    has(&report, "left", "channelMembers", "cm5", "already");
    has(&report, "left", "channelMembers", "cm6", "gone");
    has(&report, "left", "channelMembers", "cm7", "gone");
    has(&report, "left", "inviteRedemptions", "ir2", "gone");
    has(&report, "left", "encryptionKeys", "key0", "nothing");
    has(&report, "unresolved", "channels", "c3", "deleted-category");
    has(&report, "unresolved", "bots", "b1", "deleted-channel");
    has(&report, "unresolved", "members", "m2", "long-gone");
    has(&report, "unresolved", "categories", "k1", "deleted");
    assert_eq!(of("identity", "envOverrides").passed, 5);
    let behind = report
        .behind
        .iter()
        .find(|t| t.table.ends_with("/session"))
        .unwrap();
    assert_eq!((behind.rows, behind.why.is_empty()), (1, false));

    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    assert_eq!(report.of_kind("changed").count(), 0, "{report}");
    assert_eq!(report.compared.len(), 6);

    // Nobody is signed in, and nothing waits to be sent.
    for table in [
        "sessions",
        "jobs",
        "stream_events",
        "receipts",
        "email_proofs",
    ] {
        assert_eq!(world.count(table).await, 0, "{table}");
    }
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_stored_rows_say_what_1x_said() {
    let Some(world) = World::new().await else {
        return;
    };
    moved(&world, &workspace()).await;
    for expected in [
        "accounts WHERE user_id = 'mira' AND email = 'mira@example.com'
            AND email_verified_at IS NULL AND password_hash IS NOT NULL",
        "accounts WHERE user_id = 'owner' AND email_verified_at IS NOT NULL",
        "addresses WHERE user_id = 'mira' AND email = 'mira@example.com' AND NOT verified",
        "addresses WHERE user_id = 'owner' AND verified",
        "logins WHERE user_id = 'sam' AND issuer = 'https://sso.example.test/realm'
            AND subject = 'sso-4712' AND provider = 'oidc'",
        "factors WHERE account = 'mira' AND state = 'verified' AND failures = 2",
        "factors WHERE account = 'ada' AND state = 'pending'",
        "setup WHERE owner_id = 'owner' AND claimed_at IS NOT NULL AND token_hash IS NULL",
        "workspace WHERE id = 'server1' AND settings->>'auditDays' = '90'
            AND settings->'addons' = '[\"kanban\", \"github\"]' AND settings->>'maxCallParticipants' = '12'
            AND settings->'allowedEmailDomains' = '[\"example.com\"]'
            AND settings->>'videoEnabled' = 'false' AND settings->>'voiceEnabled' = 'true'
            AND settings->>'pipVideoEnabled' = 'false'
            AND settings->>'videoReductionEnabled' = 'true'",
        "sign_in_methods WHERE method = 'google' AND NOT enabled",
        "mail_settings WHERE host = 'mail.example.com' AND port = 465 AND tls = 'implicit'
            AND password_sealed IS NOT NULL",
        // An owner without a membership row.
        "members WHERE user_id = 'theo' AND owner",
        "members WHERE user_id = 'mira' AND nickname = 'Mi' AND timeout_until IS NOT NULL",
        "members WHERE user_id = 'bot_b1' AND bot_grants = 4097 AND bot_scoped",
        "bot_channels WHERE user_id = 'bot_b1' AND channel_id = 'c1'",
        "roles WHERE id = 'everyone' AND position = 0",
        "member_roles WHERE user_id = 'sam' AND role_id = 'r2'",
        "channels WHERE id = 'c3' AND category_id IS NULL AND private",
        // A grant always won over a denial for the same target.
        "overrides WHERE category_id = 'k1' AND role_id = 'r1' AND allow = 1 AND deny = 0",
        "overrides WHERE channel_id = 'c2' AND user_id = 'mira'
            AND allow = 135168 AND deny = 2097152",
        // The longest of three bans, and one of someone who is gone.
        "bans WHERE user_id = 'half' AND expires_at IS NULL AND reason = 'ban2'",
        "users WHERE id = 'deleted' AND disabled_at IS NOT NULL",
        "channel_preferences WHERE user_id = 'mira' AND channel_id = 'c4' AND pinned_at = 3",
        "channel_preferences WHERE user_id = 'mira' AND channel_id = 'c1' AND hidden",
        "invites WHERE id = 'i2' AND kind = 'email' AND email = 'new@example.com'
            AND mail_state = 'sent'",
        "invites WHERE id = 'i1' AND kind = 'link' AND max_uses = 0 AND uses = 3",
        "audit_log WHERE id = 'log00000' AND actor IS NULL
            AND metadata = '{\"number\": 0, \"by\": \"setup:anonymous\"}'",
        "audit_log WHERE id = 'log01202' AND actor = 'owner' AND at = 1202",
        "encryption_keys WHERE version = '2' AND status = 'active' AND key_check IS NOT NULL",
        "encryption_keys WHERE version = '1' AND status = 'retired' AND key_check IS NOT NULL
            AND retired_at = to_timestamp(2)",
    ] {
        assert_eq!(world.count(expected).await, 1, "{expected}");
    }
    assert_eq!(world.count("members").await, 5);
    assert_eq!(world.count("overrides").await, 4);
    // The one name that 1.x had left open is sealed now, and the others are as
    // they were.
    let sealed = "channels WHERE name LIKE 'aulora-sse-v1.";
    assert_eq!(world.count(&format!("{sealed}1.%'")).await, 3);
    assert_eq!(world.count(&format!("{sealed}2.%' AND id = 'c5'")).await, 1);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn damaged_rows_are_named_and_stop_the_move() {
    let Some(world) = World::new().await else {
        return;
    };
    let mut export = workspace();
    // The same row twice, an account with a taken address, and what isn't one.
    export.line("roles", &export.line_of("roles", "r1"));
    content::user(&mut export, "copy", "THEO@example.com", json!({}));
    content::account(&mut export, "a7", "copy", "credential", "copy");
    export.line("roles", "{ this isn't JSON");
    export.line("roles", r#"{"name":"nameless"}"#);
    export.row("roles", "r8", json!({"name": "Half a role"}));
    export.row(
        "roles",
        "r9",
        json!({
            "name": "Private text", "position": "private text", "permissions": 0,
            "hoisted": false, "mentionable": false,
        }),
    );
    export.change("channels", "c2", |row| row["kind"] = "hologram".into());
    export.change("invites", "i1", |row| row["code"] = "not a digest".into());
    content::factor(&mut export, "t3", "mira", json!({"verified": true}));
    content::account(&mut export, "a8", "theo", "github", "4711");
    content::account(&mut export, "a9", "mira", "credential", "mira");
    let report = moved(&world, &export).await;

    let roles = reasons(&report, "rejected", "roles");
    assert_eq!(roles.len(), 5, "{roles:?}");
    has(&report, "rejected", "roles", "r1#4", "twice");
    has(&report, "rejected", "roles", "line 5#5", "JSON");
    has(&report, "rejected", "roles", "line 6#6", "no ID");
    has(
        &report,
        "rejected",
        "roles",
        "r8",
        "missing field `position`",
    );
    has(&report, "rejected", "roles", "r9", "wrong type");
    // A reason never quotes what the row says.
    assert!(!report.to_string().contains("private text"));
    has(&report, "rejected", USER, "copy", "theo has the same");
    has(&report, "left", ACCOUNT, "a7", "gone");
    has(&report, "rejected", "channels", "c2", "channels_kind_check");
    has(&report, "rejected", "invites", "i1", "digest");
    has(&report, "rejected", TWO_FACTOR, "t3", "two second factors");
    has(&report, "rejected", ACCOUNT, "a8", "twice");
    has(&report, "rejected", ACCOUNT, "a9", "two passwords");
    // One bad row takes no good one with it.
    assert_eq!(world.count("roles").await, 3);
    assert_eq!(world.count("channels").await, 4);

    // Accepting the rows doesn't make up for what someone lost.
    let report = world.verify(report.rejected()).await.unwrap();
    assert!(!report.verified);
    assert_eq!(report.blocking().len(), 1, "{report}");
    let mut changed = report.of_kind("changed").map(|note| note.id.as_str());
    assert!(changed.any(|id| id == "copy"), "{report}");
    assert!(world.serve().await.is_err());
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rejected_rows_count_only_with_the_operators_word() {
    let Some(world) = World::new().await else {
        return;
    };
    let mut export = workspace();
    export.change("invites", "i1", |row| row["code"] = "not a digest".into());
    let report = moved(&world, &export).await;
    assert_eq!(report.rejected(), 1);
    for accepted in [0, 2] {
        let report = world.verify(accepted).await.unwrap();
        assert!(!report.verified, "{accepted}");
        assert!(world.serve().await.is_err());
    }
    let report = world.verify(1).await.unwrap();
    assert!(report.verified, "{report}");
    world.serve().await.unwrap();
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn verification_notices_every_kind_of_change() {
    let Some(world) = World::new().await else {
        return;
    };
    moved(&world, &workspace()).await;
    assert!(world.verify(0).await.unwrap().verified);
    for (change, undo, kind) in [
        (
            "UPDATE accounts SET name = name || '!' WHERE user_id = 'sam'",
            "UPDATE accounts SET name = left(name, -1) WHERE user_id = 'sam'",
            "difference",
        ),
        (
            "UPDATE members SET owner = true WHERE user_id = 'mira'",
            "UPDATE members SET owner = false WHERE user_id = 'mira'",
            "changed",
        ),
        (
            "INSERT INTO member_roles VALUES ('mira', 'r2')",
            "DELETE FROM member_roles WHERE user_id = 'mira' AND role_id = 'r2'",
            "changed",
        ),
        (
            "INSERT INTO channel_members VALUES ('c3', 'sam', 1)",
            "DELETE FROM channel_members WHERE channel_id = 'c3' AND user_id = 'sam'",
            "changed",
        ),
        (
            "UPDATE overrides SET deny = 0 WHERE category_id = 'k1' AND role_id = 'everyone'",
            "UPDATE overrides SET deny = 1 WHERE category_id = 'k1' AND role_id = 'everyone'",
            "difference",
        ),
        (
            "UPDATE bans SET expires_at = 1 WHERE user_id = 'half'",
            "UPDATE bans SET expires_at = NULL WHERE user_id = 'half'",
            "changed",
        ),
        (
            "UPDATE audit_log SET action = 'x' WHERE id = 'log00900'",
            "UPDATE audit_log SET action = 'role.create' WHERE id = 'log00900'",
            "difference",
        ),
        (
            "INSERT INTO sessions (id, user_id, token_hash, created_at, expires_at)
             VALUES ('s', 'sam', sha256('x'), 1, 2)",
            "DELETE FROM sessions",
            "difference",
        ),
        (
            // Flips one byte of the stored code, and back again.
            "UPDATE invites SET code_mac = set_byte(code_mac, 0, get_byte(code_mac, 0) # 255)
             WHERE id = 'i1'",
            "UPDATE invites SET code_mac = set_byte(code_mac, 0, get_byte(code_mac, 0) # 255)
             WHERE id = 'i1'",
            "difference",
        ),
        (
            "DELETE FROM import_rows WHERE source = 'invites' AND id = 'i1'",
            "INSERT INTO import_rows VALUES ('access', 'invites', 'i1', 'stored')",
            "difference",
        ),
    ] {
        world.sql(change).await;
        let report = world.verify(0).await.unwrap();
        assert!(!report.verified, "{change}");
        assert!(report.of_kind(kind).count() > 0, "{change}\n{report}");
        // An earlier pass doesn't count any more.
        assert!(world.serve().await.is_err(), "{change}");
        world.sql(undo).await;
    }
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bot_that_ran_in_the_old_server_is_named() {
    let Some(world) = World::new().await else {
        return;
    };
    let digest = workspace().write(&world.directory);
    let report = world.import(&rehearsal(&digest)).await.unwrap();
    has(&report, "noted", "bots", "b1", "stands still");
    assert!(
        report
            .to_string()
            .contains("stand still after the move: 1.")
    );
    // Neither is a switch that an owner had turned.
    has(&report, "noted", "instanceSettings", "is1", "stay off");
    // It is news and no fault.
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_push_key_must_be_here_and_1x_never_took_one_from_the_app() {
    let Some(mut world) = World::new().await else {
        return;
    };
    let mut export = workspace();
    let sealed = Root::key(KEY).seal("2", "env-override", "VAPID_PUBLIC_KEY", "another-key");
    export.row(
        "envOverrides",
        "vapid",
        json!({
            "key": "VAPID_PUBLIC_KEY", "valueCiphertext": sealed, "updatedAt": 5.0,
            "updatedBy": "mira",
        }),
    );
    let digest = export.write(&world.directory);
    let report = world.import(&rehearsal(&digest)).await.unwrap();
    has(&report, "left", "envOverrides", "vapid", "1.x ignored it");
    // Its browsers knew the key of the environment, so this row stops nobody.
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");

    world.set("VAPID_PUBLIC_KEY", "");
    let report = world.verify(0).await.unwrap();
    assert!(!report.verified);
    let missing = report.of_kind("difference").next().unwrap();
    assert!(missing.message.contains("2 browsers"), "{report}");
    world.close().await;
}

/// 1.x keeps the key of Resend when an owner switches mail off.
#[tokio::test(flavor = "multi_thread")]
async fn mail_that_was_switched_off_stays_behind_with_its_key() {
    let Some(world) = World::new().await else {
        return;
    };
    let mut export = workspace();
    let key = Root::key(KEY).seal("2", "email-setting", "resend-api-key", "synthetic");
    export.change("emailSettings", "mail1", |row| {
        *row = json!({
            "_id": row["_id"], "_creationTime": row["_creationTime"], "provider": "none",
            "from": "Aulora <aulora@example.com>", "resendApiKeyCiphertext": key,
        });
    });
    let digest = export.write(&world.directory);
    let report = world.import(&real(&digest)).await.unwrap();
    has(&report, "left", "emailSettings", "mail1", "switched off");
    assert_eq!(world.count("mail_settings").await, 0);
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_report_about_very_many_rows_stays_small() {
    let Some(world) = World::new().await else {
        return;
    };
    moved(&world, &workspace()).await;
    world
        .sql(
            "INSERT INTO import_notes SELECT 'chat', 'messages', 'gone-' || lpad(n::text, 6, '0'),
                'unresolved', 'the quoted message is gone' FROM generate_series(1, 30000) n;
             INSERT INTO import_notes SELECT 'chat', 'messages', 'odd-' || n, 'unresolved',
                'a reason of its own ' || n FROM generate_series(1, 30000) n",
        )
        .await;
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    assert!(report.count("unresolved") >= 60_000);
    assert!(report.of_kind("unresolved").count() <= 20_000);
    let text = report.to_string();
    assert!(text.contains("gone-000005 and 29995 more"), "{text:.2000}");
    assert!(text.contains("more, for other reasons"));
    // The table has all of them, for whoever needs them.
    assert!(world.count("import_notes WHERE kind = 'unresolved'").await >= 60_000);
    world.close().await;
}
