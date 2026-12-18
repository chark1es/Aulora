//! Single writer per synthetic profile. No network or async waits under its mutex.
use super::{Command, Row, Send, Update};
use anyhow::{Context, Result, ensure};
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
    // Recheck decisions saved by clients that required a manual retry.
    #[serde(alias = "Absent")]
    Checking,
}

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    cmd: Send,
    state: State,
    #[serde(default)]
    retries: u8,
    #[serde(skip)]
    retry_at: Option<Instant>,
    #[serde(skip)]
    sent_here: bool,
}

const MAX_RETRIES: u8 = 5;

impl Entry {
    fn delay_retry(&mut self) {
        let base = 600_u64 << (self.retries - 1);
        let delay = (base + rand::random_range(0..base / 3)).min(30_000);
        self.retry_at = Some(Instant::now() + Duration::from_millis(delay));
    }

    fn transition(&mut self, state: State) {
        self.sent_here = false;
        self.retry_at = None;
        self.state = state;
        if state == State::Queued {
            if self.retries == MAX_RETRIES {
                self.state = State::Failed;
                return;
            }
            self.retries += 1;
            self.cmd.epoch = 0;
            self.delay_retry();
        }
    }
}

pub struct Journal {
    path: PathBuf,
    origin: String,
    entries: Vec<Entry>,
    denied: bool,
    lock: fs::File,
    replace_pending: bool,
    sync_pending: bool,
    awaiting_save: bool,
    #[cfg(test)]
    faults: Vec<Fault>,
}

pub enum Storage {
    Synced,
    Uncertain,
}

