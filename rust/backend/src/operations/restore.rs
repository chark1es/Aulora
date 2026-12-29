//! Restores a backup next to the live database, checks all of it, and then
//! either throws the copy away or puts it in place of the live one.
use super::{
    archive::{self, Archive, Manifest},
    backup::{self, Reference, archive_of, references},
    database::{Accounts, database_exists, quoted, quoted_in},
    replaced::{BEFORE, FAILED, set_aside},
    store::Store,
};
use crate::{
    Clock, Env, Settings, administration, attachments,
    files::{self, Checked},
    installation, keys, migrations_of, modules, stopping,
};
use anyhow::{Context, anyhow, bail, ensure};
use aulora_crypto::{FileHead, KeyState, Keyring};
use aulora_files::Loss;
use serde::Serialize;
use sqlx::{AssertSqlSafe, PgPool};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    time::Duration,
};

/// The name of a copy begins with it, and the name of the backup follows.
const COPY: &str = "aulora_restore_";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    /// Restore, check and remove the copy.
    Trial,
    /// Put the copy in place. It sends nothing until `aulora go-live`.
    Replace,
    /// The same installation goes back to a moment ago, as after a failed
    /// update. Nothing ran since, so sessions and jobs go on.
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
}

impl Report {
    pub fn passed(&self) -> bool {
        self.problems.is_empty() && self.lost.is_empty()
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
            format!(
                "SELECT DISTINCT split_part({column}, '.', 2) FROM {table}
                 WHERE {column} LIKE 'aulora-sse-v1.%'"
            )
        };
        let found: Vec<String> = sqlx::query_scalar(AssertSqlSafe(sql))
            .fetch_all(pool)
            .await?;
        versions.extend(found);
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
    for version in used {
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
/// their tokens, because each would have to be set up again.
pub(super) async fn returned(pool: &PgPool) -> anyhow::Result<Vec<String>> {
    let mut said = vec![
        "whoever was removed, banned or lost a role since the backup has their place back. Look \
         through the members and roles"
            .to_owned(),
    ];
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
pub(super) async fn renew_streams(pool: &PgPool) -> anyhow::Result<()> {
    let now = Clock::System.now();
    let mut tx = pool.begin().await?;
    for sql in [
        "UPDATE installation SET streams_from = greatest(streams_from + 1, $1)",
        "UPDATE stream_heads SET head = greatest(head + 1, $1)",
        // What is older than the new heads would count as a gap anyway.
        "DELETE FROM stream_events WHERE $1::bigint > 0",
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
    }
    quoted_in(&mut tx, rename, &[copy, live]).await?;
    tx.commit().await?;
    Ok(())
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
        let accounts = Accounts::from_env(env)?;
        let admin = accounts.admin()?.pool().await?;
        Ok(Self {
            settings: Settings::from_env()?,
            archive: archive_of(env),
            accounts,
            admin,
            env,
        })
    }

    pub async fn run(&self, name: &str, mode: Mode, force: bool) -> anyhow::Result<Report> {
        let manifest = self.archive.manifest(name)?;
        let copy = format!("{COPY}{}", name.to_lowercase());
        self.remove(&copy).await?;
        let result = self.restore(&manifest, &copy, mode, force).await;
        // What went in place has another name now, so this finds only leftovers.
        let removed = self.remove(&copy).await;
        let report = result?;
        removed?;
        Ok(report)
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
        self.accounts.create(&self.admin, copy).await?;
        self.load(copy, &dump).await?;
        self.migrate(copy, manifest, &mut report).await?;
        // The way back from a failed update leaves the storage alone. Whatever is lost there or
        // sealed with a lost key was so before the update too, and is no reason to stay with a
        // version that doesn't work.
        if mode != Mode::Rewind {
            self.inspect(copy, manifest, &mut report).await?;
        }
        if mode == Mode::Trial {
            return Ok(report);
        }
        if !report.passed() && !force {
            return Ok(report);
        }
        let gone = match mode {
            Mode::Rewind => BTreeSet::new(),
            _ => self.objects(manifest, &mut report).await?,
        };
        let pool = self.accounts.owner.with_database(copy).pool().await?;
        // The dump was made while this run was still going.
        sqlx::query(
            "UPDATE backup_runs SET state = CASE WHEN $3 > 0 THEN 'incomplete' ELSE 'succeeded' END,
                finished_at = $1, name = $2, lost_files = $3 WHERE state = 'running'",
        )
        .bind(Clock::System.now())
        .bind(&manifest.name)
        .bind(manifest.lost().len() as i64)
        .execute(&pool)
        .await?;
        // Nobody wrote since the backup before a failed update, so that needs none
        // of this.
        if mode == Mode::Replace && !self.settle(&pool, force, &gone, &mut report).await? {
            stopping::close(&pool).await;
            return Ok(report);
        }
        // Whoever restores has decided already.
        installation::set_trial(&pool, None).await?;
        if mode == Mode::Replace {
            quiet(&pool, &manifest.name).await?;
            renew_streams(&pool).await?;
            report.notes.extend(returned(&pool).await?);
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

    /// Looks at all of it.
    async fn inspect(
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
        let mut used = sealed_versions(&pool).await?;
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

    /// Puts back what the bucket lost. It overwrites only altered objects. Returns the keys
    /// that neither the bucket nor the backup has whole.
    async fn objects(
        &self,
        manifest: &Manifest,
        report: &mut Report,
    ) -> anyhow::Result<BTreeSet<String>> {
        let mut gone = BTreeSet::new();
        if manifest.objects.is_empty() {
            return Ok(gone);
        }
        let altered: BTreeSet<&String> = manifest.altered.iter().collect();
        let store = Store::of_server(self.env)?.context("set S3_ENDPOINT_URL first")?;
        store.create().await?;
        let mut returned = 0;
        for (key, object) in &manifest.objects {
            let there = store.digest(key).await?;
            if there
                .as_ref()
                .is_some_and(|there| there.sha256 == object.sha256)
            {
                continue;
            }
            if altered.contains(key) && there.is_some() {
                // The backup's copy isn't the right one, so this can only be better.
                continue;
            }
            let file = self.archive.object(&object.sha256);
            if !archive::holds(&file, &object.sha256, object.bytes).await? {
                // Reported as damage, and the operator chose to go on.
                gone.insert(key.clone());
                continue;
            }
            store.send(key, &file).await?;
            let sent = store.digest(key).await?;
            ensure!(
                sent.is_some_and(|sent| sent.sha256 == object.sha256),
                "the stored file {key} didn't arrive whole"
            );
            returned += 1;
        }
        report
            .notes
            .push(format!("{returned} stored files were put back"));
        Ok(gone)
    }

    /// Makes a database fit the bucket, which is newer or older than it, before a
    /// server uses the two together. Returns whether it may take its place.
    async fn settle(
        &self,
        pool: &PgPool,
        force: bool,
        gone: &BTreeSet<String>,
        report: &mut Report,
    ) -> anyhow::Result<bool> {
        files::mark_restored(pool).await?;
        let mut bucket: Vec<(String, i64)> = Vec::new();
        if let Some(store) = Store::of_server(self.env)? {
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
            let bytes = there.get(key.as_str()).copied();
            // The files with a history are read whole, below.
            let whole = bytes.is_some_and(|b| reference.bytes.is_none_or(|want| want == b));
            if (!whole || gone.contains(key)) && !key.starts_with("o/") {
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
        let kept = format!("{live}{prefix}{stamp}");
        exchange(&self.admin, live, copy, &kept).await?;
        Ok(kept)
    }

    /// Goes back to the database from before the last restore. What was written
    /// since is kept the same way, so this can be undone too.
    pub async fn undo(&self, force: bool) -> anyhow::Result<Report> {
        let mut name = self.kept(BEFORE).await?.pop();
        if name.is_none() && !database_exists(&self.admin, &self.accounts.server.database).await? {
            // An earlier version could lose its power between the two renames.
            name = self.kept(FAILED).await?.pop();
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
        let whole = self
            .settle(&pool, force, &BTreeSet::new(), &mut report)
            .await;
        let renewed = renew_streams(&pool).await;
        stopping::close(&pool).await;
        if whole? {
            renewed?;
            let kept = self.swap(&name, Mode::Replace).await?;
            report.exchanged = true;
            report.notes.push(format!(
                "the database from before the restore is back. The other one is kept as {kept}"
            ));
        }
        Ok(report)
    }

    /// The databases that were replaced, the oldest first.
    async fn kept(&self, what: &str) -> anyhow::Result<Vec<String>> {
        let prefix = format!("{}{what}", self.accounts.server.database);
        self.own(&prefix).await
    }

    async fn own(&self, prefix: &str) -> anyhow::Result<Vec<String>> {
        let owner = Some(self.accounts.owner.user.as_str());
        Ok(set_aside(&self.admin, prefix, owner).await?)
    }

    /// Removes the databases that earlier restores and failed updates replaced, and the copies
    /// of restores that were interrupted.
    pub async fn forget(&self) -> anyhow::Result<Vec<String>> {
        let mut old = self.kept(BEFORE).await?;
        old.extend(self.kept(FAILED).await?);
        old.extend(self.own(COPY).await?);
        for name in &old {
            self.remove(name).await?;
        }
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
    use crate::operations::archive::{FORMAT, File, Object};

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
            dump: File {
                sha256: String::new(),
                bytes: 0,
            },
            vault: None,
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
