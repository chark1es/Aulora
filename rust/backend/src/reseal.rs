//! After the operator has moved to a new key, everything that an older one sealed is
//! sealed again, in small steps and while people work. Then the older key can go.
//!
//! Every feature names its sealed columns in its [`Module`], and the bytes of uploads
//! have a step of their own in `attachments`. Whether an older key is still needed isn't
//! read from that list: [`uses`] looks through every column of the database. So a value
//! in a forgotten place keeps its key, and is never lost with it.
use crate::{
    Job, Module, Result, Run, State, administration, attachments, keys,
    module::{Holds, Sealed},
};
use anyhow::{anyhow, bail, ensure};
use aulora_crypto::{Context, ResealError, ResealStore, SealedRow, StoreError, reseal};
use serde::{Deserialize, Serialize};
use sqlx::{AssertSqlSafe, PgConnection, PgPool};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::{AtomicBool, AtomicI64, Ordering},
    time::Duration,
};
use tokio::time::Instant;

/// How long one run works, so that other jobs get their turn.
const SLICE: Duration = Duration::from_secs(40);
/// Rows that one statement reads.
const LOOK: usize = 500;
const HOUR_MS: i64 = 60 * 60 * 1000;
const DAY_MS: i64 = 24 * HOUR_MS;
/// The part that isn't a column.
pub(crate) const FILES: &str = "attachments";

type Stored<T> = std::result::Result<T, StoreError>;

/// Where something still needs a key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Use {
    /// `table.column`, or [`FILES`].
    pub place: String,
    pub values: i64,
    /// These end by themselves, and nothing else can be done about them.
    pub ends: bool,
}

/// An older version of the key that is still registered.
pub(crate) struct Older {
    pub version: String,
    pub checked_at: Option<i64>,
    pub unused_since: Option<i64>,
    pub used_by: Vec<Use>,
}

type OlderRow = (String, Option<i64>, Option<i64>, serde_json::Value);

pub(crate) async fn older(db: &mut PgConnection) -> Result<Vec<Older>> {
    let rows: Vec<OlderRow> = sqlx::query_as(
        "SELECT version, checked_at, unused_since, used_by FROM encryption_keys
         WHERE status = 'retired' AND removed_at IS NULL ORDER BY created_at, version",
    )
    .fetch_all(db)
    .await?;
    let older = |(version, checked_at, unused_since, used_by)| {
        Ok(Older {
            version,
            checked_at,
            unused_since,
            used_by: serde_json::from_value(used_by)?,
        })
    };
    rows.into_iter().map(older).collect()
}

async fn active(db: &mut PgConnection) -> Result<Option<String>> {
    let version = sqlx::query_scalar("SELECT version FROM encryption_keys WHERE status = 'active'");
    Ok(version.fetch_optional(db).await?)
}

/// How far the move to the active key has come.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Progress {
    pub version: String,
    pub places: i64,
    pub finished: i64,
    pub moved: i64,
    pub failed: i64,
}

/// `None` if nothing can be left under an older key.
pub(crate) async fn progress(state: &State, db: &mut PgConnection) -> Result<Option<Progress>> {
    if older(db)
        .await?
        .iter()
        .all(|key| key.unused_since.is_some())
    {
        return Ok(None);
    }
    let Some(version) = active(db).await? else {
        return Ok(None);
    };
    let (finished, moved, failed) = sqlx::query_as::<_, (i64, i64, i64)>(
        "SELECT count(finished_at), coalesce(sum(moved), 0)::bigint,
            coalesce(sum(failed), 0)::bigint FROM reseal_cursors WHERE version = $1",
    )
    .bind(&version)
    .fetch_one(db)
    .await?;
    Ok(Some(Progress {
        version,
        places: columns(state).count() as i64 + 1,
        finished,
        moved,
        failed,
    }))
}

fn columns(state: &State) -> impl Iterator<Item = Sealed> {
    let all = state.registry().sealed.iter().copied();
    all.filter(|place| matches!(place.holds, Holds::Text { .. }))
}

fn name(place: &Sealed) -> String {
    format!("{}.{}", place.table, place.column)
}

