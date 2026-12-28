//! How long the last step of the messages takes on a large server. It connects
//! and numbers all of them in one transaction. `rust-import-scale.yml` runs this
//! and adds how much memory Postgres needed.
//!
//! The step can stay whole while a million messages take less than five minutes
//! and 512 MiB. Whoever interrupts it starts it again from the beginning, and
//! the old server is frozen meanwhile.
use crate::{
    chat::small,
    world::{World, rehearsal},
};
use aulora_backend::import::{Interrupted, Options};
use std::time::Instant;

const MIB: i64 = 1024 * 1024;

/// What the first part of the import leaves, without the slow part of sealing
/// and reading an export: 200 channels, threads with ten replies, one message in
/// ten with a quote, one in five that names two people, one in a hundred deleted.
fn history(messages: u32) -> String {
    format!(
        "INSERT INTO users (id, created_at) SELECT 'u' || n, 1 FROM generate_series(0, 511) n;
         INSERT INTO messages (id, channel_id, seq, author_id, created_at, body, mention_users,
            deleted_at, last_reply_at, repliers)
         SELECT 'm' || n, 'c' || n % 200, -n - 1, 'u' || (hashint8(n) & 511), t.at,
            CASE WHEN n % 100 <> 0
                THEN 'aulora-sse-v1.2.' || repeat(md5(n::text), 8) END,
            CASE WHEN n % 5 = 0 AND n % 100 <> 0
                THEN ARRAY['u' || n % 250, 'u' || 250 + n % 250] ELSE '{{}}' END,
            CASE WHEN n % 100 = 0 THEN t.at END,
            t.at * 4096,
            ARRAY[CASE WHEN n % 7 = 3 AND t.root >= 0 THEN 'm' || t.root ELSE '' END,
                CASE WHEN n % 10 = 1 AND n >= 2000 THEN 'm' || n - 2000 ELSE '' END]
         FROM generate_series(0::bigint, {messages} - 1) n
         CROSS JOIN LATERAL (SELECT 1790000000000 + n * 250 AS at,
            -- In the same channel, and never a reply itself.
            n - 200 - 1400 * (n / 1400 % 10) AS root) t"
    )
}

async fn number(world: &World, sql: &str) -> i64 {
    sqlx::query_scalar(sql)
        .fetch_one(&world.pool)
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "takes minutes. rust-import-scale.yml runs it"]
async fn the_last_step_on_a_long_history() {
    let world = World::new().await.expect("a test database");
    let messages = std::env::var("AULORA_SCALE_MESSAGES")
        .map_or(1_000_000, |count| count.parse::<u32>().unwrap());
    let (export, _) = small();
    let digest = export.write(&world.directory);
    // It claims the database, and stops long before the messages.
    let options = Options {
        interrupt: Some(1),
        ..rehearsal(&digest)
    };
    let error = world.import(&options).await.unwrap_err();
    assert!(error.is::<Interrupted>(), "{error:#}");
    let start = Instant::now();
    world.sql(&history(messages)).await;
    println!(
        "scale: {messages} messages stored in {:.1?}",
        start.elapsed()
    );

    let size = "SELECT pg_total_relation_size('messages')";
    let log = "SELECT pg_wal_lsn_diff(pg_current_wal_lsn(), '0/0')::bigint";
    let spilled = "SELECT temp_bytes FROM pg_stat_database WHERE datname = current_database()";
    let (old_size, old_log) = (number(&world, size).await, number(&world, log).await);
    let old_spilled = number(&world, spilled).await;
    let start = Instant::now();
    world.import(&rehearsal(&digest)).await.unwrap();
    println!("scale: last step {:.1?}", start.elapsed());
    // Postgres reports its counters with a delay.
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    println!(
        "scale: messages with indexes {} MiB before and {} MiB after, {} MiB of log, {} MiB of \
         temporary files",
        old_size / MIB,
        number(&world, size).await / MIB,
        (number(&world, log).await - old_log) / MIB,
        (number(&world, spilled).await - old_spilled) / MIB
    );
    for table in ["message_mentions", "thread_participants"] {
        println!("scale: {} rows in {table}", world.count(table).await);
    }

    // The export knows none of these messages, so this only checks that they
    // fit together.
    let start = Instant::now();
    let report = world.verify(0).await.unwrap();
    println!("scale: checked as a whole in {:.1?}", start.elapsed());
    let wrong = report.of_kind("difference").find(|n| n.feature == "chat");
    assert!(wrong.is_none(), "{wrong:?}");
    assert_eq!(
        world.count("messages WHERE seq > 0").await,
        i64::from(messages)
    );
    assert!(world.count("messages WHERE reply_count > 5").await > 0);
    world.close().await;
}
