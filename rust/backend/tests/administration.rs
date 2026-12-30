//! What owners see and change about the server.
mod support;

use aulora_api::{
    Client, Code, Command, Query, Server,
    access::{Audit, Demote},
    administration::*,
    identity::{GetMailSettings, GetSignInSettings, Source, path as auth},
    licensing,
    operations::{Backups, GetUpdates, SwitchNights},
};
use aulora_backend::{execute, modules, query, run_next, start};
use aulora_operator::settings::{SETTINGS, To};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use std::{sync::atomic::Ordering, time::Duration};
use support::{
    authority::{DAY, LIVEKIT, RELAY, VAULT},
    office::{Office, id, office},
};

const MINUTE: i64 = 60 * 1000;
const HOUR: i64 = 60 * MINUTE;

async fn overview(office: &Office) -> Overview {
    office.ask("mira", &GetOverview {}).await.unwrap()
}

/// What is said about one thing, the worst first.
fn about(overview: &Overview, what: &str) -> Vec<(Level, String)> {
    let checks = overview.checks.iter().filter(|check| check.what == what);
    checks
        .map(|check| (check.level, check.detail.clone()))
        .collect()
}

async fn change(office: &Office, set: Value, clear: Value) -> support::office::Answer {
    let token = office.token("mira").await;
    let wire = json!({"set": set, "clear": clear});
    office.post(path::SETTINGS, Some(&token), wire).await
}

async fn variable(office: &Office, key: &str) -> Variable {
    let environment = office.ask("mira", &GetEnvironment {}).await.unwrap();
    let mut variables = environment.variables.into_iter();
    variables.find(|variable| variable.key == key).unwrap()
}

