//! Restores a backup next to the live database, checks all of it, and then
//! either throws the copy away or puts it in place of the live one.
use super::{
    archive::{self, Archive, Manifest, Object},
    backup::{self, Reference, archive_of, references},
    database::{Accounts, database_exists, quoted, quoted_in},
    replaced::{BEFORE, COPY, FAILED, beside, comment_on, kept_mark, set_aside},
    store::{Digested, Store},
};
use crate::{
    Clock, Env, Settings, administration, attachments,
    files::{self, Checked},
    installation, keys, migrations_of, modules, reseal, stopping,
};
use anyhow::{Context, anyhow, bail, ensure};
use aulora_crypto::{FileHead, KeyState, Keyring, Status};
use aulora_files::Loss;
use serde::Serialize;
use sqlx::{AssertSqlSafe, Connection as _, PgConnection, PgPool};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    time::Duration,
};

/// What to do with a backup that isn't the way back from an update.
const INSTEAD: &str = "Nothing was changed. To put a backup in place whenever you like, use \
    `restore <name> --replace`. That looks whose it is and whether its keys and files are here, \
    and `restore undo` goes back";

/// Whoever works on a copy holds this lock, so that nobody else takes it for a leftover.
const LOCK: &str =
    "SELECT pg_try_advisory_lock(hashtextextended('aulora.restore.' || $1::text, 0))";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    /// Restore, check and remove the copy.
    Trial,
    /// Put the copy in place. It sends nothing until `aulora go-live`.
    Replace,
    /// The same installation goes back to the moment before an update that hasn't proved itself.
    /// Nothing ran since, so sessions and jobs go on. No other backup may do that, because this
    /// asks for less than the others: see [`Restore::leads_back`].
    Rewind,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Report {
    pub backup: String,
    /// Anything here means that the backup isn't whole.
    pub problems: Vec<String>,
    /// Stored files that the database needs and the storage doesn't have whole.
    /// `--force` gives them up for good.
    pub lost: Vec<String>,
    /// Whether the databases changed places.
    pub exchanged: bool,
    pub notes: Vec<String>,
    /// The key that the database seals with isn't here. No server starts without it, and none can
    /// change to another one, so this is no loss that somebody can put up with.
    #[serde(skip)]
    pub locked: bool,
}

impl Report {
    pub fn passed(&self) -> bool {
        self.problems.is_empty() && self.lost.is_empty()
    }

    /// Whether it may take the place of the live data.
    fn may_go_on(&self, force: bool) -> bool {
        self.passed() || (force && !self.locked)
    }
}

/// Compares what the database names with what the backup holds.
fn compare(wanted: &BTreeMap<String, Reference>, manifest: &Manifest, report: &mut Report) {
    for (key, reference) in wanted.iter().filter(|(_, reference)| !reference.given_up) {
        match manifest.objects.get(key) {
            None => report
                .problems
                .push(format!("the backup has no copy of the stored file {key}")),
            Some(object) if !reference.matches(&object.sha256, object.bytes) => {
                report.problems.push(format!(
                    "the stored file {key} isn't the one that the database recorded"
                ))
            }
            Some(_) => {}
        }
    }
    let surplus = manifest
        .objects
        .keys()
        .filter(|key| !wanted.contains_key(*key));
    let surplus = surplus.count();
    if surplus > 0 {
        report.notes.push(format!(
            "{surplus} stored files belong to nothing in the database, such as unfinished uploads"
        ));
    }
}

/// Whether the backup's copy is what the database recorded, also if somebody gave that up and the
/// manifest says nothing. What the database doesn't know can't be wrong.
fn is_right(object: &Object, reference: Option<&Reference>) -> bool {
    reference.is_none_or(|reference| reference.matches(&object.sha256, object.bytes))
}

/// Whether the backup's copy may take the place of the other bytes that are in the bucket. Only
/// what the restored database recorded can say so. What it doesn't know can be a file of the
/// database that is kept for the way back, and then nothing tells which of the two is damaged.
fn is_better(object: &Object, there: &Digested, reference: Option<&Reference>) -> bool {
    reference.is_some_and(|reference| {
        reference.matches(&object.sha256, object.bytes)
            && !reference.matches(&there.sha256, there.bytes)
    })
}

/// Every key version that some sealed value in the database names. It looks at
/// all text and JSON columns, so no feature has to list its own.
pub(super) async fn sealed_versions(pool: &PgPool) -> anyhow::Result<BTreeSet<String>> {
    let columns: Vec<(String, String, bool)> = sqlx::query_as(
        "SELECT quote_ident(c.relname), quote_ident(a.attname), t.typname = 'jsonb'
         FROM pg_attribute a JOIN pg_class c ON c.oid = a.attrelid
         JOIN pg_namespace n ON n.oid = c.relnamespace JOIN pg_type t ON t.oid = a.atttypid
         WHERE n.nspname = current_schema() AND c.relkind = 'r' AND a.attnum > 0
            AND NOT a.attisdropped AND t.typname IN ('text', 'jsonb')",
    )
    .fetch_all(pool)
    .await?;
    let mut versions = BTreeSet::new();
    for (table, column, json) in columns {
        // Postgres quoted both names.
        let sql = if json {
            format!(
                r#"SELECT DISTINCT m[1] FROM {table},
                    regexp_matches({column}::text, 'aulora-sse-v1\.([^."]+)\.', 'g') m"#
            )
        } else {
            // The registry has a proof of every key, also of those that nothing needs any more.
            // Only new data is sealed with the active one, whatever is there by now.
            let still = if table == "encryption_keys" {
                "AND status = 'active'"
            } else {
                ""
            };
            format!(
                "SELECT DISTINCT split_part({column}, '.', 2) FROM {table}
                 WHERE {column} LIKE 'aulora-sse-v1.%' {still}"
            )
        };
        let found: Vec<String> = sqlx::query_scalar(AssertSqlSafe(sql))
            .fetch_all(pool)
            .await?;
        versions.extend(found);
    }
    Ok(versions)
}