/// One column as a sweep of the crypto crate. Every name in its SQL comes from the
/// code or from the catalog.
struct Column<'a> {
    state: &'a State,
    /// The version to move to.
    version: &'a str,
    until: Instant,
    name: String,
    scope: &'static str,
    select: String,
    select_after: String,
    replace: String,
    finished: AtomicBool,
    /// It has looked once. So every turn gets on, however short it is.
    looked: AtomicBool,
    moved: AtomicI64,
}

/// The primary key's columns in order, each with its type.
async fn primary_key(state: &State, table: &str) -> Result<Vec<(String, String)>> {
    let key: Vec<(String, String)> = sqlx::query_as(
        "SELECT quote_ident(a.attname), format_type(a.atttypid, a.atttypmod)
         FROM pg_index i JOIN pg_class c ON c.oid = i.indrelid
         JOIN pg_namespace n ON n.oid = c.relnamespace
         CROSS JOIN LATERAL unnest(i.indkey::int2[]) WITH ORDINALITY AS k(attnum, nth)
         JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = k.attnum
         WHERE n.nspname = current_schema() AND c.relname = $1 AND i.indisprimary
         ORDER BY k.nth",
    )
    .bind(table)
    .fetch_all(state.pool())
    .await?;
    if key.is_empty() {
        return Err(anyhow!("the table {table} has no primary key to go by").into());
    }
    Ok(key)
}

impl<'a> Column<'a> {
    async fn new(
        state: &'a State,
        place: Sealed,
        version: &'a str,
        until: Instant,
    ) -> Result<Self> {
        let Holds::Text {
            field,
            scope,
            record,
        } = place.holds
        else {
            return Err(anyhow!("{} holds nothing sealed", name(&place)).into());
        };
        let key = primary_key(state, place.table).await?;
        let names: Vec<&str> = key.iter().map(|(name, _)| name.as_str()).collect();
        let names = names.join(", ");
        // A row's ID is the list of its key's values, as text.
        let at = |parameter: &str| {
            let part = |(nth, (_, kind)): (usize, &(String, String))| {
                format!("({parameter}::jsonb->>{nth})::{kind}")
            };
            let parts: Vec<String> = key.iter().enumerate().map(part).collect();
            parts.join(", ")
        };
        let (table, column) = (place.table, place.column);
        let (value, set) = match field {
            None => (format!("\"{column}\""), "$3".to_owned()),
            Some(field) => (
                format!("(\"{column}\"->>'{field}')"),
                format!("jsonb_set(\"{column}\", '{{{field}}}', to_jsonb($3::text))"),
            ),
        };
        let select = |after: &str| {
            format!(
                "SELECT jsonb_build_array({names})::text, coalesce(({record})::text, ''),
                    CASE WHEN {value} LIKE 'aulora-sse-v1.%' AND NOT starts_with({value}, $1)
                        THEN {value} END
                 FROM {table} {after} ORDER BY {names} LIMIT {LOOK}"
            )
        };
        Ok(Self {
            state,
            version,
            until,
            name: name(&place),
            scope,
            select: select(""),
            select_after: select(&format!("WHERE ({names}) > ({})", at("$2"))),
            replace: format!(
                "UPDATE {table} SET \"{column}\" = {set}
                 WHERE ({names}) = ({}) AND {value} = $2",
                at("$1")
            ),
            finished: AtomicBool::new(false),
            looked: AtomicBool::new(false),
            moved: AtomicI64::new(0),
        })
    }

    async fn save(&self, after: &str) -> Stored<()> {
        sqlx::query(
            "INSERT INTO reseal_cursors (sweep, version, last_id) VALUES ($1, $2, $3)
             ON CONFLICT (sweep, version) DO UPDATE SET last_id = excluded.last_id",
        )
        .bind(&self.name)
        .bind(self.version)
        .bind(after)
        .execute(self.state.pool())
        .await?;
        Ok(())
    }
}

