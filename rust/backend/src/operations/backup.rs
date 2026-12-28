//! Backups: Postgres first, then the bucket, then a copy somewhere else.
use super::{
    archive::{self, Archive, FORMAT, Key, Manifest, Object, object_path},
    database::Connection,
    store::{Digested, Store, digest_file},
};
use crate::{Clock, Env, import, new_id};
use anyhow::{Context, bail, ensure};
use sqlx::{Connection as _, PgConnection, PgPool};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Mutex,
    time::Duration,
};

/// Whoever deletes stored objects must hold this lock, shared or alone, so
/// that no object goes away while a backup copies the bucket.
const LOCK: &str = "SELECT pg_try_advisory_lock(hashtextextended('aulora.backup', 0))";
const BEAT: Duration = Duration::from_secs(20);
const SILENT_MS: i64 = 2 * 60 * 1000;
/// The doctor writes and removes objects here.
pub(super) const PROBES: &str = "aulora-doctor/";

/// An object that the database names, as its feature recorded it.
pub(super) struct Reference {
    pub sha256: Option<String>,
    pub bytes: Option<i64>,
}

/// What the database says about stored objects. Each feature that stores some
/// has a view `stored_objects_<feature>` with `key text`, `sha256 bytea` of the
/// stored bytes and `bytes bigint`, so this list can't forget one.
pub(super) async fn references(
    db: &mut PgConnection,
) -> anyhow::Result<BTreeMap<String, Reference>> {
    let views: Vec<String> = sqlx::query_scalar(
        "SELECT quote_ident(c.relname) FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
         WHERE n.nspname = current_schema() AND c.relkind = 'v'
            AND c.relname LIKE 'stored\\_objects\\_%' ORDER BY 1",
    )
    .fetch_all(&mut *db)
    .await?;
    let mut found = BTreeMap::new();
    for view in views {
        let sql = format!("SELECT key, encode(sha256, 'hex'), bytes FROM {view}");
        let rows: Vec<(String, Option<String>, Option<i64>)> =
            sqlx::query_as(&sql).fetch_all(&mut *db).await?;
        found.extend(
            rows.into_iter()
                .map(|(key, sha256, bytes)| (key, Reference { sha256, bytes })),
        );
    }
    Ok(found)
}

impl Reference {
    pub fn matches(&self, sha256: &str, bytes: u64) -> bool {
        self.sha256.as_deref().is_none_or(|want| want == sha256)
            && self
                .bytes
                .is_none_or(|want| u64::try_from(want) == Ok(bytes))
    }
}

pub(super) struct Settings {
    enabled: bool,
    hour: i64,
    keep: usize,
    separate_disk: bool,
}

impl Settings {
    pub fn from_env(env: &Env) -> anyhow::Result<Self> {
        let number = |name: &str, default: i64, range: std::ops::RangeInclusive<i64>| {
            let value = match env.get(name) {
                None => default,
                Some(text) => text.parse().unwrap_or(-1),
            };
            ensure!(
                range.contains(&value),
                "{name} must be a number from {} to {}",
                range.start(),
                range.end()
            );
            Ok(value)
        };
        Ok(Self {
            enabled: super::nights_allowed(env),
            hour: number("BACKUP_HOUR_UTC", 3, 0..=23)?,
            keep: number("BACKUP_RETENTION", 7, 1..=3650)? as usize,
            separate_disk: env.get("BACKUP_SEPARATE_DISK") == Some("true"),
        })
    }
}

pub(super) struct Runner {
    pool: PgPool,
    connection: Connection,
    pub archive: Archive,
    store: Option<Store>,
    off_site: Option<Store>,
    settings: Settings,
    /// The public address of the server that this belongs to.
    site: String,
    /// The run that this process works on.
    current: Mutex<Option<String>>,
}

struct Done {
    name: String,
    bytes: i64,
    lost: usize,
    one_disk: bool,
    note: Option<String>,
}

fn now() -> i64 {
    Clock::System.now()
}

pub(super) fn archive_of(env: &Env) -> Archive {
    Archive::new(env.get("BACKUP_DIR").unwrap_or("/backup"))
}

impl Runner {
    pub async fn from_env(env: &Env) -> anyhow::Result<Self> {
        let connection = Connection::from_env(env, "AULORA_BACKUP_DATABASE_URL")?;
        Ok(Self {
            pool: connection.pool().await?,
            connection,
            archive: archive_of(env),
            store: Store::of_server(env)?,
            off_site: Store::off_site(env)?,
            settings: Settings::from_env(env)?,
            site: env
                .get("AULORA_SITE_URL")
                .context("set AULORA_SITE_URL")?
                .trim_end_matches('/')
                .to_owned(),
            current: Mutex::default(),
        })
    }

