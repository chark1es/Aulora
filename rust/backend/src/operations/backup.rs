//! Backups: Postgres first, then the bucket, then a copy somewhere else.
use super::{
    archive::{self, Archive, FORMAT, Key, Manifest, Object},
    database::Connection,
    off_site::{Found, OffSite},
    store::{Digested, Store, digest_file},
    vault,
};
use crate::{Clock, Env, import, installation, new_id};
use anyhow::{Context, bail, ensure};
use sqlx::{AssertSqlSafe, Connection as _, PgConnection, PgPool};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    path::Path,
    sync::Mutex,
    time::Duration,
};

/// Whoever deletes stored objects must hold this lock, shared or alone, so
/// that no object goes away while a backup copies the bucket.
const LOCK: &str = "SELECT pg_try_advisory_lock(hashtextextended('aulora.backup', 0))";
/// How long the backup service waits for the lock, because fetching a backup can take long, and
/// how long somebody at the command line waits.
const PATIENCE: Duration = Duration::from_secs(60 * 60);
const SHORT: Duration = Duration::from_secs(60);
/// How long the command line waits for another backup to end.
const OTHERS: Duration = Duration::from_secs(10 * 60);
const BEAT: Duration = Duration::from_secs(20);
const SILENT_MS: i64 = 2 * 60 * 1000;
/// The doctor writes and removes objects here.
pub(super) const PROBES: &str = "aulora-doctor/";

/// An object that the database names, as its feature recorded it.
pub(super) struct Reference {
    pub sha256: Option<String>,
    pub bytes: Option<i64>,
    /// Somebody went on without it. Nobody misses it, unless it comes back.
    pub given_up: bool,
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
        // Postgres quoted the name.
        let sql = format!("SELECT key, encode(sha256, 'hex'), bytes FROM {view}");
        let rows: Vec<(String, Option<String>, Option<i64>)> = sqlx::query_as(AssertSqlSafe(sql))
            .fetch_all(&mut *db)
            .await?;
        found.extend(rows.into_iter().map(|(key, sha256, bytes)| {
            let given_up = false;
            let reference = Reference {
                sha256,
                bytes,
                given_up,
            };
            (key, reference)
        }));
    }
    let given_up: Vec<String> = sqlx::query_scalar("SELECT key FROM objects_given_up")
        .fetch_all(&mut *db)
        .await?;
    for key in given_up {
        if let Some(reference) = found.get_mut(&key) {
            reference.given_up = true;
        }
    }
    Ok(found)
}

/// Some of what was given up is there again, whole, like after a disk that wasn't mounted. From
/// now on it counts like any other, so that somebody hears if it goes once more.
pub(super) async fn take_back(pool: &PgPool, keys: &[String]) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM objects_given_up WHERE key = ANY($1)")
        .bind(keys)
        .execute(pool)
        .await?;
    Ok(())
}

/// Notes that these are gone for good, and that somebody knows.
pub(super) async fn give_up(pool: &PgPool, keys: &[String], now: i64) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO objects_given_up SELECT key, $2 FROM unnest($1::text[]) AS key
         ON CONFLICT DO NOTHING",
    )
    .bind(keys)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

impl Reference {
    /// Whether somebody has to hear that this is what is there, or nothing.
    pub fn wrong(&self, there: Option<(&str, u64)>) -> bool {
        !self.given_up && !there.is_some_and(|(sha256, bytes)| self.matches(sha256, bytes))
    }

    /// Somebody went on without it, and what is there is something else.
    pub fn is_still_lost(&self, sha256: &str, bytes: u64) -> bool {
        self.given_up && !self.matches(sha256, bytes)
    }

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
    /// Where the storage of the bundled Vault is copied to.
    vault: Option<vault::Copies>,
    settings: Settings,
    /// The public address of the server that this belongs to.
    site: String,
    /// The run that this process works on.
    current: Mutex<Option<String>>,
    /// The backup of the last update that proved itself, as far as this process knows.
    accepted: Mutex<Option<String>>,
}

/// What the lists of one stored file take in memory while a backup is made, and what
/// everything else does. Measured by a test below.
const PER_FILE: u64 = 1000;
const OTHERWISE: u64 = 50 * 1024 * 1024;

