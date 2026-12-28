//! Large histories. `rust-import-scale.yml` measures how long one takes to be read, stored,
//! connected and compared, for two sizes, so that a step shows whose time grows faster than
//! the history. It also says how much memory and disk that needs. The workflow adds the
//! memory of Postgres and the slowest statements.
use crate::{
    chat::small,
    content::{account, member, user},
    export::{Root, extend, hex},
    memory::{forget_peak, peak},
    world::{World, rehearsal},
};
use aulora_backend::import::{Interrupted, LARGE_SETS, Options};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{AssertSqlSafe, Row};
use std::{
    io::Write,
    path::Path,
    time::{Duration, Instant},
};
use zip::write::SimpleFileOptions;

const MIB: i64 = 1024 * 1024;
/// For each step with a million messages, in a history of any size.
const LIMIT: Duration = Duration::from_secs(120);
/// A statement that runs for so long shows its plan.
const SLOW: Duration = Duration::from_secs(60);
/// Without any progress for so long, the measurement gives up.
const STUCK: Duration = Duration::from_secs(300);
/// How much longer each message may take in the largest history than in the smallest.
const GROWTH: f64 = 1.5;
/// In MiB, for the import itself. The workflow has a limit for Postgres.
const MEMORY: u64 = 1024;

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

/// What the import makes for itself is missing until the export has been checked, and with
/// many messages that takes a while. Any other fault is one.
fn made_later<T: Default>(found: Result<T, sqlx::Error>) -> T {
    match found {
        Ok(found) => found,
        // Postgres has no such table or sequence.
        Err(sqlx::Error::Database(e)) if e.code().as_deref() == Some("42P01") => T::default(),
        Err(e) => panic!("{e}"),
    }
}

