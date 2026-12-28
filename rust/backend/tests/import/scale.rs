//! Large histories. How long the messages take to find their places is measured by
//! `rust-import-scale.yml`, for two sizes, so that a step shows whose time grows faster
//! than the history. The workflow adds the memory and the slowest statements.
use crate::{
    chat::small,
    world::{World, rehearsal},
};
use aulora_backend::import::{Interrupted, LARGE_SETS, Options};
use sqlx::Row;
use std::time::{Duration, Instant};

const MIB: i64 = 1024 * 1024;
/// For a million messages, in a history of any size.
const LIMIT: Duration = Duration::from_secs(120);
/// A statement that runs for so long shows its plan.
const SLOW: Duration = Duration::from_secs(60);
/// Without any progress for so long, the measurement gives up.
const STUCK: Duration = Duration::from_secs(300);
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

/// The statement that has been running longest, as another connection sees it.
struct Running {
    pid: i32,
    started: String,
    seconds: f64,
    text: String,
}

async fn running(world: &World) -> Option<Running> {
    let row: Option<(i32, String, f64, String)> = sqlx::query_as(
        "SELECT pid, query_start::text,
            extract(epoch FROM clock_timestamp() - query_start)::float8, query
         FROM pg_stat_activity WHERE datname = current_database() AND state = 'active'
            AND backend_type = 'client backend' AND pid <> pg_backend_pid()
         ORDER BY query_start LIMIT 1",
    )
    .fetch_optional(&world.pool)
    .await
    .unwrap();
    row.map(|(pid, started, seconds, text)| Running {
        pid,
        started,
        seconds,
        text,
    })
}

/// How Postgres would run this statement, for the channels that come next. It isn't run.
/// The tables are those that the running one sees, because Postgres looks at their size
/// and not at what is committed.
async fn plan(world: &World, text: &str, settings: &[&str]) -> Result<String, sqlx::Error> {
    // The first part as the import cuts it: one large channel, or several up to 20,000.
    let channels: Option<String> = sqlx::query_scalar(
        "SELECT quote_literal(array_agg(channel_id)::text) || '::text[]' FROM (
            SELECT channel_id, row_number() OVER o AS n, sum(count(*)) OVER o AS upto
            FROM message_imports GROUP BY channel_id
            WINDOW o AS (ORDER BY count(*) DESC, channel_id)) x
         WHERE n = 1 OR upto <= 20000",
    )
    .fetch_one(&world.pool)
    .await?;
    let sql = match channels {
        Some(channels) if !text.contains("$2") => {
            format!("EXPLAIN {}", text.replace("$1", &channels))
        }
        _ => format!("EXPLAIN (GENERIC_PLAN) {text}"),
    };
    let mut tx = world.pool.begin().await?;
    for setting in settings {
        sqlx::query(setting).execute(&mut *tx).await?;
    }
    let rows = sqlx::raw_sql(&sql).fetch_all(&mut *tx).await?;
    let lines: Result<Vec<String>, _> = rows.iter().map(|row| row.try_get(0)).collect();
    Ok(lines?.join("\nscale: "))
}

/// Which plan it has depends on the settings of its connection, and nobody else can see
/// those. So this shows both if they differ.
async fn explained(world: &World, text: &str) -> String {
    let short: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = short.chars().take(200).collect();
    let show = |plan: Result<String, sqlx::Error>| plan.unwrap_or_else(|e| format!("no plan: {e}"));
    let large = show(plan(world, text, &LARGE_SETS).await);
    let plain = show(plan(world, text, &[]).await);
    let mut said =
        format!("scale: statement: {short}\nscale: plan for large sets:\nscale: {large}");
    if plain != large {
        said += &format!("\nscale: plan with the defaults:\nscale: {plain}");
    }
    said
}

/// Returns only if nothing has moved for a while: no other statement and not one more
/// message written. It says then which statement it was, and which connection has it.
async fn stuck(world: &World, slow: Duration, limit: Duration) -> (String, Option<i32>) {
    let written = "SELECT last_value FROM message_imports_written";
    let mut last = (0, String::new());
    let mut since = Instant::now();
    let mut told = (String::new(), String::new());
    loop {
        tokio::time::sleep((limit / 10).min(Duration::from_secs(5))).await;
        let now = running(world).await;
        let started = now.as_ref().map(|now| now.started.clone());
        let mark = (number(world, written).await, started.unwrap_or_default());
        if mark != last {
            last = mark;
            since = Instant::now();
        }
        if let Some(now) = &now
            && now.seconds >= slow.as_secs_f64()
            && told.0 != now.started
        {
            let plan = explained(world, &now.text).await;
            println!("scale: running for {:.0} s already\n{plan}", now.seconds);
            told = (now.started.clone(), plan);
        }
        if since.elapsed() >= limit {
            let Some(now) = now else {
                return (format!("no statement ran for {limit:?}"), None);
            };
            let why = format!(
                "no progress for {limit:?}. This has been running for {:.0} s\n{}",
                now.seconds, told.1
            );
            return (why, Some(now.pid));
        }
    }
}

/// Only once nobody waits for the statement any more. Its error could otherwise be heard
/// before the reason, and look like a fault of the import.
async fn cancel(world: &World, pid: Option<i32>) {
    sqlx::query("SELECT pg_cancel_backend($1)")
        .bind(pid)
        .execute(&world.pool)
        .await
        .unwrap();
}

/// Waits for a part of the import, but not for one that hangs.
async fn guarded<T>(world: &World, work: impl Future<Output = T>) -> T {
    let (why, pid) = tokio::select! {
        done = work => return done,
        why = stuck(world, SLOW, STUCK) => why,
    };
    println!("scale: stopped, {why}");
    cancel(world, pid).await;
    panic!("{why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_statement_that_hangs_is_stopped_and_shows_its_plan() {
    let Some(world) = World::new().await else {
        return;
    };
    waiting(&world, 2_000).await;
    let hangs =
        sqlx::query("SELECT pg_sleep(600) FROM message_imports WHERE channel_id = ANY($1) LIMIT 1")
            .bind(vec!["c0".to_owned()])
            .execute(&world.pool);
    let (why, pid) = tokio::select! {
        done = hangs => panic!("{done:?}"),
        why = stuck(&world, Duration::ZERO, Duration::from_secs(2)) => why,
    };
    cancel(&world, pid).await;
    assert!(why.contains("no progress for 2s"), "{why}");
    assert!(why.contains("pg_sleep"), "{why}");
    // With the first part's channel instead of the parameter.
    assert!(why.contains("on message_imports"), "{why}");
    assert!(why.contains("'{c0"), "{why}");
    for _ in 0..50 {
        if running(&world).await.is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(running(&world).await.is_none(), "it still runs");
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
    let done = guarded(&world, world.import(&rehearsal(&digest))).await;
    done.unwrap();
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
    guarded(&world, fits(&world, messages)).await;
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
