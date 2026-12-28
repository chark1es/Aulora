//! The commercial license against a fake licensing server. The real one is
//! never asked.
mod support;

use aulora_api::{
    Code,
    access::CreateChannel,
    administration::SetStorage,
    chat::{Pin, SendMessage},
    licensing::*,
};
use aulora_backend::{execute, run_next};
use serde_json::{Value, json};
use std::sync::Arc;
use support::{
    authority::{DAY, Gate, LICENSES},
    call,
    office::{Office, office},
};

const MINUTE: i64 = 60 * 1000;
const HOUR: i64 = 60 * MINUTE;
const VALIDATE: &str = "/licenses/validate";
const USAGE: &str = "/licenses/usage";

/// Synthetic: no licensing server ever made these.
fn key(letter: char) -> String {
    format!("AULORA2_{}", letter.to_string().repeat(43))
}

async fn save(office: &Office, key: &str) -> Value {
    let token = office.token("mira").await;
    let wire = json!({ "key": key });
    office.post(path::KEY, Some(&token), wire).await.ok()
}

async fn license(office: &Office) -> License {
    office.ask("mira", &GetLicense {}).await.unwrap()
}

/// With an active license that is billed by activity. Nobody is counted yet.
async fn licensed() -> Option<Office> {
    let office = office(&[]).await?;
    save(&office, &key('a')).await;
    office.drain().await;
    assert_eq!(license(&office).await.state, LicenseState::Active);
    office.sql("DELETE FROM license_activity").await;
    office.net.take(VALIDATE);
    office.net.take(USAGE);
    Some(office)
}