impl ResealStore for Column<'_> {
    async fn cursor(&self, version: &str) -> Stored<Option<String>> {
        cursor(self.state, &self.name, version).await
    }

    /// Goes past everything that is current already, and ends early when the time is up.
    async fn page(&self, after: Option<&str>, _: usize) -> Stored<Vec<SealedRow>> {
        let current = format!("aulora-sse-v1.{}.", self.version);
        let mut after = after.map(str::to_owned);
        loop {
            if self.looked.swap(true, Ordering::Relaxed) && Instant::now() >= self.until {
                return Ok(vec![]);
            }
            let sql = match after {
                None => &self.select,
                Some(_) => &self.select_after,
            };
            let mut rows =
                sqlx::query_as::<_, (String, String, Option<String>)>(AssertSqlSafe(sql.as_str()))
                    .bind(&current);
            if let Some(after) = &after {
                rows = rows.bind(after);
            }
            let rows = rows.fetch_all(self.state.pool()).await?;
            let Some(last) = rows.last().map(|row| row.0.clone()) else {
                self.finished.store(true, Ordering::Relaxed);
                return Ok(vec![]);
            };
            let old = rows.into_iter().filter_map(|(id, record, sealed)| {
                Some(SealedRow {
                    id,
                    context: Context::new(self.scope).record(record),
                    sealed: sealed?,
                })
            });
            let old: Vec<SealedRow> = old.collect();
            if !old.is_empty() {
                return Ok(old);
            }
            self.save(&last).await?;
            after = Some(last);
        }
    }

    /// Whoever changed the value meanwhile has sealed theirs with the active key.
    async fn replace(&self, id: &str, old: &str, new: &str) -> Stored<bool> {
        let done = sqlx::query(AssertSqlSafe(self.replace.as_str()))
            .bind(id)
            .bind(old)
            .bind(new)
            .execute(self.state.pool())
            .await?;
        let replaced = done.rows_affected() == 1;
        self.moved.fetch_add(i64::from(replaced), Ordering::Relaxed);
        Ok(replaced)
    }

    async fn save_cursor(&self, _: &str, after: &str) -> Stored<()> {
        self.save(after).await
    }
}

/// Where a part stopped. `None` at its start.
pub(crate) async fn cursor(state: &State, part: &str, version: &str) -> Stored<Option<String>> {
    let last: Option<String> =
        sqlx::query_scalar("SELECT last_id FROM reseal_cursors WHERE sweep = $1 AND version = $2")
            .bind(part)
            .bind(version)
            .fetch_optional(state.pool())
            .await?;
    Ok(last.filter(|last| !last.is_empty()))
}

/// What one run did in a part.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Done {
    pub moved: i64,
    pub failed: i64,
    pub finished: bool,
}

/// A finished part forgets where it stopped. The ID of that row can hold a fingerprint
/// made with an older key, and [`uses`] would find it here for good.
async fn note(state: &State, part: &str, version: &str, done: Done) -> Result<()> {
    sqlx::query(
        "INSERT INTO reseal_cursors AS c (sweep, version, last_id, moved, failed, finished_at)
         VALUES ($1, $2, '', $3, $4, $5)
         ON CONFLICT (sweep, version) DO UPDATE SET moved = c.moved + excluded.moved,
            failed = c.failed + excluded.failed, finished_at = excluded.finished_at,
            last_id = CASE WHEN excluded.finished_at IS NULL THEN c.last_id ELSE '' END",
    )
    .bind(part)
    .bind(version)
    .bind(done.moved)
    .bind(done.failed)
    .bind(done.finished.then(|| state.now()))
    .execute(state.pool())
    .await?;
    Ok(())
}

/// Goes on in one column. A value that doesn't open is left as it is, and counted.
async fn sweep(state: &State, place: Sealed, version: &str, until: Instant) -> Result<Done> {
    let column = Column::new(state, place, version, until).await?;
    let mut failed = 0;
    let stopped = loop {
        match reseal(state.keys(), &column, LOOK).await {
            Ok(_) => break None,
            Err(ResealError::Row { error, .. }) if keys::may_pass(&error) => {
                break Some(anyhow::Error::new(error));
            }
            Err(ResealError::Row { id, error }) => {
                eprintln!("a value of {} can't be sealed again: {error}", column.name);
                failed += 1;
                column.save(&id).await.map_err(|e| anyhow!(e))?;
            }
            Err(e) => break Some(anyhow::Error::new(e)),
        }
    };
    let done = Done {
        moved: column.moved.load(Ordering::Relaxed),
        failed,
        finished: stopped.is_none() && column.finished.load(Ordering::Relaxed),
    };
    note(state, &column.name, version, done).await?;
    match stopped {
        Some(e) => Err(e.into()),
        None => Ok(done),
    }
}

type Found = (String, String, String);

