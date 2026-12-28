//! What it costs when everybody's access may have changed, with many devices that follow as
//! much as a desktop does in a large workspace. `rust-devices.yml` runs this by hand.
mod support;

use aulora_api::{
    Client, Query, Server,
    access::{GetSettings, UpdateSettings},
};
use aulora_backend::{execute, modules, query};
use serde_json::json;
use sqlx::AssertSqlSafe;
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
    sqlx::raw_sql(AssertSqlSafe(format!(
        "UPDATE workspace SET id = 'w', claimed_at = 1;
         INSERT INTO roles (id, name, position, permissions)
            VALUES ('everyone', 'everyone', 0, {all});
         INSERT INTO members (user_id, owner, joined_at)
            SELECT id, id = 'owner', 1 FROM users;
         INSERT INTO channels (id, kind, position, created_at)
            SELECT 'c' || n, 'text', n, 1 FROM generate_series(1, {STREAMS}) n;
         INSERT INTO channel_members SELECT c.id, u.id, 1 FROM channels c CROSS JOIN users u;",
        all = aulora_api::access::Permissions::ALL.bits(),
    )))
    .execute(server.state.pool())
    .await
    .unwrap();

    let started = Instant::now();
    let mut opening = JoinSet::new();
    for token in tokens {
        let address = server.address.clone();
        opening.spawn(async move {
            let mut socket = Fixture::connect_to(&address, &token).await;
            for n in 1..=STREAMS {
                socket.subscribe(&format!("activity:c{n}"), None).await;
            }
            let mut ready = 0;
            while ready < STREAMS {
                match socket.next().await.expect("the server closed the socket") {
                    Server::Ready { .. } => ready += 1,
                    Server::Snapshot { .. } => {}
                    other => panic!("{other:?}"),
                }
            }
            socket
        });
    }
    let sockets: Vec<Socket> = opening.join_all().await;
    let opened = started.elapsed();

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
    // Somebody else goes on working meanwhile.
    let mut others = Vec::new();
    let (mut times, mut quiet) = (Vec::new(), Vec::new());
    while times.len() < devices {
        let asked = Instant::now();
        let settings = query(&server.state, &owner, GetSettings::NAME, json!({})).await;
        settings.expect("the server was too busy to answer");
        others.push(asked.elapsed());
        while let Some(done) = waiting.try_join_next() {
            let (time, socket) = done.unwrap();
            times.push(time);
            quiet.push(socket);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    times.sort();
    others.sort();
    let after = transactions(&server).await;
    println!(
        "devices: {devices} with {STREAMS} streams each, {} connections to the database",
        server.state.pool().options().get_max_connections()
    );
    println!("devices: all were ready after {} ms", opened.as_millis());
    println!(
        "devices: a change for everybody was checked after {} ms (half), {} ms (95%), {} ms (all)",
        percentile(&times, 50),
        percentile(&times, 95),
        percentile(&times, 100)
    );
    println!("devices: it took {} transactions", after - before);
    println!(
        "devices: somebody else was answered after {} ms (half), {} ms (95%), {} ms (all) meanwhile",
        percentile(&others, 50),
        percentile(&others, 95),
        percentile(&others, 100)
    );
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
