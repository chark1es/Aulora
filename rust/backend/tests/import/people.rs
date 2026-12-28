//! Profiles, private notes, statuses, devices and notification preferences.
use crate::{
    content::workspace,
    export::{Export, FROZEN},
    world::{Server, World, real},
};
use aulora_api::{Id, Query, notifications::*, people::*};
use aulora_backend::{import::Report, query};
use serde_json::json;

fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}

async fn moved(world: &World, export: &Export) -> Report {
    let digest = export.write(&world.directory);
    world.import(&real(&digest)).await.unwrap()
}

#[track_caller]
fn has(report: &Report, kind: &str, table: &str, row: &str) {
    assert!(
        report
            .of_kind(kind)
            .any(|note| note.table == table && note.id == row),
        "{kind} {table} {row}\n{report}"
    );
}

async fn ask<Q: Query>(server: &Server, user: &str, question: Q) -> Q::Output {
    let caller = server.caller(user).await;
    let args = serde_json::to_value(question).unwrap();
    let output = query(&server.state, &caller, Q::NAME, args).await.unwrap();
    serde_json::from_value(output).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_personal_moves_and_reads_the_same() {
    let Some(world) = World::new().await else {
        return;
    };
    let report = moved(&world, &workspace()).await;
    assert_eq!(report.rejected(), 0, "{report}");
    for (table, row) in [
        ("userNotes", "un3"),
        ("userNotes", "un4"),
        ("presence", "ps4"),
        ("presence", "ps5"),
        ("devices", "dv7"),
        ("notificationPrefs", "np4"),
        ("notificationPrefs", "np5"),
        // It says that it is for a channel, and not for which one.
        ("notificationPrefs", "np-sam-all"),
    ] {
        has(&report, "left", table, row);
    }
    let muted = i64::MAX;
    let later = FROZEN + 90_000_000;
    for expected in [
        "profiles WHERE user_id = 'mira' AND avatar = 'object1' AND bio LIKE 'aulora-sse-v1.1.%'"
            .to_owned(),
        // Two importers write the profile of a bot.
        "profiles WHERE user_id = 'bot_b1' AND bot_name = 'Helper' AND bio IS NOT NULL".into(),
        "member_notes WHERE id = 'un1' AND updated_at = 11".into(),
        "presence WHERE user_id = 'sam' AND choice = 'invisible' AND status = 'offline'".into(),
        "presence WHERE user_id = 'owner' AND choice = 'automatic' AND status = 'offline'".into(),
        "presence WHERE user_id = 'mira' AND status = 'dnd' AND last_online_at IS NULL".into(),
        "devices WHERE id = 'dv1' AND kind IS NULL AND seen_at = 20".into(),
        "devices WHERE id = 'dv2' AND kind = 'web' AND address LIKE 'aulora-sse-v1.2.%'".into(),
        "devices WHERE id = 'dv3' AND kind = 'ios' AND session_id IS NULL".into(),
        "devices WHERE id = 'dv4' AND kind = 'unified_push'".into(),
        "devices WHERE id = 'dv5' AND kind IS NULL AND platform = 'desktop'".into(),
        "devices WHERE id = 'dv6' AND kind IS NULL".into(),
        "notification_preferences WHERE id = 'np1' AND channel_id IS NULL
            AND level = 'mentions' AND no_broadcasts"
            .into(),
        // What it was before the mute is unknown, so it follows the workspace.
        format!(
            "notification_preferences WHERE id = 'np2' AND level IS NULL AND muted_until = {muted}"
        ),
        format!(
            "notification_preferences WHERE id = 'np3' AND level = 'nothing'
                AND muted_until = {later}"
        ),
        // Hiding a channel had copied a level, which stays.
        "notification_preferences WHERE id = 'np-mira-c1' AND level = 'all'".into(),
    ] {
        assert_eq!(world.count(&expected).await, 1, "{expected}");
    }
    assert_eq!(world.count("profiles WHERE bot_name IS NULL").await, 1);
    assert_eq!(world.count("member_notes").await, 2);
    assert_eq!(world.count("presence").await, 3);
    assert_eq!(world.count("devices").await, 6);

    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    let server = world.serve().await.unwrap();
    let mira = || id("mira");
    let profile = ask(&server, "sam", GetProfile { user: mira() }).await;
    assert_eq!(profile.bio.as_deref(), Some("Climbs mountains"));
    assert_eq!(profile.person.avatar, Some(id("object1")));
    assert_eq!(profile.person.presence.status, Status::Dnd);
    let text = StatusText {
        text: "In a cave".into(),
        until: None,
    };
    assert_eq!(profile.person.presence.text, Some(text));
    let note = ask(&server, "mira", GetNote { about: id("theo") }).await;
    assert_eq!(note.unwrap().body.as_deref(), Some("About theo"));
    let note = ask(
        &server,
        "theo",
        GetNote {
            about: id("bot_b1"),
        },
    )
    .await;
    assert_eq!(note.unwrap().body.as_deref(), Some("About bot_b1"));
    let own = ask(&server, "sam", GetStatus {}).await;
    assert_eq!(own.choice, Choice::Invisible);
    let preferences = ask(&server, "mira", GetPreferences { after: None }).await;
    assert_eq!(preferences.workspace.level, Some(Level::Mentions));
    let mutes = preferences.channels.iter().map(|one| one.preference.mute);
    assert_eq!(mutes.flatten().collect::<Vec<_>>(), [Mute::Forever]);
    // Nothing can wake a device that hasn't signed in here.
    let devices = ask(&server, "mira", Devices {}).await;
    assert_eq!(devices.len(), 2);
    assert!(devices.iter().all(|device| !device.push && !device.current));
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn damage_to_what_is_personal_is_named_and_noticed() {
    let Some(world) = World::new().await else {
        return;
    };
    let mut export = workspace();
    let copy = |export: &Export, table: &str, row: &str| {
        let mut row: serde_json::Value = serde_json::from_str(&export.line_of(table, row)).unwrap();
        row["_id"] = "copy".into();
        row.to_string()
    };
    for (table, row) in [("userNotes", "un1"), ("presence", "ps2")] {
        let line = copy(&export, table, row);
        export.line(table, &line);
    }
    let odd = json!({"userId": "half", "status": "asleep", "manual": true, "lastHeartbeat": 1.0});
    export.row("presence", "ps9", odd);
    export.change("notificationPrefs", "np1", |row| {
        row["level"] = "loud".into()
    });
    let report = moved(&world, &export).await;
    has(&report, "rejected", "userNotes", "copy");
    has(&report, "rejected", "presence", "copy");
    has(&report, "rejected", "presence", "ps9");
    has(&report, "rejected", "notificationPrefs", "np1");
    assert_eq!(report.rejected(), 4, "{report}");
    let accepted = report.rejected();
    assert!(world.verify(accepted).await.unwrap().verified);
    for (change, undo) in [
        (
            "UPDATE profiles SET avatar = 'other' WHERE user_id = 'mira'",
            "UPDATE profiles SET avatar = 'object1' WHERE user_id = 'mira'",
        ),
        (
            "UPDATE member_notes SET updated_at = 1 WHERE id = 'un1'",
            "UPDATE member_notes SET updated_at = 11 WHERE id = 'un1'",
        ),
        (
            "UPDATE presence SET choice = 'idle' WHERE user_id = 'mira'",
            "UPDATE presence SET choice = 'dnd' WHERE user_id = 'mira'",
        ),
        (
            "UPDATE devices SET user_id = 'theo' WHERE id = 'dv3'",
            "UPDATE devices SET user_id = 'mira' WHERE id = 'dv3'",
        ),
        (
            "UPDATE notification_preferences SET muted_until = 1 WHERE id = 'np2'",
            "UPDATE notification_preferences SET muted_until = 9223372036854775807
                WHERE id = 'np2'",
        ),
    ] {
        world.sql(change).await;
        let report = world.verify(accepted).await.unwrap();
        assert!(!report.verified, "{change}");
        assert!(report.of_kind("difference").count() > 0, "{report}");
        world.sql(undo).await;
    }
    assert!(world.verify(accepted).await.unwrap().verified);
    world.close().await;
}
