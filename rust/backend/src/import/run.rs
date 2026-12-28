//! Copies and verifies, one bounded transaction at a time.
use super::{
    Options, Progress, check,
    meter::{EVERY, Meter, Written, watched},
    plain, progress,
    report::Report,
    source::{BATCH_ROWS, Batch, STORAGE, Source},
    tables::Plan,
    target::{Entry, Import, Kind, Missing, Note, Old, Outcome, Raw, Reference, Target, refused},
};
use crate::{
    Module, Result, Settings, build,
    keys::{self, PgRegistry},
    prepare,
};
use anyhow::{Context as _, anyhow, bail, ensure};
use aulora_api::Id;
use aulora_crypto::{KeyState, Keyring, Providers, Registry, Status, attest, rotate};
use serde::Deserialize;
use serde_json::Value;
use sqlx::{AssertSqlSafe, Connection, PgConnection, PgPool, postgres::PgPoolOptions};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

/// One import or verification at a time on one database.
const LOCK: i64 = 0x696d_706f_7274;
/// After so many differences the comparison of a table stops. A few examples are enough to
/// find the reason, and one for each of millions of rows would fill the memory.
const MOST_DIFFERENCES: usize = 1000;
/// What a migration writes by itself, and how to see that nobody used it.
const SEEDED: [(&str, &str); 13] = [
    ("workspace", "id IS NOT NULL"),
    // The first server that starts writes its address here.
    (
        "installation",
        "origin IS NOT NULL OR held_since IS NOT NULL",
    ),
    ("host_updates", "seen_at IS NOT NULL OR request IS NOT NULL"),
    ("setup", "claimed_at IS NOT NULL OR token_hash IS NOT NULL"),
    ("attachment_import_name", "false"),
    ("bot_event_places", "last > 0 OR pruned > 0"),
    ("bot_runner", "seen_at IS NOT NULL"),
    // One row each, which a server fills in and an import may.
    ("checkup", "first_at IS NOT NULL OR at IS NOT NULL"),
    ("storage_limits", "quota_bytes IS NOT NULL"),
    (
        "license",
        "key_hash IS NOT NULL OR attempted_at IS NOT NULL",
    ),
    ("file_gate", "restored OR NOT writes_open"),
    ("file_policy", "generation > 0"),
    // Anything but the defaults: from an import, an owner or the transcriber.
    (
        "transcription",
        "(id, provider, base_url, model, retention_days, speech_model, speech_status, loaded)
            <> ('transcription', 'openrouter', 'https://openrouter.ai/api/v1', '', 30,
                'parakeet-tdt-0.6b-v3', 'not_installed', false)
         OR num_nonnulls(api_key, language, style, speech_error, speech_at, seen_at) > 0",
    ),
];
const OWN: [&str; 5] = [
    "_sqlx_migrations",
    "imports",
    "import_steps",
    "import_rows",
    "import_notes",
];
/// What must stay empty, because it would let someone in or reach someone.
const QUIET: [(&str, &str, &str); 7] = [
    ("sessions", "true", "a session"),
    ("handoffs", "true", "a sign-in that is under way"),
    ("factor_challenges", "true", "a sign-in that is under way"),
    ("email_proofs", "true", "a mailed code"),
    ("password_resets", "true", "a mailed link"),
    ("jobs", "key IS DISTINCT FROM 'periodic'", "a queued job"),
    ("stream_events", "true", "an event"),
];

/// Holds the lock on a connection of its own. Postgres frees it when the
/// process ends, however that happens.
struct Lock(PgConnection);

impl Lock {
    async fn take(pool: &PgPool) -> anyhow::Result<Self> {
        let mut db = pool.acquire().await?.detach();
        // The connection of a killed run can linger for a moment.
        for _ in 0..50 {
            let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
                .bind(LOCK)
                .fetch_one(&mut db)
                .await?;
            if locked {
                return Ok(Self(db));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        bail!("another import is running on this database")
    }

    async fn release(self) {
        // The lock goes with the connection, also if this fails.
        drop(self.0.close().await);
    }
}

/// A run was ended on purpose, by a test.
#[derive(Debug)]
pub struct Interrupted;
impl std::fmt::Display for Interrupted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the import was interrupted")
    }
}
impl std::error::Error for Interrupted {}

