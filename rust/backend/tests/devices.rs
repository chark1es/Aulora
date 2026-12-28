//! What it costs when many devices open everything at once, as after an update of the server,
//! and when everybody's access may have changed. Each follows as much as a desktop does in a
//! large workspace. `rust-devices.yml` runs this by hand.
mod support;

use aulora_api::{
    Client, Query, Server,
    access::{GetSettings, Permissions, UpdateSettings},
};
use aulora_backend::{Caller, execute, modules, query};
use serde_json::json;
use std::time::{Duration, Instant};
use support::{Fixture, Socket, call, server_with};
use tokio::task::JoinSet;

/// The most that the desktop follows, in `rust/crates/account/src/counts.rs`.
const STREAMS: usize = 180;

async fn transactions(server: &Fixture) -> i64 {
    // Each process of Postgres reports its numbers after a second of rest at the latest.
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    sqlx::query_scalar(
        "SELECT xact_commit + xact_rollback FROM pg_stat_database
         WHERE datname = current_database()",
    )
    .fetch_one(server.state.pool())
    .await
    .unwrap()
}

/// Of sorted times, the one below which so many percent are.
fn percentile(sorted: &[Duration], percent: usize) -> u128 {
    let last = sorted.len().saturating_sub(1);
    sorted[last * percent / 100].as_millis()
}

/// Waits for all of this work, and asks something as `owner` all the while. Returns what came
/// of the work, and how long each of these questions took, sorted.
async fn meanwhile<T: 'static>(
    server: &Fixture,
    owner: &Caller,
    mut work: JoinSet<T>,
) -> (Vec<T>, Vec<Duration>) {
    let (mut done, mut others) = (Vec::new(), Vec::new());
    while !work.is_empty() {
        let asked = Instant::now();
        let settings = query(&server.state, owner, GetSettings::NAME, json!({})).await;
        settings.expect("the server was too busy to answer");
        others.push(asked.elapsed());
        while let Some(one) = work.try_join_next() {
            done.push(one.unwrap());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    others.sort();
    (done, others)
}

fn told(what: &str, times: &[Duration]) {
    println!(
        "devices: {what} {} ms (half), {} ms (95%), {} ms (all)",
        percentile(times, 50),
        percentile(times, 95),
        percentile(times, 100)
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "it measures, and takes minutes"]
async fn every_device_checks_all_its_streams_after_a_change_for_everybody() {
    let devices = std::env::var("AULORA_SCALE_DEVICES").ok();
    let devices: usize = devices.map_or(100, |count| count.parse().unwrap());
    let Some(server) = server_with(modules(), |_| {}).await else {
        return;
    };
    let names: Vec<String> = (0..devices).map(|n| format!("person{n}")).collect();
    let mut tokens = Vec::new();
    for name in &names {
        tokens.push(server.sign_in(name).await.1);
    }
    let (owner, _) = server.sign_in("owner").await;
    // Fixed texts, so that this also compiles with the sqlx of an older state to compare with.
    let pool = server.state.pool();
    sqlx::query(
        "INSERT INTO roles (id, name, position, permissions)
         VALUES ('everyone', 'everyone', 0, $1)",
    )
    .bind(i64::try_from(Permissions::ALL.bits()).unwrap())
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO channels (id, kind, position, created_at)
         SELECT 'c' || n, 'text', n, 1 FROM generate_series(1, $1::int) n",
    )
    .bind(i32::try_from(STREAMS).unwrap())
    .execute(pool)
    .await
    .unwrap();
    for sql in [
        "UPDATE workspace SET id = 'w', claimed_at = 1",
        "INSERT INTO members (user_id, owner, joined_at)
         SELECT id, id = 'owner', 1 FROM users",
        "INSERT INTO channel_members SELECT c.id, u.id, 1 FROM channels c CROSS JOIN users u",
    ] {
        sqlx::query(sql).execute(pool).await.unwrap();
    }

    let started = Instant::now();
    let mut opening = JoinSet::new();
    for token in tokens {
        let address = server.address.clone();
        opening.spawn(async move {
            let mut socket = Fixture::connect_to(&address, &token).await;
            // As clients do it: by name, so the channel on the screen comes last.
            for n in 1..=STREAMS {
                socket.subscribe(&format!("activity:c{n}"), None).await;
            }
            socket.subscribe("chat:c1", None).await;
            let (mut ready, mut contents, mut shown) = (0, 0, Duration::ZERO);
            while ready <= STREAMS {
                match socket.next().await.expect("the server closed the socket") {
                    Server::Ready { stream, .. } => {
                        ready += 1;
                        assert_eq!(contents, ready, "{stream} came without its content");
                        if stream == "chat:c1" {
                            shown = started.elapsed();
                        }
                    }
                    Server::Snapshot { stream, data, .. } => {
                        contents += 1;
                        if let Some(channel) = stream.strip_prefix("activity:") {
                            assert_eq!(data["channel"], channel);
                        }
                    }
                    other => panic!("{other:?}"),
                }
            }
            (started.elapsed(), shown, socket)
        });
    }
    let (devices_open, others) = meanwhile(&server, &owner, opening).await;
    println!(
        "devices: {devices} with {STREAMS} streams each, {} connections to the database",
        server.state.pool().options().get_max_connections()
    );
    let (mut opened, mut shown) = (Vec::new(), Vec::new());
    let mut sockets: Vec<Socket> = Vec::new();
    for (all, screen, socket) in devices_open {
        opened.push(all);
        shown.push(screen);
        sockets.push(socket);
    }
    opened.sort();
    shown.sort();
    // Good enough are 10 seconds for 200 devices and 50 for 1,000, and 500 ms (95%) for
    // somebody else.
    println!(
        "devices: all were ready after {} ms",
        percentile(&opened, 100)
    );
    told("what is on the screen was there after", &shown);
    told("meanwhile somebody else was answered after", &others);

    let before = transactions(&server).await;
    let change: UpdateSettings = serde_json::from_value(json!({"voiceEnabled": false})).unwrap();
    let change = call("change", server.now(), &change);
    execute(&server.state, &owner, &change).await.unwrap();
    // It was committed just now. A socket checks all its streams before it answers.
    let changed = Instant::now();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut waiting = JoinSet::new();
    for mut socket in sockets {
        waiting.spawn(async move {
            socket.send(&Client::Ping).await;
            while socket.next().await.expect("the server closed the socket") != Server::Pong {}
            (changed.elapsed(), socket)
        });
    }
    let (checked, others) = meanwhile(&server, &owner, waiting).await;
    let (mut times, quiet): (Vec<Duration>, Vec<Socket>) = checked.into_iter().unzip();
    times.sort();
    let after = transactions(&server).await;
    told("a change for everybody was checked after", &times);
    println!("devices: it took {} transactions", after - before);
    told("meanwhile somebody else was answered after", &others);
    // Every quiet socket checks its access each 30 seconds, also if nothing happens.
    let before = transactions(&server).await;
    let started = Instant::now();
    tokio::time::sleep(Duration::from_secs(60)).await;
    let checks = transactions(&server).await - before;
    let each_second = checks as f64 / started.elapsed().as_secs_f64();
    println!("devices: at rest they need {each_second:.0} transactions a second");
    drop(quiet);
    server.close().await;
}
