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
    Checking,
    Absent,
}

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    cmd: Send,
    state: State,
    #[serde(skip)]
    sent: bool,
}

pub struct Journal {
    path: PathBuf,
    origin: String,
    entries: Vec<Entry>,
    retry: Option<Instant>,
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
            retry: None,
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
        let Some(entries) = entries.filter(|_| !blocked) else {
            return Ok(None);
        };
        ensure!(entries.len() <= 32);
        let mut ids = std::collections::HashSet::new();
        for entry in &entries {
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
            sent: false,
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

    pub fn awaiting_reply(&self) -> bool {
        self.entries.iter().any(|entry| entry.sent)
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
        Ok(Some(self.batch(Instant::now())))
    }

    // New operations leave immediately. All outstanding retries share one
    // deadline, so a later operation cannot overtake an earlier retry.
    fn batch(&mut self, now: Instant) -> Vec<Command> {
        let resend = self.retry.is_none_or(|deadline| now >= deadline);
        let mut commands = Vec::new();
        for e in self.entries.iter_mut().filter(|e| resend || !e.sent) {
            commands.push(match e.state {
                State::Queued => Command::Send(e.cmd.clone()),
                State::Checking => Command::Check(e.cmd.clone()),
                _ => continue,
            });
            e.sent = true;
        }
        if resend && !commands.is_empty() {
            self.retry = Some(now + Duration::from_millis(rand::random_range(600..800)));
        }
        commands
    }

    pub fn resolve(&mut self, id: &str, state: Option<State>) -> bool {
        let Some(i) = self.entries.iter().position(|e| e.cmd.id == id) else {
            return false;
        };
        if let Some(state) = state {
            let from = self.entries[i].state;
            if !matches!(
                (from, state),
                (State::Queued, State::Checking | State::Failed)
                    | (State::Checking, State::Absent | State::Failed)
            ) {
                return false;
            }
            self.entries[i].state = state;
            self.entries[i].sent = false;
        } else {
            self.entries.remove(i);
        }
        // Keep the server's decision in memory. On failure due() backs off
        // and retries the journal replacement or sync before the next send.
        if !self.awaiting_reply() {
            self.retry = None;
        }
        self.replace_pending = true;
        if let Err(error) = self.finish_sync() {
            eprintln!("Could not persist outbox decision: {error:#}");
        }
        true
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
        self.retry = None;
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