/// Every column that text can be in, as table, name and type.
async fn catalog(pool: &PgPool) -> Result<Vec<Found>> {
    Ok(sqlx::query_as(
        "SELECT c.relname::text, a.attname::text, t.typname::text
         FROM pg_attribute a JOIN pg_class c ON c.oid = a.attrelid
         JOIN pg_namespace n ON n.oid = c.relnamespace JOIN pg_type t ON t.oid = a.atttypid
         WHERE n.nspname = current_schema() AND c.relkind IN ('r', 'p') AND a.attnum > 0
            AND NOT a.attisdropped
            AND t.typname IN ('text', 'varchar', 'bpchar', 'json', 'jsonb', 'bytea', '_text')
         ORDER BY c.relname, a.attnum",
    )
    .fetch_all(pool)
    .await?)
}

/// SQL that is true if a column has one of the two words, `$1` and `$2`, in it.
fn has(column: &str, kind: &str) -> String {
    if kind == "bytea" {
        format!(
            "(position(convert_to($1::text, 'UTF8') IN {column}) > 0
                OR position(convert_to($2::text, 'UTF8') IN {column}) > 0)"
        )
    } else {
        format!("(strpos({column}::text, $1::text) > 0 OR strpos({column}::text, $2::text) > 0)")
    }
}

/// Counts the rows that have one of the two words, for each place where there are any.
/// `look_at` gives SQL for what to look at in a column, or leaves the column out.
async fn search(
    pool: &PgPool,
    words: [&str; 2],
    look_at: impl Fn(&str, &str) -> Option<String>,
) -> Result<Vec<(String, i64)>> {
    let mut tables: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for (table, column, kind) in catalog(pool).await? {
        // The registry's own proof of each key.
        if table == "encryption_keys" {
            continue;
        }
        if let Some(value) = look_at(&table, &column) {
            let place = format!("{table}.{column}");
            let list = tables.entry(table).or_default();
            list.push((place, has(&value, &kind)));
        }
    }
    let mut found = Vec::new();
    for (table, columns) in tables {
        let counts: Vec<String> = columns
            .iter()
            .map(|(_, has)| format!("count(*) FILTER (WHERE {has})"))
            .collect();
        // The names of the catalog, which are those of our migrations.
        let sql = format!("SELECT ARRAY[{}] FROM \"{table}\"", counts.join(", "));
        let counts: Vec<i64> = sqlx::query_scalar(AssertSqlSafe(sql))
            .bind(words[0])
            .bind(words[1])
            .fetch_one(pool)
            .await?;
        let places = columns.into_iter().map(|(place, _)| place);
        found.extend(places.zip(counts).filter(|(_, count)| *count > 0));
    }
    Ok(found)
}

fn quoted(column: &str) -> String {
    format!("\"{column}\"")
}

/// The columns of a database that hold something sealed or marked with this version, whatever
/// server uses it. `named` is what the features say about theirs.
async fn held(pool: &PgPool, named: &[Sealed], version: &str) -> Result<Vec<Use>> {
    let holds = |place: &str| {
        let mut listed = named.iter().filter(|sealed| name(sealed) == place);
        listed.next().map(|sealed| sealed.holds)
    };
    let sealed = format!("aulora-sse-v1.{version}.");
    let marked = format!("aulora-mac-v1.{version}.");
    let found = search(pool, [&sealed, &marked], |table, column| {
        let passing = matches!(holds(&format!("{table}.{column}")), Some(Holds::Passing));
        (!passing).then(|| quoted(column))
    });
    let mut uses: Vec<Use> = Vec::new();
    for (place, values) in found.await? {
        let ends = matches!(holds(&place), Some(Holds::Mark));
        uses.push(Use {
            place,
            values,
            ends,
        });
    }
    Ok(uses)
}

/// Everything here that still needs this version of the key, found by looking through
/// the whole database. It reads every table once, so ask rarely.
pub(crate) async fn uses(state: &State, version: &str) -> Result<Vec<Use>> {
    let mut uses = held(state.pool(), &state.registry().sealed, version).await?;
    let mut db = state.pool().acquire().await?;
    let values = attachments::sealed_by(&mut db, version).await?;
    if values > 0 {
        uses.push(Use {
            place: FILES.into(),
            values,
            ends: false,
        });
    }
    Ok(uses)
}

