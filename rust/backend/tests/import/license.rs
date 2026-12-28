//! The commercial license, its reports and the server's settings after the move.
use crate::{
    bucket::Bucket,
    content::{license_key, workspace},
    export::{FROZEN, sha256},
    support::authority::{Authority, LICENSES, public_pem},
    world::{World, real, rehearsal},
};
use aulora_api::{
    administration::{GetEnvironment, GetOverview, Overview},
    licensing::{GetLicense, GetUsage, License, LicenseState, Month},
};
use aulora_backend::{HttpClient, Outbound, Request, Sending, import::Report, query, run_next};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::sync::Arc;

const HOUR: i64 = 60 * 60 * 1000;

/// The world's storage, and a fake licensing server for every other request.
struct Network {
    bucket: Arc<Bucket>,
    others: Arc<Authority>,
}

impl HttpClient for Network {
    fn send(&self, request: Request) -> Sending<'_> {
        if Bucket::serves(&request.url) {
            self.bucket.send(request)
        } else {
            self.others.send(request)
        }
    }
}

async fn world() -> Option<(World, Arc<Authority>)> {
    let mut world = World::new().await?;
    let net = Arc::new(Authority::default());
    net.clock.set(world.settings.clock.clone()).unwrap();
    world.settings.outbound = Outbound::new(Arc::new(Network {
        bucket: world.bucket.clone(),
        others: net.clone(),
    }));
    world.set("AULORA_LICENSE_SERVER_URL", LICENSES);
    world.set("AULORA_LICENSE_PUBLIC_KEY", &public_pem());
    Some((world, net))
}

fn reasons<'a>(report: &'a Report, kind: &'a str, id: &'a str) -> Vec<&'a str> {
    let notes = report.of_kind(kind);
    notes
        .filter(|note| note.feature == "admin" && note.id == id)
        .map(|note| note.message.as_str())
        .collect()
}

#[track_caller]
fn has(report: &Report, kind: &str, id: &str, part: &str) {
    let found = reasons(report, kind, id);
    assert!(
        found.iter().any(|why| why.contains(part)),
        "{kind} {id}: {found:?}"
    );
}