/// The statement that has been running longest, as another connection sees it. Those of
/// [`Seen`] say nothing about the import.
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
            AND query NOT LIKE '%pg_ls_waldir%' AND query NOT LIKE '%/* seen */%'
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
async fn plan(world: &World, text: &str, settings: &[&'static str]) -> Result<String, sqlx::Error> {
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
        sqlx::query(*setting).execute(&mut *tx).await?;
    }
    let rows = sqlx::raw_sql(AssertSqlSafe(sql))
        .fetch_all(&mut *tx)
        .await?;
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
        let count: Result<i64, _> = sqlx::query_scalar(written)
            .persistent(false)
            .fetch_one(&world.pool)
            .await;
        let mark = (made_later(count), started.unwrap_or_default());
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

/// As while a large export is checked, before the import has made its tables.
#[tokio::test(flavor = "multi_thread")]
async fn the_watchers_can_begin_before_the_import_has_written_anything() {
    let Some(world) = World::new().await else {
        return;
    };
    let mut seen = Seen::new();
    let found = tokio::select! {
        found = stuck(&world, SLOW, Duration::from_secs(2)) => found,
        () = seen.watch(&world, 1) => unreachable!("it never ends"),
    };
    // What the watchers ask themselves doesn't count as progress.
    assert_eq!(found, ("no statement ran for 2s".to_owned(), None));
    assert!(seen.begun.is_none() && seen.most.database > 0);
    world.close().await;
}

async fn number(world: &World, sql: &str) -> i64 {
    sqlx::query_scalar(AssertSqlSafe(sql))
        .fetch_one(&world.pool)
        .await
        .unwrap()
}

/// An ID as long as those of Convex, and in no order either.
fn name(n: u32) -> String {
    const LETTERS: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
    let (mut id, mut state) = (String::from("j"), u64::from(n));
    while id.len() < 32 {
        // SplitMix64.
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = (state ^ (state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^= mixed >> 31;
        for place in 0..(32 - id.len()).min(12) {
            id.push(char::from(LETTERS[((mixed >> (place * 5)) & 31) as usize]));
        }
    }
    id
}

const PEOPLE: u32 = 512;

fn person(n: u32) -> String {
    name(u32::MAX - n)
}
fn channel(n: u32) -> String {
    name(u32::MAX - 1000 - n)
}
/// Of a message that 1.x didn't have any more.
fn gone() -> String {
    name(u32::MAX - 2000)
}

/// Mostly a line or two, and now and then a page.
fn text(n: u32) -> String {
    const WORDS: &str = "the release moves to friday because two checks still fail there and ";
    let length = match n % 50 {
        7 => 2000,
        _ => 10 + (n as usize * 7919) % 200,
    };
    let mut text = format!("{n} ");
    while text.len() < length {
        text.push_str(WORDS);
    }
    text.truncate(length);
    text
}

/// One message as 1.x stored it, in a history like that of [`history`]. One in a hundred
/// quotes a message that is gone.
fn line(root: &Root, n: u32) -> String {
    let place = channel(if n.is_multiple_of(2) { 0 } else { n % 200 });
    let mut row = json!({
        "_id": name(n), "_creationTime": 1_790_000_000_000.25 + f64::from(n) * 250.0,
        "channelId": place, "authorId": person(n.wrapping_mul(2_654_435_761) >> 23),
        "ciphertext": root.seal("2", "message", &place, &text(n)),
        "attachmentIds": [], "mentionUserIds": [],
    });
    if n.is_multiple_of(5) {
        row["mentionUserIds"] = json!([person(n % 250), person(250 + n % 250)]);
    }
    // In the same channel, and never a reply itself.
    let first = n.checked_sub(200 + 1400 * (n / 1400 % 10));
    if let Some(first) = first.filter(|_| n % 7 == 3) {
        row["threadRootId"] = name(first).into();
    }
    if n % 10 == 1 && n >= 2000 {
        let quote = if n % 100 == 51 {
            gone()
        } else {
            name(n - 2000)
        };
        row["replyToId"] = quote.into();
    }
    if n.is_multiple_of(100) {
        row["deletedAt"] = json!(1_796_000_000_000.0);
    }
    format!("{row}\n")
}

/// Writes a workspace with this many messages, each sealed as 1.x did it. They are never in
/// memory together. Returns the digest.
fn exported(directory: &Path, messages: u32) -> String {
    let (mut export, root) = small();
    for n in 0..PEOPLE {
        let id = person(n);
        user(
            &mut export,
            &id,
            &format!("person{n}@example.com"),
            json!({}),
        );
        account(&mut export, &format!("login{n}"), &id, "credential", &id);
        member(&mut export, &format!("member{n}"), &id, &["@everyone"]);
    }
    for n in std::iter::once(0).chain((1..200).step_by(2)) {
        let row = json!({
            "kind": "text", "overrides": [], "archived": false,
            "nameCiphertext": root.seal("2", "channel.name", "", &format!("channel {n}")),
        });
        export.row("channels", &channel(n), row);
    }
    export.write(directory);
    extend(directory, |zip, manifest| {
        let options = SimpleFileOptions::default()
            .compression_level(Some(1))
            .large_file(true);
        zip.start_file("messages/documents.jsonl", options).unwrap();
        let (mut hash, mut bytes) = (Sha256::new(), 0);
        for n in 0..messages {
            let line = line(&root, n);
            hash.update(&line);
            bytes += line.len();
            zip.write_all(line.as_bytes()).unwrap();
        }
        manifest["tables"]["messages"] = json!({
            "rows": messages, "bytes": bytes, "sha256": hex(&hash.finalize()),
        });
    })
}

/// What Postgres has on its disk, in bytes. All of it is asked at once, so that the sum is
/// what one moment needed.
#[derive(Clone, Copy, Debug, Default)]
struct Disk {
    database: i64,
    temporary: i64,
    log: i64,
}

impl Disk {
    fn total(self) -> i64 {
        self.database + self.temporary + self.log
    }
}

/// Several processes that work on one join share a folder of temporary files.
const DISK: &str = "SELECT pg_database_size(current_database()),
    (SELECT coalesce(sum((pg_stat_file('base/pgsql_tmp/' || path, true)).size), 0)::bigint
     FROM (SELECT path FROM pg_ls_dir('base/pgsql_tmp', true, false) AS path
        UNION ALL
        SELECT folder || '/' || file FROM pg_ls_dir('base/pgsql_tmp', true, false) AS folder,
            LATERAL pg_ls_dir('base/pgsql_tmp/' || folder, true, false) AS file
        WHERE folder LIKE '%.fileset') files),
    (SELECT sum(size)::bigint FROM pg_ls_waldir())";

/// What another connection sees while an import or its verification runs.
struct Seen {
    start: Instant,
    /// When the first message was asked for, when all were stored, and when all had their
    /// place.
    begun: Option<Duration>,
    read: Option<Duration>,
    connected: Option<Duration>,
    /// The moment with the most on the disk.
    most: Disk,
    temporary: i64,
}

impl Seen {
    fn new() -> Self {
        Self {
            start: Instant::now(),
            begun: None,
            read: None,
            connected: None,
            most: Disk::default(),
            temporary: 0,
        }
    }

    async fn look(&mut self, world: &World, messages: u32) {
        let step: Result<Option<(i64, bool)>, _> = sqlx::query_as(
            "SELECT /* seen */ position, finished FROM import_steps
             WHERE feature = 'chat' AND source = 'messages'",
        )
        .persistent(false)
        .fetch_optional(&world.pool)
        .await;
        let step = made_later(step);
        let now = Some(self.start.elapsed());
        if let Some((position, finished)) = step {
            self.begun = self.begun.or(now);
            if position >= i64::from(messages) {
                self.read = self.read.or(now);
            }
            if finished {
                self.connected = self.connected.or(now);
            }
        }
        let (database, temporary, log): (i64, i64, i64) =
            sqlx::query_as(DISK).fetch_one(&world.pool).await.unwrap();
        let disk = Disk {
            database,
            temporary,
            log,
        };
        if disk.total() > self.most.total() {
            self.most = disk;
        }
        self.temporary = self.temporary.max(temporary);
    }

    /// Never returns by itself.
    async fn watch(&mut self, world: &World, messages: u32) {
        loop {
            self.look(world, messages).await;
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// The most memory of this process, in MiB.
    fn tell(&self, what: &str) -> u64 {
        let peak = peak();
        println!("scale: {what} needed at most {peak} MiB of our own memory");
        println!(
            "scale: {what} needed at most {} MiB of disk at one moment: {} of database, {} of \
             temporary files, {} of log. Temporary files alone never took more than {} MiB",
            self.most.total() / MIB,
            self.most.database / MIB,
            self.most.temporary / MIB,
            self.most.log / MIB,
            self.temporary / MIB
        );
        peak
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_history_with_sealed_messages_moves_and_a_broken_one_is_given_up() {
    let Some(world) = World::new().await else {
        return;
    };
    const MESSAGES: u32 = 3000;
    let digest = exported(&world.directory, MESSAGES);
    let mut seen = Seen::new();
    seen.look(&world, MESSAGES).await;
    assert!(seen.begun.is_none() && seen.most.database > 0 && seen.most.log > 0);
    let report = world.import(&rehearsal(&digest)).await.unwrap();
    seen.look(&world, MESSAGES).await;
    assert!(seen.begun.is_some() && seen.read.is_some() && seen.connected.is_some());
    // The quotes that lead nowhere.
    assert_eq!(report.of_kind("unresolved").count(), 10, "{report}");
    let report = world.verify(0).await.unwrap();
    assert!(report.verified, "{report}");
    assert!(world.count("messages WHERE thread_id IS NOT NULL").await > 300);
    let quotes = "messages WHERE reply_to IS NOT NULL";
    assert_eq!(world.count(quotes).await, 90);

    // Nobody needs three thousand examples, and with millions they would fill the memory.
    world
        .sql("UPDATE messages SET edited_at = 5 WHERE deleted_at IS NULL")
        .await;
    let report = world.verify(0).await.unwrap();
    assert!(!report.verified);
    let differences: Vec<_> = report.of_kind("difference").collect();
    assert_eq!(report.count("difference"), 3 * 495 + 1);
    // The report holds a thousand with the same reason. It says how many there are.
    assert_eq!(differences.len(), 1_000 + 1);
    assert!(differences.iter().any(|note| note.same == 3 * 495));
    let last = differences.iter().find(|note| note.id == "all").unwrap();
    assert!(last.message.contains("first 1500 rows"), "{last:?}");
    world.close().await;
}

/// Seconds for each million messages.
fn pace(messages: u32, time: Duration) -> f64 {
    time.as_secs_f64() * 1e6 / f64::from(messages)
}

/// The parts of a move whose time is measured, in seconds for each million messages.
const PARTS: [&str; 3] = [
    "reading and storing",
    "connecting",
    "reading again and comparing",
];

async fn measure(messages: u32) -> [f64; 3] {
    let world = World::new().await.expect("a test database");
    let start = Instant::now();
    let digest = exported(&world.directory, messages);
    let archive = std::fs::metadata(world.directory.join("convex.zip")).unwrap();
    println!(
        "scale: {messages} messages sealed and exported in {:.1?}, {} MiB",
        start.elapsed(),
        archive.len() / 1024 / 1024
    );

    let log = "SELECT pg_wal_lsn_diff(pg_current_wal_lsn(), '0/0')::bigint";
    let old_log = number(&world, log).await;
    let options = rehearsal(&digest);
    forget_peak();
    let mut seen = Seen::new();
    let done = tokio::select! {
        done = guarded(&world, world.import(&options)) => done,
        () = seen.watch(&world, messages) => unreachable!("it never ends"),
    };
    done.unwrap();
    seen.look(&world, messages).await;
    let (begun, read) = (seen.begun.unwrap(), seen.read.unwrap());
    let connected = seen.connected.unwrap();
    println!("scale: checked before the first message in {begun:.1?}");
    for (what, time) in [(PARTS[0], read - begun), (PARTS[1], connected - read)] {
        let each = pace(messages, time);
        println!("scale: {what} took {time:.1?}, {each:.1} s for each million");
    }
    let importing = seen.tell("the import");
    let size = "SELECT pg_total_relation_size";
    println!(
        "scale: {} MiB of messages with indexes, {} of what became of each row, {} still in the \
         waiting table, {} of log written",
        number(&world, &format!("{size}('messages')")).await / MIB,
        number(&world, &format!("{size}('import_rows')")).await / MIB,
        number(&world, &format!("{size}('message_imports')")).await / MIB,
        (number(&world, log).await - old_log) / MIB
    );
    for table in ["message_mentions", "thread_participants", "import_notes"] {
        println!("scale: {} rows in {table}", world.count(table).await);
    }

    forget_peak();
    let mut seen = Seen::new();
    let done = tokio::select! {
        done = guarded(&world, world.verify(0)) => done,
        () = seen.watch(&world, messages) => unreachable!("it never ends"),
    };
    let compared = seen.start.elapsed();
    let report = done.unwrap();
    assert!(report.verified, "{report}");
    let each = pace(messages, compared);
    println!(
        "scale: {} took {compared:.1?}, {each:.1} s for each million",
        PARTS[2]
    );
    let verifying = seen.tell("the verification");
    for peak in [importing, verifying] {
        assert!(peak <= MEMORY, "{peak} MiB");
    }
    let stored = world.count("messages WHERE seq > 0").await;
    assert_eq!(stored, i64::from(messages));
    world.close().await;
    [
        pace(messages, read - begun),
        pace(messages, connected - read),
        each,
    ]
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "takes minutes. rust-import-scale.yml runs it"]
async fn the_time_grows_with_the_history_and_no_faster() {
    let sizes = std::env::var("AULORA_SCALE_MESSAGES").unwrap_or("1000000,5000000".into());
    let mut histories = Vec::new();
    for size in sizes.split(',') {
        let paces = measure(size.trim().parse().unwrap()).await;
        // Before a larger one begins.
        for (what, pace) in PARTS.iter().zip(paces) {
            assert!(pace <= LIMIT.as_secs_f64(), "{what} is too slow: {pace}");
        }
        histories.push(paces);
    }
    for (part, what) in PARTS.iter().enumerate() {
        let paces: Vec<f64> = histories.iter().map(|paces| paces[part]).collect();
        let (first, last) = (paces[0], paces[paces.len() - 1]);
        assert!(last <= first * GROWTH, "{what} grows too fast: {paces:?}");
    }
}
