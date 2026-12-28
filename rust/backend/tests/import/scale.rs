//! Large histories. How long the messages take to find their places is measured by
//! `rust-import-scale.yml`, for two sizes, so that a step shows whose time grows faster
//! than the history. The workflow adds the memory and the slowest statements.
use crate::{
    chat::small,
    world::{World, rehearsal},
};
use aulora_backend::import::{Interrupted, Options};
use std::time::{Duration, Instant};

const MIB: i64 = 1024 * 1024;
/// For a million messages, in a history of any size.
const LIMIT: Duration = Duration::from_secs(120);
/// How much longer each message may take in the largest history than in the smallest.
const GROWTH: f64 = 1.5;

/// Messages that wait for their place, as reading an export leaves them. Half of them
/// are in one channel and the rest in a hundred others. There are threads with ten
/// replies, one message in ten has a quote, one in five names two people and one in a
/// hundred is deleted. The import has seen as many other rows.
fn history(messages: u32) -> String {
    format!(
        "INSERT INTO users (id, created_at) SELECT 'u' || n, 1 FROM generate_series(0, 511) n;
         INSERT INTO import_rows
         SELECT 'scale', 'rows', 'm' || n, 'stored' FROM generate_series(0, {messages} - 1) n;
         INSERT INTO message_imports (id, channel_id, place, thread, quote, author_id,
            created_at, body, attachments, mention_users, mention_channels, mention_categories,
            mention_everyone, mention_here, deleted_at)
         SELECT 'm' || n, CASE WHEN n % 2 = 0 THEN 'c0' ELSE 'c' || n % 200 END, t.at * 4096,
            CASE WHEN n % 7 = 3 AND t.root >= 0 THEN 'm' || t.root END,
            CASE WHEN n % 10 = 1 AND n >= 2000 THEN 'm' || n - 2000 END,
            'u' || (hashint8(n) & 511), t.at,
            CASE WHEN n % 100 <> 0
                THEN 'aulora-sse-v1.2.' || repeat(md5(n::text), 8) END,
            '{{}}',
            CASE WHEN n % 5 = 0 AND n % 100 <> 0
                THEN ARRAY['u' || n % 250, 'u' || 250 + n % 250] ELSE '{{}}' END,
            '{{}}', '{{}}', false, false, CASE WHEN n % 100 = 0 THEN t.at END
         FROM generate_series(0::bigint, {messages} - 1) n
         CROSS JOIN LATERAL (SELECT 1790000000000 + n * 250 AS at,
            -- In the same channel, and never a reply itself.
            n - 200 - 1400 * (n / 1400 % 10) AS root) t"
    )
}

/// A workspace whose import stopped before the messages, and its digest.
async fn waiting(world: &World, messages: u32) -> String {
    let (export, _) = small();
    let digest = export.write(&world.directory);
    step(world, &digest).await;
    world.sql(&history(messages)).await;
    digest
}

/// Goes on for one transaction.
async fn step(world: &World, digest: &str) {
    let options = Options {
        interrupt: Some(1),
        ..rehearsal(digest)
    };
    let error = world.import(&options).await.unwrap_err();
    assert!(error.is::<Interrupted>(), "{error:#}");
}

/// The export knows none of these messages, so this only checks that they fit together.
async fn fits(world: &World, messages: u32) {
    let report = world.verify(0).await.unwrap();
    let wrong = report.of_kind("difference").find(|n| n.feature == "chat");
    assert!(wrong.is_none(), "{wrong:?}");
    assert_eq!(
        world.count("messages WHERE seq > 0").await,
        i64::from(messages)
    );
    assert!(world.count("messages WHERE reply_count > 5").await > 0);
    assert_eq!(world.count("message_imports").await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_history_goes_on_with_the_channel_where_it_stopped() {
    let Some(world) = World::new().await else {
        return;
    };
    // Three parts: the large channel, and the others in two.
    const MESSAGES: u32 = 45_000;
    let all = i64::from(MESSAGES);
    let digest = waiting(&world, MESSAGES).await;
    let mut left = vec![all];
    while left.last() != Some(&0) {
        step(&world, &digest).await;
        let now = world.count("message_imports").await;
        // Each message is in exactly one of the two, whenever it stops.
        assert_eq!(world.count("messages").await, all - now);
        if left.last() != Some(&now) {
            left.push(now);
            assert!(world.serve().await.is_err(), "half an import was opened");
            assert!(world.verify(0).await.is_err(), "half an import passed");
        }
    }
    assert_eq!(left[1], all / 2);
    assert_eq!(left.len(), 4, "{left:?}");
    world.import(&rehearsal(&digest)).await.unwrap();
    fits(&world, MESSAGES).await;
    // What an operator sees grow during a part: each message once, in blocks of a
    // thousand for each connection.
    let written = number(&world, "SELECT last_value FROM message_imports_written").await;
    assert!((all..all + 10_000).contains(&written), "{written}");
    world.close().await;
}

async fn number(world: &World, sql: &str) -> i64 {
    sqlx::query_scalar(sql)
        .fetch_one(&world.pool)
        .await
        .unwrap()
}

/// Seconds for each million messages.
fn pace(messages: u32, time: Duration) -> f64 {
    time.as_secs_f64() * 1e6 / f64::from(messages)
}

async fn measure(messages: u32) -> Duration {
    let world = World::new().await.expect("a test database");
    let start = Instant::now();
    let digest = waiting(&world, messages).await;
    println!("scale: {messages} messages wait, {:.1?}", start.elapsed());

    let log = "SELECT pg_wal_lsn_diff(pg_current_wal_lsn(), '0/0')::bigint";
    let spilled = "SELECT temp_bytes FROM pg_stat_database WHERE datname = current_database()";
    let old_log = number(&world, log).await;
    let old_spilled = number(&world, spilled).await;
    let start = Instant::now();
    world.import(&rehearsal(&digest)).await.unwrap();
    let time = start.elapsed();
    println!(
        "scale: {messages} messages connected in {time:.1?}, {:.1} s for each million",
        pace(messages, time)
    );
    // Postgres reports its counters with a delay.
    tokio::time::sleep(Duration::from_secs(2)).await;
    println!(
        "scale: messages with indexes {} MiB, {} MiB of log, {} MiB of temporary files",
        number(&world, "SELECT pg_total_relation_size('messages')").await / MIB,
        (number(&world, log).await - old_log) / MIB,
        (number(&world, spilled).await - old_spilled) / MIB
    );
    for table in ["message_mentions", "thread_participants"] {
        println!("scale: {} rows in {table}", world.count(table).await);
    }
    let start = Instant::now();
    fits(&world, messages).await;
    println!("scale: checked as a whole in {:.1?}", start.elapsed());
    world.close().await;
    time
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "takes minutes. rust-import-scale.yml runs it"]
async fn the_time_grows_with_the_history_and_no_faster() {
    let sizes = std::env::var("AULORA_SCALE_MESSAGES").unwrap_or("1000000,5000000".into());
    let mut paces = Vec::new();
    for size in sizes.split(',') {
        let messages = size.trim().parse::<u32>().unwrap();
        paces.push(pace(messages, measure(messages).await));
    }
    for pace in &paces {
        assert!(*pace <= LIMIT.as_secs_f64(), "too slow: {paces:?}");
    }
    let (first, last) = (paces[0], paces[paces.len() - 1]);
    assert!(last <= first * GROWTH, "it grows too fast: {paces:?}");
}