/// The same, and every older version that is registered and still needed for anything else, such as
/// the receipts of commands. `with_files` is for a database whose files nobody reads here.
async fn needed_versions(pool: &PgPool, with_files: bool) -> anyhow::Result<BTreeSet<String>> {
    let mut versions = sealed_versions(pool).await?;
    let older = reseal::needed(pool, with_files).await;
    versions.extend(older.map_err(|e| anyhow!("{e:?}"))?);
    if with_files {
        versions.extend(attachments::sealing_versions(pool).await?);
    }
    Ok(versions)
}

/// The key versions of stored files, from the clear start of each.
fn file_versions(archive: &Archive, manifest: &Manifest) -> (BTreeSet<String>, usize) {
    let (mut versions, mut other) = (BTreeSet::new(), 0);
    for object in manifest.objects.values().filter(|object| object.referenced) {
        let mut start = Vec::new();
        let read = std::fs::File::open(archive.object(&object.sha256))
            .and_then(|file| file.take(8192).read_to_end(&mut start));
        match read.ok().and_then(|_| FileHead::parse(&start).ok()?) {
            Some((head, _)) => {
                versions.insert(head.version().to_owned());
            }
            None => other += 1,
        }
    }
    (versions, other)
}

fn check_keys(used: &BTreeSet<String>, ring: &Keyring, report: &mut Report) {
    let ready = ring.readiness();
    let active = ring.active_version();
    report.locked = ready.iter().any(|key| {
        active.as_ref() == Some(&key.version) && matches!(key.state, KeyState::Blocked(_))
    });
    // The active one is needed also where nothing is sealed yet.
    let unused = active.as_ref().filter(|version| !used.contains(*version));
    for version in used.iter().chain(unused) {
        match ready.iter().find(|key| key.version == *version) {
            None => report.problems.push(format!(
                "data is sealed with key version {version}, which isn't registered"
            )),
            Some(key) => match &key.state {
                KeyState::Ready => {}
                KeyState::Unproven => report.notes.push(format!(
                    "key version {version} has nothing yet that proves it"
                )),
                KeyState::Blocked(e) => report.problems.push(format!(
                    "data sealed with key version {version} can't be read: {e}"
                )),
            },
        }
    }
    // A backup from after the last use of a key, and from before somebody removed it.
    let idle = ready.iter().filter(|key| {
        !used.contains(&key.version)
            && key.status == Status::Retired
            && matches!(key.state, KeyState::Blocked(_))
    });
    for key in idle {
        report.notes.push(format!(
            "nothing in it needs key version {0}, whose key isn't here. After the restore, \
             `docker compose exec server /aulora remove-key {0}` forgets it once more",
            key.version
        ));
    }
}

/// Only whether a server could start. Whatever needs an older key did so before too.
fn check_active(ring: &Keyring, report: &mut Report) {
    let active = ring.active_version();
    for key in ring.readiness() {
        if active.as_ref() == Some(&key.version)
            && let KeyState::Blocked(e) = &key.state
        {
            report.locked = true;
            report.problems.push(format!(
                "data sealed with key version {} can't be read: {e}",
                key.version
            ));
        }
    }
}

/// Names no content: only IDs, which an operator can look up.
fn lost(loss: &Loss) -> String {
    let versions = match loss.revisions.len() {
        1 => "a version".to_owned(),
        count => format!("{count} versions"),
    };
    let how = if loss.altered { "altered" } else { "missing" };
    let current = if loss.current {
        ", the current one among them"
    } else {
        ""
    };
    format!(
        "{versions} of the file {}{current}: {} is {how}",
        loss.file, loss.key
    )
}

/// Ends the run that made this backup. The dump is from the middle of it, so the restored history
/// has it as running. What became of it is in the manifest: it is as old as that says, and lacks
/// what that says. `is_whole` is what a restore has just seen of all its files. Without Vault's
/// storage that is no proof: a trial would fail, and only this machine has the key.
pub(super) async fn end_own_run(
    pool: &PgPool,
    manifest: &Manifest,
    is_whole: Option<bool>,
) -> anyhow::Result<()> {
    let is_whole = is_whole.filter(|whole| !(*whole && manifest.without_vault));
    let lost = manifest.lost().len();
    let files = (lost > 0).then(|| format!("{lost} stored files were already missing or altered."));
    let vault = manifest.without_vault.then(|| {
        "Vault's storage isn't in this backup, so nobody can read it once this machine is lost."
            .to_owned()
    });
    let said: Vec<String> = files.into_iter().chain(vault).collect();
    sqlx::query(
        "UPDATE backup_runs SET state = CASE WHEN $3 > 0 THEN 'incomplete' ELSE 'succeeded' END,
            finished_at = $1, name = $2, lost_files = $3, without_vault = $4, bytes = $5,
            message = $6, check_passed = $7::boolean,
            checked_at = CASE WHEN $7::boolean IS NOT NULL THEN $8::bigint END, dump_schema = $9,
            dump_shape = $10
         WHERE state = 'running'",
    )
    .bind(manifest.created_at)
    .bind(&manifest.name)
    .bind(lost as i64)
    .bind(manifest.without_vault)
    .bind(i64::try_from(manifest.bytes()).unwrap_or(i64::MAX))
    .bind((!said.is_empty()).then(|| said.join(" ")))
    .bind(is_whole)
    .bind(Clock::System.now())
    .bind(manifest.migration)
    .bind(manifest.shape.as_deref())
    .execute(pool)
    .await?;
    Ok(())
}