/// Fails if the lists of so many files don't fit into the memory of this service. The kernel
/// would end it in the middle, and nobody would know why.
fn enough_memory(files: usize, limit: Option<u64>) -> anyhow::Result<()> {
    let need = (OTHERWISE + files as u64 * PER_FILE).div_ceil(1024 * 1024);
    let have = limit.map(|limit| limit / (1024 * 1024));
    ensure!(
        have.is_none_or(|have| need <= have),
        "a backup of {files} stored files needs about {need} MB of memory, and this service may \
         take {}. Set BACKUP_MEMORY_LIMIT={}m",
        have.unwrap_or(0),
        need.next_multiple_of(256)
    );
    Ok(())
}

fn memory_limit() -> Option<u64> {
    aulora_operator::limits::Usage::here().and_then(|usage| usage.limit())
}

/// What an earlier run has of this file, if that is what the storage has now. A key is never
/// written twice, so the length is enough, unless the copy isn't the file that the database
/// knows. Then somebody may have repaired it since, and only its bytes tell.
fn copied_before<'a>(
    earlier: Option<&'a Manifest>,
    wanted: &BTreeMap<String, Reference>,
    key: &str,
    size: u64,
) -> Option<&'a Object> {
    let object = earlier?.objects.get(key)?;
    let is_right = |reference: &Reference| reference.matches(&object.sha256, object.bytes);
    (object.bytes == size && wanted.get(key).is_none_or(is_right)).then_some(object)
}

struct Done {
    name: String,
    /// The newest migration in the dump, and a digest of all.
    schema: i64,
    shape: Option<String>,
    bytes: i64,
    /// Files that the backup doesn't have either.
    lost: usize,
    /// Files that were still there at the backup before this one.
    new: usize,
    /// Files that the storage lost, and of which an earlier backup had a copy.
    saved: usize,
    one_disk: bool,
    /// Why nobody could read it on another machine, if Vault's storage isn't in it.
    without_vault: Option<String>,
    note: Option<String>,
    kept: u64,
    free: Option<u64>,
    growing: u64,
}

impl Done {
    /// The state of the run, and what owners read about it. Files and Vault are two different
    /// things to do something about, so neither hides the other.
    fn told(&self) -> (&'static str, Option<String>) {
        let (state, files) = if self.lost > 0 {
            let files = format!(
                "{} stored files were already missing or altered.",
                self.lost
            );
            ("incomplete", Some(files))
        } else if self.saved > 0 {
            let files = format!(
                "{} stored files are gone from the storage. This backup has them from an earlier \
                 one, and a restore of it puts them back.",
                self.saved
            );
            ("succeeded", Some(files))
        } else {
            ("succeeded", None)
        };
        let problems = [files, self.without_vault.clone()];
        let problems: Vec<String> = problems.into_iter().flatten().collect();
        if problems.is_empty() {
            (state, self.note.clone())
        } else {
            (state, Some(problems.join(" ")))
        }
    }
}