/// A run that ended this long ago.
async fn backup(office: &Office, state: &str, age: i64) {
    sqlx::query(
        "INSERT INTO backup_runs (id, trigger, state, requested_at, finished_at, bytes, one_disk,
            message, checked_at, check_passed)
         VALUES ($1, 'scheduled', $2, $3, $3, 7, false,
            CASE WHEN $2 = 'failed' THEN 'the disk is full' END, $3, $2 <> 'failed')",
    )
    .bind(format!("run-{:x}", rand::random::<u64>()))
    .bind(state)
    .bind(office.server.now() - age)
    .execute(office.server.state.pool())
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_here_is_for_anyone_but_owners() {
    let Some(office) = office(&[]).await else {
        return;
    };
    let storage = json!({"quotaBytes": 0, "maxUploadBytes": 1024});
    let state = &office.server.state;
    for user in ["boss", "lena", "robo", "stranger"] {
        let (caller, token) = office.server.sign_in(user).await;
        for name in [GetOverview::NAME, GetDeadJobs::NAME, GetEnvironment::NAME] {
            let refused = query(state, &caller, name, json!({})).await;
            assert_eq!(refused.unwrap_err().code(), Code::Denied, "{user} {name}");
        }
        for (name, args) in [
            (CheckNow::NAME, json!({})),
            (RetryJobs::NAME, json!({"kind": "x"})),
            (SetStorage::NAME, storage.clone()),
        ] {
            let call = aulora_api::Call {
                op: id(&format!("op-{:x}", rand::random::<u64>())),
                epoch: office.server.now(),
                name: name.into(),
                args,
            };
            let refused = execute(state, &caller, &call).await;
            assert_eq!(refused.unwrap_err().code(), Code::Denied, "{user} {name}");
        }
        let wire = json!({"set": [["TURN_TTL_SECONDS", "60"]]});
        let answer = office.post(path::SETTINGS, Some(&token), wire).await;
        answer.refused("denied");
        let mut socket = office.server.connect(&token).await;
        socket.subscribe(STREAM, None).await;
        let Some(Server::Closed { error, .. }) = socket.next().await else {
            panic!("{user} follows the owners' stream");
        };
        assert_eq!(error.code, Code::Denied);
    }
    assert_eq!(
        office
            .number("SELECT count(*) FROM instance_overrides")
            .await,
        0
    );
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_overview_counts_and_says_what_is_missing() {
    let Some(office) = office(&[]).await else {
        return;
    };
    office
        .sql(
            "INSERT INTO channels (id, kind, name, dm_key, created_at) VALUES
                ('c', 'text', NULL, NULL, 1), ('d', 'dm', NULL, 'dm:lena:mira', 1)",
        )
        .await;
    let new = overview(&office).await;
    let exact = |value| Count { value, exact: true };
    assert_eq!(
        (new.counts.members, new.counts.channels),
        (exact(5), exact(1))
    );
    assert_eq!(new.counts.devices, Some(exact(0)));
    assert_eq!(new.counts.files, Some(exact(0)));
    assert_eq!(new.storage.used_bytes, Some(exact(0)));
    assert_eq!(new.storage.deleted_bytes, Some(exact(0)));
    office
        .sql(
            "INSERT INTO attachment_objects (key, record, size, state, sha256, bytes, changed_at)
             VALUES ('kept', 'a', 30, 'stored', sha256('a'), 40, 1),
                ('gone', 'b', 5, 'doomed', NULL, NULL, 1)",
        )
        .await;
    let storage = overview(&office).await.storage;
    assert_eq!(storage.used_bytes, Some(exact(30)));
    assert_eq!(storage.deleted_bytes, Some(exact(5)));
    assert_eq!(new.api_version, aulora_api::API_VERSION);
    assert!(!new.database_version.is_empty() && new.schema >= 1601);
    assert_eq!(new.checked_at, None);
    // A new server isn't alarmed about its first night.
    let backups = about(&new, "backups");
    assert_eq!(backups[0].0, Level::Warning, "{backups:?}");
    assert_eq!(about(&new, "license")[0].0, Level::Off);
    assert_eq!(new.keys.len(), 1);
    assert!(new.keys[0].active && new.keys[0].health == KeyHealth::Ready);

    office.drain().await;
    let looked = overview(&office).await;
    assert_eq!(looked.checked_at, Some(office.server.now()));
    // Nothing is configured, and nothing is asked on the network.
    assert_eq!(about(&looked, "object storage")[0].0, Level::Broken);
    assert_eq!(about(&looked, "calls")[0].0, Level::Off);
    assert_eq!(about(&looked, "push relay")[0].0, Level::Off);
    assert_eq!(about(&looked, "mail")[0].0, Level::Ok);
    let levels: Vec<Level> = looked.checks.iter().map(|check| check.level).collect();
    assert_eq!(levels[0], Level::Broken);
    assert_eq!(levels.last(), Some(&Level::Off));

    office.server.advance(2 * HOUR);
    let stale = overview(&office).await;
    assert_eq!(about(&stale, "checkup")[0].0, Level::Warning);
    // The periodic jobs are late as well.
    assert_eq!(about(&stale, "jobs")[0].0, Level::Broken);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_large_workspace_is_counted_in_the_background() {
    let Some(office) = office(&[]).await else {
        return;
    };
    office
        .sql(
            "INSERT INTO users (id, created_at) SELECT 'u' || n, 1 FROM generate_series(1, 6000) n;
             INSERT INTO members (user_id, joined_at) SELECT 'u' || n, 1
                FROM generate_series(1, 6000) n",
        )
        .await;
    let before = overview(&office).await.counts.members;
    assert!(!before.exact && before.value > 5000 && before.value < 6005);
    office.drain().await;
    let after = overview(&office).await.counts;
    let measured = Count {
        value: 6005,
        exact: false,
    };
    assert_eq!(after.members, measured);
    assert!(after.channels.exact);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn owners_hear_when_backups_fail_or_stop() {
    let Some(office) = office(&[]).await else {
        return;
    };
    let hour_later = async || {
        office.server.advance(HOUR);
        office.drain().await;
        office.letters()
    };
    backup(&office, "succeeded", 0).await;
    assert!(hour_later().await.is_empty());
    let fine = overview(&office).await;
    assert_eq!(about(&fine, "backups")[0].0, Level::Ok);
    assert_eq!(fine.backups.last_good_at, Some(office.server.now() - HOUR));

    // A failure is told at once, although there is a good one from today.
    backup(&office, "failed", 0).await;
    let failed = overview(&office).await;
    assert_eq!(about(&failed, "backups")[0].0, Level::Broken);
    assert!(about(&failed, "backups")[0].1.contains("the disk is full"));
    let last = failed.backups.last.unwrap();
    assert_eq!(last.message.as_deref(), Some("the disk is full"));
    let letters = hour_later().await;
    let to: Vec<&str> = letters.iter().map(|(to, _)| to.as_str()).collect();
    assert_eq!(to, ["mira@example.com", "theo@example.com"]);
    assert!(letters[0].1.contains("the disk is full"));
    // Once, until a week has passed.
    assert!(hour_later().await.is_empty());
    office.server.advance(6 * DAY);
    assert!(hour_later().await.is_empty());
    office.server.advance(DAY);
    let letters = hour_later().await;
    assert_eq!(letters.len(), 2);
    assert!(letters[0].1.contains("Backups have stopped"));

    // After a good one the next trouble is news again.
    backup(&office, "succeeded", 0).await;
    assert!(hour_later().await.is_empty());
    office.server.advance(2 * DAY);
    assert_eq!(hour_later().await.len(), 2);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn owners_still_hear_of_backups_after_a_long_outage_of_the_relay() {
    let Some(office) = office(&[]).await else {
        return;
    };
    let later = async |ms: i64| {
        office.server.advance(ms);
        office.drain().await;
        office.letters()
    };
    let mails = "SELECT count(*) FROM jobs WHERE kind = 'mail.send'";
    let given_up = "SELECT count(*) FROM jobs WHERE kind = 'mail.send' AND state = 'dead'";
    let heard = "SELECT count(*) FROM checkup WHERE backups_mailed_at IS NOT NULL";
    office.net.trick(|tricks| tricks.mail_down = true);
    backup(&office, "failed", 0).await;
    later(HOUR).await;
    // One letter for each owner, however often the server looks meanwhile.
    for _ in 0..13 {
        assert_eq!(office.number(mails).await, 2);
        later(90 * MINUTE).await;
    }
    assert_eq!(office.number(given_up).await, 2);
    assert_eq!(office.number(heard).await, 0);
    office.net.trick(|tricks| tricks.mail_down = false);
    assert!(later(5 * HOUR).await.is_empty());
    let to: Vec<String> = later(HOUR).await.into_iter().map(|(to, _)| to).collect();
    assert_eq!(to, ["mira@example.com", "theo@example.com"]);
    // Now they know, and a week begins.
    assert_eq!(office.number(heard).await, 1);
    assert!(later(HOUR).await.is_empty());

    // What is over before the relay returns isn't told any more.
    backup(&office, "succeeded", 0).await;
    later(HOUR).await;
    office.net.trick(|tricks| tricks.mail_down = true);
    backup(&office, "failed", 0).await;
    later(HOUR).await;
    assert_eq!(office.number(mails).await, 2);
    backup(&office, "succeeded", 0).await;
    office.net.trick(|tricks| tricks.mail_down = false);
    assert!(later(HOUR).await.is_empty());
    assert_eq!(office.number(mails).await, 0);
    office.server.close().await;
}

/// A letter can wait for hours. Then it says what is wrong when it goes out.
#[tokio::test(flavor = "multi_thread")]
async fn a_letter_that_waited_is_about_what_is_wrong_now() {
    let Some(office) = office(&[]).await else {
        return;
    };
    office
        .sql(
            "INSERT INTO users (id, created_at) VALUES ('bot_a', 1), ('bot_b', 1);
             INSERT INTO members (user_id, joined_at, bot_grants) VALUES
                ('bot_a', 1, 0), ('bot_b', 1, 0);
             INSERT INTO bots (id, user_id, name, created_by, created_at, revision, status_at)
                VALUES ('a', 'bot_a', 'Weather', 'lena', 1, 1, 1),
                    ('b', 'bot_b', 'Builds', 'lena', 1, 1, 1);
             INSERT INTO bot_holders (bot_id, held, user_id, beyond, above) VALUES
                ('a', 'token', 'lena', '{}', 0), ('b', 'token', 'lena', '{}', 0)",
        )
        .await;
    office.drain().await;
    office.letters();
    office.net.trick(|tricks| tricks.mail_down = true);
    backup(&office, "failed", 0).await;
    let kick = aulora_api::access::Kick { user: id("lena") };
    office.run("mira", &kick).await.unwrap();
    office.server.advance(HOUR);
    office.drain().await;
    let waits = "SELECT count(*) FROM jobs WHERE kind = 'mail.send'";
    assert_eq!(office.number(waits).await, 5);
    // What the relay refused so far.
    office.letters();

    // Another fault takes the place of the first, and somebody has seen to one of the bots. The
    // relay is back before the server looks at itself again.
    office.server.advance(MINUTE);
    backup(&office, "succeeded", 0).await;
    office
        .sql(
            "UPDATE backup_runs SET without_vault = true WHERE state = 'succeeded';
             UPDATE bot_holders SET lost_at = NULL WHERE bot_id = 'a';
             UPDATE jobs SET run_at = CASE WHEN kind = 'mail.send' THEN 0
                ELSE 9000000000000000 END",
        )
        .await;
    office.net.trick(|tricks| tricks.mail_down = false);
    office.drain().await;
    let letters = office.letters();
    let of = |words: &str| {
        let own = letters.iter().filter(|(_, text)| text.contains(words));
        own.map(|(_, text)| text.as_str()).collect::<Vec<_>>()
    };
    let backups = of("backups of your Aulora server");
    assert_eq!(backups.len(), 2, "{letters:?}");
    for text in backups {
        assert!(text.contains("Vault's storage") && !text.contains("the disk is full"));
    }
    let bots = of("These bots stopped working");
    assert_eq!(bots.len(), 3, "{letters:?}");
    for text in bots {
        assert!(text.contains("Builds") && !text.contains("Weather"));
    }
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn owners_hear_of_every_file_that_was_lost_lately() {
    let Some(office) = office(&[]).await else {
        return;
    };
    let lacks = async |lost: i64, newly: i64| {
        office.server.advance(HOUR);
        backup(&office, "incomplete", 0).await;
        let newest = format!(
            "UPDATE backup_runs SET lost_files = {lost}, newly_lost = {newly}
             WHERE finished_at = (SELECT max(finished_at) FROM backup_runs)"
        );
        office.sql(&newest).await;
        let found = about(&overview(&office).await, "backups");
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].1.contains("has lost"), "{found:?}");
        found[0].0
    };
    // There was none before the first one, so nobody has heard of them yet.
    assert_eq!(lacks(2, 2).await, Level::Broken);
    office.server.advance(HOUR);
    office.drain().await;
    assert_eq!(office.letters().len(), 2);

    // Later they know. Then one file comes back and another one goes, and the number is the same.
    office.server.advance(8 * DAY);
    assert_eq!(lacks(2, 0).await, Level::Warning);
    office.drain().await;
    assert!(office.letters().is_empty());
    assert_eq!(lacks(2, 1).await, Level::Broken);
    office.server.advance(HOUR);
    office.drain().await;
    assert_eq!(office.letters().len(), 2);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_good_backup_is_one_that_lacks_nothing() {
    let Some(office) = office(&[]).await else {
        return;
    };
    backup(&office, "succeeded", 0).await;
    let good = office.server.now();
    let newest = |change: &str| {
        format!(
            "UPDATE backup_runs SET {change}
             WHERE finished_at = (SELECT max(finished_at) FROM backup_runs)"
        )
    };
    for (state, change) in [
        ("incomplete", "lost_files = 2"),
        ("succeeded", "check_passed = false"),
        ("succeeded", "without_vault = true"),
        ("failed", "bytes = NULL"),
    ] {
        office.server.advance(HOUR);
        backup(&office, state, 0).await;
        office.sql(&newest(change)).await;
        let backups = overview(&office).await.backups;
        assert_eq!(backups.last_good_at, Some(good), "{state} {change}");
        assert_eq!(backups.last.unwrap().at, office.server.now());
    }
    office.server.advance(HOUR);
    backup(&office, "succeeded", 0).await;
    let backups = overview(&office).await.backups;
    assert_eq!(backups.last_good_at, Some(office.server.now()));
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn owners_hear_when_a_backup_lacks_the_storage_of_vault() {
    let Some(office) = office(&[]).await else {
        return;
    };
    let hour_later = async || {
        office.server.advance(HOUR);
        office.drain().await;
        office.letters()
    };
    // One from before the column says nothing, like one of a server without that Vault.
    backup(&office, "succeeded", 0).await;
    assert!(hour_later().await.is_empty());
    let fine = about(&overview(&office).await, "backups");
    assert!(fine.len() == 1 && fine[0].0 == Level::Ok, "{fine:?}");

    backup(&office, "succeeded", 0).await;
    let newest = "UPDATE backup_runs SET without_vault = true
        WHERE finished_at = (SELECT max(finished_at) FROM backup_runs)";
    office.sql(newest).await;
    let closed = about(&overview(&office).await, "backups");
    assert!(
        closed.len() == 1 && closed[0].0 == Level::Broken,
        "{closed:?}"
    );
    assert!(closed[0].1.contains("Vault's storage"), "{closed:?}");
    let letters = hour_later().await;
    let to: Vec<&str> = letters.iter().map(|(to, _)| to.as_str()).collect();
    assert_eq!(to, ["mira@example.com", "theo@example.com"]);
    assert!(letters[0].1.contains("Vault's storage"));
    // Once, and a failure after it doesn't hide it.
    assert!(hour_later().await.is_empty());
    backup(&office, "failed", 0).await;
    let both = about(&overview(&office).await, "backups");
    assert!(both.len() == 2 && both[1] == closed[0], "{both:?}");

    // The next whole one ends it.
    office.server.advance(HOUR);
    backup(&office, "succeeded", 0).await;
    let fine = about(&overview(&office).await, "backups");
    assert!(fine.len() == 1 && fine[0].0 == Level::Ok, "{fine:?}");
    assert!(hour_later().await.is_empty());
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_never_had_a_backup_says_so_after_two_days() {
    let Some(office) = office(&[]).await else {
        return;
    };
    office.drain().await;
    assert!(office.letters().is_empty());
    office.server.advance(2 * DAY);
    // Two workers look at the same moment.
    tokio::join!(office.drain(), office.drain());
    let letters = office.letters();
    assert_eq!(letters.len(), 2, "{letters:?}");
    assert!(letters[0].1.contains("There is no backup"));
    let none = overview(&office).await;
    assert_eq!(about(&none, "backups")[0].0, Level::Broken);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restored_copy_leaves_everyone_alone() {
    let relay = [("PUSH_RELAY_URL", RELAY), ("PUSH_RELAY_TOKEN", "synthetic")];
    let Some(office) = office(&relay).await else {
        return;
    };
    backup(&office, "failed", 0).await;
    let token = office.token("mira").await;
    let key = json!({"key": format!("AULORA2_{}", "a".repeat(43))});
    let route = aulora_api::licensing::path::KEY;
    office.post(route, Some(&token), key).await.ok();
    // The same database at another address, before the real server did anything.
    let mut settings = office.server.state.settings().clone();
    settings.origin = "https://copy.example".into();
    let pool = office.server.state.pool().clone();
    let (_, copy) = start(pool, settings, modules()).await.unwrap();
    assert!(copy.held().is_some());
    while run_next(&copy).await.unwrap() {}
    // Not one request, to whomever. `connections/held.rs` plants more work.
    let asked = office.net.take("");
    assert!(asked.is_empty(), "{asked:?}");
    let looked = "SELECT count(*) FROM checkup WHERE at IS NOT NULL
        OR backups_mailed_at IS NOT NULL";
    assert_eq!(office.number(looked).await, 0);
    // It says why no license can be checked.
    let problems = "SELECT count(*) FROM license WHERE problem IS NOT NULL";
    assert_eq!(office.number(problems).await, 1);
    // It still counts, and as much as the real server does.
    let counts = "SELECT count(*) FROM instance_counts";
    let counted = office.number(counts).await;
    office.sql("DELETE FROM instance_counts").await;
    office.server.advance(30 * MINUTE);
    office.drain().await;
    assert!(counted > 0);
    assert_eq!(office.number(counts).await, counted);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deployment_without_nightly_backups_gets_no_mail() {
    let Some(office) = office(&[("BACKUP_ENABLED", "false")]).await else {
        return;
    };
    office.drain().await;
    office.server.advance(30 * DAY);
    office.drain().await;
    assert!(office.letters().is_empty());
    let off = overview(&office).await;
    assert!(!off.backups.nightly && !off.backups.can_switch);
    assert!(about(&off, "backups")[0].1.contains("BACKUP_ENABLED"));
    // An owner can't have more than the deployment allows.
    let refused = office.run("mira", &SwitchNights { on: true }).await;
    assert_eq!(refused.unwrap_err().code(), Code::Conflict);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_owner_turns_the_nightly_backups_off_and_on() {
    let Some(office) = office(&[]).await else {
        return;
    };
    let on = overview(&office).await.backups;
    assert!(on.nightly && on.can_switch);
    for user in ["boss", "lena", "stranger"] {
        let refused = office.run(user, &SwitchNights { on: false }).await;
        assert_eq!(refused.unwrap_err().code(), Code::Denied, "{user}");
    }
    // Twice is once.
    for _ in 0..2 {
        let off = SwitchNights { on: false };
        office.run("mira", &off).await.unwrap();
    }
    assert_eq!(office.audited("instance.backups.update").await, 1);
    let off = overview(&office).await;
    assert!(!off.backups.nightly && off.backups.can_switch);
    assert!(about(&off, "backups")[0].1.contains("an owner"));
    // Nobody is alarmed about something that they chose.
    office.server.advance(30 * DAY);
    office.drain().await;
    assert!(office.letters().is_empty());
    office
        .run("theo", &SwitchNights { on: true })
        .await
        .unwrap();
    assert!(overview(&office).await.backups.nightly);
    assert_eq!(office.audited("instance.backups.update").await, 2);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failure_is_no_mail_any_more_once_the_nightly_backups_are_off() {
    let Some(office) = office(&[]).await else {
        return;
    };
    backup(&office, "failed", 0).await;
    office.server.advance(HOUR);
    office.drain().await;
    assert_eq!(office.letters().len(), 2);
    office
        .run("mira", &SwitchNights { on: false })
        .await
        .unwrap();
    office.server.advance(8 * DAY);
    office.drain().await;
    assert!(office.letters().is_empty());
    // Whoever looks still sees it.
    let off = overview(&office).await;
    let (level, words) = about(&off, "backups").remove(0);
    assert_eq!(level, Level::Warning);
    assert!(words.contains("the disk is full"), "{words}");
    // Switched on again, it is worth a mail again.
    office
        .run("mira", &SwitchNights { on: true })
        .await
        .unwrap();
    office.server.advance(HOUR);
    office.drain().await;
    assert_eq!(office.letters().len(), 2);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn bots_that_the_move_silenced_are_counted_until_they_are_off() {
    let Some(office) = office(&[]).await else {
        return;
    };
    let look = async || {
        office.run("mira", &CheckNow {}).await.unwrap();
        office.drain().await;
        about(&overview(&office).await, "bots")
    };
    assert!(look().await.is_empty());
    office
        .sql(
            "INSERT INTO users (id, created_at) VALUES ('bot_a', 1), ('bot_b', 1), ('bot_c', 1);
             INSERT INTO bots (id, user_id, name, created_by, created_at, revision, status_at,
                stands_still)
             VALUES ('a', 'bot_a', 'Private name', 'mira', 1, 1, 1, true),
                ('b', 'bot_b', 'Other', 'mira', 1, 1, 1, true),
                ('c', 'bot_c', 'Third', 'mira', 1, 1, 1, false)",
        )
        .await;
    let found = look().await;
    assert_eq!(found[0].0, Level::Warning);
    assert!(found[0].1.starts_with("2 bots ran"), "{found:?}");
    assert!(!found[0].1.contains("Private name"), "{found:?}");
    office
        .sql("UPDATE users SET disabled_at = 1 WHERE id = 'bot_b'")
        .await;
    assert!(look().await[0].1.starts_with("1 bot ran"));
    office.sql("UPDATE bots SET stands_still = false").await;
    assert!(look().await.is_empty());
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn dead_jobs_are_seen_and_tried_again() {
    let Some(office) = office(&[]).await else {
        return;
    };
    office.drain().await;
    office
        .sql(
            "INSERT INTO jobs (id, kind, payload, state, run_at, attempts, error, created_at)
             VALUES ('a', 'x.send', '{\"private\": 1}', 'dead', 0, 8, 'older', 0),
                ('b', 'x.send', '{}', 'dead', 0, 8, 'newer', 1),
                ('c', 'x.other', '{}', 'dead', 0, 8, NULL, 1)",
        )
        .await;
    let seen = overview(&office).await;
    assert_eq!(seen.jobs.dead, 3);
    assert_eq!(about(&seen, "jobs")[0].0, Level::Warning);
    let dead = office.ask("mira", &GetDeadJobs {}).await.unwrap();
    let expected = DeadJobs {
        kind: "x.send".into(),
        count: 2,
        error: Some("newer".into()),
        newest_at: 1,
    };
    assert_eq!((dead.len(), &dead[0]), (2, &expected));
    assert!(!serde_json::to_string(&dead).unwrap().contains("private"));

    let retry = RetryJobs {
        kind: "x.send".into(),
    };
    assert_eq!(office.run_as("op-retry", "mira", &retry).await.unwrap(), 2);
    let queued = "SELECT count(*) FROM jobs WHERE kind = 'x.send' AND state = 'queued'
        AND attempts = 0 AND error IS NULL";
    assert_eq!(office.number(queued).await, 2);
    // They give up again, and the first request comes a second time.
    office
        .sql("UPDATE jobs SET state = 'dead' WHERE kind = 'x.send'")
        .await;
    assert_eq!(office.run_as("op-retry", "mira", &retry).await.unwrap(), 2);
    assert_eq!(office.number(queued).await, 0);
    let none = RetryJobs {
        kind: "x.none".into(),
    };
    let refused = office.run("mira", &none).await.unwrap_err();
    assert_eq!(refused.code(), Code::Conflict);
    assert_eq!(office.audited("instance.jobs.retry").await, 1);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn jobs_of_a_newer_version_are_named_and_not_late() {
    let Some(office) = office(&[]).await else {
        return;
    };
    office.drain().await;
    // One was waiting and one was running when the update was rolled back.
    office
        .sql(
            "INSERT INTO jobs (id, kind, key, payload, state, run_at, lease, lease_until,
                created_at)
             VALUES ('a', 'later.sweep', 'periodic', '{}', 'queued', 1, NULL, NULL, 1),
                ('b', 'later.send', NULL, '{}', 'running', 1, 'gone', 1, 1)",
        )
        .await;
    let seen = overview(&office).await;
    let jobs = about(&seen, "jobs");
    assert_eq!(jobs.len(), 2, "{jobs:?}");
    assert_eq!((jobs[0].0, jobs[1].0), (Level::Warning, Level::Ok));
    assert!(jobs[0].1.starts_with("2 waiting"), "{jobs:?}");
    assert!(jobs[0].1.contains("later.send, later.sweep"), "{jobs:?}");
    // No worker takes them, and they hide no job that really is late.
    office.drain().await;
    let left = "SELECT count(*) FROM jobs WHERE kind LIKE 'later.%'";
    assert_eq!(office.number(left).await, 2);
    office.server.advance(2 * HOUR);
    // The periodic jobs of this version are late now, each lane by its name.
    let jobs = about(&overview(&office).await, "jobs");
    let level = |start: &str| {
        let mut found = jobs.iter().filter(|(_, text)| text.starts_with(start));
        found
            .next()
            .unwrap_or_else(|| panic!("{start}: {jobs:?}"))
            .0
    };
    assert_eq!(level("Background work: behind"), Level::Broken);
    assert_eq!(level("Work with other services"), Level::Warning);
    assert_eq!(level("2 waiting"), Level::Warning);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_saved_value_wins_at_once_and_can_be_taken_back() {
    let Some(office) = office(&[("AUTH_RATE_LIMIT_MAX", "50")]).await else {
        return;
    };
    let attempt = async || {
        let wire = json!({"email": "nobody@example.com", "password": "wrong-wrong"});
        office.post(auth::SIGN_IN, None, wire).await
    };
    for _ in 0..3 {
        attempt().await.refused("invalid");
    }
    change(&office, json!([["AUTH_RATE_LIMIT_MAX", " 2 "]]), json!([]))
        .await
        .ok();
    attempt().await.refused("invalid");
    attempt().await.refused("invalid");
    attempt().await.refused("rate_limited");
    let saved = variable(&office, "AUTH_RATE_LIMIT_MAX").await;
    assert_eq!((saved.source, saved.place), (Source::Owner, Place::Here));
    assert_eq!(saved.value.as_deref(), Some("2"));
    assert_eq!(saved.updated_at, Some(office.server.now()));

    // A value that can't be opened any more leaves the deployment's in force.
    office
        .sql("UPDATE instance_overrides SET sealed = replace(sealed, 'v1.1.', 'v1.9.')")
        .await;
    office.server.advance(MINUTE);
    for _ in 0..3 {
        attempt().await.refused("invalid");
    }
    change(&office, json!([]), json!(["AUTH_RATE_LIMIT_MAX"]))
        .await
        .ok();
    let back = variable(&office, "AUTH_RATE_LIMIT_MAX").await;
    // What the deployment set is only said to be there.
    assert_eq!((back.source, back.value), (Source::Environment, None));
    assert_eq!(office.audited("instance.env.override").await, 1);
    assert_eq!(office.audited("instance.env.reset").await, 1);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_secret_goes_in_and_never_comes_out() {
    let deployment = [
        ("PUSH_RELAY_URL", "https://deployment.example"),
        ("PUSH_RELAY_TOKEN", "deploy-deploy-deploy"),
    ];
    let Some(office) = office(&deployment).await else {
        return;
    };
    // The deployment's token never goes to an address that an owner typed.
    let half = change(&office, json!([["PUSH_RELAY_URL", RELAY]]), json!([])).await;
    half.refused("invalid");
    let set = json!([
        ["PUSH_RELAY_URL", RELAY],
        ["PUSH_RELAY_TOKEN", "owner-owner-owner"]
    ]);
    change(&office, set, json!([])).await.ok();
    let half = change(&office, json!([]), json!(["PUSH_RELAY_TOKEN"])).await;
    half.refused("invalid");

    let token = variable(&office, "PUSH_RELAY_TOKEN").await;
    assert!(token.secret);
    assert_eq!((token.source, token.value), (Source::Owner, None));
    let environment = office.ask("mira", &GetEnvironment {}).await.unwrap();
    let shown = serde_json::to_string(&environment).unwrap();
    for table in [
        "instance_overrides",
        "audit_log",
        "stream_events",
        "receipts",
    ] {
        let text = format!("{shown}{}", office.dump(table).await);
        for secret in [
            "owner-owner-owner",
            "deploy-deploy-deploy",
            "deployment.example",
        ] {
            assert!(!text.contains(secret), "{table} has {secret}");
        }
    }
    assert!(office.dump("audit_log").await.contains("PUSH_RELAY_TOKEN"));

    // The checkup asks the owner's relay and not the deployment's.
    let own = Some("owner-owner-owner".to_owned());
    office.net.trick(|tricks| tricks.relay_token = own);
    office.drain().await;
    assert_eq!(
        office.net.take("/v1/wake")[0].url,
        format!("{RELAY}/v1/wake")
    );
    assert_eq!(
        about(&overview(&office).await, "push relay")[0].0,
        Level::Ok
    );
    office.net.trick(|tricks| tricks.status = Some(502));
    office.run("mira", &CheckNow {}).await.unwrap();
    office.run("theo", &CheckNow {}).await.unwrap();
    office.drain().await;
    assert_eq!(office.net.take("/v1/wake").len(), 1);
    let broken = overview(&office).await;
    assert_eq!(about(&broken, "push relay")[0].0, Level::Broken);
    // Switched off, nobody is asked.
    change(&office, json!([["PUSH_RELAY_ENABLED", "false"]]), json!([]))
        .await
        .ok();
    office.run("mira", &CheckNow {}).await.unwrap();
    office.drain().await;
    assert!(office.net.take("/v1/wake").is_empty());
    let (level, why) = about(&overview(&office).await, "push relay").remove(0);
    assert_eq!(level, Level::Off);
    assert!(why.contains("turned off") && why.contains("while they sleep"));
    // With phones that nobody wakes, it isn't just an option that nobody took.
    office
        .sql(
            "INSERT INTO devices (id, user_id, platform, kind, address, address_hash, created_at,
                seen_at)
             VALUES ('d1', 'lena', 'ios', 'ios', 'x', sha256('a'), 1, 1),
                ('d2', 'lena', 'web', 'web', 'y', sha256('b'), 1, 1)",
        )
        .await;
    office.run("mira", &CheckNow {}).await.unwrap();
    office.drain().await;
    let (level, why) = about(&overview(&office).await, "push relay").remove(0);
    assert_eq!(level, Level::Warning);
    assert!(why.contains("1 phone is"), "{why}");
    office.server.close().await;
}

/// Every secret of the server has a value of its own here, and none of them may
/// turn up in anything that a client gets or that is stored for reading.
#[tokio::test(flavor = "multi_thread")]
async fn no_secret_leaves_the_server() {
    let marked: Vec<(&str, String)> = SETTINGS
        .iter()
        .filter(|setting| setting.secret && setting.to.contains(&To::Server))
        // The server really uses these two. The first one is looked for below.
        .filter(|setting| !["AULORA_ENCRYPTION_KEY", "AULORA_RETIRED_KEYS"].contains(&setting.name))
        .map(|setting| {
            (
                setting.name,
                format!("deploy-{}", setting.name.to_lowercase()),
            )
        })
        .collect();
    assert!(marked.iter().any(|(name, _)| *name == "TURN_SECRET"));
    let mut variables: Vec<(&str, &str)> = marked
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .collect();
    // So that the checkup has a use for them.
    variables.extend([
        ("PUSH_RELAY_URL", RELAY),
        ("LIVEKIT_API_URL", LIVEKIT),
        ("LIVEKIT_API_KEY", "aulora"),
        ("TURN_URLS", "turn:relay.example"),
    ]);
    let Some(office) = office(&variables).await else {
        return;
    };
    let mut secrets: Vec<String> = marked.iter().map(|(_, value)| value.clone()).collect();
    secrets.push(support::KEY.into());
    let mut said = Vec::new();

    office.drain().await;
    said.push(views(&office).await);
    // An owner's own secrets, together with the answers to what was wrong.
    let mine = "owner-owner-owner";
    let license = format!("AULORA2_{}", "o".repeat(43));
    secrets.extend([mine.to_owned(), license.clone()]);
    let token = office.token("mira").await;
    let long = mine.repeat(1000);
    for (route, wire) in [
        (path::SETTINGS, json!({"set": [["PUSH_RELAY_TOKEN", mine]]})),
        (path::SETTINGS, json!({"set": [["PUSH_RELAY_TOKEN", long]]})),
        (path::SETTINGS, json!({ "set": mine })),
        (licensing::path::KEY, json!({"key": [license]})),
        (licensing::path::KEY, json!(license)),
        (
            path::SETTINGS,
            json!({"set": [["PUSH_RELAY_TOKEN", format!("a\n{mine}")]]}),
        ),
        (path::SETTINGS, json!({"set": [["PUSH_RELAY_URL", mine]]})),
        (path::SETTINGS, json!({"set": [["TURN_TTL_SECONDS", mine]]})),
        (path::SETTINGS, json!({"set": [["TURN_SECRET", mine]]})),
        (auth::SETTINGS, json!({"set": [["OIDC_ISSUER", mine]]})),
        (licensing::path::KEY, json!({"key": format!("{license}!")})),
    ] {
        let answer = office.post(route, Some(&token), wire).await;
        assert_ne!(answer.status, 200, "{answer:?}");
        said.push(answer.text);
    }
    let pair = json!([["PUSH_RELAY_URL", RELAY], ["PUSH_RELAY_TOKEN", mine]]);
    change(&office, pair, json!([])).await.ok();
    let sign_in = json!({"set": [["GITHUB_CLIENT_ID", "id"], ["GITHUB_CLIENT_SECRET", mine]]});
    let answer = office.post(auth::SETTINGS, Some(&token), sign_in).await;
    said.push(answer.ok().to_string());
    let key = json!({ "key": license });
    let answer = office.post(licensing::path::KEY, Some(&token), key).await;
    said.push(answer.ok().to_string());

    // While everything works, while everything answers wrongly, and while
    // nothing answers.
    for (status, down) in [(None, false), (Some(500), false), (None, true)] {
        office.net.trick(|tricks| {
            tricks.status = status;
            tricks.down = down;
        });
        office.server.advance(HOUR);
        office.drain().await;
        said.push(views(&office).await);
    }
    for table in [
        "audit_log",
        "stream_events",
        "receipts",
        "jobs",
        "checkup",
        "license",
        "license_report_keys",
        "instance_overrides",
        "setting_overrides",
    ] {
        said.push(office.dump(table).await);
    }
    for text in &said {
        for secret in &secrets {
            assert!(!text.contains(secret), "{secret} is in {text}");
        }
    }
    // The names are there, so this did look at the right places.
    assert!(said.iter().any(|text| text.contains("PUSH_RELAY_TOKEN")));
    office.server.close().await;
}

/// Everything about the server that an owner can ask for.
async fn views(office: &Office) -> String {
    let (caller, _) = office.server.sign_in("mira").await;
    let mut all = String::new();
    for name in [
        GetOverview::NAME,
        GetEnvironment::NAME,
        GetDeadJobs::NAME,
        GetSignInSettings::NAME,
        GetMailSettings::NAME,
        licensing::GetLicense::NAME,
        licensing::GetUsage::NAME,
        Backups::NAME,
        GetUpdates::NAME,
        Audit::NAME,
    ] {
        let answer = query(&office.server.state, &caller, name, json!({})).await;
        all.push_str(
            &answer
                .unwrap_or_else(|e| panic!("{name}: {e:?}"))
                .to_string(),
        );
    }
    all
}

#[tokio::test(flavor = "multi_thread")]
async fn the_push_relay_is_asked_what_it_can_answer_and_wakes_nobody() {
    let relay = [("PUSH_RELAY_URL", RELAY), ("PUSH_RELAY_TOKEN", "synthetic")];
    let Some(office) = office(&relay).await else {
        return;
    };
    let look = async |status: Option<u16>, down: bool, token: &str| {
        office.net.trick(|tricks| {
            tricks.status = status;
            tricks.down = down;
            tricks.relay_token = Some(token.into());
        });
        office.run("mira", &CheckNow {}).await.unwrap();
        office.drain().await;
        let mut found = about(&overview(&office).await, "push relay");
        assert_eq!(found.len(), 1, "{found:?}");
        found.remove(0)
    };
    let (level, detail) = look(None, false, "synthetic").await;
    assert_eq!(level, Level::Ok, "{detail}");
    let (level, detail) = look(None, false, "another-one").await;
    assert_eq!(level, Level::Broken);
    assert!(detail.contains("PUSH_RELAY_TOKEN"), "{detail}");
    // Whatever else can answer at an address, or not.
    for (status, part) in [
        (200, "Something else"),
        (301, "Something else"),
        // A web server's own, and not the relay's.
        (400, "Something else"),
        (404, "Something else"),
        (405, "Something else"),
        (500, "broken itself"),
        (502, "broken itself"),
        (503, "broken itself"),
    ] {
        let (level, detail) = look(Some(status), false, "synthetic").await;
        assert_eq!(level, Level::Broken, "{status}");
        assert!(detail.contains(part), "{status}: {detail}");
    }
    let (level, detail) = look(None, true, "synthetic").await;
    assert_eq!(level, Level::Broken);
    assert!(detail.contains("can't be reached"), "{detail}");

    let asked = office.net.take("");
    let asked: Vec<_> = asked.iter().filter(|a| a.url.starts_with(RELAY)).collect();
    // The first regular checkup ran with the first question.
    assert!(asked.len() >= 11, "{}", asked.len());
    for one in asked {
        assert_eq!(one.url, format!("{RELAY}/v1/wake"));
        assert_eq!(one.bearer.as_deref(), Some("synthetic"));
        assert!(serde_json::from_slice::<Value>(&one.raw).is_err());
    }
    assert_eq!(office.net.woken.load(Ordering::SeqCst), 0);
    office.server.close().await;
}

/// A page of a web server at LiveKit's address is no LiveKit.
#[tokio::test(flavor = "multi_thread")]
async fn livekit_has_to_answer_like_livekit() {
    let calls = [
        ("LIVEKIT_API_URL", LIVEKIT),
        ("LIVEKIT_API_KEY", "synthetic"),
        ("LIVEKIT_API_SECRET", "synthetic"),
    ];
    let Some(office) = office(&calls).await else {
        return;
    };
    for (status, level, part) in [
        (None, Level::Ok, "knows the key"),
        // The stand-in's body is `null` then, as little a list as HTML is.
        (Some(200), Level::Broken, "Something else"),
        (Some(404), Level::Broken, "Something else"),
        (Some(401), Level::Broken, "refuses the key"),
        (Some(503), Level::Broken, "HTTP 503"),
    ] {
        office.net.trick(|tricks| tricks.status = status);
        office.run("mira", &CheckNow {}).await.unwrap();
        office.drain().await;
        let found = about(&overview(&office).await, "calls");
        assert_eq!(found[0].0, level, "{status:?}: {found:?}");
        assert!(found[0].1.contains(part), "{status:?}: {found:?}");
    }
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_of_several_servers_does_the_checkup() {
    let relay = [("PUSH_RELAY_URL", RELAY), ("PUSH_RELAY_TOKEN", "synthetic")];
    let Some(office) = office(&relay).await else {
        return;
    };
    let pool = office.server.state.pool().clone();
    let settings = office.server.state.settings().clone();
    let (_, second) = start(pool, settings, modules()).await.unwrap();
    for _ in 0..3 {
        let other = async { while run_next(&second).await.unwrap() {} };
        tokio::join!(office.drain(), other);
        assert_eq!(office.net.take("/v1/wake").len(), 1);
        office.server.advance(30 * MINUTE);
    }
    let rows = "SELECT count(*) FROM jobs WHERE kind = 'administration.checkup'";
    assert_eq!(office.number(rows).await, 1);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_regular_look_joins_no_call() {
    let calls = [
        ("LIVEKIT_API_URL", LIVEKIT),
        ("LIVEKIT_API_KEY", "synthetic"),
        ("LIVEKIT_API_SECRET", "synthetic"),
        ("TURN_URLS", "turn:relay.example:3478"),
        ("TURN_SECRET", "synthetic"),
    ];
    let Some(office) = office(&calls).await else {
        return;
    };
    office.drain().await;
    // It asks LiveKit's API for its rooms. So does the sweep of calls, whose
    // token has no subject.
    let looks = office.net.take("/ListRooms");
    let from_checkup = looks.iter().filter(|asked| {
        let token = asked.bearer.as_deref().unwrap();
        let claims = URL_SAFE_NO_PAD.decode(token.split('.').nth(1).unwrap());
        let claims: Value = serde_json::from_slice(&claims.unwrap()).unwrap();
        claims["sub"] == "doctor"
    });
    assert_eq!(from_checkup.count(), 1);
    // Nobody does anything else there.
    let mut others = office.net.take("").into_iter();
    assert!(!others.any(|asked| asked.url.starts_with(LIVEKIT)));
    let seen = overview(&office).await;
    assert_eq!(about(&seen, "calls")[0].0, Level::Ok);
    let relay = about(&seen, "call relay");
    assert_eq!((relay.len(), relay[0].0), (1, Level::Warning));
    assert!(relay[0].1.contains("never tried"), "{relay:?}");
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_mail_relay_sees_a_sign_in_once_a_day() {
    let Some(office) = office(&[]).await else {
        return;
    };
    let signed_in = "SELECT coalesce(mail_signed_in_at, 0) FROM checkup";
    let look = async |later: i64| {
        office.server.advance(later);
        office.drain().await;
        (office.number(signed_in).await, office.server.now())
    };
    let (first, now) = look(0).await;
    assert_eq!(first, now);
    assert_eq!(look(30 * MINUTE).await.0, first);
    // Another account at the relay.
    let token = office.token("mira").await;
    let wire = json!({
        "provider": "resend", "sender": "Aulora <aulora@team.example>", "port": 443,
        "tls": "none", "resendKey": "another",
    });
    office.post(auth::MAIL, Some(&token), wire).await.ok();
    let (changed, now) = look(30 * MINUTE).await;
    assert_eq!(changed, now);
    assert_eq!(look(DAY - MINUTE).await.0, changed);
    let (next, now) = look(30 * MINUTE).await;
    assert_eq!(next, now);
    // An owner who asks wants to know it now.
    office.run("mira", &CheckNow {}).await.unwrap();
    let (asked, now) = look(MINUTE).await;
    assert_eq!(asked, now);
    // A failure is forgotten only once it works again.
    office
        .sql("UPDATE mail_settings SET sender = 'nobody'")
        .await;
    assert_eq!(look(30 * MINUTE).await.0, 0);
    office
        .sql("UPDATE mail_settings SET sender = 'a@team.example'")
        .await;
    let (works, now) = look(30 * MINUTE).await;
    assert_eq!(works, now);
    assert!(!office.dump("checkup").await.contains("another"));
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_changes_change_nothing() {
    let Some(office) = office(&[]).await else {
        return;
    };
    let good = ["TURN_TTL_SECONDS", "60"];
    for (set, clear) in [
        (json!([]), json!([])),
        (
            json!([good, ["AULORA_SITE_URL", "https://x.example"]]),
            json!([]),
        ),
        (json!([good, ["TURN_TTL_SECONDS", "61"]]), json!([])),
        (json!([good]), json!(["TURN_TTL_SECONDS"])),
        (json!([good, ["TURN_URLS", "https://x.example"]]), json!([])),
        (json!([good]), json!(["DATABASE_URL"])),
    ] {
        let label = format!("{set} {clear}");
        let answer = change(&office, set, clear).await;
        assert_eq!(answer.body["code"], "invalid", "{label}");
    }
    let (_, token) = office.server.sign_in("mira").await;
    office.server.advance(11 * MINUTE);
    let wire = json!({ "set": [good] });
    let answer = office.post(path::SETTINGS, Some(&token), wire).await;
    answer.refused("confirm_required");
    assert_eq!(
        office
            .number("SELECT count(*) FROM instance_overrides")
            .await,
        0
    );
    assert_eq!(office.audited("instance.env.override").await, 0);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_deployment_can_forbid_changes() {
    let locked = [("AULORA_ALLOW_UI_ENV_OVERRIDES", "false")];
    let Some(office) = office(&locked).await else {
        return;
    };
    let answer = change(&office, json!([["TURN_TTL_SECONDS", "60"]]), json!([])).await;
    answer.refused("denied");
    let environment = office.ask("mira", &GetEnvironment {}).await.unwrap();
    assert!(environment.locked);
    // Storage limits are no variables, as in 1.x.
    let limits = SetStorage {
        quota_bytes: 0,
        max_upload_bytes: 1024,
    };
    office.run("mira", &limits).await.unwrap();
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn every_variable_says_where_it_can_be_changed() {
    let Some(office) = office(&[("GITHUB_CLIENT_SECRET", "synthetic")]).await else {
        return;
    };
    for (key, place, source) in [
        ("GITHUB_CLIENT_SECRET", Place::SignIn, Source::Environment),
        ("AULORA_EMAIL_FROM", Place::Mail, Source::Environment),
        ("TURN_URLS", Place::Here, Source::Unset),
        ("UPLOAD_MAX_BYTES", Place::Storage, Source::Unset),
        (
            "AULORA_ENCRYPTION_KEY",
            Place::Deployment,
            Source::Environment,
        ),
        (
            "AULORA_ALLOW_UI_ENV_OVERRIDES",
            Place::Deployment,
            Source::Unset,
        ),
    ] {
        let found = variable(&office, key).await;
        assert_eq!((found.place, found.source), (place, source), "{key}");
        assert_eq!(found.value, None, "{key}");
        assert!(!found.help.is_empty());
    }
    // One that identity keeps.
    let token = office.token("mira").await;
    let wire = json!({"set": [["GITHUB_CLIENT_ID", "id"], ["GITHUB_CLIENT_SECRET", "own"]]});
    office.post(auth::SETTINGS, Some(&token), wire).await.ok();
    let found = variable(&office, "GITHUB_CLIENT_SECRET").await;
    assert_eq!((found.source, found.value), (Source::Owner, None));
    // Nothing that only other containers get, because its state is unknown.
    let environment = office.ask("mira", &GetEnvironment {}).await.unwrap();
    let keys: Vec<&str> = environment
        .variables
        .iter()
        .map(|v| v.key.as_str())
        .collect();
    assert!(!keys.contains(&"POSTGRES_PASSWORD") && keys.contains(&"DATABASE_URL"));
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn storage_limits_come_from_the_owner_once_saved() {
    const GIB: i64 = 1024 * 1024 * 1024;
    let Some(office) = office(&[("UPLOAD_MAX_BYTES", "2048")]).await else {
        return;
    };
    let limits = async || {
        let storage = overview(&office).await.storage;
        (storage.quota_bytes, storage.max_upload_bytes)
    };
    assert_eq!(limits().await, (0, 2048));
    let set = |quota_bytes, max_upload_bytes| SetStorage {
        quota_bytes,
        max_upload_bytes,
    };
    for wrong in [
        set(-1, 1024),
        set(0, 1023),
        set(2048, 4096),
        set(1 << 53, 1024),
        set(0, 1 << 53),
    ] {
        let refused = office.run("mira", &wrong).await.unwrap_err();
        assert_eq!(refused.code(), Code::Invalid, "{wrong:?}");
    }
    assert_eq!(limits().await, (0, 2048));
    // Two owners at once: one of them is last, and both are in the log.
    let (one, two) = (set(GIB, GIB), set(0, 4096));
    let (a, b) = tokio::join!(office.run("mira", &one), office.run("theo", &two));
    a.unwrap();
    b.unwrap();
    assert!([(GIB, GIB), (0, 4096)].contains(&limits().await));
    assert_eq!(office.audited("instance.storage.update").await, 2);
    office.server.close().await;
}

/// Someone may have typed a password into the wrong field, so no refusal says
/// what was sent.
#[tokio::test(flavor = "multi_thread")]
async fn no_route_repeats_what_it_could_not_read() {
    let Some(office) = office(&[]).await else {
        return;
    };
    let token = office.token("mira").await;
    let sent = "typed-typed-typed";
    let overview = format!("{}/{}", aulora_api::QUERY, GetOverview::NAME);
    for route in [
        auth::REGISTER,
        auth::VERIFY,
        auth::RESEND,
        auth::SIGN_IN,
        auth::FACTOR,
        auth::EXCHANGE,
        auth::CONNECT,
        auth::RESET,
        auth::RESET_FINISH,
        auth::CONFIRM,
        auth::PASSWORD,
        auth::FACTOR_ENABLE,
        auth::FACTOR_REMOVE,
        auth::CLAIM,
        auth::SETTINGS,
        auth::PROBE,
        auth::MAIL,
        auth::MAIL_TEST,
        path::SETTINGS,
        licensing::path::KEY,
        aulora_api::COMMAND,
        &overview,
    ] {
        let answer = office.post(route, Some(&token), json!(sent)).await;
        answer.refused("invalid");
        assert!(
            answer.body["message"]
                .as_str()
                .unwrap()
                .contains("malformed")
        );
        assert!(!answer.text.contains(sent), "{route}: {}", answer.text);
    }
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_may_be_larger_than_one_request_through_the_proxy() {
    let Some(office) = office(&[("AULORA_MAX_UPLOAD", "8m")]).await else {
        return;
    };
    const MIB: i64 = 1024 * 1024;
    assert_eq!(
        overview(&office).await.storage.max_upload_bytes,
        25 * MIB,
        "files arrive in parts"
    );
    let set = |max_upload_bytes| SetStorage {
        quota_bytes: 0,
        max_upload_bytes,
    };
    let most = 16 * 1024 * MIB;
    office.run("mira", &set(most)).await.unwrap();
    assert_eq!(overview(&office).await.storage.max_upload_bytes, most);
    let refused = office.run("mira", &set(most + 1)).await.unwrap_err();
    assert_eq!(refused.code(), Code::Invalid);
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_key_is_shown_for_as_long_as_it_is_missing() {
    let Some(office) = office(&[]).await else {
        return;
    };
    // The second server has an older key in a sealed Vault, and the first one
    // doesn't know of it.
    office
        .sql(
            "INSERT INTO encryption_keys (version, provider, kek_id, status, retired_at)
             VALUES ('0', 'vault', 'aulora-kek', 'retired', now())",
        )
        .await;
    let older = json!({"0": {
        "AULORA_EKM_PROVIDER": "vault", "VAULT_ADDR": VAULT, "VAULT_TOKEN": "synthetic",
        "AULORA_KEK_WRAPPED": "vault:v1:synthetic",
    }});
    let pool = office.server.state.pool().clone();
    let mut settings = office.server.state.settings().clone();
    let older = older.to_string();
    settings.env = settings.env.with("AULORA_RETIRED_KEYS", &older);
    office.net.trick(|tricks| tricks.status = Some(503));
    let (_, second) = start(pool, settings, modules()).await.unwrap();
    let (caller, _) = office.server.sign_in("mira").await;
    let seen = async || {
        let answer = query(&second, &caller, GetOverview::NAME, json!({})).await;
        let seen: Overview = serde_json::from_value(answer.unwrap()).unwrap();
        about(&seen, "encryption key")
    };
    // At once, and not twice after the checkup.
    let broken = seen().await;
    assert_eq!((broken.len(), broken[0].0), (2, Level::Broken));
    for part in ["older version 0", "Vault is sealed", "keeps trying"] {
        assert!(broken[0].1.contains(part), "{broken:?}");
    }
    while run_next(&second).await.unwrap() {}
    assert_eq!(seen().await, broken);
    // A server that has every key doesn't repeat what the other one found.
    let whole = overview(&office).await;
    let keys = about(&whole, "encryption key");
    assert_eq!((keys.len(), keys[0].0), (1, Level::Ok));

    // Someone opens Vault. No checkup runs, and the overview knows.
    office.net.trick(|tricks| tricks.status = None);
    let opened = async {
        while seen().await[0].0 == Level::Broken {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let opened = tokio::time::timeout(Duration::from_secs(20), opened).await;
    opened.expect("the overview still says that the key is missing");
    office.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn owners_follow_changes_until_they_are_no_owners() {
    let Some(office) = office(&[]).await else {
        return;
    };
    let token = office.token("theo").await;
    let mut socket = office.server.connect(&token).await;
    socket.subscribe(STREAM, None).await;
    let Some(Server::Snapshot { data, .. }) = socket.next().await else {
        panic!("no snapshot");
    };
    assert_eq!(data, json!({}));
    let Some(Server::Ready { cursor, .. }) = socket.next().await else {
        panic!("not ready");
    };
    let limits = SetStorage {
        quota_bytes: 0,
        max_upload_bytes: 1024,
    };
    office.run("mira", &limits).await.unwrap();
    let Some(Server::Event { kind, data, .. }) = socket.next().await else {
        panic!("no event");
    };
    assert_eq!((kind.as_str(), data), ("storage", Some(json!({}))));

    // Back after a lost connection, it gets what it missed.
    drop(socket);
    let mut socket = office.server.connect(&token).await;
    let stream = STREAM.into();
    let cursor = Some(cursor);
    socket.send(&Client::Subscribe { stream, cursor }).await;
    assert!(matches!(socket.next().await, Some(Server::Event { .. })));
    assert!(matches!(socket.next().await, Some(Server::Ready { .. })));

    let demote = Demote { user: id("theo") };
    office.run("mira", &demote).await.unwrap();
    office.run("mira", &limits).await.unwrap();
    let Some(Server::Closed { error, .. }) = socket.next().await else {
        panic!("the stream goes on");
    };
    assert_eq!(error.code, Code::Denied);
    office.server.close().await;
}