/// Makes a copy that can do no harm: it is held, nothing that was waiting runs
/// by itself, and everyone signs in again, because the backup also brings back
/// sessions that ended after it was made.
pub(super) async fn quiet(pool: &PgPool, name: &str) -> anyhow::Result<()> {
    let now = Clock::System.now();
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE installation SET held_since = $1, held_reason = $2")
        .bind(now)
        .bind(format!("it was restored from the backup {name}"))
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE jobs SET state = CASE WHEN key = 'periodic' THEN 'queued' ELSE 'dead' END,
            error = CASE WHEN key = 'periodic' THEN NULL ELSE
                'It was waiting when the backup was made, and may have run since.' END,
            lease = NULL, lease_until = NULL, again = false
         WHERE state <> 'dead'",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE sessions SET revoked_at = $1 WHERE revoked_at IS NULL")
        .bind(now)
        .execute(&mut *tx)
        .await?;
    // Which version runs now has nothing to do with the updates that this database knows of.
    sqlx::query("UPDATE backup_runs SET accepted_at = NULL WHERE accepted_at IS NOT NULL")
        .execute(&mut *tx)
        .await?;
    // Some of them may have been revoked since. New ones are quickly made.
    sqlx::query("DELETE FROM mcp_tokens")
        .execute(&mut *tx)
        .await?;
    // The backup before an update has it under way, and the job that would end it is dead.
    sqlx::query(
        "UPDATE host_updates SET request = NULL, step = NULL, deployment = NULL, started_at = NULL,
            error = CASE WHEN phase = 'idle' THEN error
                ELSE 'The data is from a backup that was made during an update. Check again.' END,
            phase = 'idle'",
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// What a restore brings back although somebody may have taken it away since: programs keep
/// their tokens, because each would have to be set up again, and people their way in.
pub(super) async fn returned(pool: &PgPool, now: i64) -> anyhow::Result<Vec<String>> {
    let mut said = vec![
        "whoever was removed, banned or lost a role since the backup has their place back. Look \
         through the members and roles"
            .to_owned(),
        "everyone has the password and the second factor that they had then. Whoever changed one \
         since, because somebody else knew it, has to change it again"
            .to_owned(),
    ];
    let (invites, links) = sqlx::query_as::<_, (i64, i64)>(
        "SELECT (SELECT count(*) FROM invites WHERE revoked_at IS NULL
                AND (expires_at IS NULL OR expires_at > $1) AND (max_uses = 0 OR uses < max_uses)),
            (SELECT count(*) FROM guest_links WHERE revoked_at IS NULL
                AND expires_at > $1 AND uses < max_uses)",
    )
    .bind(now)
    .fetch_one(pool)
    .await?;
    if invites + links > 0 {
        said.push(format!(
            "invites that are open: {invites}, links for guests: {links}. Those that were revoked \
             since the backup are among them. Look through both, and revoke what nobody should have"
        ));
    }
    for (what, sql) in [
        (
            "bots",
            "SELECT name FROM bots WHERE token_hash IS NOT NULL ORDER BY name",
        ),
        (
            "webhooks",
            "SELECT name FROM webhooks WHERE token_hash IS NOT NULL AND deleted_at IS NULL
             ORDER BY name",
        ),
    ] {
        let names: Vec<String> = sqlx::query_scalar(sql).fetch_all(pool).await?;
        if !names.is_empty() {
            let more = match names.len().saturating_sub(20) {
                0 => String::new(),
                more => format!(" and {more} more"),
            };
            said.push(format!(
                "these {what} have the token that they had then, also if it was replaced since: \
                 {}{more}. Replace what became known",
                names[..names.len().min(20)].join(", ")
            ));
        }
    }
    Ok(said)
}