/// Counts down to the interruption that a test asked for.
struct Fuse(Option<u32>);

impl Fuse {
    fn burn(&mut self) -> anyhow::Result<()> {
        match &mut self.0 {
            Some(0) => Err(Interrupted.into()),
            Some(left) => {
                *left -= 1;
                Ok(())
            }
            None => Ok(()),
        }
    }
}

/// Imports an export, or continues where an earlier run stopped. It writes
/// nothing from the export before every check has passed.
pub async fn run(
    pool: &PgPool,
    settings: &Settings,
    features: Vec<Module>,
    directory: &Path,
    options: &Options,
) -> anyhow::Result<Report> {
    let plan = Plan::new(&features)?;
    let checked = check::check(directory, settings, options, &plan).await?;
    prepare(pool, settings, features).await?;
    let lock = Lock::take(pool).await?;
    let result = async {
        begin(pool, settings, &checked.source, options).await?;
        let ring = register(pool, &checked.source, &checked.providers).await?;
        let source = Arc::new(checked.source.replace_keys(Arc::new(ring)));
        let mut fuse = Fuse(options.interrupt);
        for entry in &plan.steps {
            copy(pool, settings, &source, entry, &mut fuse).await?;
        }
        finish(pool, settings).await?;
        Report::load(pool, &source.manifest, &plan).await
    }
    .await;
    lock.release().await;
    result
}