#[cfg(test)]
#[derive(Clone, Copy, PartialEq)]
enum Fault {
    PurgeOpen,
    PurgeWrite,
    PurgeSync,
    Replace,
    Truncate,
    MarkerOpen,
    MarkerWrite,
    MarkerSync,
    DirectorySync,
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
        Self::prepare_directory(dir)?;
        let path = dir.join(format!("{member}.json"));
        let lock = private_file(&path.with_extension("lock"), false)?;
        lock.try_lock()?;
        let tmp = path.with_extension("tmp");
        if tmp.try_exists()? {
            fs::remove_file(tmp)?;
        }
        // A nonempty legacy lock, even a partial one, also means denied.
        let blocked = lock.metadata()?.len() != 0
            || path.with_extension("denied").try_exists()?
            || path.with_extension("purge").try_exists()?;
        let restored = if path.try_exists()? {
            Self::load(&path, &origin, blocked)?
        } else {
            (!blocked).then(Vec::new)
        };
        let denied = restored.is_none();
        let entries = restored.unwrap_or_default();
        Ok(Self {
            path,
            origin,
            entries,
            denied,
            lock,
            replace_pending: false,
            sync_pending: false,
            awaiting_save: false,
            #[cfg(test)]
            faults: vec![],
        })
    }

    fn prepare_directory(dir: &Path) -> Result<()> {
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
        Ok(())
    }

    fn load(path: &Path, origin: &str, blocked: bool) -> Result<Option<Vec<Entry>>> {
        ensure!(fs::metadata(path)?.len() < 1_000_000);
        let data = fs::read(path)?;
        let Ok((saved, entries)) = serde_json::from_slice::<(String, Option<Vec<Entry>>)>(&data)
        else {
            return Ok(None);
        };
        ensure!(saved == origin);
        let Some(mut entries) = entries.filter(|_| !blocked) else {
            return Ok(None);
        };
        ensure!(entries.len() <= 32);
        let mut ids = std::collections::HashSet::new();
        for entry in &mut entries {
            ensure!(entry.retries <= MAX_RETRIES);
            if entry.state == State::Queued && entry.retries > 0 {
                entry.delay_retry();
            }
            let mut cmd = entry.cmd.clone();
            if cmd.epoch == 0 && entry.state == State::Queued {
                cmd.epoch = 1;
            }
            ensure!(cmd.valid() && ids.insert(cmd.id));
        }
        Ok(Some(entries))
    }

    #[cfg(test)]
    fn inject(&self, step: Fault) -> Result<()> {
        ensure!(!self.faults.contains(&step), "injected storage failure");
        Ok(())
    }

    fn sync_directory(&self) -> Result<()> {
        #[cfg(test)]
        self.inject(Fault::DirectorySync)?;
        #[cfg(unix)]
        fs::File::open(self.path.parent().unwrap())?.sync_all()?;
        Ok(())
    }

    fn replace(&self, entries: Option<&[Entry]>) -> Result<()> {
        let tmp = self
            .path
            .with_extension(if entries.is_some() { "tmp" } else { "purge" });
        #[cfg(test)]
        self.inject(Fault::PurgeOpen)?;
        let mut file = private_file(&tmp, true)?;
        let result = (|| -> Result<()> {
            #[cfg(test)]
            self.inject(Fault::PurgeWrite)?;
            file.write_all(&serde_json::to_vec(&(&self.origin, entries))?)?;
            #[cfg(test)]
            self.inject(Fault::PurgeSync)?;
            file.sync_all()?;
            drop(file);
            #[cfg(test)]
            self.inject(Fault::Replace)?;
            fs::rename(&tmp, &self.path)?;
            Ok(())
        })();
        // Retain an interrupted purge as independent evidence of denial.
        if result.is_err() && entries.is_some() {
            let _ = fs::remove_file(tmp);
        }
        result
    }

    fn publish(&mut self, next: Vec<Entry>) -> Result<()> {
        self.replace(Some(&next))?;
        self.entries = next;
        self.replace_pending = false;
        self.sync_pending = true;
        Ok(())
    }

    fn save(&mut self, next: Vec<Entry>) -> Result<()> {
        self.publish(next)?;
        self.finish_sync()
    }

    fn finish_sync(&mut self) -> Result<()> {
        if self.replace_pending {
            self.replace(Some(&self.entries))?;
            self.replace_pending = false;
            self.sync_pending = true;
        }
        if self.sync_pending {
            self.sync_directory()?;
            self.sync_pending = false;
        }
        Ok(())
    }

    pub fn enqueue(&mut self, id: String, body: String, replace: Option<&str>) -> Result<Storage> {
        ensure!(!self.denied);
        let mut next = self.entries.clone();
        if let Some(old) = replace {
            let index = next
                .iter()
                .position(|e| {
                    e.cmd.id == old && e.cmd.body == body && e.state == State::Failed && old != id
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
            retries: 0,
            retry_at: None,
            sent_here: false,
        });
        self.publish(next)?;
        Ok(if self.finish_sync().is_ok() {
            Storage::Synced
        } else {
            self.awaiting_save = true;
            Storage::Uncertain
        })
    }

    pub fn confirm_save(&mut self) -> Result<bool> {
        if self.denied {
            return Ok(false);
        }
        self.finish_sync()?;
        self.awaiting_save = false;
        Ok(true)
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

    pub fn due(&mut self, epoch: i64) -> Result<Option<Vec<Command>>> {
        // The writer must post Saved before a tick can transmit the operation.
        if self.awaiting_save {
            return Ok(None);
        }
        self.finish_sync()?;
        if self.entries.iter().any(|e| e.cmd.epoch == 0) {
            let mut next = self.entries.clone();
            for e in &mut next {
                if e.cmd.epoch == 0 {
                    e.cmd.epoch = epoch;
                }
            }
            self.save(next)?;
        }
        Ok(Some(self.batch(epoch, Instant::now())))
    }

    // Current-epoch sends pipeline on one ordered socket. On reconnect,
    // replay the prefix first, even if its retry timer hasn't elapsed.
    fn batch(&self, epoch: i64, now: Instant) -> Vec<Command> {
        let mut commands = Vec::new();
        for entry in &self.entries {
            if entry.state == State::Failed {
                continue;
            }
            let barrier = entry.state != State::Queued || entry.cmd.epoch != epoch;
            if entry.retry_at.is_none_or(|at| now >= at) {
                commands.push(match entry.state {
                    State::Queued => Command::Send(entry.cmd.clone()),
                    State::Checking => Command::Check(entry.cmd.clone()),
                    _ => break,
                });
            } else if !entry.sent_here {
                break;
            }
            if barrier {
                break;
            }
        }
        commands
    }

    pub fn sent(&mut self, command: &Command, now: Instant) {
        let (Command::Send(cmd) | Command::Check(cmd)) = command else {
            return;
        };
        if let Some(entry) = self.entries.iter_mut().find(|e| e.cmd.id == cmd.id) {
            entry.sent_here = true;
            entry.retry_at = Some(now + Duration::from_millis(rand::random_range(600..800)));
        }
    }

    pub fn resolve(&mut self, id: &str, decision: Result<i64, State>) -> Option<Update> {
        let i = self.entries.iter().position(|e| e.cmd.id == id)?;
        let update = match decision {
            Ok(seq) => {
                self.entries.remove(i);
                Update::Acknowledged(id.into(), seq)
            }
            Err(state) => {
                let entry = &mut self.entries[i];
                if !matches!(
                    (entry.state, state),
                    (State::Queued, State::Checking | State::Failed)
                        | (State::Checking, State::Queued | State::Failed)
                ) {
                    return None;
                }
                entry.transition(state);
                Update::Status(id.into(), entry.state)
            }
        };
        // Keep the server's decision in memory. On failure due() backs off
        // and retries the journal replacement or sync before the next send.
        self.replace_pending = true;
        if let Err(error) = self.finish_sync() {
            eprintln!("Could not persist outbox decision: {error:#}");
        }
        Some(update)
    }

    fn mark_denied(&self) -> Result<()> {
        #[cfg(test)]
        self.inject(Fault::MarkerOpen)?;
        let mut marker = private_file(&self.path.with_extension("denied"), false)?;
        #[cfg(test)]
        self.inject(Fault::MarkerWrite)?;
        marker.write_all(self.origin.as_bytes())?;
        #[cfg(test)]
        self.inject(Fault::MarkerSync)?;
        marker.sync_all()?;
        self.sync_directory()
    }

    pub fn deny(&mut self) -> Result<()> {
        self.purge().context(crate::PURGE_FAILED)
    }

    fn purge(&mut self) -> Result<()> {
        self.denied = true;
        self.replace_pending = false;
        self.awaiting_save = false;
        self.sync_pending = false;
        self.entries.clear();
        let purge = self.replace(None).and_then(|()| self.sync_directory());
        let marker = self.mark_denied();
        if purge.is_err() {
            // Even if creating files fails, the old inode may still be writable.
            #[cfg(test)]
            self.inject(Fault::Truncate)?;
            if let Ok(file) = fs::File::options()
                .write(true)
                .truncate(true)
                .open(&self.path)
            {
                file.sync_all()?;
            }
        }
        purge.and(marker)
    }

    pub fn authorize(&mut self) -> Result<()> {
        for entry in &mut self.entries {
            entry.sent_here = false;
        }
        if self.denied {
            // Only a denial observed here or recovered from disk triggers this reset.
            self.save(Vec::new())?;
            self.lock.set_len(0)?;
            self.lock.sync_all()?;
            for extension in ["purge", "denied"] {
                let path = self.path.with_extension(extension);
                if path.try_exists()? {
                    fs::remove_file(path)?;
                }
            }
            self.sync_directory()?;
            self.denied = false;
        }
        Ok(())
    }
}

#[cfg(test)]
mod order;
#[cfg(test)]
mod tests;
