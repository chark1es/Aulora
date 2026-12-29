//! The storage of the bundled Vault, which holds the root key of this server.
//!
//! A backup without it is worth nothing once the machine is lost: `.env` has the root key only as
//! Vault has wrapped it. The service `vault-copy` of the Compose file copies the storage into a
//! folder that the backups can read. It stays closed, as it is on the disk.
use super::store::{Digested, digest_file};
use crate::Env;
use anyhow::{Context, bail};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// Beside the dump of a run.
pub(super) const FILE: &str = "vault.tar";

pub(super) struct Copies {
    folder: PathBuf,
    patience: Duration,
}

impl Copies {
    /// `None` without the bundled Vault. Another key manager has backups of its own.
    pub fn from_env(env: &Env) -> Option<Self> {
        let profiles = env.get("COMPOSE_PROFILES").unwrap_or_default();
        let is_on = profiles.split(',').any(|profile| profile.trim() == "vault");
        is_on.then(|| Self {
            folder: "/vault".into(),
            // It looks every 15 seconds.
            patience: Duration::from_secs(90),
        })
    }

    /// Takes the storage as it was at `since` or later. The dump is from before that, so
    /// every key that it needs is in there.
    pub async fn take(&self, since: i64, to: &Path) -> anyhow::Result<Digested> {
        let until = tokio::time::Instant::now() + self.patience;
        while !self.seen().await.is_some_and(|at| at >= since) {
            if tokio::time::Instant::now() >= until {
                bail!("nothing copies it. See: docker compose logs vault-copy");
            }
            tokio::time::sleep(Duration::from_millis(500).min(self.patience)).await;
        }
        tokio::fs::copy(self.folder.join(FILE), to)
            .await
            .context("the copy can't be read")?;
        // Windows only lets somebody who may write wait for the disk. Elsewhere the copy can have
        // come without that right, and doesn't need it.
        let mut open = tokio::fs::OpenOptions::new();
        let copy = open.read(true).write(cfg!(windows)).open(to).await?;
        copy.sync_all().await?;
        digest_file(to).await
    }

    /// When the copy was last compared with the storage.
    async fn seen(&self) -> Option<i64> {
        let text = tokio::fs::read_to_string(self.folder.join("seen")).await;
        let seconds: i64 = text.ok()?.trim().parse().ok()?;
        seconds.checked_mul(1000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_bundled_vault_is_copied() {
        let with = |profiles: &str| Copies::from_env(&Env::new([("COMPOSE_PROFILES", profiles)]));
        assert!(with("calls, vault").is_some() && with("vault").is_some());
        assert!(with("calls").is_none() && with("").is_none() && with("vaults").is_none());
        assert!(Copies::from_env(&Env::default()).is_none());
    }

    #[tokio::test]
    async fn a_copy_from_before_the_dump_is_too_old() {
        let folder = std::env::temp_dir().join(format!("aulora-{:032x}", rand::random::<u128>()));
        std::fs::create_dir_all(&folder).unwrap();
        let copies = Copies {
            folder: folder.clone(),
            patience: Duration::from_millis(50),
        };
        let to = folder.join("taken");
        assert!(copies.take(1, &to).await.is_err(), "nothing is there");
        std::fs::write(folder.join(FILE), "synthetic").unwrap();
        std::fs::write(folder.join("seen"), "1700\n").unwrap();
        assert!(copies.take(1_700_001, &to).await.is_err());
        assert!(!to.exists());
        let taken = copies.take(1_700_000, &to).await.unwrap();
        assert_eq!(taken.bytes, 9);
        assert_eq!(std::fs::read(&to).unwrap(), b"synthetic");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
