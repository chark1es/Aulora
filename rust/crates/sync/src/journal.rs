//! Single writer per synthetic profile. No network or async waits under its mutex.
use super::{Command, Row, Send, Update};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum State {
    Queued,
    Failed,
    Checking,
    Absent,
}

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    cmd: Send,
    state: State,
    #[serde(skip, default = "Instant::now")]
    due: Instant,
}

pub struct Journal {
    path: PathBuf,
    origin: String,
    entries: Vec<Entry>,
    denied: bool,
    lock: fs::File,
}

fn private_file(path: &Path, exclusive: bool) -> Result<fs::File> {
    let mut opts = fs::OpenOptions::new();
    opts.read(true)
        .write(true)
        .create(true)
        .create_new(exclusive);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    Ok(opts.open(path)?)
}

impl Journal {
    pub fn open(dir: &Path, origin: String, member: &str) -> Result<Self> {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
            builder.mode(0o700);
            builder.recursive(true).create(dir)?;
            let info = dir.symlink_metadata()?;
            ensure!(
                info.is_dir() && info.permissions().mode() & 0o077 == 0,
                "private M0B_STATE required"
            );
        }
        #[cfg(not(unix))]
        builder.recursive(true).create(dir)?;
        let path = dir.join(format!("{member}.json"));
        let lock = private_file(&path.with_extension("lock"), false)?;
        lock.try_lock()?;
        let tmp = path.with_extension("tmp");
        if tmp.try_exists()? {
            fs::remove_file(tmp)?;
        }
        // The exclusive profile lock doubles as a durable revocation marker.
        let length = lock.metadata()?.len();
        let denied = length != 0;
        if denied {
            // Windows enforces the lock even against another handle in this process.
            ensure!(length == origin.len() as u64 && std::io::read_to_string(&lock)? == origin);
        }
        let entries = if !denied && path.try_exists()? {
            Self::load(&path, &origin)?
        } else {
            Vec::new()
        };
        Ok(Self {
            path,
            origin,
            entries,
            denied,
            lock,
        })
    }

    fn load(path: &Path, origin: &str) -> Result<Vec<Entry>> {
        ensure!(fs::metadata(path)?.len() < 1_000_000);
        let (saved, entries): (String, Vec<Entry>) = serde_json::from_slice(&fs::read(path)?)?;
        ensure!(saved == origin && entries.len() <= 32);
        let mut ids = std::collections::HashSet::new();
        for entry in &entries {
            let mut cmd = entry.cmd.clone();
            if cmd.epoch == 0 && entry.state == State::Queued {
                cmd.epoch = 1;
            }
            ensure!(cmd.valid() && ids.insert(cmd.id));
        }
        Ok(entries)
    }

    fn save(&mut self, next: Vec<Entry>) -> Result<()> {
        let tmp = self.path.with_extension("tmp");
        let mut file = private_file(&tmp, true)?;
        let result = (|| -> Result<()> {
            file.write_all(&serde_json::to_vec(&(&self.origin, &next))?)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, &self.path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result?;
        self.entries = next;
        #[cfg(unix)]
        fs::File::open(self.path.parent().unwrap())?.sync_all()?;
        Ok(())
    }

    pub fn enqueue(&mut self, id: String, body: String, replace: Option<&str>) -> Result<()> {
        ensure!(!self.denied);
        let mut next = self.entries.clone();
        if let Some(old) = replace {
            let index = next
                .iter()
                .position(|e| {
                    e.cmd.id == old
                        && e.cmd.body == body
                        && matches!(
                            (e.state, old == id),
                            (State::Failed, false) | (State::Absent, true)
                        )
                })
                .ok_or_else(|| anyhow::anyhow!("invalid retry"))?;
            next.remove(index);
        }
        ensure!(next.len() < 32 && !next.iter().any(|e| e.cmd.id == id));
        // Zero is local only. Bind a server epoch durably before first transmission.
        let cmd = Send { id, body, epoch: 0 };
        next.push(Entry {
            cmd,
            state: State::Queued,
            due: Instant::now(),
        });
        self.save(next)
    }

    pub fn restore(&self, author: &str) -> Vec<Update> {
        self.entries
            .iter()
            .flat_map(|e| {
                let id = e.cmd.id.clone();
                let row = Row {
                    seq: 0,
                    author: author.into(),
                    id: id.clone(),
                    body: e.cmd.body.clone(),
                };
                [Update::Insert(row), Update::Status(id, e.state)]
            })
            .collect()
    }

    pub fn due(&mut self, epoch: i64) -> Result<Vec<Command>> {
        if self.entries.iter().any(|e| e.cmd.epoch == 0) {
            let mut next = self.entries.clone();
            for e in &mut next {
                if e.cmd.epoch == 0 {
                    e.cmd.epoch = epoch;
                }
            }
            self.save(next)?;
        }
        let now = Instant::now();
        let mut commands = Vec::new();
        for e in self.entries.iter_mut().filter(|e| e.due <= now) {
            commands.push(match e.state {
                State::Queued => Command::Send(e.cmd.clone()),
                State::Checking => Command::Check(e.cmd.clone()),
                _ => continue,
            });
            e.due = now + Duration::from_millis(rand::random_range(600..800));
        }
        Ok(commands)
    }

    pub fn resolve(&mut self, id: &str, state: Option<State>) -> Result<bool> {
        let mut next = self.entries.clone();
        let Some(i) = next.iter().position(|e| e.cmd.id == id) else {
            return Ok(false);
        };
        if let Some(state) = state {
            let from = next[i].state;
            if !matches!(
                (from, state),
                (State::Queued, State::Checking | State::Failed)
                    | (State::Checking, State::Absent | State::Failed)
            ) {
                return Ok(false);
            }
            next[i].state = state;
            next[i].due = Instant::now();
        } else {
            next.remove(i);
        }
        self.save(next)?;
        Ok(true)
    }

    pub fn deny(&mut self) -> Result<()> {
        self.denied = true;
        self.entries.clear();
        use std::io::Seek;
        self.lock.rewind()?;
        self.lock.write_all(self.origin.as_bytes())?;
        self.lock.sync_all()?;
        #[cfg(unix)]
        fs::File::open(self.path.parent().unwrap())?.sync_all()?;
        self.save(Vec::new())
    }

    pub fn authorize(&mut self) -> Result<()> {
        if self.denied {
            // Never resurrect a pre-revocation journal, even on reauthorization.
            self.save(Vec::new())?;
            self.lock.set_len(0)?;
            self.lock.sync_all()?;
            self.denied = false;
        }
        Ok(())
    }
}

#[test]
fn restart_preserves_recovery_and_retries_atomically() -> Result<()> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("journal-{:032x}", rand::random::<u128>()));
    let open = || Journal::open(&dir, "https://fixture.test".into(), "mira");
    let mut j = open()?;
    for id in ["expired", "conflict"] {
        j.enqueue(id.into(), id.into(), None)?;
    }
    assert!(open().is_err());
    drop(j);
    let mut j = open()?;
    assert_eq!(j.due(7)?.len(), 2);
    j.resolve("expired", Some(State::Checking))?;
    j.resolve("conflict", Some(State::Failed))?;
    drop(j);
    let mut j = open()?;
    assert!(matches!(&j.due(8)?[..],[Command::Check(cmd)] if cmd.epoch==7));
    drop(j);
    check_retry(&open)?;
    assert!(Journal::open(&dir, "https://other.test".into(), "mira").is_err());
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[cfg(test)]
fn check_retry(open: &impl Fn() -> Result<Journal>) -> Result<()> {
    let mut j = open()?;
    assert!(
        j.enqueue("new".into(), "expired".into(), Some("expired"))
            .is_err()
    );
    j.resolve("expired", Some(State::Absent))?;
    drop(j);
    let mut j = open()?;
    assert!(j.due(8)?.is_empty());
    j.enqueue("expired".into(), "expired".into(), Some("expired"))?;
    j.enqueue("new".into(), "conflict".into(), Some("conflict"))?;
    drop(j);
    let mut j = open()?;
    assert!(matches!(&j.due(8)?[..],[Command::Send(a),Command::Send(b)]
        if a.id=="expired" && a.epoch==8 && b.id=="new"));
    j.deny()?;
    drop(j);
    assert!(open()?.entries.is_empty());
    Ok(())
}

#[test]
fn failed_purge_cannot_restore_revoked_content() -> Result<()> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("failed-purge-{:032x}", rand::random::<u128>()));
    let open = || Journal::open(&dir, "https://fixture.test".into(), "mira");
    let mut j = open()?;
    j.enqueue("old".into(), "private draft".into(), None)?;
    let old = fs::read(&j.path)?;
    // Force exclusive creation of the replacement journal to fail.
    private_file(&j.path.with_extension("tmp"), true)?;
    assert!(j.deny().is_err());
    assert_eq!(fs::read(&j.path)?, old);
    drop(j);
    let mut j = open()?;
    assert!(j.restore("mira").is_empty() && j.due(1)?.is_empty());
    assert!(j.enqueue("blocked".into(), "body".into(), None).is_err());
    j.authorize()?;
    assert!(j.due(2)?.is_empty());
    drop(j);
    assert!(open()?.entries.is_empty());
    fs::remove_dir_all(dir)?;
    Ok(())
}