async fn ask<Q: aulora_api::Query + Serialize>(
    server: &crate::world::Server,
    question: &Q,
) -> Q::Output
where
    Q::Output: DeserializeOwned,
{
    let caller = server.caller("owner").await;
    let args = serde_json::to_value(question).unwrap();
    let answer = query(&server.state, &caller, Q::NAME, args).await.unwrap();
    serde_json::from_value(answer).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn everything_is_stored_or_has_a_reason() {
    let Some((world, net)) = world().await else {
        return;
    };
    let digest = workspace().write(&world.directory);
    let report = world.import(&real(&digest)).await.unwrap();
    let new = sha256(license_key('n').as_bytes());
    for expected in [
        &format!(
            "license WHERE key_hash = '{new}' AND key_sealed LIKE 'aulora-sse-v1.2.%'
             AND verdict->>'licenseId' = 'license-2' AND verdict->'expiresAt' = '1799422400000'
             AND attempted_at IS NULL"
        ) as &str,
        // The envelopes are those of 1.x.
        "license_report_keys WHERE id = 'lk1' AND license_id = 'license-1'
            AND sealed LIKE 'aulora-sse-v1.1.%' AND instance_id = 'server1'",
        "license_months WHERE id = 'lm1' AND active_users = 7 AND reported_users = 7
            AND final_reported",
        "license_months WHERE id = 'lm2' AND active_users = 2 AND reported_at = 6
            AND NOT final_reported",
        "license_activity WHERE license_id = 'license-1' AND user_id = 'deleted'",
        "storage_limits WHERE quota_bytes = 5368709120 AND max_upload_bytes = 52428800",
        "installation WHERE nights_off_since = 4",
        "instance_overrides WHERE key = 'TURN_URLS' AND updated_at = 4
            AND updated_by = 'former-owner'",
        "instance_overrides WHERE key = 'AUTH_RATE_LIMIT_MAX'",
    ] {
        assert_eq!(world.count(expected).await, 1, "{expected}");
    }
    assert_eq!(world.count("license_activity").await, 3);
    assert_eq!(world.count("instance_overrides").await, 2);

    has(&report, "left", "la1", "last report was accepted");
    has(&report, "left", "la4", "already");
    has(&report, "left", "env-AULORA_ICE_SERVERS", "LiveKit");
    has(&report, "left", "env-LIVEKIT_URL", "1.x ignored it");
    has(&report, "left", "env-PUSH_RELAY_URL", "1.x ignored it");
    has(&report, "noted", "is1", "could stop push that works");
    has(&report, "noted", "is1", "they stay off");
    let mut behind = report.behind.iter();
    let backups = behind.find(|table| table.table == "backups").unwrap();
    assert_eq!(backups.rows, 1);
    assert!(backups.why.contains("restore"));

    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    // Neither the report nor any table has a key in the open.
    let all = format!("{report}{:?}", world.dump().await);
    for letter in ['o', 'n'] {
        assert!(!all.contains(&license_key(letter)));
    }
    assert!(net.take("").is_empty(), "the import asked someone");
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rehearsal_never_tells_the_licensing_server() {
    let Some((mut world, net)) = world().await else {
        return;
    };
    let digest = workspace().write(&world.directory);
    world.import(&rehearsal(&digest)).await.unwrap();
    assert!(world.verify(0).await.unwrap().verified);
    world.set("AULORA_OPEN_REHEARSAL", "1");
    let server = world.serve().await.unwrap();
    // The program runs no jobs then. Even if it did, nothing would get out.
    world
        .sql("UPDATE jobs SET run_at = 9000000000000000 WHERE kind NOT LIKE 'licensing.%'")
        .await;
    while run_next(&server.state).await.unwrap() {}
    assert!(net.take("").is_empty());
    let license: License = ask(&server, &GetLicense {}).await;
    assert_eq!(license.state, LicenseState::Active);
    assert_eq!(world.count("license_months WHERE final_reported").await, 1);
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_real_server_goes_on_where_1x_stopped() {
    let Some((world, net)) = world().await else {
        return;
    };
    let digest = workspace().write(&world.directory);
    world.import(&real(&digest)).await.unwrap();
    assert!(world.verify(0).await.unwrap().verified);
    let server = world.serve().await.unwrap();
    // Before anyone was asked, the license is what it was.
    let license: License = ask(&server, &GetLicense {}).await;
    assert_eq!(license.state, LicenseState::Active);
    assert_eq!(license.masked_key.as_deref(), Some("AULORA2_…nnnn"));
    assert_eq!(license.licensee.as_deref(), Some("Ridgeline Inc"));
    let overview: Overview = ask(&server, &GetOverview {}).await;
    assert_eq!(overview.storage.max_upload_bytes, 52_428_800);
    let environment = ask(&server, &GetEnvironment {}).await;
    let mut variables = environment.variables.iter();
    let relay = variables.find(|v| v.key == "TURN_URLS").unwrap();
    assert_eq!(relay.value.as_deref(), Some("turn:relay.example.test:3478"));

    net.trick(|tricks| tricks.claims = json!({"licenseId": "license-2"}));
    world
        .sql("UPDATE jobs SET run_at = 9000000000000000 WHERE kind NOT LIKE 'licensing.%'")
        .await;
    while run_next(&server.state).await.unwrap() {}
    // It is the same installation to the licensing server.
    let asked = net.take("/validate");
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].bearer, Some(license_key('n')));
    assert_eq!(asked[0].body["instanceId"], "server1");
    let mut sent = net.take("/usage");
    sent.sort_by_key(|one| one.body["month"].to_string());
    let told: Vec<(Option<String>, Value)> =
        sent.into_iter().map(|one| (one.bearer, one.body)).collect();
    let report = |license: &str, month: &str, users: i64, last: bool| {
        json!({
            "instanceId": "server1", "licenseId": license, "month": month,
            "activeUsers": users, "final": last,
        })
    };
    // The old license's key delivers its last month, and October isn't sent
    // again. The owner was already counted in December.
    let expected = [
        (
            Some(license_key('o')),
            report("license-1", "2026-11", 2, true),
        ),
        (
            Some(license_key('n')),
            report("license-2", "2026-12", 1, false),
        ),
    ];
    assert_eq!(told, expected);
    let names = "license_activity WHERE license_id = 'license-1'";
    assert_eq!(world.count(names).await, 0);
    let usage: Vec<Month> = ask(&server, &GetUsage {}).await;
    let months: Vec<(&str, bool)> = usage
        .iter()
        .map(|month| (month.month.as_str(), month.final_reported))
        .collect();
    assert_eq!(
        months,
        [("2026-12", false), ("2026-11", true), ("2026-10", true)]
    );
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workspace_without_a_license_moves_without_one() {
    let Some((world, net)) = world().await else {
        return;
    };
    let mut export = workspace();
    export.change("server", "server1", |row| {
        row["licenseKey"] = "  ".into();
        row.as_object_mut().unwrap().remove("licenseValidation");
    });
    let digest = export.write(&world.directory);
    world.import(&real(&digest)).await.unwrap();
    assert!(world.verify(0).await.unwrap().verified);
    assert_eq!(world.count("license WHERE key_hash IS NULL").await, 1);
    // What the old license still owes is there all the same.
    assert_eq!(world.count("license_report_keys").await, 2);
    assert!(net.take("").is_empty());
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn damaged_rows_are_named_and_never_quoted() {
    let Some((world, _)) = world().await else {
        return;
    };
    let mut export = workspace();
    export.change("server", "server1", |row| {
        row["licenseValidation"]["state"] = "private words".into();
    });
    let twice = export
        .line_of("licenseReportKeys", "lk1")
        .replace("lk1", "lk9");
    export.line("licenseReportKeys", &twice);
    for (id, field, value) in [
        ("lm4", "month", json!("private words")),
        ("lm5", "month", json!("2026-13")),
        ("lm6", "activeUsers", json!(1.5)),
        ("lm7", "activeUsers", json!(-1.0)),
        ("lm8", "month", json!("2026-10")),
    ] {
        let mut row = json!({"licenseId": "license-1", "month": "2026-01", "activeUsers": 1.0});
        row[field] = value;
        export.row("licenseUsageMonths", id, row);
    }
    let nobody = json!({"licenseId": "license-1", "month": "never", "userId": "mira"});
    export.row("licenseActivity", "la9", nobody);
    export.change("envOverrides", "env-TURN_URLS", |row| {
        let root = crate::export::Root::key(crate::support::KEY);
        let value = root.seal("2", "env-override", "TURN_URLS", "private words");
        row["valueCiphertext"] = value.into();
    });
    export.change("instanceSettings", "is1", |row| {
        row["maxUploadBytes"] = 10.0.into();
    });
    let digest = export.write(&world.directory);
    let report = world.import(&real(&digest)).await.unwrap();
    has(&report, "noted", "server1", "malformed");
    for (id, why) in [
        ("lk9", "another key"),
        ("lm4", "no month"),
        ("lm5", "no month"),
        ("lm6", "wrong type"),
        ("lm7", "the database refuses it"),
        ("lm8", "the month already"),
        ("la9", "no month"),
        ("env-TURN_URLS", "Enter it again"),
        ("is1", "the database refuses it"),
    ] {
        has(&report, "rejected", id, why);
    }
    assert_eq!(report.rejected(), 9, "{report}");
    assert!(!report.to_string().contains("private words"));
    // The key moves without its damaged answer, and the good rows with it.
    let key = "license WHERE key_hash IS NOT NULL AND verdict IS NULL";
    assert_eq!(world.count(key).await, 1);
    assert_eq!(world.count("license_months").await, 3);
    assert!(!world.verify(0).await.unwrap().verified);
    let report = world.verify(9).await.unwrap();
    assert!(report.verified, "{report}");
    world.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn verification_notices_every_change_of_the_license_and_the_settings() {
    let Some((world, _)) = world().await else {
        return;
    };
    let digest = workspace().write(&world.directory);
    world.import(&real(&digest)).await.unwrap();
    assert!(world.verify(0).await.unwrap().verified);
    for (change, undo) in [
        (
            "UPDATE license SET key_hash = repeat('0', 64)",
            &format!(
                "UPDATE license SET key_hash = '{}'",
                sha256(license_key('n').as_bytes())
            ) as &str,
        ),
        (
            "UPDATE license SET verdict = jsonb_set(verdict, '{seats}', '4')",
            "UPDATE license SET verdict = jsonb_set(verdict, '{seats}', '3')",
        ),
        (
            "UPDATE license_report_keys SET sealed = sealed || 'x' WHERE id = 'lk1'",
            "UPDATE license_report_keys SET sealed = left(sealed, -1) WHERE id = 'lk1'",
        ),
        (
            "UPDATE license_months SET active_users = 1 WHERE id = 'lm2'",
            "UPDATE license_months SET active_users = 2 WHERE id = 'lm2'",
        ),
        (
            "UPDATE license_activity SET at = at + 1 WHERE user_id = 'owner'",
            "UPDATE license_activity SET at = at - 1 WHERE user_id = 'owner'",
        ),
        (
            "INSERT INTO license_activity VALUES ('license-2', '2026-12', 'sam', 1)",
            "DELETE FROM license_activity WHERE user_id = 'sam'",
        ),
        (
            "UPDATE instance_overrides SET updated_at = 5 WHERE key = 'TURN_URLS'",
            "UPDATE instance_overrides SET updated_at = 4 WHERE key = 'TURN_URLS'",
        ),
        (
            "UPDATE storage_limits SET quota_bytes = 0",
            "UPDATE storage_limits SET quota_bytes = 5368709120",
        ),
    ] {
        world.sql(change).await;
        let report = world.verify(0).await.unwrap();
        assert!(!report.verified, "{change}");
        assert!(report.of_kind("difference").count() > 0, "{change}");
        world.sql(undo).await;
    }
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    world.close().await;
}

/// The paid term goes on, and the answer about it ends as it would have in 1.x.
#[tokio::test(flavor = "multi_thread")]
async fn time_passes_for_the_license_during_the_move() {
    let Some((world, _)) = world().await else {
        return;
    };
    let digest = workspace().write(&world.directory);
    world.import(&real(&digest)).await.unwrap();
    assert!(world.verify(0).await.unwrap().verified);
    world.at(FROZEN + HOUR);
    let server = world.serve().await.unwrap();
    let stale: License = ask(&server, &GetLicense {}).await;
    assert_eq!(stale.state, LicenseState::Invalid);
    assert!(stale.note.contains("Server validation has expired"));
    world.close().await;
}