/// How many are counted in each month.
async fn months(office: &Office) -> Vec<(String, i64)> {
    // As the database has it, because a signed-in owner would count too.
    sqlx::query_as("SELECT month, count(*) FROM license_activity GROUP BY month ORDER BY month")
        .fetch_all(office.server.state.pool())
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_is_checked_and_never_shown() {
    let Some(office) = office(&[]).await else {
        return;
    };
    // Without a key nobody is asked.
    office.drain().await;
    assert_eq!(license(&office).await.state, LicenseState::Unlicensed);
    assert!(office.net.take(VALIDATE).is_empty());

    let secret = key('k');
    let waiting = save(&office, &format!("  {secret}\n")).await;
    assert_eq!(waiting["state"], "invalid");
    assert_eq!(waiting["maskedKey"], "AULORA2_…kkkk");
    assert!(waiting["note"].as_str().unwrap().contains("awaiting"));
    office.drain().await;
    let active = license(&office).await;
    assert_eq!(active.state, LicenseState::Active);
    assert_eq!(active.licensee.as_deref(), Some("Acme"));
    assert_eq!(active.license_id.as_deref(), Some("license-1"));
    assert_eq!(active.checked_at, Some(office.server.now()));
    assert_eq!(active.problem, None);

    // Exactly what 1.x sent.
    let asked = office.net.take(VALIDATE);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].url, format!("{LICENSES}/api/v1/licenses/validate"));
    assert_eq!(asked[0].bearer.as_ref(), Some(&secret));
    let nonce = asked[0].body["nonce"].as_str().unwrap();
    assert_eq!(nonce.len(), 48);
    let body = json!({"instanceId": "w", "nonce": nonce, "members": 5});
    assert_eq!(asked[0].body, body);

    // The same key again changes nothing.
    assert_eq!(save(&office, &secret).await["state"], "active");
    assert_eq!(office.audited("instance.license.set").await, 1);
    for table in [
        "license",
        "license_report_keys",
        "audit_log",
        "receipts",
        "jobs",
        "stream_events",
    ] {
        let dump = office.dump(table).await;
        assert!(!dump.contains(&secret), "{table}");
    }
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_confirmed_owner_changes_the_license() {
    let Some(office) = licensed().await else {
        return;
    };
    let wire = json!({ "key": key('b') });
    for user in ["boss", "lena", "robo", "stranger"] {
        let refused = office.ask(user, &GetLicense {}).await.unwrap_err();
        assert_eq!(refused.code(), Code::Denied, "{user}");
        let refused = office.ask(user, &GetUsage {}).await.unwrap_err();
        assert_eq!(refused.code(), Code::Denied, "{user}");
        let refused = office.run(user, &RemoveKey {}).await.unwrap_err();
        assert_eq!(refused.code(), Code::Denied, "{user}");
        let token = office.token(user).await;
        for route in [path::KEY, path::VERIFY] {
            let answer = office.post(route, Some(&token), wire.clone()).await;
            answer.refused("denied");
        }
    }
    let answer = office.post(path::KEY, None, wire.clone()).await;
    answer.refused("sign_in_required");

    let (owner, token) = office.server.sign_in("theo").await;
    office.server.advance(11 * MINUTE);
    let answer = office.post(path::KEY, Some(&token), wire.clone()).await;
    answer.refused("confirm_required");
    let remove = call("op-old", office.server.now(), &RemoveKey {});
    let refused = execute(&office.server.state, &owner, &remove).await;
    assert_eq!(refused.unwrap_err().code(), Code::ConfirmRequired);

    for bad in ["", "AULORA2_short", "AULORA1.CO.0.0.ACME.ABCD"] {
        let token = office.token("mira").await;
        let wire = json!({ "key": bad });
        let answer = office.post(path::KEY, Some(&token), wire).await;
        answer.refused("invalid");
    }
    assert_eq!(license(&office).await.state, LicenseState::Active);
    assert_eq!(office.audited("instance.license.set").await, 1);
    assert_eq!(office.audited("instance.license.clear").await, 0);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repeated_removal_doesnt_remove_a_newer_key() {
    let Some(office) = licensed().await else {
        return;
    };
    office
        .run_as("op-remove", "mira", &RemoveKey {})
        .await
        .unwrap();
    assert_eq!(license(&office).await.state, LicenseState::Unlicensed);
    save(&office, &key('b')).await;
    // The reply was lost, so the client sends the same operation again.
    office
        .run_as("op-remove", "mira", &RemoveKey {})
        .await
        .unwrap();
    assert!(license(&office).await.masked_key.is_some());
    assert_eq!(office.audited("instance.license.clear").await, 1);
    office.server.close().await;
}

/// Somebody who may do something still can.
async fn everyone_can_work(office: &Office) {
    let limits = SetStorage {
        quota_bytes: 0,
        max_upload_bytes: 1024 * 1024,
    };
    office.run("mira", &limits).await.unwrap();
    let me = aulora_api::identity::GetMe {};
    for user in ["mira", "boss", "lena"] {
        office.ask(user, &me).await.unwrap();
        let channels = aulora_api::access::Channels { after: None };
        office.ask(user, &channels).await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_outage_costs_the_label_after_an_hour_and_nothing_else() {
    let Some(office) = licensed().await else {
        return;
    };
    office.net.trick(|tricks| tricks.down = true);
    office.server.advance(HOUR - 1);
    office.drain().await;
    let still = license(&office).await;
    assert_eq!(still.state, LicenseState::Active);
    assert!(still.problem.unwrap().contains("connectivity"));
    office.server.advance(1);
    let stale = license(&office).await;
    assert_eq!(stale.state, LicenseState::Invalid);
    assert!(stale.note.contains("Server validation has expired"));
    everyone_can_work(&office).await;

    // A long outage doesn't wear the job out.
    for _ in 0..20 {
        office.server.advance(HOUR);
        office.drain().await;
    }
    let dead = "SELECT count(*) FROM jobs WHERE state = 'dead' AND kind LIKE 'licensing.%'";
    assert_eq!(office.number(dead).await, 0);
    office.net.trick(|tricks| tricks.down = false);
    office.server.advance(HOUR);
    office.drain().await;
    let back = license(&office).await;
    assert_eq!((back.state, back.problem), (LicenseState::Active, None));
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_license_that_ended_locks_nobody_out() {
    let Some(office) = licensed().await else {
        return;
    };
    for (reason, state) in [
        ("expired", LicenseState::Expired),
        ("revoked", LicenseState::Invalid),
    ] {
        let claims = json!({"valid": false, "reason": reason, "expiresAt": 1});
        office.net.trick(|tricks| tricks.claims = claims);
        office.server.advance(HOUR);
        office.drain().await;
        let ended = license(&office).await;
        assert_eq!(ended.state, state);
        assert!(ended.note.contains(reason), "{}", ended.note);
        everyone_can_work(&office).await;
    }
    // Nobody is counted any more.
    office.sql("DELETE FROM license_activity").await;
    everyone_can_work(&office).await;
    let counted = "SELECT count(*) FROM license_activity";
    assert_eq!(office.number(counted).await, 0);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_proves_nothing_changes_nothing() {
    let Some(office) = licensed().await else {
        return;
    };
    let before = license(&office).await;
    let verify = async || {
        let token = office.token("mira").await;
        let answer = office.post(path::VERIFY, Some(&token), json!({})).await;
        serde_json::from_value::<Verified>(answer.ok()).unwrap()
    };
    for claims in [
        json!({"instanceId": "another"}),
        json!({"nonce": "an-older-one"}),
        json!({"sub": "another key"}),
        json!({"iss": "https://elsewhere.example"}),
        json!({"expiresAt": null}),
    ] {
        office.net.trick(|tricks| tricks.claims = claims.clone());
        let answer = verify().await;
        assert!(!answer.verified && answer.error.is_some(), "{claims}");
        let after = license(&office).await;
        assert_eq!(after.state, LicenseState::Active, "{claims}");
        assert_eq!(after.checked_at, before.checked_at);
        assert!(after.problem.is_some());
    }
    office.net.trick(|tricks| {
        tricks.claims = Value::Null;
        tricks.status = Some(500);
    });
    office.server.advance(MINUTE);
    assert!(verify().await.error.is_some());

    // A refusal is an answer, and no error.
    office.net.trick(|tricks| {
        tricks.status = None;
        tricks.claims = json!({"valid": false, "reason": "suspended"});
    });
    let refused = verify().await;
    assert_eq!((refused.verified, refused.error), (false, None));
    assert_eq!(license(&office).await.state, LicenseState::Invalid);
    office.net.trick(|tricks| tricks.claims = Value::Null);
    assert!(verify().await.verified);
    assert_eq!(license(&office).await.state, LicenseState::Active);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_about_a_removed_key_is_dropped() {
    let Some(office) = licensed().await else {
        return;
    };
    let token = office.token("mira").await;
    let gate = Arc::new(Gate::default());
    *office.net.gate.lock().unwrap() = Some(gate.clone());
    let verifying = office.post(path::VERIFY, Some(&token), json!({}));
    let removing = async {
        gate.arrived.notified().await;
        office.run("theo", &RemoveKey {}).await.unwrap();
        gate.open.notify_one();
    };
    tokio::join!(verifying, removing).0.ok();
    let gone = license(&office).await;
    assert_eq!(gone.state, LicenseState::Unlicensed);
    assert_eq!((gone.masked_key, gone.license_id), (None, None));
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_license_by_seats_counts_everyone() {
    let Some(office) = office(&[]).await else {
        return;
    };
    let seats = |seats| json!({"billingModel": null, "licenseId": null, "seats": seats});
    office.net.trick(|tricks| tricks.claims = seats(5));
    save(&office, &key('a')).await;
    office.drain().await;
    let fits = license(&office).await;
    assert_eq!(
        (fits.state, fits.billing_model),
        (LicenseState::Active, None)
    );
    office.net.trick(|tricks| tricks.claims = seats(4));
    office.server.advance(HOUR);
    office.drain().await;
    let crowded = license(&office).await;
    assert_eq!(crowded.state, LicenseState::Invalid);
    assert!(crowded.note.contains("seat count"));
    // Such a license has no monthly reports.
    assert!(months(&office).await.is_empty());
    assert!(office.net.take(USAGE).is_empty());
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_counts_once_a_month() {
    let Some(office) = licensed().await else {
        return;
    };
    // Every new session is noted, as is one that goes on.
    let all = ["lena", "lena", "boss", "robo", "stranger"];
    for user in all {
        office.server.sign_in(user).await;
    }
    assert_eq!(months(&office).await, [("2027-01".to_owned(), 2)]);
    // Many at once are still one.
    let signing = (0..8).map(|_| office.server.sign_in("theo"));
    futures_util::future::join_all(signing).await;
    assert_eq!(months(&office).await, [("2027-01".to_owned(), 3)]);

    // An outage doesn't stop the count within the paid term.
    office.net.trick(|tricks| tricks.down = true);
    let february = 1_801_440_000_000;
    office.server.advance(february - 1 - office.server.now());
    office.server.sign_in("lena").await;
    assert_eq!(months(&office).await, [("2027-01".to_owned(), 3)]);
    office.server.advance(1);
    office.server.sign_in("lena").await;
    assert_eq!(
        months(&office).await,
        [("2027-01".to_owned(), 3), ("2027-02".to_owned(), 1)]
    );
    // The month is there for its report, although no license could open it.
    office.drain().await;
    let february = "SELECT count(*) FROM license_months WHERE month = '2027-02'";
    assert_eq!(office.number(february).await, 1);
    // After the term nobody counts.
    office.server.advance(90 * DAY);
    office.server.sign_in("lena").await;
    assert_eq!(months(&office).await.len(), 2);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_on_an_old_session_counts_too() {
    let Some(office) = licensed().await else {
        return;
    };
    let token = office.token("lena").await;
    office.sql("DELETE FROM license_activity").await;
    let me = "/v2/query/identity.me";
    // The session was noted a moment ago.
    office.post(me, Some(&token), json!({})).await.ok();
    assert!(months(&office).await.is_empty());
    office.server.advance(5 * MINUTE);
    office.post(me, Some(&token), json!({})).await.ok();
    assert_eq!(months(&office).await, [("2027-01".to_owned(), 1)]);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_only_sends_messages_counts_once() {
    let Some(office) = licensed().await else {
        return;
    };
    let general: CreateChannel =
        serde_json::from_value(json!({"kind": "text", "name": "general"})).unwrap();
    let channel = office.run("boss", &general).await.unwrap();
    // The session was noted when it began, so only the message can count now.
    let (boss, _) = office.server.sign_in("boss").await;
    office.sql("DELETE FROM license_activity").await;
    let send = async |op: &str| {
        let wire = json!({"channel": channel, "body": "hello"});
        let message: SendMessage = serde_json::from_value(wire).unwrap();
        let call = call(op, office.server.now(), &message);
        execute(&office.server.state, &boss, &call).await
    };
    let sent = send("op-1").await.unwrap();
    assert_eq!(months(&office).await, [("2027-01".to_owned(), 1)]);
    let row = "SELECT xmin::text::bigint FROM license_activity";
    let written = office.number(row).await;
    office.server.advance(MINUTE);
    let (two, three) = tokio::join!(send("op-2"), send("op-3"));
    two.unwrap();
    three.unwrap();
    // Nothing was written a second time.
    assert_eq!(office.number(row).await, written);

    // The line about a pin is the server's.
    office.sql("DELETE FROM license_activity").await;
    let pin: Pin = serde_json::from_value(json!({"message": sent["id"], "pinned": true})).unwrap();
    let pin = call("op-pin", office.server.now(), &pin);
    execute(&office.server.state, &boss, &pin).await.unwrap();
    assert!(months(&office).await.is_empty());

    // Whatever is stored about the license, a message gets through.
    for verdict in [
        json!({"state": "active", "billingModel": "monthly-active-users", "licenseId": "x",
            "expiresAt": "soon"}),
        json!({"state": 5}),
        json!([]),
    ] {
        let sql = "UPDATE license SET verdict = $1";
        let update = sqlx::query(sql).bind(&verdict);
        update.execute(office.server.state.pool()).await.unwrap();
        send(&format!("op-{:x}", rand::random::<u32>()))
            .await
            .unwrap_or_else(|e| panic!("{verdict}: {e:?}"));
        assert!(months(&office).await.is_empty(), "{verdict}");
    }
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn reports_say_how_many_and_never_who() {
    let Some(office) = licensed().await else {
        return;
    };
    office.server.sign_in("lena").await;
    office.server.sign_in("boss").await;
    // Two workers find one job.
    office.server.advance(HOUR);
    let state = &office.server.state;
    let drain = async || while run_next(state).await.unwrap() {};
    tokio::join!(drain(), drain());
    let sent = office.net.take(USAGE);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].url, format!("{LICENSES}/api/v1/licenses/usage"));
    assert_eq!(sent[0].bearer, Some(key('a')));
    let report = json!({
        "instanceId": "w", "licenseId": "license-1", "month": "2027-01", "activeUsers": 2,
        "final": false,
    });
    assert_eq!(sent[0].body, report);
    let usage = office.ask("theo", &GetUsage {}).await.unwrap();
    assert_eq!(usage.len(), 1);
    // Whoever asks is active as well.
    assert_eq!(
        (usage[0].active_users, usage[0].reported_users),
        (3, Some(2))
    );
    assert!(!usage[0].final_reported);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_report_survives_the_key_and_ends_the_names() {
    let Some(office) = licensed().await else {
        return;
    };
    office.server.sign_in("lena").await;
    office.run("mira", &RemoveKey {}).await.unwrap();
    let counted = "SELECT count(*) FROM license_activity";
    assert_eq!(office.number(counted).await, 2);

    // February begins, but January's last command could still be running.
    let february = 1_801_440_000_000;
    office
        .server
        .advance(february + 4 * MINUTE - office.server.now());
    office.drain().await;
    let sent = office.net.take(USAGE);
    assert_eq!((sent.len(), &sent[0].body["final"]), (1, &json!(false)));
    assert_eq!(office.number(counted).await, 2);

    // Neither an outage nor a refusal loses it.
    for trick in ["down", "refuses", "broken"] {
        office.net.trick(|tricks| {
            tricks.down = trick == "down";
            tricks.refuses_reports = trick == "refuses";
            tricks.status = (trick == "broken").then_some(503);
        });
        office.server.advance(HOUR);
        office.drain().await;
        assert_eq!(office.net.take(USAGE).len(), 1, "{trick}");
        assert_eq!(office.number(counted).await, 2, "{trick}");
    }
    office.net.trick(|tricks| tricks.status = None);
    office.server.advance(HOUR);
    office.drain().await;
    let sent = office.net.take(USAGE);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].bearer, Some(key('a')));
    assert_eq!(sent[0].body["final"], true);
    assert_eq!(sent[0].body["activeUsers"], 2);
    // The number stays, and who it was is forgotten.
    assert_eq!(office.number(counted).await, 0);
    let usage = office.ask("mira", &GetUsage {}).await.unwrap();
    assert!(usage[0].final_reported);
    assert_eq!(
        (usage[0].active_users, usage[0].reported_users),
        (2, Some(2))
    );
    // It isn't sent again.
    office.server.advance(HOUR);
    office.drain().await;
    assert!(office.net.take(USAGE).is_empty());
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_number_that_changed_on_the_way_isnt_marked_as_reported() {
    let Some(office) = licensed().await else {
        return;
    };
    office.server.sign_in("lena").await;
    let gate = Arc::new(Gate::default());
    office.server.advance(HOUR);
    office.drain().await;
    office
        .sql("UPDATE license_months SET reported_at = NULL, reported_users = NULL")
        .await;
    office.server.advance(HOUR);
    // Only the report is due now.
    office
        .sql("UPDATE jobs SET run_at = run_at + 86400000 WHERE kind <> 'licensing.report'")
        .await;
    *office.net.gate.lock().unwrap() = Some(gate.clone());
    let joining = async {
        gate.arrived.notified().await;
        office.server.sign_in("boss").await;
        gate.open.notify_one();
    };
    tokio::join!(office.drain(), joining);
    let reported = "SELECT count(*) FROM license_months WHERE reported_at IS NOT NULL";
    assert_eq!(office.number(reported).await, 0);
    office.server.advance(HOUR);
    office.drain().await;
    let users = "SELECT reported_users FROM license_months";
    assert_eq!(office.number(users).await, 2);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_server_leaves_no_names_behind() {
    let Some(office) = licensed().await else {
        return;
    };
    office.server.sign_in("lena").await;
    // It stopped between the acceptance and the clean-up.
    office
        .sql("UPDATE license_months SET active_users = 1, final_reported = true")
        .await;
    office.server.advance(HOUR);
    office.drain().await;
    let counted = "SELECT count(*) FROM license_activity";
    assert_eq!(office.number(counted).await, 0);
    assert!(office.net.take(USAGE).is_empty());
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn months_without_anyone_are_reported_and_old_licenses_too() {
    let Some(office) = licensed().await else {
        return;
    };
    save(&office, &key('b')).await;
    office.sql("DELETE FROM license_activity").await;
    let claims = json!({"licenseId": "license-2"});
    office.net.trick(|tricks| tricks.claims = claims);
    office.server.advance(HOUR);
    office.drain().await;
    let mut sent: Vec<(Value, i64, String)> = office
        .net
        .take(USAGE)
        .into_iter()
        .map(|one| {
            let users = one.body["activeUsers"].as_i64().unwrap();
            (one.body["licenseId"].clone(), users, one.bearer.unwrap())
        })
        .collect();
    sent.sort_by_key(|one| one.0.to_string());
    let expected = [
        (json!("license-1"), 0, key('a')),
        (json!("license-2"), 0, key('b')),
    ];
    // The report may run before the new license is known. Then it follows.
    assert!(sent == expected || sent == expected[..1], "{sent:?}");
    office.server.advance(HOUR);
    office.drain().await;
    assert_eq!(office.net.take(USAGE).len(), 2);
    office.server.close().await;
}

/// One owner saves the key that is there already, and another one a new key.
#[tokio::test(flavor = "multi_thread")]
async fn two_keys_at_once_dont_get_mixed_up() {
    let Some(office) = licensed().await else {
        return;
    };
    let pool = office.server.state.pool();
    let mut other = pool.begin().await.unwrap();
    sqlx::query("UPDATE license SET key_sealed = 'x', key_hash = repeat('0', 64), verdict = NULL")
        .execute(&mut *other)
        .await
        .unwrap();
    let waits = "SELECT count(*) FROM pg_stat_activity
        WHERE datname = current_database() AND wait_event_type = 'Lock'";
    let finish = async {
        while office.number(waits).await == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        other.commit().await.unwrap();
    };
    let again = key('a');
    tokio::join!(save(&office, &again), finish);
    // The key and its hash belong together.
    let mine = format!(
        "SELECT count(*) FROM license WHERE key_sealed <> 'x'
         AND key_hash = encode(sha256('{again}'::bytea), 'hex')"
    );
    assert_eq!(office.number(&mine).await, 1);
    office.drain().await;
    assert_eq!(license(&office).await.state, LicenseState::Active);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn months_that_never_arrive_dont_keep_the_others_waiting() {
    let Some(office) = licensed().await else {
        return;
    };
    // As many as fit into one hour, with a key that can't be opened any more.
    office
        .sql(
            "INSERT INTO license_report_keys VALUES ('k', 'license-0', 'x', 'broken', 'w', 1);
             INSERT INTO license_months (id, license_id, month, created_at)
             SELECT 'm' || n, 'license-0',
                to_char(make_date(2000 + n / 12, n % 12 + 1, 1), 'YYYY-MM'), 1
             FROM generate_series(0, 99) n",
        )
        .await;
    let mut sent = 0;
    for _ in 0..2 {
        office.server.advance(HOUR);
        office.drain().await;
        let reports = office.net.take(USAGE);
        sent += reports.len();
        assert!(
            reports
                .iter()
                .all(|one| one.body["licenseId"] == "license-1")
        );
    }
    assert_eq!(sent, 1);
    office.server.close().await;
}