/// Claims an empty database, or finds the import that it belongs to.
async fn begin(
    pool: &PgPool,
    settings: &Settings,
    source: &Source,
    options: &Options,
) -> anyhow::Result<()> {
    let saved: Option<(String, bool)> = sqlx::query_as("SELECT digest, rehearsal FROM imports")
        .fetch_optional(pool)
        .await?;
    if let Some((digest, rehearsal)) = saved {
        ensure!(
            digest == source.digest,
            "this database holds part of another export. Continue with that one, or start over \
             in an empty database"
        );
        ensure!(
            rehearsal == options.rehearsal,
            "this database was started {} --rehearsal. Continue the same way, or start over in an \
             empty database",
            if rehearsal { "with" } else { "without" }
        );
        ensure!(
            !progress(pool).await?.is_some_and(|p| p.opened),
            "the server has been opened with this import, so people may have written since. \
             Nothing can be imported any more"
        );
        return Ok(());
    }
    let used = used_tables(pool).await?;
    ensure!(
        used.is_empty(),
        "this database isn't empty ({}). Import into a new database that no server has started on",
        used.join(", ")
    );
    let info = &source.manifest.source;
    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO imports (digest, source_version, source_revision, rehearsal, started_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(&source.digest)
    .bind(&info.version)
    .bind(&info.revision)
    .bind(options.rehearsal)
    .bind(settings.clock.now())
    .execute(&mut *tx)
    .await?;
    for object in &source.manifest.storage.missing {
        sqlx::query("INSERT INTO import_notes VALUES ('import', $1, $2, 'noted', $3)")
            .bind(&object.table)
            .bind(&object.id)
            .bind(format!(
                "the stored file in {} was already lost on the old server",
                object.column
            ))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn used_tables(pool: &PgPool) -> anyhow::Result<Vec<String>> {
    let tables: Vec<(String, String)> = sqlx::query_as(
        "SELECT c.relname::text, quote_ident(c.relname) FROM pg_class c
         JOIN pg_namespace n ON n.oid = c.relnamespace
         WHERE n.nspname = current_schema() AND c.relkind IN ('r', 'p') ORDER BY 1",
    )
    .fetch_all(pool)
    .await?;
    let mut used = Vec::new();
    for (name, quoted) in tables {
        if OWN.contains(&name.as_str()) {
            continue;
        }
        let condition = SEEDED
            .iter()
            .find(|(seeded, _)| *seeded == name)
            .map_or("true", |(_, condition)| *condition);
        // Postgres quoted the name, and the condition is one of ours.
        let sql = format!("SELECT EXISTS (SELECT 1 FROM {quoted} WHERE {condition})");
        if sqlx::query_scalar(AssertSqlSafe(sql))
            .fetch_one(pool)
            .await?
        {
            used.push(name);
        }
    }
    Ok(used)
}

/// Writes the key registry and proves each version in it. Safe to repeat.
async fn register(
    pool: &PgPool,
    source: &Source,
    providers: &Providers,
) -> anyhow::Result<Keyring> {
    for record in check::records(&source.manifest) {
        let active = record.status == Status::Active;
        sqlx::query(
            "INSERT INTO encryption_keys (version, provider, kek_id, status, retired_at)
             VALUES ($1, $2, $3, $4, CASE WHEN $5 THEN NULL ELSE now() END)
             ON CONFLICT (version) DO NOTHING",
        )
        .bind(&record.version)
        .bind(record.provider.as_str())
        .bind(&record.kek_id)
        .bind(if active { "active" } else { "retired" })
        .bind(active)
        .execute(pool)
        .await?;
    }
    let registry = PgRegistry(pool.clone());
    attest(&source.keys, &registry)
        .await
        .context("the encryption keys couldn't be recorded")?;
    // If the active version has sealed nothing yet, it is registered as new.
    if source.keys.active_version().is_none() {
        rotate(&source.keys, providers, &registry)
            .await
            .context("the active encryption key couldn't be recorded")?;
    }
    let records = registry.list().await.map_err(|e| anyhow!(e))?;
    let ring = Keyring::load(providers, &records).await;
    for version in ring.readiness() {
        ensure!(
            version.state == KeyState::Ready,
            "the encryption key version {} isn't proven",
            version.version
        );
    }
    Ok(ring)
}

/// The versions themselves are written before anything else. This adds their
/// dates and accounts for the rows.
pub(super) struct KeyVersions;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct KeyRow {
    key_version: String,
    created_at: super::Ms,
    retired_at: Option<super::Ms>,
}

impl Import for KeyVersions {
    const FEATURE: &'static str = "import";
    const TABLE: &'static str = "encryptionKeys";
    type Row = KeyRow;

    async fn store(to: &mut Target, rows: Vec<Old<KeyRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let done = sqlx::query(
                "UPDATE encryption_keys SET created_at = to_timestamp($2::bigint / 1000.0),
                    retired_at = CASE WHEN status = 'retired'
                        THEN coalesce(to_timestamp($3::bigint / 1000.0), retired_at) END
                 WHERE version = $1",
            )
            .bind(&row.key_version)
            .bind(row.created_at.0)
            .bind(row.retired_at.map(|at| at.0))
            .execute(to.db())
            .await?;
            if done.rows_affected() == 0 {
                to.leave(&id, "nothing is sealed with this key version");
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<KeyRow>>) -> Result<()> {
        let registry: Vec<String> =
            sqlx::query_scalar("SELECT version FROM encryption_keys WHERE key_check IS NOT NULL")
                .fetch_all(to.db())
                .await?;
        for Old { id, row, .. } in rows {
            if !registry.contains(&row.key_version) {
                to.differs(&id, "the key version isn't registered and proven");
            }
        }
        Ok(())
    }
}

/// Shows how far the stored files are. Every other table is quick. `position` files were
/// done before.
async fn stored_files(
    source: &Source,
    table: &str,
    what: &str,
    position: i64,
) -> anyhow::Result<Option<Meter>> {
    if table != STORAGE {
        return Ok(None);
    }
    let mut before = 0;
    if position > 0 {
        let mut batches = source.batches(table, 0, BATCH_ROWS);
        while let Some(batch) = batches.recv().await {
            let lines = batch?.lines;
            let done = lines.iter().filter(|(line, _)| (*line as i64) < position);
            before += done.map(|(_, text)| listed_bytes(text)).sum::<u64>();
        }
    }
    let total = source.manifest.storage.bytes;
    Ok(Some(Meter::new(
        format!("{what} the stored files"),
        before,
        total,
    )))
}

/// The size of a stored file, from its line in the export.
fn listed_bytes(text: &str) -> u64 {
    let row: Option<Value> = serde_json::from_str(text).ok();
    let size = row.and_then(|row| row["size"].as_f64());
    size.unwrap_or_default() as u64
}

fn file_bytes(meter: &Option<Meter>, batch: &Batch) -> u64 {
    let lines = batch.lines.iter().filter(|_| meter.is_some());
    lines.map(|(_, text)| listed_bytes(text)).sum()
}

/// Reads one table for one feature, from its checkpoint to the end.
async fn copy(
    pool: &PgPool,
    settings: &Settings,
    source: &Arc<Source>,
    entry: &Entry,
    fuse: &mut Fuse,
) -> anyhow::Result<()> {
    let (feature, table) = (entry.feature, entry.table);
    sqlx::query(
        "INSERT INTO import_steps (feature, source) VALUES ($1, $2) ON CONFLICT DO NOTHING",
    )
    .bind(feature)
    .bind(table)
    .execute(pool)
    .await?;
    let (position, finished): (i64, bool) = sqlx::query_as(
        "SELECT position, finished FROM import_steps WHERE feature = $1 AND source = $2",
    )
    .bind(feature)
    .bind(table)
    .fetch_one(pool)
    .await?;
    if finished {
        return Ok(());
    }
    let target = async || -> anyhow::Result<Target> {
        let tx = pool.begin().await?;
        Ok(Target::new(tx, source.clone(), settings.clock.now()))
    };
    let mut meter = stored_files(source, table, "copying", position).await?;
    let mut reached = position;
    let mut batches = source.batches(table, position.unsigned_abs(), entry.batch);
    while let Some(batch) = batches.recv().await {
        let batch = batch?;
        let Some((last, _)) = batch.lines.last() else {
            continue;
        };
        let next = *last as i64 + 1;
        let bytes = file_bytes(&meter, &batch);
        let mut to = target().await?;
        store(&mut to, entry, batch)
            .await
            .map_err(plain)
            .with_context(|| format!("{feature} couldn't import {table}"))?;
        commit(to, entry, Some(next), fuse).await?;
        reached = next;
        if let Some(meter) = &mut meter {
            meter.add(bytes);
        }
    }
    // Work on the stored rows. What an earlier run has done isn't named any more.
    let failed = || format!("{feature} couldn't finish {table}");
    let mut to = target().await?;
    let what = format!("{feature}: {table}, looking what is left to connect");
    let parts = watched(&what, None, (entry.parts)(&mut to)).await;
    let parts = parts.map_err(plain).with_context(failed)?;
    drop(to);
    let total: u64 = parts.iter().map(|part| part.rows).sum();
    let (mut done, mut said) = (0, Instant::now());
    for part in parts {
        let rows = part.rows;
        let what = format!("{feature}: {table}, connecting {rows} rows");
        let mut to = target().await?;
        let so_far = match entry.written {
            Some(count) => Some(Written::new(pool, count, rows).await?),
            None => None,
        };
        let work = (entry.part)(&mut to, part);
        let result = watched(&what, so_far.as_ref(), work).await;
        result.map_err(plain).with_context(failed)?;
        commit(to, entry, Some(reached), fuse).await?;
        done += rows;
        if said.elapsed() >= EVERY || done == total {
            said = Instant::now();
            eprintln!("{feature}: {table}, {done} of {total} rows are connected");
        }
    }
    let mut to = target().await?;
    let what = format!("{feature}: {table}, the last step");
    let result = watched(&what, None, (entry.finish)(&mut to)).await;
    result.map_err(plain).with_context(failed)?;
    commit(to, entry, None, fuse).await?;
    let rows = source.manifest.rows(table);
    if rows > 0 {
        eprintln!("{feature}: {table}, {rows} rows");
    }
    Ok(())
}

/// Commits a batch with its checkpoint. `None` completes the table.
async fn commit(
    mut to: Target,
    entry: &Entry,
    position: Option<i64>,
    fuse: &mut Fuse,
) -> anyhow::Result<()> {
    let notes = std::mem::take(&mut to.notes);
    write_notes(to.db(), entry.feature, entry.table, notes).await?;
    sqlx::query(
        "UPDATE import_steps SET position = coalesce($3, position), finished = $3 IS NULL
         WHERE feature = $1 AND source = $2",
    )
    .bind(entry.feature)
    .bind(entry.table)
    .bind(position)
    .execute(to.db())
    .await?;
    fuse.burn()?;
    to.tx.commit().await?;
    fuse.burn()
}

async fn write_notes(
    db: &mut PgConnection,
    feature: &str,
    table: &str,
    notes: Vec<Note>,
) -> anyhow::Result<()> {
    if notes.is_empty() {
        return Ok(());
    }
    let (mut rows, mut kinds, mut messages) = (Vec::new(), Vec::new(), Vec::new());
    for note in notes {
        rows.push(note.row);
        kinds.push(note.kind.name());
        messages.push(note.message);
    }
    sqlx::query(
        "INSERT INTO import_notes
         SELECT $1, $2, * FROM unnest($3::text[], $4::text[], $5::text[])",
    )
    .bind(feature)
    .bind(table)
    .bind(rows)
    .bind(kinds)
    .bind(messages)
    .execute(db)
    .await?;
    Ok(())
}

/// Stores one batch and the outcome of each of its rows.
async fn store(to: &mut Target, entry: &Entry, batch: Batch) -> Result<()> {
    let parsed: Vec<_> = batch
        .lines
        .iter()
        .map(|(number, text)| (*number, Raw::parse(*number, text)))
        .collect();
    let ids: Vec<&str> = parsed
        .iter()
        .filter_map(|(_, row)| Some(row.as_ref().ok()?.id.as_str()))
        .collect();
    let mut known = known(to, entry, &ids).await?;
    let mut rows = Vec::with_capacity(parsed.len());
    // The ID that each row is recorded under. All are different.
    let mut recorded = Vec::with_capacity(parsed.len());
    for (number, row) in parsed {
        match row {
            Ok(raw) if !known.insert(raw.id.clone()) => {
                let name = repeated(&raw.id, number);
                to.reject(&name, "its ID appears twice in the export");
                recorded.push(name);
            }
            Ok(raw) => {
                recorded.push(raw.id.clone());
                rows.push(raw);
            }
            Err((name, why)) => {
                let name = repeated(&name, number);
                to.reject(&name, why);
                recorded.push(name);
            }
        }
    }
    let rows = resolve(to, entry.references, rows, true).await?;
    if !rows.is_empty() {
        each(to, entry, rows).await?;
    }
    let outcomes: Vec<&str> = recorded
        .iter()
        .map(|id| to.outcomes.get(id).unwrap_or(&Outcome::Stored).name())
        .collect();
    sqlx::query("INSERT INTO import_rows SELECT $1, $2, * FROM unnest($3::text[], $4::text[])")
        .bind(entry.feature)
        .bind(entry.table)
        .bind(&recorded)
        .bind(outcomes)
        .execute(to.db())
        .await?;
    Ok(())
}

/// The name for a row whose own ID is taken or missing.
fn repeated(id: &str, number: u64) -> String {
    format!("{id}#{}", number + 1)
}

/// Which of these IDs an earlier batch had already.
///
/// **A lookup of many IDs is planned anew each time** where the table grows with the
/// import. Postgres would keep a plan from when the table was small, and that one can
/// read all of it for each batch.
async fn known(to: &mut Target, entry: &Entry, ids: &[&str]) -> Result<HashSet<String>> {
    let known: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM import_rows WHERE feature = $1 AND source = $2 AND id = ANY($3)",
    )
    .persistent(false)
    .bind(entry.feature)
    .bind(entry.table)
    .bind(ids)
    .fetch_all(to.db())
    .await?;
    Ok(known.into_iter().collect())
}

/// Stores all rows together. If Postgres refuses a value, it stores them one by
/// one, so that only the rows at fault are rejected.
async fn each(to: &mut Target, entry: &Entry, rows: Vec<Raw>) -> Result<()> {
    let before = to.mark();
    sql(to, "SAVEPOINT batch").await?;
    match (entry.store)(to, rows.clone()).await {
        Ok(()) => return sql(to, "RELEASE SAVEPOINT batch").await,
        Err(e) if refused(&e).is_some() => {}
        Err(e) => return Err(e),
    }
    sql(to, "ROLLBACK TO SAVEPOINT batch").await?;
    to.back_to(before);
    for raw in rows {
        let (id, before) = (raw.id.clone(), to.mark());
        sql(to, "SAVEPOINT one").await?;
        if let Err(e) = (entry.store)(to, vec![raw]).await {
            let Some(why) = refused(&e) else {
                return Err(e);
            };
            sql(to, "ROLLBACK TO SAVEPOINT one").await?;
            to.back_to(before);
            to.reject(&id, why);
        }
        sql(to, "RELEASE SAVEPOINT one").await?;
    }
    sql(to, "RELEASE SAVEPOINT batch").await
}

async fn sql(to: &mut Target, sql: &'static str) -> Result<()> {
    sqlx::query(sql).execute(to.db()).await?;
    Ok(())
}

/// The IDs in one field, which holds one or a list of them.
fn named(value: &Value) -> Vec<&str> {
    match value {
        Value::String(id) => vec![id],
        Value::Array(ids) => ids.iter().filter_map(Value::as_str).collect(),
        _ => vec![],
    }
}

/// Takes away what refers to nothing. While storing, it says so, and makes the
/// empty accounts that shared history needs.
async fn resolve(
    to: &mut Target,
    references: &[Reference],
    mut rows: Vec<Raw>,
    storing: bool,
) -> Result<Vec<Raw>> {
    for reference in references {
        let field = reference.field;
        let ids: BTreeSet<String> = rows
            .iter()
            .flat_map(|raw| named(&raw.value[field]))
            .map(str::to_owned)
            .collect();
        let ids: Vec<String> = ids.into_iter().collect();
        let found = match reference.to {
            Some((feature, table)) => to.stored(feature, table, &ids).await?,
            None if reference.missing == Missing::Former => anyone(to, &ids, storing).await?,
            None => to.people(&ids).await?,
        };
        let mut kept = Vec::with_capacity(rows.len());
        for mut raw in rows {
            let gone: Vec<String> = named(&raw.value[field])
                .into_iter()
                .filter(|id| !found.contains(*id))
                .map(str::to_owned)
                .collect();
            if gone.is_empty() {
                kept.push(raw);
                continue;
            }
            let what = reference.to.map_or("account", |(_, table)| table);
            let why = format!("{field} names {} in {what}, which is gone", gone.join(", "));
            if reference.missing == Missing::Field {
                without(&mut raw.value, field, &found);
                if storing {
                    to.unresolved(&raw.id, why);
                }
                kept.push(raw);
            } else if storing {
                to.leave(&raw.id, why);
            } else {
                to.differs(&raw.id, why);
            }
        }
        rows = kept;
    }
    Ok(rows)
}

fn without(row: &mut Value, field: &str, found: &HashSet<String>) {
    let Some(row) = row.as_object_mut() else {
        return;
    };
    match row.get_mut(field) {
        Some(Value::Array(ids)) => {
            ids.retain(|id| id.as_str().is_some_and(|id| found.contains(id)));
        }
        _ => drop(row.remove(field)),
    }
}

/// Everyone with an account, open or closed. While storing, whoever is missing
/// gets a closed one: 1.x had deleted them, and shared history names them.
async fn anyone(to: &mut Target, ids: &[String], storing: bool) -> Result<HashSet<String>> {
    let found: Vec<String> = sqlx::query_scalar("SELECT id FROM users WHERE id = ANY($1)")
        .persistent(false)
        .bind(ids)
        .fetch_all(to.db())
        .await?;
    let mut found: HashSet<String> = found.into_iter().collect();
    let gone: Vec<&str> = ids
        .iter()
        .map(String::as_str)
        .filter(|id| storing && !found.contains(*id) && Id::new(*id).is_some())
        .collect();
    if gone.is_empty() {
        return Ok(found);
    }
    let now = to.now();
    let former: Vec<String> = sqlx::query_scalar(
        "INSERT INTO users (id, created_at, disabled_at)
         SELECT id, $2, $2 FROM unnest($1::text[]) AS id RETURNING id",
    )
    .bind(gone)
    .bind(now)
    .fetch_all(to.db())
    .await?;
    // So that nothing personal is stored for them later, whatever the order.
    sqlx::query(
        "INSERT INTO import_rows
         SELECT 'import', 'former', id, 'stored' FROM unnest($1::text[]) AS id",
    )
    .bind(&former)
    .execute(to.db())
    .await?;
    found.extend(former);
    Ok(found)
}

async fn finish(pool: &PgPool, settings: &Settings) -> anyhow::Result<()> {
    sqlx::query("UPDATE imports SET finished_at = $1 WHERE finished_at IS NULL")
        .bind(settings.clock.now())
        .execute(pool)
        .await?;
    Ok(())
}

const OPENED: &str = "the server has been opened with this import, so people may have written \
    since. The export can't be compared any more";

/// Reads the export again and compares it with the database. Rejected rows stop
/// it unless `accepted` is exactly their number.
pub async fn verify(
    pool: &PgPool,
    settings: &Settings,
    features: Vec<Module>,
    directory: &Path,
    accepted: u64,
) -> anyhow::Result<Report> {
    let plan = Plan::new(&features)?;
    let modules = prepare(pool, settings, features).await?;
    let Some(Progress {
        rehearsal,
        finished,
        opened,
        ..
    }) = progress(pool).await?
    else {
        bail!("nothing has been imported into this database");
    };
    ensure!(
        finished,
        "the import isn't finished. Run \"aulora import\" again with the same export first"
    );
    ensure!(!opened, OPENED);
    ensure!(
        rehearsal || plan.missing.is_empty(),
        "this version of Aulora can't import everything. Use the version that started the import"
    );
    let digest: String = sqlx::query_scalar("SELECT digest FROM imports")
        .fetch_one(pool)
        .await?;
    // The database remembers which export it is, so nobody has to type that again.
    let options = Options {
        rehearsal: true,
        ..Options::new(digest)
    };
    let checked = check::check(directory, settings, &options, &plan).await?;
    let lock = Lock::take(pool).await?;
    let result = async {
        // The keys as the server will load them.
        let ring = keys::load(pool, settings).await?;
        let source = Arc::new(checked.source.replace_keys(Arc::new(ring)));
        // A server can have started since the look above. Only one of the two gets this row.
        let ours = sqlx::query("UPDATE imports SET verified_at = NULL WHERE opened_at IS NULL")
            .execute(pool)
            .await?;
        ensure!(ours.rows_affected() == 1, OPENED);
        sqlx::query("DELETE FROM import_notes WHERE kind IN ('difference', 'changed', 'expected')")
            .execute(pool)
            .await?;
        for entry in &plan.steps {
            compare(pool, settings, &source, entry).await?;
        }
        let compared = overall(pool, settings, &source, &plan, modules).await?;
        let mut report = Report::load(pool, &source.manifest, &plan).await?;
        report.compared = compared;
        report.accepted = accepted;
        if report.blocking().is_empty() {
            sqlx::query("UPDATE imports SET verified_at = $1")
                .bind(settings.clock.now())
                .execute(pool)
                .await?;
            report.verified = true;
        }
        anyhow::Ok(report)
    }
    .await;
    lock.release().await;
    result
}

/// Compares the rows of one part, until so many differ that the rest says nothing new.
async fn compare(
    pool: &PgPool,
    settings: &Settings,
    source: &Arc<Source>,
    entry: &Entry,
) -> anyhow::Result<()> {
    let (feature, table) = (entry.feature, entry.table);
    let mut to = Target::new(pool.begin().await?, source.clone(), settings.clock.now());
    let mut meter = stored_files(source, table, "comparing", 0).await?;
    let mut batches = source.batches(table, 0, entry.batch);
    let (mut seen, mut stopped) = (0, false);
    while let Some(batch) = batches.recv().await {
        let batch = batch?;
        seen += batch.lines.len() as i64;
        let bytes = file_bytes(&meter, &batch);
        // Any line that can't be read was rejected.
        let rows: Vec<(String, Raw)> = batch
            .lines
            .iter()
            .filter_map(|(number, text)| {
                let raw = Raw::parse(*number, text).ok()?;
                Some((repeated(&raw.id, *number), raw))
            })
            .collect();
        let ids: Vec<&str> = rows
            .iter()
            .flat_map(|(repeated, raw)| [repeated.as_str(), raw.id.as_str()])
            .collect();
        let outcomes: HashMap<String, String> = sqlx::query_as(
            "SELECT id, outcome FROM import_rows
             WHERE feature = $1 AND source = $2 AND id = ANY($3)",
        )
        .bind(feature)
        .bind(table)
        .bind(ids)
        .fetch_all(to.db())
        .await?
        .into_iter()
        .collect();
        let mut stored = Vec::new();
        for (repeated, raw) in rows {
            if outcomes.contains_key(&repeated) {
                continue;
            }
            match outcomes.get(&raw.id).map(String::as_str) {
                Some("stored") => stored.push(raw),
                Some(_) => {}
                None => to.differs(&raw.id, "the import never saw it"),
            }
        }
        let result = async {
            let stored = resolve(&mut to, entry.references, stored, false).await?;
            (entry.compare)(&mut to, stored).await
        };
        result
            .await
            .map_err(plain)
            .with_context(|| format!("{feature} couldn't compare {table}"))?;
        if let Some(meter) = &mut meter {
            meter.add(bytes);
        }
        let differs = |note: &&Note| note.kind == Kind::Difference;
        if to.notes.iter().filter(differs).count() > MOST_DIFFERENCES {
            stopped = true;
            break;
        }
    }
    let recorded: i64 =
        sqlx::query_scalar("SELECT count(*) FROM import_rows WHERE feature = $1 AND source = $2")
            .bind(feature)
            .bind(table)
            .fetch_one(to.db())
            .await?;
    if stopped {
        to.differs(
            "all",
            format!("so much is different that only the first {seen} rows were compared"),
        );
    } else if recorded != seen {
        to.differs(
            "all",
            format!("the export has {seen} rows, and the import saw {recorded}"),
        );
    }
    let notes = std::mem::take(&mut to.notes);
    write_notes(to.db(), feature, table, notes).await?;
    to.tx.commit().await?;
    Ok(())
}

/// What only shows once everything is there.
async fn overall(
    pool: &PgPool,
    settings: &Settings,
    source: &Arc<Source>,
    plan: &Plan,
    modules: Vec<Module>,
) -> anyhow::Result<Vec<String>> {
    let mut to = Target::new(pool.begin().await?, source.clone(), settings.clock.now());
    for (table, condition, what) in QUIET {
        // The names and conditions are the ones above.
        let sql = format!("SELECT count(*) FROM {table} WHERE {condition}");
        let count: i64 = sqlx::query_scalar(AssertSqlSafe(sql))
            .fetch_one(to.db())
            .await?;
        if count > 0 {
            to.differs(
                table,
                format!("the import left {what} behind, {count} in all"),
            );
        }
    }
    let missing: BTreeSet<&str> = plan.missing.iter().map(|(_, table)| *table).collect();
    let nobodys: Vec<(String, String)> = sqlx::query_as(
        "SELECT source, id FROM import_rows GROUP BY source, id
         HAVING bool_and(outcome = 'passed') ORDER BY source, id",
    )
    .fetch_all(to.db())
    .await?;
    for (table, id) in nobodys {
        if !missing.contains(&*table) {
            to.differs(&id, format!("no feature took this row of {table}"));
        }
    }
    let notes = std::mem::take(&mut to.notes);
    write_notes(to.db(), "import", "all", notes).await?;
    to.tx.commit().await?;

    // The real server, without workers and without anyone connected. It listens
    // until its pool closes, so it gets one of its own.
    let own = PgPoolOptions::new()
        .max_connections(4)
        .connect_with((*pool.connect_options()).clone())
        .await?;
    let result = async {
        let (_, state) = build(own.clone(), settings.clone(), modules).await?;
        let mut compared = Vec::new();
        for check in &plan.checks {
            let mut to = Target::new(pool.begin().await?, source.clone(), settings.clock.now());
            let sentence = (check.run)(&state, &mut to)
                .await
                .map_err(plain)
                .with_context(|| format!("{} couldn't be compared", check.feature))?;
            compared.push(sentence);
            let notes = std::mem::take(&mut to.notes);
            write_notes(to.db(), check.feature, "all", notes).await?;
            to.tx.commit().await?;
        }
        anyhow::Ok(compared)
    }
    .await;
    own.close().await;
    result
}