/// The older versions that a database without a server still needs, by the same look that lets a
/// key go: what one finds, the other does too. `with_files` also asks for uploads, where nobody
/// reads the files themselves. An upload that nobody has looked at can need any of them.
pub(crate) async fn needed(pool: &PgPool, with_files: bool) -> Result<BTreeSet<String>> {
    let named: Vec<Sealed> = crate::modules()
        .into_iter()
        .flat_map(|module| module.sealed)
        .collect();
    let older: Vec<String> = sqlx::query_scalar(
        "SELECT version FROM encryption_keys WHERE status = 'retired' AND removed_at IS NULL",
    )
    .fetch_all(pool)
    .await?;
    let mut needed = BTreeSet::new();
    for version in older {
        let mut is_needed = !held(pool, &named, &version).await?.is_empty();
        if with_files && !is_needed {
            let mut db = pool.acquire().await?;
            is_needed = attachments::sealed_by(&mut db, &version).await? > 0;
        }
        if is_needed {
            needed.insert(version);
        }
    }
    Ok(needed)
}

/// Columns that hold something sealed or marked and that no feature has named. A new
/// key would never reach them. Every test asks this at its end.
#[doc(hidden)]
pub async fn unnamed_seals(state: &State) -> Result<Vec<String>> {
    let found = search(
        state.pool(),
        ["aulora-sse-v1.", "aulora-mac-v1."],
        |table, column| {
            let mut named = state.registry().sealed.iter();
            let named = named.find(|sealed| sealed.table == table && sealed.column == column);
            match named.map(|sealed| sealed.holds) {
                None => Some(quoted(column)),
                Some(Holds::Text {
                    field: Some(field), ..
                }) => Some(format!("(\"{column}\" - '{field}')")),
                Some(_) => None,
            }
        },
    );
    Ok(found.await?.into_iter().map(|(place, _)| place).collect())
}

/// Looks for uses of an older version, and notes what there is.
async fn check(state: &State, version: &str) -> Result<()> {
    let now = state.now();
    let found = uses(state, version).await?;
    sqlx::query(
        "UPDATE encryption_keys SET checked_at = $2, used_by = $3,
            unused_since = CASE WHEN $4 THEN coalesce(unused_since, $2) END
         WHERE version = $1 AND status = 'retired' AND removed_at IS NULL",
    )
    .bind(version)
    .bind(now)
    .bind(serde_json::to_value(&found)?)
    .bind(found.is_empty())
    .execute(state.pool())
    .await?;
    Ok(())
}

/// Goes on where the last run stopped, on whichever server has the job now.
#[derive(Serialize, Deserialize)]
pub(crate) struct Reseal {}

impl Job for Reseal {
    const KIND: &'static str = "keys.reseal";
    const LANE: crate::Lane = crate::Lane::Outside;
    const EVERY: Option<Duration> = Some(Duration::from_secs(60));
    /// An outage of the storage or of a key manager can last. It never gives up.
    const ATTEMPTS: i32 = i32::MAX;

    fn periodic() -> Option<Self> {
        Some(Self {})
    }

    async fn run(self, run: &Run) -> Result<()> {
        if step(&run.state, SLICE).await? {
            let mut ctx = run.begin().await?;
            administration::changed(&mut ctx, "overview");
            ctx.commit().await?;
        }
        Ok(())
    }
}