/// Makes every client load its streams anew. One that was here while the other database was
/// live has a cursor that would fit events in this one which it never saw. Behind the current
/// time no cursor fits, because nobody gets a thousand events each second.
///
/// The same goes for bots that ask for their events, which learn that they missed some, and for the
/// versions of files: a device can still have a change of one that this database never had.
pub(super) async fn renew_streams(pool: &PgPool) -> anyhow::Result<()> {
    let now = Clock::System.now();
    let mut tx = pool.begin().await?;
    for sql in [
        "UPDATE installation SET streams_from = greatest(streams_from + 1, $1)",
        "UPDATE stream_heads SET head = greatest(head + 1, $1)",
        // What is older than the new heads would count as a gap anyway.
        "DELETE FROM stream_events WHERE $1::bigint > 0",
        "UPDATE bot_event_places SET last = greatest(last + 1, $1), pruned = greatest(last + 1, $1)",
        "DELETE FROM bot_events WHERE $1::bigint > 0",
        "SELECT setval('file_revisions_id_seq', greatest(last_value + 1, $1))
         FROM file_revisions_id_seq",
    ] {
        sqlx::query(sql).bind(now).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Gives the live database another name and `copy` its place. Both happen or neither, also if
/// the power fails.
pub(super) async fn exchange(
    admin: &PgPool,
    live: &str,
    copy: &str,
    kept: &str,
) -> anyhow::Result<()> {
    let mut tries = 0;
    loop {
        let result = try_exchange(admin, live, copy, kept).await;
        if result.is_ok() || tries == 20 || !database_exists(admin, copy).await? {
            return result.context("the restored database couldn't take its place");
        }
        // Somebody connected again.
        tries += 1;
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn try_exchange(admin: &PgPool, live: &str, copy: &str, kept: &str) -> anyhow::Result<()> {
    let there = database_exists(admin, live).await?;
    let mut tx = admin.begin().await?;
    sqlx::query(
        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity
         WHERE datname IN ($1, $2) AND pid <> pg_backend_pid()",
    )
    .bind(live)
    .bind(copy)
    .execute(&mut *tx)
    .await?;
    let rename = "ALTER DATABASE %I RENAME TO %I";
    if there {
        quoted_in(&mut tx, rename, &[live, kept]).await?;
        // With the name, so that there is never one without the other.
        let mark = kept_mark(live);
        quoted_in(&mut tx, "COMMENT ON DATABASE %I IS %L", &[kept, &mark]).await?;
    }
    quoted_in(&mut tx, rename, &[copy, live]).await?;
    // It is no copy any more, and none that is kept.
    quoted_in(&mut tx, "COMMENT ON DATABASE %I IS NULL", &[live]).await?;
    tx.commit().await?;
    Ok(())
}

/// A database that one restore works on, and what keeps everybody else away from it.
pub(super) struct Scratch {
    pub name: String,
    lock: PgConnection,
}

/// What a restore has just read in the bucket.
#[derive(Default)]
struct Bucket {
    /// The same bytes as in the backup.
    whole: BTreeSet<String>,
    /// Neither the bucket nor the backup has these whole.
    gone: BTreeSet<String>,
}

pub(super) struct Restore<'a> {
    env: &'a Env,
    settings: Settings,
    accounts: Accounts,
    archive: Archive,
    admin: PgPool,
}

impl<'a> Restore<'a> {
    pub async fn new(env: &'a Env) -> anyhow::Result<Self> {
        Self::with(env, Settings::from_env()?).await
    }

    pub async fn with(env: &'a Env, settings: Settings) -> anyhow::Result<Self> {
        let accounts = Accounts::from_env(env)?;
        let admin = accounts.admin()?.pool().await?;
        Ok(Self {
            settings,
            archive: archive_of(env),
            accounts,
            admin,
            env,
        })
    }

    pub async fn run(&self, name: &str, mode: Mode, force: bool) -> anyhow::Result<Report> {
        let manifest = self.archive.manifest(name)?;
        if mode == Mode::Rewind {
            self.leads_back(&manifest).await?;
        }
        // They can be as large as the live one. But they are no reason not to restore.
        if let Err(e) = self.abandoned().await {
            eprintln!("the rest of an interrupted restore is still there: {e:#}");
        }
        let copy = self.scratch().await?;
        let result = self.restore(&manifest, &copy.name, mode, force).await;
        let removed = self.discard(copy).await;
        let report = result?;
        match removed {
            // The data is in place, and whoever hears of a failure would think that it isn't.
            Err(e) if report.exchanged => eprintln!("the end of the restore: {e:#}"),
            removed => removed?,
        }
        Ok(report)
    }

    /// Makes an empty database under a name that nobody else has. Several restores can run at
    /// once, also of the same backup.
    pub async fn scratch(&self) -> anyhow::Result<Scratch> {
        let live = &self.accounts.server.database;
        let mut at = Clock::System.now();
        loop {
            let name = beside(live, COPY) + &archive::name(at).to_lowercase();
            if let Some(copy) = self.claim(name).await? {
                if !database_exists(&self.admin, &copy.name).await? {
                    self.accounts.create(&self.admin, &copy.name).await?;
                    let sql = "COMMENT ON DATABASE %I IS %L";
                    quoted(&self.admin, sql, &[&copy.name, &self.mark()]).await?;
                    return Ok(copy);
                }
                let _ = copy.lock.close().await;
            }
            at += 1000;
        }
    }

    /// What stands on a copy for as long as it is one. A name says nothing about who made a
    /// database, and somebody may keep one of their own under such a name.
    fn mark(&self) -> String {
        let live = &self.accounts.server.database;
        format!("Aulora restores a backup of {live} in here, and removes it afterwards.")
    }

    /// `None` if another restore works on it now.
    async fn claim(&self, name: String) -> anyhow::Result<Option<Scratch>> {
        let mut lock = self.admin.acquire().await?.detach();
        let is_free: bool = sqlx::query_scalar(LOCK)
            .bind(&name)
            .fetch_one(&mut lock)
            .await?;
        if is_free {
            return Ok(Some(Scratch { name, lock }));
        }
        let _ = lock.close().await;
        Ok(None)
    }

    /// Removes the copy, unless it took the live database's place. Then it has another name.
    pub async fn discard(&self, copy: Scratch) -> anyhow::Result<()> {
        let removed = self.remove(&copy.name).await;
        let _ = copy.lock.close().await;
        removed
    }

    /// Removes the copies of restores that were interrupted, and none that is in use. What only
    /// has such a name is named, and stays.
    async fn abandoned(&self) -> anyhow::Result<Vec<String>> {
        let mut gone = Vec::new();
        for name in self.kept(COPY).await? {
            let Some(copy) = self.claim(name.clone()).await? else {
                continue;
            };
            if comment_on(&self.admin, &name).await? == Some(self.mark()) {
                self.discard(copy).await?;
                gone.push(name);
            } else {
                let _ = copy.lock.close().await;
                eprintln!(
                    "the database {name} has a name like a copy of a restore, and nothing says \
                     that it is one. So it stays. If nobody needs it, remove it by hand"
                );
            }
        }
        Ok(gone)
    }

    /// Whose data is live here. `None` without an owner, and on a machine that lost its data. An
    /// error says that there is something, and that nobody can tell whose it is.
    async fn lives_here(&self) -> anyhow::Result<Option<String>> {
        let live = &self.accounts.server.database;
        if !database_exists(&self.admin, live).await? {
            return Ok(None);
        }
        // Its tables belong to this role, also if the serving one has lost its rights.
        let pool = self.accounts.owner.pool().await?;
        let id: sqlx::Result<Option<String>> = async {
            // A setup that never came this far. The catalog can be read without any right.
            let has_one: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT FROM pg_catalog.pg_class
                    WHERE relname = 'workspace' AND relkind = 'r')",
            )
            .fetch_one(&pool)
            .await?;
            if !has_one {
                return Ok(None);
            }
            sqlx::query_scalar("SELECT id FROM workspace WHERE claimed_at IS NOT NULL")
                .fetch_optional(&pool)
                .await
        }
        .await;
        stopping::close(&pool).await;
        id.with_context(|| format!("the database {live} doesn't say whose it is"))
    }

    /// Why this backup may not simply take the place of what is live here. Another server's can
    /// have the same name, because that is only a time.
    pub async fn foreign(&self, manifest: &Manifest) -> Option<String> {
        match (self.lives_here().await, &manifest.workspace) {
            (Ok(None), _) => None,
            (Ok(Some(ours)), Some(theirs)) => (ours != *theirs).then(|| {
                format!(
                    "it is a backup of another server, {}. With --force its data takes the place \
                     of yours",
                    manifest.origin
                )
            }),
            // Like the one of a new machine, from before somebody brought the data back.
            (Ok(Some(_)), None) => Some(format!(
                "the server that it is from, {}, had no owner yet, so nothing of yours is in it. \
                 With --force that empty server takes the place of yours",
                manifest.origin
            )),
            (Err(e), _) => Some(format!(
                "nobody can tell whether it is a backup of this server or of another one, because \
                 the data that is here can't be read: {e:#}. It is from {}. With --force it takes \
                 the place of what is here",
                manifest.origin
            )),
        }
    }

    /// Fails unless this is the backup from before the update that is on trial here. Only then has
    /// nobody written since, and only then may it take the place of the data without the looks of a
    /// real restore. `auloractl` begins the trial before the new version touches the database, and
    /// ends it when that is accepted. So a version may never rename what this reads.
    pub async fn leads_back(&self, manifest: &Manifest) -> anyhow::Result<()> {
        let live = &self.accounts.server.database;
        ensure!(
            database_exists(&self.admin, live).await?,
            "there is no database {live}, so no update can have changed it. {INSTEAD}"
        );
        let pool = self.accounts.owner.pool().await?;
        let found = async {
            let trial = installation::trial_since(&pool).await?;
            let workspace: Option<String> = sqlx::query_scalar("SELECT id FROM workspace")
                .fetch_one(&pool)
                .await?;
            let backup: Option<String> = sqlx::query_scalar(
                "SELECT name FROM backup_runs WHERE trigger = 'update' AND name IS NOT NULL
                 ORDER BY requested_at DESC, id DESC LIMIT 1",
            )
            .fetch_optional(&pool)
            .await?;
            anyhow::Ok((trial, workspace, backup))
        }
        .await;
        stopping::close(&pool).await;
        let (trial, workspace, backup) = found.with_context(|| {
            format!("the database {live} doesn't say whether an update is on trial. {INSTEAD}")
        })?;
        ensure!(
            trial.is_some(),
            "no update is on trial here, so people can have written since this backup, and \
             --rewind would lose that. {INSTEAD}"
        );
        ensure!(
            backup.as_ref() == Some(&manifest.name),
            "the backup from before the update that is on trial is {}, and not {}. {INSTEAD}",
            backup.as_deref().unwrap_or("unknown"),
            manifest.name
        );
        ensure!(
            workspace == manifest.workspace,
            "this is a backup of another server, {}. {INSTEAD}",
            manifest.origin
        );
        Ok(())
    }

    async fn remove(&self, database: &str) -> anyhow::Result<()> {
        quoted(
            &self.admin,
            "DROP DATABASE IF EXISTS %I WITH (FORCE)",
            &[database],
        )
        .await
    }

    async fn restore(
        &self,
        manifest: &Manifest,
        copy: &str,
        mode: Mode,
        force: bool,
    ) -> anyhow::Result<Report> {
        let dump = self.archive.run(&manifest.name).join("postgres.dump");
        let sound = archive::holds(&dump, &manifest.dump.sha256, manifest.dump.bytes).await?;
        let mut report = Report {
            backup: manifest.name.clone(),
            ..Report::default()
        };
        if mode != Mode::Rewind {
            report.problems = self.archive.damage(manifest).await?;
        } else if !sound {
            report
                .problems
                .push("the database dump is missing or altered".into());
        }
        if manifest.vault.is_some() {
            report
                .notes
                .push("the storage of the bundled Vault is in it".into());
        }
        if manifest.without_vault {
            let without = "the storage of the bundled Vault isn't in it, so without this machine \
                           nobody can open it";
            // Here that Vault is, or the check of the keys says otherwise.
            match mode {
                Mode::Trial => report.problems.push(without.into()),
                _ => report.notes.push(without.into()),
            }
        }
        let mut foreign = 0;
        if mode == Mode::Replace
            && let Some(why) = self.foreign(manifest).await
        {
            report.problems.push(why);
            foreign = 1;
        }
        for (keys, what) in [
            (&manifest.missing, "missing"),
            (&manifest.altered, "altered"),
        ] {
            if !keys.is_empty() {
                let count = keys.len();
                let note = format!("{count} stored files were already {what} at the backup");
                report.notes.push(note);
            }
        }
        if !sound {
            // Nothing else can be checked, and nothing may take its place.
            return Ok(report);
        }
        self.load(copy, &dump).await?;
        self.migrate(copy, manifest, &mut report).await?;
        // The way back from a failed update leaves the storage alone. Whatever is lost there or
        // sealed with a lost key was so before the update too, and is no reason to stay with a
        // version that doesn't work. But without the active key the old one wouldn't either.
        if mode == Mode::Rewind {
            self.can_start(copy, &mut report).await?;
        } else {
            self.inspect(copy, manifest, &mut report).await?;
        }
        if mode == Mode::Trial {
            return Ok(report);
        }
        // Whose it is says nothing about its files. A way back looks at none of them.
        let is_whole = (mode == Mode::Replace).then_some(report.problems.len() == foreign);
        if !report.may_go_on(force) {
            return Ok(report);
        }
        let pool = self.accounts.owner.with_database(copy).pool().await?;
        let read = match mode {
            Mode::Rewind => Bucket::default(),
            _ => {
                let mut db = pool.acquire().await?;
                let wanted = references(&mut db).await?;
                drop(db);
                self.objects(manifest, &wanted, &mut report).await?
            }
        };
        end_own_run(&pool, manifest, is_whole).await?;
        // Nobody wrote since the backup before a failed update, so that needs none
        // of this.
        if mode == Mode::Replace && !self.settle(&pool, force, &read, &mut report).await? {
            stopping::close(&pool).await;
            return Ok(report);
        }
        // Whoever restores has decided already.
        installation::set_trial(&pool, None).await?;
        if mode == Mode::Replace {
            quiet(&pool, &manifest.name).await?;
            renew_streams(&pool).await?;
            report
                .notes
                .extend(returned(&pool, Clock::System.now()).await?);
            report.notes.push(
                "the restored server sends no mail, push, webhooks or licence reports until you \
                 run `aulora go-live`. Everyone has to sign in again"
                    .into(),
            );
        }
        stopping::close(&pool).await;
        let kept = self.swap(copy, mode).await?;
        report.exchanged = true;
        report.notes.push(if mode == Mode::Replace {
            format!(
                "the database from before the restore is still there, as {kept}. `auloractl \
                 restore --undo` goes back to it. Until `auloractl restore --forget` removes it, \
                 files that people delete stay in the storage"
            )
        } else {
            format!("the database of the failed update is still there, as {kept}")
        });
        Ok(report)
    }

    async fn load(&self, copy: &str, dump: &std::path::Path) -> anyhow::Result<()> {
        let into = format!("--dbname={copy}");
        let role = format!("--role={}", self.accounts.owner.user);
        let dump = dump
            .to_str()
            .context("the backup folder has a strange name")?;
        let args = [
            "--no-owner",
            "--exit-on-error",
            "--single-transaction",
            role.as_str(),
            into.as_str(),
            dump,
        ];
        self.accounts.admin()?.tool("pg_restore", &args).await
    }

    /// Migrates the copy as a real start would.
    async fn migrate(
        &self,
        copy: &str,
        manifest: &Manifest,
        report: &mut Report,
    ) -> anyhow::Result<()> {
        let pool = self.accounts.owner.with_database(copy).pool().await?;
        match installation::schema(&pool, &migrations_of(modules())?).await? {
            installation::Schema::Current => {}
            installation::Schema::Behind(count) => report.notes.push(format!(
                "{count} migrations ran, because the backup is older"
            )),
            installation::Schema::Ahead(version) => bail!(
                "a newer server made this backup (migration {version}). Restore it with version {} \
                 or later",
                manifest.server_version
            ),
            installation::Schema::Changed(version) => {
                bail!("migration {version} of this backup isn't from an official version")
            }
        }
        stopping::close(&pool).await;
        self.accounts.prepare(copy).await
    }

    /// Looks whether a server could start with this database.
    pub async fn can_start(&self, copy: &str, report: &mut Report) -> anyhow::Result<()> {
        let pool = self.accounts.owner.with_database(copy).pool().await?;
        let ring = keys::inspect(&pool, &self.settings).await;
        stopping::close(&pool).await;
        check_active(&ring?, report);
        Ok(())
    }

    /// Looks at all of it.
    pub async fn inspect(
        &self,
        copy: &str,
        manifest: &Manifest,
        report: &mut Report,
    ) -> anyhow::Result<()> {
        let pool = self.accounts.owner.with_database(copy).pool().await?;
        let mut db = pool.acquire().await?;
        let wanted = references(&mut db).await?;
        drop(db);
        compare(&wanted, manifest, report);
        let mut used = needed_versions(&pool, false).await?;
        let (in_files, unknown) = file_versions(&self.archive, manifest);
        used.extend(in_files);
        if unknown > 0 {
            report.notes.push(format!(
                "{unknown} stored files don't start like sealed ones, so their key is unknown"
            ));
        }
        check_keys(&used, &keys::inspect(&pool, &self.settings).await?, report);
        let counts: (i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM accounts), (SELECT count(*) FROM factors)",
        )
        .fetch_one(&pool)
        .await?;
        report.notes.push(format!(
            "{} accounts, {} second factors, {} stored files, {} key versions in use",
            counts.0,
            counts.1,
            manifest.objects.len(),
            used.len()
        ));
        stopping::close(&pool).await;
        Ok(())
    }

    /// Puts back what the bucket lost. It overwrites only altered objects, and only with what the
    /// database of the backup knows as right.
    async fn objects(
        &self,
        manifest: &Manifest,
        wanted: &BTreeMap<String, Reference>,
        report: &mut Report,
    ) -> anyhow::Result<Bucket> {
        let mut read = Bucket::default();
        if manifest.objects.is_empty() {
            return Ok(read);
        }
        let altered: BTreeSet<&String> = manifest.altered.iter().collect();
        let store = Store::of_server(self.env)?.context("set S3_ENDPOINT_URL first")?;
        store.create().await?;
        let (mut returned, mut left) = (0, 0);
        for (key, object) in &manifest.objects {
            let reference = wanted.get(key);
            let is_right = !altered.contains(key) && is_right(object, reference);
            let there = store.digest(key).await?;
            if there
                .as_ref()
                .is_some_and(|there| there.sha256 == object.sha256)
            {
                if is_right {
                    read.whole.insert(key.clone());
                }
                continue;
            }
            let goes = match &there {
                Some(there) => is_better(object, there, reference),
                // Nobody waits any more for what was given up.
                None => is_right || reference.is_none_or(|r| !r.given_up),
            };
            if !goes {
                left += usize::from(there.is_some() && reference.is_none());
                continue;
            }
            let file = self.archive.object(&object.sha256);
            if !archive::holds(&file, &object.sha256, object.bytes).await? {
                // Reported as damage, and the operator chose to go on.
                read.gone.insert(key.clone());
                continue;
            }
            store.send(key, &file).await?;
            let sent = store.digest(key).await?;
            ensure!(
                sent.is_some_and(|sent| sent.sha256 == object.sha256),
                "the stored file {key} didn't arrive whole"
            );
            if is_right {
                read.whole.insert(key.clone());
            }
            returned += 1;
        }
        report
            .notes
            .push(format!("{returned} stored files were put back"));
        if left > 0 {
            report.notes.push(format!(
                "{left} stored files that this database doesn't know are others here than in the \
                 backup, and stay as they are"
            ));
        }
        Ok(read)
    }

    /// Makes a database fit the bucket, which is newer or older than it, before a
    /// server uses the two together. Returns whether it may take its place.
    async fn settle(
        &self,
        pool: &PgPool,
        force: bool,
        read: &Bucket,
        report: &mut Report,
    ) -> anyhow::Result<bool> {
        files::mark_restored(pool).await?;
        let mut bucket: Vec<(String, i64)> = Vec::new();
        let store = Store::of_server(self.env)?;
        if let Some(store) = &store {
            store.create().await?;
            for (key, bytes) in store.list("").await? {
                bucket.push((key, i64::try_from(bytes)?));
            }
        }
        let there: BTreeMap<&str, i64> = bucket.iter().map(|(k, b)| (k.as_str(), *b)).collect();
        let mut db = pool.acquire().await?;
        let wanted = references(&mut db).await?;
        drop(db);
        let mut gone_for_good = Vec::new();
        for (key, reference) in wanted.iter().filter(|(_, reference)| !reference.given_up) {
            // The files with a history are read whole, below.
            if key.starts_with("o/") {
                continue;
            }
            let bytes = there.get(key.as_str()).copied();
            let mut whole = !read.gone.contains(key)
                && bytes.is_some_and(|b| reference.bytes.is_none_or(|want| want == b));
            // Damage can keep the length, so every byte is read, if it wasn't just now.
            if whole
                && !read.whole.contains(key)
                && let Some(store) = &store
                && let Some(want) = &reference.sha256
            {
                let there = store.digest(key).await?;
                whole = there.is_some_and(|there| there.sha256 == *want);
            }
            if !whole {
                let how = if bytes.is_some() {
                    "altered"
                } else {
                    "missing"
                };
                report.lost.push(format!("the stored file {key} is {how}"));
                gone_for_good.push(key.clone());
            }
        }

        let ring = keys::inspect(pool, &self.settings).await?;
        let mut checked = files::verify_restore(pool, &ring, &self.settings, &[]).await;
        let losses: Vec<Loss> = match &checked {
            Ok(Checked::Lost(losses)) => losses.clone(),
            _ => Vec::new(),
        };
        report.lost.extend(losses.iter().map(lost));
        if force && !losses.is_empty() {
            let keys: Vec<String> = losses.into_iter().map(|loss| loss.key).collect();
            checked = files::verify_restore(pool, &ring, &self.settings, &keys).await;
        }
        let surplus = match checked {
            Ok(Checked::Open(restored)) => restored.surplus as u64,
            Ok(Checked::Lost(_)) if !force => 0,
            Ok(Checked::Lost(_)) => bail!("more files were lost just now. Run it again"),
            // Without its key nobody can tell whether a file is whole. Whoever has lost
            // a key for good still wants the rest.
            Err(e)
                if force
                    && ring
                        .readiness()
                        .iter()
                        .any(|key| matches!(key.state, KeyState::Blocked(_))) =>
            {
                report.notes.push(format!(
                    "files with a history can be read where their key is there, and can't be \
                     changed, because they couldn't be checked: {e:#}"
                ));
                0
            }
            Err(e) => return Err(e.context("the stored files couldn't be checked. Run it again")),
        };
        if !report.lost.is_empty() && !force {
            return Ok(false);
        }

        // What this database doesn't know is still in the bucket. It counts as deleted,
        // and goes once nobody can go back any more.
        let now = Clock::System.now();
        backup::give_up(pool, &gone_for_good, now).await?;
        let uploads = attachments::adopt(pool, &bucket, now).await?;
        files::measure(pool, &bucket).await?;
        administration::recount(pool, now)
            .await
            .map_err(|e| anyhow!(e.into_failure().message))?;
        if surplus + uploads > 0 {
            report.notes.push(format!(
                "{} stored files are unknown to this database, such as those from after the \
                 backup. They count as deleted, and stay until `auloractl restore --forget`",
                surplus + uploads
            ));
        }
        Ok(true)
    }

    /// Exchanges the databases by name. The old one stays under another name.
    async fn swap(&self, copy: &str, mode: Mode) -> anyhow::Result<String> {
        let live = &self.accounts.server.database;
        let stamp = archive::name(Clock::System.now()).to_lowercase();
        // Nobody wrote into the database of a failed update.
        let prefix = if mode == Mode::Rewind { FAILED } else { BEFORE };
        let kept = beside(live, prefix) + &stamp;
        exchange(&self.admin, live, copy, &kept).await?;
        Ok(kept)
    }

    /// Goes back to the database from before the last restore. What was written
    /// since is kept the same way, so this can be undone too.
    pub async fn undo(&self, force: bool) -> anyhow::Result<Report> {
        let mut name = self.replaced(BEFORE).await?.pop();
        if name.is_none() && !database_exists(&self.admin, &self.accounts.server.database).await? {
            // An earlier version could lose its power between the two renames.
            name = self.replaced(FAILED).await?.pop();
        }
        let name = name.context("there is no database from before a restore any more")?;
        let pool = self.accounts.owner.with_database(&name).pool().await?;
        let schema = installation::schema(&pool, &migrations_of(modules())?).await;
        stopping::close(&pool).await;
        match schema? {
            installation::Schema::Current | installation::Schema::Behind(_) => {}
            installation::Schema::Ahead(_) | installation::Schema::Changed(_) => bail!(
                "another version of Aulora used the database {name}, and this one can't read it. \
                 Install that version first"
            ),
        }
        self.accounts.prepare(&name).await?;
        let mut report = Report {
            backup: name.clone(),
            ..Report::default()
        };
        let pool = self.accounts.owner.with_database(&name).pool().await?;
        // It removes events, so only once nothing refuses. What is kept has to stay as it is.
        let ready = match self.fits(&pool, force, &mut report).await {
            Ok(true) => renew_streams(&pool).await.map(|()| true),
            refused => refused,
        };
        stopping::close(&pool).await;
        if ready? {
            let kept = self.swap(&name, Mode::Replace).await?;
            report.exchanged = true;
            report.notes.push(format!(
                "the database from before the restore is back. The other one is kept as {kept}"
            ));
        }
        Ok(report)
    }

    /// Whether everything is here that the database from before a restore needs, to be live
    /// again: its keys, which can have been removed since, and its files.
    async fn fits(&self, pool: &PgPool, force: bool, report: &mut Report) -> anyhow::Result<bool> {
        let used = needed_versions(pool, true).await?;
        check_keys(&used, &keys::inspect(pool, &self.settings).await?, report);
        if !report.may_go_on(force) {
            return Ok(false);
        }
        self.settle(pool, force, &Bucket::default(), report).await
    }

    /// The databases with this between the live one's name and a time, the oldest first.
    async fn kept(&self, what: &str) -> anyhow::Result<Vec<String>> {
        let prefix = beside(&self.accounts.server.database, what);
        let owner = Some(self.accounts.owner.user.as_str());
        Ok(set_aside(&self.admin, &prefix, owner).await?)
    }

    /// Those of them that an exchange has kept. What only has such a name is named, and nothing
    /// goes back to it or removes it.
    async fn replaced(&self, what: &str) -> anyhow::Result<Vec<String>> {
        let mark = kept_mark(&self.accounts.server.database);
        let mut ours = Vec::new();
        for name in self.kept(what).await? {
            if comment_on(&self.admin, &name).await?.as_ref() == Some(&mark) {
                ours.push(name);
                continue;
            }
            eprintln!(
                "the database {name} has a name like one that a restore keeps, and nothing says \
                 that Aulora kept it. So it stays as it is. As long as it has this name, files \
                 that people delete stay in the storage. If a preview of Aulora 2 kept it, say so \
                 as the administrator of Postgres, and try again:\n  \
                 COMMENT ON DATABASE \"{name}\" IS '{}'",
                mark.replace('\'', "''")
            );
        }
        Ok(ours)
    }

    /// Removes the databases that earlier restores and failed updates replaced, and the copies
    /// of restores that were interrupted.
    pub async fn forget(&self) -> anyhow::Result<Vec<String>> {
        let mut old = self.replaced(BEFORE).await?;
        old.extend(self.replaced(FAILED).await?);
        for name in &old {
            self.remove(name).await?;
        }
        old.extend(self.abandoned().await?);
        Ok(old)
    }
}

