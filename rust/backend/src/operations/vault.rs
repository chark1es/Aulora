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
/// The digest of the copy from when it was made and compared with the storage. Whoever takes the
/// copy compares it once more, because one that was damaged since opens nothing.
const DIGEST: &str = "vault.tar.sha256";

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
        loop {
            let is_new = self.seen().await.is_some_and(|at| at >= since);
            if is_new {
                let taken = self.copy(to).await?;
                // The service puts a new one in place of a damaged one, and may be doing it now.
                if self
                    .digest()
                    .await
                    .is_some_and(|digest| digest == taken.sha256)
                {
                    return Ok(taken);
                }
            }
            if tokio::time::Instant::now() >= until {
                if is_new {
                    tokio::fs::remove_file(to).await?;
                    bail!("its copy is damaged. See: docker compose logs vault-copy");
                }
                bail!("nothing copies it. See: docker compose logs vault-copy");
            }
            tokio::time::sleep(Duration::from_millis(500).min(self.patience)).await;
        }
    }

    async fn copy(&self, to: &Path) -> anyhow::Result<Digested> {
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

    async fn digest(&self) -> Option<String> {
        let text = tokio::fs::read_to_string(self.folder.join(DIGEST)).await;
        Some(text.ok()?.trim().to_owned())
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
        // Nobody has said yet that it is whole, and then it is damaged, or empty.
        assert!(copies.take(1_700_000, &to).await.is_err());
        let sha256 = digest_file(&folder.join(FILE)).await.unwrap().sha256;
        std::fs::write(folder.join(DIGEST), sha256 + "\n").unwrap();
        for damaged in ["synthetiC", "synth", ""] {
            std::fs::write(folder.join(FILE), damaged).unwrap();
            let error = copies.take(1_700_000, &to).await.unwrap_err().to_string();
            assert!(error.contains("damaged"), "{error}");
            assert!(!to.exists(), "a backup would have it");
        }
        std::fs::write(folder.join(FILE), "synthetic").unwrap();
        let taken = copies.take(1_700_000, &to).await.unwrap();
        assert_eq!(taken.bytes, 9);
        assert_eq!(std::fs::read(&to).unwrap(), b"synthetic");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