/// Works for this long at most. Says whether owners have something new to see.
pub(crate) async fn step(state: &State, time: Duration) -> Result<bool> {
    // A copy shares its bucket with the real server, and is no place to change keys.
    if state.held().is_some() {
        return Ok(false);
    }
    let (version, older) = {
        let mut db = state.pool().acquire().await?;
        (active(&mut db).await?, older(&mut db).await?)
    };
    // This server may still have to hear of the new key.
    let Some(version) =
        version.filter(|version| state.keys().active_version().as_ref() == Some(version))
    else {
        return Ok(false);
    };
    let left: Vec<&Older> = older
        .iter()
        .filter(|key| key.unused_since.is_none())
        .collect();
    if left.is_empty() || keys::some_away(state.keys()) {
        return Ok(false);
    }
    let finished: Vec<(String, i64)> = sqlx::query_as(
        "SELECT sweep, finished_at FROM reseal_cursors
         WHERE version = $1 AND finished_at IS NOT NULL",
    )
    .bind(&version)
    .fetch_all(state.pool())
    .await?;
    let is_done = |part: &str| finished.iter().any(|(done, _)| done == part);
    let until = Instant::now() + time;
    let mut worked = false;
    let mut complete = true;
    for place in columns(state).filter(|place| !is_done(&name(place))) {
        if Instant::now() >= until {
            return Ok(worked);
        }
        complete &= sweep(state, place, &version, until).await?.finished;
        worked = true;
    }
    if !is_done(FILES) {
        let done = attachments::reseal(state, &version, until).await?;
        note(state, FILES, &version, done).await?;
        complete &= done.finished;
        worked |= done != Done::default();
    }
    if !complete {
        return Ok(worked);
    }

    // Everything has been gone through once. Now a look at what is really left.
    let since = finished.iter().map(|(_, at)| *at).max().unwrap_or(0);
    let checked = left.iter().map(|key| key.checked_at).min().flatten();
    let now = state.now();
    let Some(checked) = checked.filter(|at| !worked && *at >= since) else {
        for key in left {
            check(state, &key.version).await?;
        }
        return Ok(true);
    };
    // Digests end by themselves. Anything else was sealed after its place was done, by a
    // server that hadn't heard of the new key, or it can't be opened.
    let ends = left
        .iter()
        .all(|key| key.used_by.iter().all(|one| one.ends));
    if ends {
        if checked + DAY_MS > now {
            return Ok(false);
        }
        for key in left {
            check(state, &key.version).await?;
        }
        return Ok(true);
    }
    let failed: i64 = sqlx::query_scalar(
        "SELECT coalesce(sum(failed), 0)::bigint FROM reseal_cursors WHERE version = $1",
    )
    .bind(&version)
    .fetch_one(state.pool())
    .await?;
    let pause = if failed > 0 { DAY_MS } else { HOUR_MS };
    if checked + pause > now {
        return Ok(false);
    }
    again(state, &version).await?;
    Ok(true)
}

/// Goes through everything once more.
async fn again(state: &State, version: &str) -> Result<()> {
    sqlx::query(
        "UPDATE reseal_cursors SET last_id = '', failed = 0, finished_at = NULL
         WHERE version = $1",
    )
    .bind(version)
    .execute(state.pool())
    .await?;
    Ok(())
}

/// Stops asking for an older key, if nothing here needs it. Says since when that is so.
pub(crate) async fn remove(state: &State, version: &str) -> anyhow::Result<i64> {
    let mut tx = state.pool().begin().await?;
    keys::lock(&mut tx).await?;
    let row = sqlx::query_as::<_, (String, Option<i64>, Option<i64>)>(
        "SELECT status, unused_since, removed_at FROM encryption_keys WHERE version = $1",
    )
    .bind(version)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((status, unused_since, removed_at)) = row else {
        bail!("this server knows no key version {version}");
    };
    if let (Some(since), Some(_)) = (unused_since, removed_at) {
        return Ok(since);
    }
    ensure!(
        status == "retired",
        "version {version} isn't an older key. New data is sealed with it"
    );
    let Some(since) = unused_since else {
        bail!(
            "version {version} is still in use, or nobody has looked yet. The server seals \
             everything again by itself. See `aulora keys`"
        );
    };
    // The last look may be old, and removing a key can't be undone here.
    let found = uses(state, version).await.map_err(|e| anyhow!("{e:?}"))?;
    if !found.is_empty() {
        sqlx::query(
            "UPDATE encryption_keys SET unused_since = NULL, checked_at = NULL, used_by = $2
             WHERE version = $1",
        )
        .bind(version)
        .bind(serde_json::to_value(&found)?)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        bail!(
            "something uses version {version} again: {}. A server may still run with the old \
             settings. Restart every one of them",
            told(&found)
        );
    }
    sqlx::query("UPDATE encryption_keys SET removed_at = $2 WHERE version = $1")
        .bind(version)
        .bind(state.now())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(since)
}

/// A moment as operators compare it with the names of backups.
pub(crate) fn day(at: i64) -> String {
    let time = jiff::Timestamp::from_millisecond(at).unwrap_or_default();
    time.strftime("%Y-%m-%d %H:%M UTC").to_string()
}

/// The places in words, for an operator.
pub(crate) fn told(uses: &[Use]) -> String {
    let one = |one: &Use| format!("{} in {}", one.values, one.place);
    uses.iter().map(one).collect::<Vec<_>>().join(", ")
}

pub fn module() -> Module {
    Module::new().job::<Reseal>()
}

#[cfg(test)]
mod tests;