/// What the backups take, in words for owners and operators, and whether that is too much for
/// their disk.
pub(crate) fn space(kept: i64, free: Option<i64>, growing: i64) -> (bool, String) {
    let size = |bytes: i64| {
        let mb = bytes as f64 / (1024.0 * 1024.0);
        if mb < 1000.0 {
            format!("{} MB", mb.ceil())
        } else {
            format!("{:.1} GB", mb / 1024.0)
        }
    };
    let mut text = format!("All backups here take {}", size(kept));
    if growing > 0 {
        text.push_str(&format!(
            ", and about {} more until the oldest ones go",
            size(growing)
        ));
    }
    let Some(free) = free else {
        return (false, text + ".");
    };
    text.push_str(&format!(". {} are free on their disk.", size(free)));
    let tight = free < growing.saturating_add(archive::SPARE as i64);
    if tight {
        text.push_str(
            " That isn't enough. Lower BACKUP_RETENTION, or put BACKUP_PATH on a larger disk.",
        );
    }
    (tight, text)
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
            vault: vault::Copies::from_env(env),
            settings: Settings::from_env(env)?,
            site: site(env)?,
            current: Mutex::default(),
            accepted: Mutex::default(),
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
        let claimed: Option<(String, String)> = sqlx::query_as(
            "UPDATE backup_runs SET state = 'running', beat_at = $1 WHERE id = (
                SELECT id FROM backup_runs WHERE state = 'requested' FOR UPDATE SKIP LOCKED)
                AND NOT EXISTS (SELECT 1 FROM backup_runs WHERE state = 'running')
             RETURNING id, trigger",
        )
        .bind(now())
        .fetch_optional(&self.pool)
        .await?;
        if let Some((id, trigger)) = claimed {
            let update = trigger == "update";
            let done = self.run(&id, update, PATIENCE).await?;
            if update {
                self.keep_ways_back(Some(&done.name)).await?;
            }
        }
        self.follow_updates().await
    }

    /// Coolify has no `auloractl` to say which backups have to stay, so this does. It is the one
    /// from before the last update that proved itself, and those of every attempt since, because
    /// a deployment can still land long after somebody has tried again. Of several attempts for
    /// one version and with one shape of the database, the newest is enough. All of them go once
    /// a newer version runs.
    pub async fn keep_ways_back(&self, made: Option<&str>) -> anyhow::Result<()> {
        let mut names: Vec<String> = sqlx::query_scalar(
            "WITH accepted AS (
                SELECT name, requested_at FROM backup_runs
                WHERE accepted_at IS NOT NULL AND name IS NOT NULL
                ORDER BY accepted_at DESC, requested_at DESC LIMIT 1)
             SELECT name FROM accepted
             UNION
             SELECT name FROM (
                SELECT DISTINCT ON (update_to, dump_shape) name FROM backup_runs
                WHERE trigger = 'update' AND name IS NOT NULL
                    AND requested_at > coalesce((SELECT requested_at FROM accepted), -1)
                ORDER BY update_to, dump_shape, requested_at DESC) AS attempts",
        )
        .fetch_all(&self.pool)
        .await?;
        names.extend(made.map(str::to_owned));
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        self.archive.pin(&names)
    }

    /// Hears from the server that an update has proved itself. Only one through Coolify does so.
    pub async fn follow_updates(&self) -> anyhow::Result<()> {
        let accepted: Option<String> = sqlx::query_scalar(
            "SELECT name FROM backup_runs WHERE accepted_at IS NOT NULL AND name IS NOT NULL
             ORDER BY accepted_at DESC, requested_at DESC LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await?;
        let known = self.accepted.lock().ok().and_then(|known| known.clone());
        if accepted.is_none() || accepted == known {
            return Ok(());
        }
        self.keep_ways_back(None).await?;
        if let Ok(mut known) = self.accepted.lock() {
            *known = accepted;
        }
        Ok(())
    }

    /// Asks for the nightly backup if none has started since it was due. A
    /// machine that was off at night makes up for it. The deployment or an owner can have
    /// turned these off, and a server without an owner has nothing to keep.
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
                AND EXISTS (SELECT 1 FROM workspace WHERE claimed_at IS NOT NULL)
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
                message = 'The backup runner stopped before it was done. If that happens again, '
                    || 'it may need more memory: BACKUP_MEMORY_LIMIT.'
             WHERE state = 'running' AND coalesce(beat_at, 0) < $2",
        )
        .bind(now())
        .bind(now() - SILENT_MS)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// One backup now, for the command line. Returns its name. Before an update it fails if the
    /// storage lost files since the backup before, because that is the moment to look for
    /// them. The next one knows about them and goes on.
    pub async fn once(&self, trigger: &str) -> anyhow::Result<String> {
        let id = self.begin(trigger, OTHERS).await?;
        let update = trigger == "update";
        let done = self.run(&id, update, SHORT).await?;
        ensure!(
            !update || done.new == 0,
            "{} stored files are missing or altered that were still whole at the backup before, \
             and no earlier backup has them. `auloractl restore {}` names them. If they can't be \
             had back, start the update again, and it goes on without them",
            done.new,
            done.name
        );
        Ok(done.name)
    }

    /// Notes that a backup begins now, once no other one runs. The nightly one can have begun a
    /// moment ago, also on a server that was only just set up.
    pub async fn begin(&self, trigger: &str, patience: Duration) -> anyhow::Result<String> {
        let until = tokio::time::Instant::now() + patience;
        let mut told = false;
        loop {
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
            if started.rows_affected() == 1 {
                return Ok(id);
            }
            ensure!(
                tokio::time::Instant::now() < until,
                "another backup is still running. Try it again when that one is done"
            );
            if !told {
                eprintln!("another backup is running. Waiting for it");
                told = true;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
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

    async fn run(&self, id: &str, pin: bool, patience: Duration) -> anyhow::Result<Done> {
        if let Ok(mut current) = self.current.lock() {
            *current = Some(id.to_owned());
        }
        let result = tokio::select! {
            result = self.perform(pin, patience) => result,
            () = self.beat(id) => unreachable!("the beat never ends"),
        };
        let (state, done, message) = match &result {
            Ok(done) => {
                let (state, message) = done.told();
                (state, Some(done), message)
            }
            Err(e) => ("failed", None, Some(format!("{e:#}"))),
        };
        sqlx::query(
            "UPDATE backup_runs SET state = $2, finished_at = $3, bytes = $4, name = $5,
                one_disk = $6, message = $7, lost_files = $8, kept_bytes = $9, free_bytes = $10,
                growing_bytes = $11, without_vault = $12, newly_lost = $13, dump_schema = $14,
                dump_shape = $15 WHERE id = $1",
        )
        .bind(id)
        .bind(state)
        .bind(now())
        .bind(done.map(|done| done.bytes))
        .bind(done.map(|done| done.name.as_str()))
        .bind(done.is_none_or(|done| done.one_disk))
        .bind(message.map(|text| text.chars().take(500).collect::<String>()))
        .bind(done.map_or(0, |done| (done.lost + done.saved) as i64))
        .bind(done.map(|done| done.kept as i64))
        .bind(done.and_then(|done| done.free).map(|free| free as i64))
        .bind(done.map(|done| done.growing as i64))
        .bind(done.is_some_and(|done| done.without_vault.is_some()))
        .bind(done.map(|done| done.new as i64))
        .bind(done.map(|done| done.schema))
        .bind(done.and_then(|done| done.shape.as_deref()))
        .execute(&self.pool)
        .await?;
        result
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

    async fn perform(&self, pin: bool, patience: Duration) -> anyhow::Result<Done> {
        let lock = alone(&self.pool, patience).await?;
        let mut result = self.write(pin).await;
        if result.is_err() {
            if self.archive.room(0).is_err() {
                result = result.context("the disk with the backups is full");
            }
            // Half a backup is worth nothing, and may be what fills the disk.
            let _ = self.archive.sweep();
        }
        // Closing it here lets the next backup start at once.
        let _ = lock.close().await;
        result
    }

    async fn write(&self, pin: bool) -> anyhow::Result<Done> {
        self.archive.sweep()?;
        let earlier = self.archive.names()?.pop();
        let earlier = earlier.and_then(|name| self.archive.manifest(&name).ok());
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
        // The next dump is hardly smaller than the last one.
        let dump = earlier.as_ref().map_or(0, |earlier| earlier.dump.bytes);
        self.archive.room(dump)?;
        let known: BTreeSet<String> = earlier
            .iter()
            .flat_map(Manifest::lost)
            .map(str::to_owned)
            .collect();
        let (mut manifest, wanted) = self.dump(&name, at, &partial).await?;
        let dumped = now();
        let mut saved = 0;
        if let Some(store) = &self.store {
            let back = self
                .copy(store, earlier.as_ref(), &mut manifest, &wanted)
                .await?;
            if !back.is_empty() {
                take_back(&self.pool, &back).await?;
                eprintln!("{} files that were given up are there again", back.len());
            }
            // Each of these lists every file, and there are more to come.
            drop(earlier);
            saved = self.save(&mut manifest, &wanted).await?;
        } else if !wanted.is_empty() {
            bail!("the database names stored files, and S3_ENDPOINT_URL isn't set");
        }
        drop(wanted);
        // After the files, so that hardly anybody waits for a new copy of it.
        let vault = self.vault.as_ref();
        let without_vault = with_vault(vault, dumped, &partial, &mut manifest).await;
        let file = partial.join("manifest.json");
        // Not as one text in memory, because it names every stored file.
        let mut out = std::io::BufWriter::new(std::fs::File::create(&file)?);
        serde_json::to_writer_pretty(&mut out, &manifest)?;
        out.flush()?;
        for path in [&file, &partial] {
            std::fs::File::open(path)?.sync_all()?;
        }
        if pin {
            tokio::fs::write(partial.join(archive::PIN), "").await?;
        }
        tokio::fs::rename(&partial, self.archive.run(&name)).await?;
        std::fs::File::open(self.archive.runs())?.sync_all()?;
        // Before the second copy, because a store that can't be reached must not fill the disk.
        let old = self
            .archive
            .prune(self.settings.keep, manifest.workspace.as_deref());
        let stays = self.stays().await?;
        if let Some(off_site) = self.off_site.as_ref().filter(|_| stays.is_none()) {
            OffSite::new(off_site, &self.site, manifest.workspace.as_deref())
                .upload_apart(
                    self.store.as_ref(),
                    &self.archive,
                    &manifest,
                    self.settings.keep,
                )
                .await
                .with_context(|| format!("backup {name} is here, but its second copy failed"))?;
        }
        let old = old?;
        let lost = manifest.lost();
        let (kept, free) = self.archive.space()?;
        let runs = self.archive.names()?.len();
        let missing = (2 * self.settings.keep - 1).saturating_sub(runs);
        Ok(Done {
            name,
            schema: manifest.migration,
            shape: manifest.shape.clone(),
            bytes: manifest.bytes().try_into().unwrap_or(i64::MAX),
            kept,
            free,
            growing: missing as u64 * manifest.dump.bytes,
            new: lost.iter().filter(|key| !known.contains(**key)).count(),
            lost: lost.len(),
            saved,
            one_disk: self.one_disk() || (stays.is_some() && !self.settings.separate_disk),
            without_vault,
            note: match (&self.off_site, stays) {
                (Some(_), Some(why)) => Some(format!("{why}, so its backups stay here.")),
                _ => (!old.is_empty()).then(|| format!("Removed {} old backups.", old.len())),
            },
        })
    }

    /// Why no backup leaves this machine. A copy of another server, a rehearsal of the move
    /// from 1.x, and a server that was only just installed have the same settings as the real
    /// one, whose backups are in the store off site.
    pub(super) async fn stays(&self) -> anyhow::Result<Option<&'static str>> {
        let (copy, empty): (bool, bool) = sqlx::query_as(
            "SELECT held_since IS NOT NULL OR (origin IS NOT NULL AND origin <> $1),
                NOT EXISTS (SELECT 1 FROM workspace WHERE claimed_at IS NOT NULL)
             FROM installation",
        )
        .bind(&self.site)
        .fetch_one(&self.pool)
        .await?;
        Ok(if copy || import::is_rehearsal(&self.pool).await? {
            Some("This is a copy")
        } else if empty {
            Some("This server has no owner yet")
        } else {
            None
        })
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
        enough_memory(wanted.len(), memory_limit())?;
        let keys: Vec<(String, String, String, String)> = sqlx::query_as(
            "SELECT version, provider, kek_id, status FROM encryption_keys
             WHERE removed_at IS NULL ORDER BY version",
        )
        .fetch_all(&mut *tx)
        .await?;
        let migration: i64 = sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations")
            .fetch_one(&mut *tx)
            .await?;
        let shape = installation::fingerprint(&mut tx).await?;
        let origin: Option<String> = sqlx::query_scalar("SELECT origin FROM installation")
            .fetch_one(&mut *tx)
            .await?;
        let workspace: Option<String> = sqlx::query_scalar("SELECT id FROM workspace")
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
            workspace,
            migration,
            shape: Some(shape),
            dump: digest_file(&file).await?.into(),
            vault: None,
            without_vault: false,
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
    /// feature without a view loses nothing. Returns what was given up and is whole again.
    async fn copy(
        &self,
        store: &Store,
        earlier: Option<&Manifest>,
        manifest: &mut Manifest,
        wanted: &BTreeMap<String, Reference>,
    ) -> anyhow::Result<Vec<String>> {
        // If the copy went bad since, it needs a second download all the same.
        let copy_of = |key: &str, size: u64| copied_before(earlier, wanted, key, size);
        let mut there = store.list("").await?;
        there.retain(|(key, _)| !key.starts_with(PROBES));
        enough_memory(there.len(), memory_limit())?;
        let mut back = Vec::new();
        let more = there
            .iter()
            .filter(|(key, size)| copy_of(key, *size).is_none());
        self.archive.room(more.map(|(_, size)| size).sum())?;
        for (key, size) in there {
            let mut copied = None;
            if let Some(object) = copy_of(&key, size) {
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
            let is = (copied.sha256.as_str(), copied.bytes);
            // These bytes are no copy of it. In the backup, a restore could put them over the right
            // ones, once somebody has those again.
            if reference.is_some_and(|r| r.is_still_lost(is.0, is.1)) {
                continue;
            }
            if reference.is_some_and(|r| r.wrong(Some(is))) {
                manifest.altered.push(key.clone());
            }
            if reference.is_some_and(|r| r.given_up && r.matches(is.0, is.1)) {
                back.push(key.clone());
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
            .iter()
            .filter(|(key, reference)| {
                !manifest.objects.contains_key(*key) && reference.wrong(None)
            })
            .map(|(key, _)| key.clone())
            .collect();
        Ok(back)
    }

    /// Looks in earlier backups for what the storage lost, and takes it over from there. Without
    /// this, retention would delete the last copy of it. Returns how many files that were.
    async fn save(
        &self,
        manifest: &mut Manifest,
        wanted: &BTreeMap<String, Reference>,
    ) -> anyhow::Result<usize> {
        let mut lost: BTreeSet<String> = manifest.lost().into_iter().map(Into::into).collect();
        let before = lost.len();
        for name in self.archive.names()?.iter().rev() {
            if lost.is_empty() {
                break;
            }
            let Ok(earlier) = self.archive.manifest(name) else {
                continue;
            };
            for key in lost.clone() {
                let (Some(object), Some(reference)) = (earlier.objects.get(&key), wanted.get(&key))
                else {
                    continue;
                };
                let path = self.archive.object(&object.sha256);
                if reference.matches(&object.sha256, object.bytes)
                    && archive::holds(&path, &object.sha256, object.bytes).await?
                {
                    lost.remove(&key);
                    let object = Object {
                        referenced: true,
                        ..object.clone()
                    };
                    manifest.objects.insert(key, object);
                }
            }
        }
        manifest.missing.retain(|key| lost.contains(key));
        manifest.altered.retain(|key| lost.contains(key));
        Ok(before - lost.len())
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

/// Puts the storage of the bundled Vault into the folder of a backup. If a key needs it and it can't
/// be had, the manifest says so, and this returns why, for owners.
pub(super) async fn with_vault(
    vault: Option<&vault::Copies>,
    since: i64,
    folder: &Path,
    manifest: &mut Manifest,
) -> Option<String> {
    // Somebody has given it up, and nothing of it is missed.
    let vault = vault.filter(|vault| vault.is_on || manifest.needs_vault())?;
    match vault.take(since, &folder.join(vault::FILE)).await {
        Ok(taken) => manifest.vault = Some(taken.into()),
        // It is there, and this server's keys are somewhere else.
        Err(e) if !manifest.needs_vault() => {
            eprintln!("Vault's storage isn't in this backup, and nothing needs it: {e:#}");
        }
        Err(e) => {
            let why = format!(
                "Vault's storage isn't in this backup, so nobody can read it once this machine is \
                 lost: {e:#}."
            );
            eprintln!("warning: {why}");
            manifest.without_vault = true;
            return Some(why);
        }
    }
    None
}

/// Keeps everybody else from the backups, for as long as the connection lasts.
async fn alone(pool: &PgPool, patience: Duration) -> anyhow::Result<PgConnection> {
    let mut lock = pool.acquire().await?.detach();
    let until = tokio::time::Instant::now() + patience;
    while !sqlx::query_scalar::<_, bool>(LOCK)
        .fetch_one(&mut lock)
        .await?
    {
        ensure!(
            tokio::time::Instant::now() < until,
            "another backup or a cleanup is running"
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    Ok(lock)
}

/// What is off site. Without its database a machine still finds everything there.
pub(super) async fn copies(env: &Env) -> anyhow::Result<Vec<Found>> {
    let Some(there) = Store::off_site(env)? else {
        return Ok(Vec::new());
    };
    let workspace = match Connection::from_env(env, "AULORA_BACKUP_DATABASE_URL")?
        .pool()
        .await
    {
        Ok(pool) => workspace(&pool).await.ok().flatten(),
        Err(_) => None,
    };
    let site = site(env)?;
    OffSite::new(&there, &site, workspace.as_deref())
        .copies()
        .await
}

/// Brings one run back from off site, for a machine that lost its own.
pub(super) async fn bring_back(env: &Env, called: &str) -> anyhow::Result<()> {
    let there = Store::off_site(env)?.context("set BACKUP_S3_ENDPOINT_URL first")?;
    let (archive, site) = (archive_of(env), site(env)?);
    // A backup that ends meanwhile would remove what no whole run names yet.
    let pool = Connection::from_env(env, "AULORA_BACKUP_DATABASE_URL")?
        .pool()
        .await?;
    let workspace = workspace(&pool).await?;
    let lock = alone(&pool, PATIENCE).await?;
    let from = OffSite::new(&there, &site, workspace.as_deref());
    let result = from.bring(&archive, called).await;
    if result.is_err() {
        let _ = archive.sweep();
    }
    let _ = lock.close().await;
    result
}

/// Whose server this is. Nobody's until somebody has claimed it.
async fn workspace(pool: &PgPool) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar("SELECT id FROM workspace")
        .fetch_one(pool)
        .await
}

fn site(env: &Env) -> anyhow::Result<String> {
    let site = env.get("AULORA_SITE_URL").context("set AULORA_SITE_URL")?;
    Ok(site.trim_end_matches('/').to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The process has to be its own, so CI runs this one alone.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "measures the memory of the whole process"]
    fn the_lists_of_a_backup_take_what_the_guide_says() {
        const FILES: usize = 300_000;
        let root = std::env::temp_dir().join(format!("aulora-{:032x}", rand::random::<u128>()));
        let archive = Archive::new(&root);
        let key = |n: usize| format!("a/{n:052x}");
        let sha = |n: usize| format!("{n:064x}");
        let empty = |name: &str| Manifest {
            format: FORMAT,
            name: name.into(),
            created_at: 0,
            server_version: String::new(),
            origin: String::new(),
            workspace: Some("ours".into()),
            migration: 0,
            shape: None,
            dump: archive::File {
                sha256: sha(0),
                bytes: 0,
            },
            vault: None,
            without_vault: false,
            objects: BTreeMap::new(),
            missing: vec![],
            altered: vec![],
            keys: vec![],
        };
        let store = |manifest: &Manifest| {
            let run = archive.run(&manifest.name);
            std::fs::create_dir_all(&run).unwrap();
            let file = std::fs::File::create(run.join("manifest.json")).unwrap();
            let mut out = std::io::BufWriter::new(file);
            serde_json::to_writer_pretty(&mut out, manifest).unwrap();
            out.flush().unwrap();
        };
        let object = |n: usize| Object {
            sha256: sha(n),
            bytes: 1,
            referenced: true,
        };
        let mut before = empty("20261227T030000Z");
        before.objects = (0..FILES).map(|n| (key(n), object(n))).collect();
        store(&before);
        drop(before);

        // The same steps as in `write`, with the same lists at the same time.
        let earlier = archive.manifest("20261227T030000Z").unwrap();
        let reference = |n: usize| Reference {
            sha256: Some(sha(n)),
            bytes: Some(1),
            given_up: false,
        };
        let wanted: BTreeMap<String, Reference> =
            (0..FILES).map(|n| (key(n), reference(n))).collect();
        let there: Vec<(String, u64)> = (0..FILES).map(|n| (key(n), 1)).collect();
        let mut manifest = empty("20261228T030000Z");
        for (key, _) in there {
            let object = earlier.objects[&key].clone();
            assert!(wanted[&key].matches(&object.sha256, object.bytes));
            manifest.objects.insert(key, object);
        }
        drop(earlier);
        drop(wanted);
        store(&manifest);
        archive.prune(7, Some("ours")).unwrap();
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let peak = status.lines().find_map(|line| line.strip_prefix("VmHWM:"));
        let peak = peak.unwrap().trim().trim_end_matches(" kB");
        let peak = peak.parse::<u64>().unwrap() * 1024;
        std::fs::remove_dir_all(root).unwrap();
        let each = peak / FILES as u64;
        println!(
            "{FILES} files: {} MB, {each} bytes each",
            peak / 1024 / 1024
        );
        assert!(
            (PER_FILE / 2..=PER_FILE).contains(&each),
            "{each} bytes each"
        );
    }

    #[test]
    fn a_copy_of_a_damaged_file_is_never_used_again() {
        let sha = |text: &str| text.repeat(32);
        let object = |sha256: String| Object {
            sha256,
            bytes: 4,
            referenced: true,
        };
        let earlier = Manifest {
            format: FORMAT,
            name: "20261227T030000Z".into(),
            created_at: 0,
            server_version: String::new(),
            origin: String::new(),
            workspace: None,
            migration: 0,
            shape: None,
            dump: archive::File {
                sha256: sha("00"),
                bytes: 0,
            },
            vault: None,
            without_vault: false,
            objects: ["good", "damaged", "given up", "unknown", "without a digest"]
                .map(|key| (key.to_owned(), object(sha("aa"))))
                .into(),
            missing: vec![],
            altered: vec!["damaged".into()],
            keys: vec![],
        };
        let reference = |sha256: Option<String>, given_up: bool| Reference {
            sha256,
            bytes: Some(4),
            given_up,
        };
        let wanted: BTreeMap<String, Reference> = [
            ("good", reference(Some(sha("aa")), false)),
            ("damaged", reference(Some(sha("bb")), false)),
            ("given up", reference(Some(sha("bb")), true)),
            ("without a digest", reference(None, false)),
        ]
        .map(|(key, reference)| (key.to_owned(), reference))
        .into();
        let is_used = |key: &str, size| copied_before(Some(&earlier), &wanted, key, size).is_some();
        // The storage has the same length again, and only its bytes say whether it was repaired.
        for (key, used) in [
            ("good", true),
            ("damaged", false),
            ("given up", false),
            ("unknown", true),
            ("without a digest", true),
            ("new", false),
        ] {
            assert_eq!(is_used(key, 4), used, "{key}");
        }
        assert!(!is_used("good", 5));
        assert!(copied_before(None, &wanted, "good", 4).is_none());
    }

    #[test]
    fn owners_read_about_lost_files_and_about_vault() {
        let told = |lost: usize, saved: usize, vault: bool| {
            let done = Done {
                name: "20261228T030000Z".into(),
                schema: 1,
                shape: None,
                bytes: 1,
                lost,
                new: 0,
                saved,
                one_disk: false,
                without_vault: vault.then(|| "Vault's storage isn't in this backup.".into()),
                note: Some("Removed 2 old backups.".into()),
                kept: 1,
                free: None,
                growing: 0,
            };
            let (state, message) = done.told();
            (state, message.unwrap())
        };
        for (lost, saved, state, words) in [
            (3, 0, "incomplete", "3 stored files were already missing"),
            (
                0,
                2,
                "succeeded",
                "2 stored files are gone from the storage",
            ),
        ] {
            let (told_state, message) = told(lost, saved, true);
            assert_eq!(told_state, state);
            assert!(message.contains(words), "{message}");
            assert!(message.contains(" Vault's storage isn't"), "{message}");
            let (_, message) = told(lost, saved, false);
            assert!(message.contains(words) && !message.contains("Vault"));
        }
        let (state, message) = told(0, 0, true);
        assert_eq!(state, "succeeded");
        assert_eq!(message, "Vault's storage isn't in this backup.");
        // What needs nobody stands there only if all is well.
        assert_eq!(told(0, 0, false).1, "Removed 2 old backups.");
    }

    #[test]
    fn too_many_files_for_the_memory_are_named_before_the_dump() {
        const MB: u64 = 1024 * 1024;
        assert!(enough_memory(480_000, Some(512 * MB)).is_ok());
        assert!(enough_memory(5_000_000, None).is_ok());
        let error = enough_memory(1_000_000, Some(512 * MB)).unwrap_err();
        let error = error.to_string();
        assert!(error.contains("BACKUP_MEMORY_LIMIT=1024m"), "{error}");
    }

    #[test]
    fn a_disk_that_will_be_too_small_is_named_before_it_is_full() {
        const MB: i64 = 1024 * 1024;
        let (tight, text) = space(300 * MB, Some(5000 * MB), 1200 * MB);
        assert!(
            !tight && text.contains("take 300 MB, and about 1.2 GB more"),
            "{text}"
        );
        assert!(text.contains("4.9 GB are free"), "{text}");
        let (tight, text) = space(300 * MB, Some(1250 * MB), 1200 * MB);
        assert!(tight && text.contains("BACKUP_RETENTION"), "{text}");
        assert_eq!(
            space(MB, None, 0),
            (false, "All backups here take 1 MB.".into())
        );
    }
}