/// Tells the live server how the trial went. It may not exist any more.
pub(super) async fn note(env: &Env, report: &Report) {
    let noted = async {
        backup::Runner::from_env(env)
            .await?
            .checked(&report.backup, report.passed())
            .await
    };
    if noted.await.is_err() {
        eprintln!("the live server couldn't be told about this check");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operations::archive::{FORMAT, File};

    #[test]
    fn a_lost_version_is_named_by_its_ids() {
        let mut loss = Loss {
            key: "o/1".into(),
            file: "f1".into(),
            revisions: vec![3],
            current: false,
            altered: true,
        };
        assert_eq!(lost(&loss), "a version of the file f1: o/1 is altered");
        (loss.revisions, loss.current, loss.altered) = (vec![3, 4], true, false);
        assert!(lost(&loss).starts_with("2 versions of the file f1, the current one"));
        let report = Report {
            lost: vec![lost(&loss)],
            ..Report::default()
        };
        assert!(!report.passed());
    }

    #[test]
    fn nobody_can_put_up_with_a_database_that_no_server_opens() {
        let mut report = Report::default();
        assert!(report.may_go_on(false));
        report.problems.push("an older key isn't here".into());
        assert!(!report.may_go_on(false) && report.may_go_on(true));
        report.locked = true;
        assert!(!report.may_go_on(true));
    }

    #[test]
    fn every_difference_is_reported() {
        let object = |sha: &str| Object {
            sha256: sha.into(),
            bytes: 3,
            referenced: true,
        };
        let manifest = Manifest {
            format: FORMAT,
            name: "20261228T030000Z".into(),
            created_at: 0,
            server_version: "2.0.0".into(),
            origin: String::new(),
            workspace: None,
            migration: 1,
            shape: None,
            dump: File {
                sha256: String::new(),
                bytes: 0,
            },
            vault: None,
            without_vault: false,
            objects: ["good", "altered", "surplus"]
                .map(|key| (key.to_owned(), object("aa")))
                .into(),
            missing: vec![],
            altered: vec![],
            keys: vec![],
        };
        let reference = |sha: &str| Reference {
            sha256: Some(sha.into()),
            bytes: Some(3),
            given_up: false,
        };
        let given_up = |sha: &str| Reference {
            given_up: true,
            ..reference(sha)
        };
        // Nothing is wrong with these, but the second one counts again if it is right.
        assert!(!given_up("aa").wrong(None) && !given_up("aa").wrong(Some(("bb", 3))));
        // But other bytes are no copy of it, neither for a backup nor for a restore.
        assert!(given_up("aa").is_still_lost("bb", 3) && !given_up("aa").is_still_lost("aa", 3));
        assert!(
            !reference("aa").is_still_lost("bb", 3),
            "that one is altered"
        );
        assert!(!is_right(&object("bb"), Some(&given_up("aa"))));
        assert!(is_right(&object("aa"), Some(&given_up("aa"))) && is_right(&object("bb"), None));
        // Over other bytes goes only what the database knows as right, and never over the right
        // ones. Without a digest both can be right.
        let there = |sha: &str| Digested {
            sha256: sha.into(),
            bytes: 3,
        };
        assert!(is_better(
            &object("aa"),
            &there("bb"),
            Some(&reference("aa"))
        ));
        assert!(!is_better(
            &object("bb"),
            &there("aa"),
            Some(&reference("aa"))
        ));
        assert!(!is_better(&object("aa"), &there("bb"), None));
        let unknown = Reference {
            sha256: None,
            ..reference("aa")
        };
        assert!(!is_better(&object("aa"), &there("bb"), Some(&unknown)));
        assert!(reference("aa").wrong(None) && !reference("aa").wrong(Some(("aa", 3))));
        let wanted = [
            ("good".to_owned(), reference("aa")),
            ("altered".to_owned(), reference("bb")),
            ("lost".to_owned(), reference("cc")),
            ("given up".to_owned(), given_up("dd")),
        ]
        .into();
        let mut report = Report::default();
        compare(&wanted, &manifest, &mut report);
        assert_eq!(report.problems.len(), 2, "{report:?}");
        assert!(report.problems.iter().any(|p| p.contains("lost")));
        assert!(report.problems.iter().any(|p| p.contains("altered")));
        assert!(report.notes[0].starts_with("1 stored files"));
        assert!(!report.passed());
    }
}