    /// Whether one broken disk would take the data and every backup.
    fn one_disk(&self) -> bool {
        let elsewhere = self.off_site.as_ref().is_some_and(|off_site| {
            self.store
                .as_ref()
                .is_none_or(|store| store.host() != off_site.host())
        });
        !elsewhere && !self.settings.separate_disk
    }

    /// Serves requests and the nightly schedule until the process ends.
    pub async fn watch(&self) -> anyhow::Result<()> {
        if self.one_disk() {
            eprintln!(
                "warning: every backup is on the disk that also holds the data. Set \
                 BACKUP_S3_ENDPOINT_URL to keep a copy somewhere else"
            );
        }
        loop {
            if let Err(e) = self.turn().await {
                eprintln!("backup: {e:#}");
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    }

    async fn turn(&self) -> anyhow::Result<()> {
        self.bury_silent().await?;
        self.schedule().await?;
        let claimed: Option<String> = sqlx::query_scalar(
            "UPDATE backup_runs SET state = 'running', beat_at = $1 WHERE id = (
                SELECT id FROM backup_runs WHERE state = 'requested' FOR UPDATE SKIP LOCKED)
                AND NOT EXISTS (SELECT 1 FROM backup_runs WHERE state = 'running')
             RETURNING id",
        )
        .bind(now())
        .fetch_optional(&self.pool)
        .await?;
        if let Some(id) = claimed {
            self.run(&id).await?;
        }
        Ok(())
    }

    /// Asks for the nightly backup if none has started since it was due. A
    /// machine that was off at night makes up for it. The deployment or an owner can have
    /// turned these off.
    pub async fn schedule(&self) -> anyhow::Result<()> {
        if !self.settings.enabled {
            return Ok(());
        }
        let now = now();
        sqlx::query(
            "INSERT INTO backup_runs (id, trigger, state, requested_at)
             SELECT $1, 'scheduled', 'requested', $2 WHERE NOT EXISTS (
                SELECT 1 FROM backup_runs WHERE trigger = 'scheduled' AND requested_at >= $3)
                AND NOT EXISTS (
                    SELECT 1 FROM installation WHERE nights_off_since IS NOT NULL)
             ON CONFLICT DO NOTHING",
        )
        .bind(new_id(now).as_str())
        .bind(now)
        .bind(archive::due(now, self.settings.hour))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn bury_silent(&self) -> anyhow::Result<()> {
        sqlx::query(
            "UPDATE backup_runs SET state = 'failed', finished_at = $1,
                message = 'The backup runner stopped before it was done.'
             WHERE state = 'running' AND coalesce(beat_at, 0) < $2",
        )
        .bind(now())
        .bind(now() - SILENT_MS)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// One backup now, for the command line. Returns its name.
    pub async fn once(&self, trigger: &str) -> anyhow::Result<String> {
        self.bury_silent().await?;
        let id = new_id(now()).to_string();
        let started = sqlx::query(
            "INSERT INTO backup_runs (id, trigger, state, requested_at, beat_at)
             VALUES ($1, $2, 'running', $3, $3) ON CONFLICT DO NOTHING",
        )
        .bind(&id)
        .bind(trigger)
        .bind(now())
        .execute(&self.pool)
        .await?;
        ensure!(
            started.rows_affected() == 1,
            "a backup is already running. Wait for it to finish"
        );
        self.run(&id).await
    }

    /// The process ends. Whoever makes the next backup needn't wait until this
    /// one counts as silent.
    pub async fn give_up(&self) -> anyhow::Result<()> {
        let current = self.current.lock().ok().and_then(|current| current.clone());
        sqlx::query(
            "UPDATE backup_runs SET state = 'failed', finished_at = $2,
                message = 'The backup runner was stopped.' WHERE id = $1 AND state = 'running'",
        )
        .bind(current)
        .bind(now())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn run(&self, id: &str) -> anyhow::Result<String> {
        if let Ok(mut current) = self.current.lock() {
            *current = Some(id.to_owned());
        }
        let result = tokio::select! {
            result = self.perform() => result,
            () = self.beat(id) => unreachable!("the beat never ends"),
        };
        let (state, done, message) = match &result {
            Ok(done) if done.lost > 0 => {
                let message = format!(
                    "{} stored files were already missing or altered.",
                    done.lost
                );
                ("incomplete", Some(done), Some(message))
            }
            Ok(done) => ("succeeded", Some(done), done.note.clone()),
            Err(e) => ("failed", None, Some(format!("{e:#}"))),
        };
        sqlx::query(
            "UPDATE backup_runs SET state = $2, finished_at = $3, bytes = $4, name = $5,
                one_disk = $6, message = $7 WHERE id = $1",
        )
        .bind(id)
        .bind(state)
        .bind(now())
        .bind(done.map(|done| done.bytes))
        .bind(done.map(|done| done.name.as_str()))
        .bind(done.is_none_or(|done| done.one_disk))
        .bind(message.map(|text| text.chars().take(500).collect::<String>()))
        .execute(&self.pool)
        .await?;
        result.map(|done| done.name)
    }

    async fn beat(&self, id: &str) {
        loop {
            tokio::time::sleep(BEAT).await;
            // A failed beat may be a passing fault. There is time for more.
            let _ = sqlx::query("UPDATE backup_runs SET beat_at = $2 WHERE id = $1")
                .bind(id)
                .bind(now())
                .execute(&self.pool)
                .await;
        }
    }

    async fn perform(&self) -> anyhow::Result<Done> {
        // The lock lasts as long as this connection.
        let mut lock = self.pool.acquire().await?.detach();
        let alone: bool = sqlx::query_scalar(LOCK).fetch_one(&mut lock).await?;
        ensure!(alone, "another backup or a cleanup is running");
        let result = self.write().await;
        // Closing it here lets the next backup start at once.
        let _ = lock.close().await;
        result
    }

    async fn write(&self) -> anyhow::Result<Done> {
        // Two backups within a second must not share a name.
        let mut at = now();
        while self.archive.run(&archive::name(at)).exists() {
            at += 1000;
        }
        let name = archive::name(at);
        let partial = self.archive.run(&format!("{name}.partial"));
        tokio::fs::create_dir_all(&partial)
            .await
            .context("the backup folder can't be written")?;
        let (mut manifest, wanted) = self.dump(&name, at, &partial).await?;
        if let Some(store) = &self.store {
            self.copy(store, &mut manifest, &wanted).await?;
        } else if !wanted.is_empty() {
            bail!("the database names stored files, and S3_ENDPOINT_URL isn't set");
        }
        let file = partial.join("manifest.json");
        tokio::fs::write(&file, serde_json::to_vec_pretty(&manifest)?).await?;
        for path in [&file, &partial] {
            std::fs::File::open(path)?.sync_all()?;
        }
        tokio::fs::rename(&partial, self.archive.run(&name)).await?;
        std::fs::File::open(self.archive.runs())?.sync_all()?;
        let held = self.held().await?;
        if let Some(off_site) = self.off_site.as_ref().filter(|_| !held) {
            self.upload(off_site, &manifest)
                .await
                .with_context(|| format!("backup {name} is here, but its second copy failed"))?;
        }
        let old = self.archive.prune(self.settings.keep)?;
        let sizes: BTreeMap<&str, u64> = manifest
            .objects
            .values()
            .map(|object| (object.sha256.as_str(), object.bytes))
            .collect();
        let bytes = manifest.dump.bytes + sizes.values().sum::<u64>();
        Ok(Done {
            name,
            bytes: bytes.try_into().unwrap_or(i64::MAX),
            lost: manifest.missing.len() + manifest.altered.len(),
            note: match (&self.off_site, held) {
                (Some(_), true) => Some("This is a copy, so its backups stay here.".into()),
                _ => (!old.is_empty()).then(|| format!("Removed {} old backups.", old.len())),
            },
            one_disk: self.one_disk() || (held && !self.settings.separate_disk),
        })
    }

    /// Whether this is a copy of another server, or a rehearsal of the move from 1.x.
    /// It has the same settings, and would push the real server's backups out of the
    /// store off site.
    pub(super) async fn held(&self) -> anyhow::Result<bool> {
        let copy: bool = sqlx::query_scalar(
            "SELECT held_since IS NOT NULL OR (origin IS NOT NULL AND origin <> $1)
             FROM installation",
        )
        .bind(&self.site)
        .fetch_one(&self.pool)
        .await?;
        Ok(copy || import::is_rehearsal(&self.pool).await?)
    }

    /// Dumps Postgres, and reads what it says about files and keys in the same
    /// snapshot.
    async fn dump(
        &self,
        name: &str,
        at: i64,
        folder: &Path,
    ) -> anyhow::Result<(Manifest, BTreeMap<String, Reference>)> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await?;
        let snapshot: String = sqlx::query_scalar("SELECT pg_export_snapshot()")
            .fetch_one(&mut *tx)
            .await?;
        let wanted = references(&mut tx).await?;
        let keys: Vec<(String, String, String, String)> = sqlx::query_as(
            "SELECT version, provider, kek_id, status FROM encryption_keys
             WHERE removed_at IS NULL ORDER BY version",
        )
        .fetch_all(&mut *tx)
        .await?;
        let migration: i64 = sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations")
            .fetch_one(&mut *tx)
            .await?;
        let origin: Option<String> = sqlx::query_scalar("SELECT origin FROM installation")
            .fetch_one(&mut *tx)
            .await?;
        let file = folder.join("postgres.dump");
        let path = file
            .to_str()
            .context("the backup folder has a strange name")?;
        let snapshot = format!("--snapshot={snapshot}");
        let args = ["--format=custom", snapshot.as_str(), "--file", path];
        self.connection.tool("pg_dump", &args).await?;
        tx.rollback().await?;
        std::fs::File::open(&file)?.sync_all()?;
        let manifest = Manifest {
            format: FORMAT,
            name: name.into(),
            created_at: at,
            server_version: crate::VERSION.into(),
            origin: origin.unwrap_or_default(),
            migration,
            dump: digest_file(&file).await?.into(),
            objects: BTreeMap::new(),
            missing: Vec::new(),
            altered: Vec::new(),
            keys: keys
                .into_iter()
                .map(|(version, provider, id, status)| Key {
                    version,
                    provider,
                    id,
                    status,
                })
                .collect(),
        };
        Ok((manifest, wanted))
    }

    /// Copies the whole bucket, also what the database doesn't name, so that a
    /// feature without a view loses nothing.
    async fn copy(
        &self,
        store: &Store,
        manifest: &mut Manifest,
        wanted: &BTreeMap<String, Reference>,
    ) -> anyhow::Result<()> {
        // A key is never written twice, so a file that an earlier run copied
        // needs no second download. If the copy went bad since, it does.
        let earlier = self.archive.names()?.pop();
        let earlier = earlier.and_then(|name| self.archive.manifest(&name).ok());
        let earlier = earlier.map(|manifest| manifest.objects).unwrap_or_default();
        for (key, size) in store.list("").await? {
            if key.starts_with(PROBES) {
                continue;
            }
            let mut copied = None;
            if let Some(object) = earlier.get(&key).filter(|object| object.bytes == size) {
                let path = self.archive.object(&object.sha256);
                if archive::holds(&path, &object.sha256, object.bytes).await? {
                    copied = Some(Digested {
                        sha256: object.sha256.clone(),
                        bytes: object.bytes,
                    });
                }
            }
            if copied.is_none() {
                copied = self.fetch(store, &key).await?;
            }
            // Removed since the listing. If it matters, it's missing below.
            let Some(copied) = copied else { continue };
            let reference = wanted.get(&key);
            if reference.is_some_and(|r| !r.matches(&copied.sha256, copied.bytes)) {
                manifest.altered.push(key.clone());
            }
            manifest.objects.insert(
                key,
                Object {
                    sha256: copied.sha256,
                    bytes: copied.bytes,
                    referenced: reference.is_some(),
                },
            );
        }
        manifest.missing = wanted
            .keys()
            .filter(|key| !manifest.objects.contains_key(*key))
            .cloned()
            .collect();
        Ok(())
    }

    async fn fetch(&self, store: &Store, key: &str) -> anyhow::Result<Option<Digested>> {
        let incoming = self.archive.runs().join("incoming.partial");
        tokio::fs::create_dir_all(&incoming).await?;
        let file = incoming.join("object");
        let Some(digested) = store.fetch(key, &file).await? else {
            return Ok(None);
        };
        self.keep(&file, &digested.sha256).await?;
        Ok(Some(digested))
    }

    async fn keep(&self, file: &Path, sha256: &str) -> anyhow::Result<()> {
        let to = self.archive.object(sha256);
        if let Some(folder) = to.parent() {
            tokio::fs::create_dir_all(folder).await?;
        }
        tokio::fs::rename(file, to).await?;
        Ok(())
    }

    /// Sends a run off site, the manifest last, and prunes there too.
    async fn upload(&self, to: &Store, manifest: &Manifest) -> anyhow::Result<()> {
        to.create().await?;
        let there: BTreeSet<String> = to
            .list("objects/")
            .await?
            .into_iter()
            .map(|(key, _)| key)
            .collect();
        let digests: BTreeSet<&str> = manifest
            .objects
            .values()
            .map(|object| object.sha256.as_str())
            .collect();
        for sha256 in digests {
            let key = object_path(sha256);
            if !there.contains(&key) {
                to.send(&key, &self.archive.object(sha256)).await?;
            }
        }
        let folder = self.archive.run(&manifest.name);
        for file in ["postgres.dump", "manifest.json"] {
            let key = format!("runs/{}/{file}", manifest.name);
            to.send(&key, &folder.join(file)).await?;
        }
        self.prune_off_site(to).await
    }

    async fn prune_off_site(&self, there: &Store) -> anyhow::Result<()> {
        let mut names = off_site_names(there).await?;
        let extra = names.len().saturating_sub(self.settings.keep);
        for name in names.drain(..extra) {
            for file in ["manifest.json", "postgres.dump"] {
                there.delete(&format!("runs/{name}/{file}")).await?;
            }
        }
        let scratch = self.archive.runs().join("off-site.partial");
        tokio::fs::create_dir_all(&scratch).await?;
        let file = scratch.join("manifest.json");
        let mut wanted = BTreeSet::new();
        for name in &names {
            let key = format!("runs/{name}/manifest.json");
            there.fetch(&key, &file).await?.context("a run vanished")?;
            let manifest: Manifest = serde_json::from_slice(&tokio::fs::read(&file).await?)
                .with_context(|| format!("the second copy of {name} is damaged"))?;
            let objects = manifest.objects.into_values();
            wanted.extend(objects.map(|object| object_path(&object.sha256)));
        }
        for (key, _) in there.list("objects/").await? {
            if !wanted.contains(&key) {
                there.delete(&key).await?;
            }
        }
        tokio::fs::remove_dir_all(scratch).await?;
        Ok(())
    }

    /// Notes the result of a trial restore, for the owner.
    pub async fn checked(&self, name: &str, passed: bool) -> anyhow::Result<()> {
        sqlx::query("UPDATE backup_runs SET checked_at = $2, check_passed = $3 WHERE name = $1")
            .bind(name)
            .bind(now())
            .bind(passed)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

/// Whole runs off site, oldest first.
pub(super) async fn off_site_names(there: &Store) -> anyhow::Result<Vec<String>> {
    let mut names: Vec<String> = there
        .list("runs/")
        .await?
        .into_iter()
        .filter_map(|(key, _)| {
            let name = key.strip_prefix("runs/")?.strip_suffix("/manifest.json")?;
            archive::is_name(name).then(|| name.to_owned())
        })
        .collect();
    names.sort();
    Ok(names)
}

/// Brings one run back from off site, for a machine that lost its own.
pub(super) async fn bring_back(env: &Env, name: &str) -> anyhow::Result<()> {
    ensure!(
        archive::is_name(name),
        "a backup is named like 20261228T030000Z"
    );
    let there = Store::off_site(env)?.context("set BACKUP_S3_ENDPOINT_URL first")?;
    let archive = archive_of(env);
    let partial = archive.run(&format!("{name}.partial"));
    tokio::fs::create_dir_all(&partial).await?;
    for file in ["postgres.dump", "manifest.json"] {
        let key = format!("runs/{name}/{file}");
        there
            .fetch(&key, &partial.join(file))
            .await?
            .with_context(|| format!("there is no backup {name} off site"))?;
    }
    let manifest: Manifest =
        serde_json::from_slice(&tokio::fs::read(partial.join("manifest.json")).await?)
            .with_context(|| format!("the second copy of {name} is damaged"))?;
    for object in manifest.objects.values() {
        ensure!(
            archive::is_digest(&object.sha256),
            "the second copy of {name} is damaged"
        );
        let to = archive.object(&object.sha256);
        if archive::holds(&to, &object.sha256, object.bytes).await? {
            continue;
        }
        if let Some(folder) = to.parent() {
            tokio::fs::create_dir_all(folder).await?;
        }
        // The restore checks every digest, so a wrong one is reported there.
        there
            .fetch(&object_path(&object.sha256), &to)
            .await?
            .context("a stored file is missing off site")?;
    }
    tokio::fs::rename(&partial, archive.run(name)).await?;
    Ok(())
}
