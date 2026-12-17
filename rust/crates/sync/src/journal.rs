//! A synthetic-only outbox. Use a private, per-test directory, never a profile.
use super::{Pending, Send};
use anyhow::{Result, ensure};
use std::{collections::BTreeMap, fs, io::Write, path::PathBuf, time::Instant};

pub struct Journal {
    path: PathBuf,
    origin: String,
}

impl Journal {
    pub fn open(origin: String, member: &str) -> Result<Self> {
        let dir = PathBuf::from(std::env::var("M0B_STATE")?);
        fs::create_dir_all(&dir)?;
        Ok(Self {
            path: dir.join(format!("{member}.json")),
            origin,
        })
    }

    pub fn load(&self) -> Result<BTreeMap<String, Pending>> {
        let mut entries = BTreeMap::new();
        if !self.path.try_exists()? {
            return Ok(entries);
        }
        ensure!(fs::metadata(&self.path)?.len() < 1_000_000);
        let (origin, commands): (String, Vec<Send>) =
            serde_json::from_slice(&fs::read(&self.path)?)?;
        ensure!(origin == self.origin && commands.len() <= 32);
        for cmd in commands {
            ensure!(cmd.valid() && !entries.contains_key(&cmd.id));
            entries.insert(
                cmd.id.clone(),
                Pending {
                    cmd,
                    due: Instant::now(),
                },
            );
        }
        Ok(entries)
    }

    pub fn save(&self, entries: &BTreeMap<String, Pending>) -> Result<()> {
        let commands: Vec<_> = entries.values().map(|p| &p.cmd).collect();
        let temp = self.path.with_extension("tmp");
        let mut file = fs::File::create(&temp)?;
        file.write_all(&serde_json::to_vec(&(&self.origin, commands))?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(temp, &self.path)?;
        Ok(())
    }
}

#[test]
fn pending_id_and_epoch_survive_restart() -> Result<()> {
    let path = std::env::temp_dir().join(format!("m0b-{:032x}.json", rand::random::<u128>()));
    let mut journal = Journal {
        path,
        origin: "https://fixture.test".into(),
    };
    let mut entries = journal.load()?;
    let cmd = Send {
        id: "op".into(),
        body: "synthetic".into(),
        epoch: 42,
    };
    entries.insert(
        cmd.id.clone(),
        Pending {
            cmd: cmd.clone(),
            due: Instant::now(),
        },
    );
    journal.save(&entries)?;
    assert_eq!(journal.load()?["op"].cmd, cmd);
    journal.origin = "https://another.test".into();
    assert!(journal.load().is_err());
    fs::remove_file(journal.path)?;
    Ok(())
}
