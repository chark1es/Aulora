//! Commands, and the stage that holds their bytes until they are published.

use crate::{Actor, Error, Files, Format, ObjectStore, StoreError, crypto, tx};
use serde::Serialize;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Serialize)]
pub struct Member {
    pub member: String,
    pub editor: bool,
}

/// A new file, from an upload or an import.
#[derive(Clone, Debug, Serialize)]
pub struct Create {
    pub file: String,
    pub save: String,
    pub epoch: i64,
    pub name: String,
    pub format: Format,
    /// The confirmed readers and editors. It must make the actor an editor.
    pub access: Vec<Member>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Save {
    pub file: String,
    pub save: String,
    pub epoch: i64,
    /// The revision the editor opened.
    pub base: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Side {
    Head,
    Branch,
}

/// Keep one side in this file and fork the other into a new one.
#[derive(Clone, Debug, Serialize)]
pub struct Fork {
    pub keep: Side,
    pub file: String,
    pub name: String,
    pub access: Vec<Member>,
}

#[derive(Clone, Debug, Serialize)]
pub enum Choice {
    Head,
    Branch,
    /// A manual merge, supplied as new bytes.
    Merged,
    KeepBoth(Fork),
}

#[derive(Clone, Debug, Serialize)]
pub struct Resolve {
    pub file: String,
    pub save: String,
    pub epoch: i64,
    pub conflict: i64,
    /// Both tips as the editor compared them.
    pub head: i64,
    pub tip: i64,
    pub choice: Choice,
}

#[derive(Clone, Debug, Serialize)]
pub enum Command {
    Create(Create),
    Save(Save),
    Resolve(Resolve),
}

/// An object committed to the database before its upload.
#[derive(Clone, Debug)]
pub struct Staged {
    pub(crate) key: String,
    /// The file the object will belong to.
    pub(crate) file: String,
    pub(crate) digest: Vec<u8>,
    pub(crate) length: i64,
}

impl Staged {
    pub fn key(&self) -> &str {
        &self.key
    }
}

fn id(text: &str) -> Result<(), Error> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    if (1..=64).contains(&text.len()) && text.bytes().all(plain) {
        Ok(())
    } else {
        Err(Error::Invalid("IDs are 1 to 64 letters, digits, - or _"))
    }
}

fn name(text: &str) -> Result<(), Error> {
    if text.trim().is_empty() || text.len() > 255 || text.chars().any(char::is_control) {
        Err(Error::Invalid("file name"))
    } else {
        Ok(())
    }
}

impl Command {
    pub(crate) fn file(&self) -> &str {
        match self {
            Self::Create(c) => &c.file,
            Self::Save(c) => &c.file,
            Self::Resolve(c) => &c.file,
        }
    }

    pub(crate) fn save(&self) -> &str {
        match self {
            Self::Create(c) => &c.save,
            Self::Save(c) => &c.save,
            Self::Resolve(c) => &c.save,
        }
    }

    pub(crate) fn epoch(&self) -> i64 {
        match self {
            Self::Create(c) => c.epoch,
            Self::Save(c) => c.epoch,
            Self::Resolve(c) => c.epoch,
        }
    }

    pub(crate) fn fork(&self) -> Option<&Fork> {
        match self {
            Self::Resolve(Resolve {
                choice: Choice::KeepBoth(fork),
                ..
            }) => Some(fork),
            _ => None,
        }
    }

    /// Whether the caller brings the bytes. A fork copies stored ones.
    pub(crate) fn carries_bytes(&self) -> bool {
        match self {
            Self::Create(_) | Self::Save(_) => true,
            Self::Resolve(r) => matches!(r.choice, Choice::Merged),
        }
    }

    pub(crate) fn validate(&self) -> Result<(), Error> {
        id(self.file())?;
        id(self.save())?;
        if let Self::Create(c) = self {
            name(&c.name)?;
        }
        if let Some(fork) = self.fork() {
            id(&fork.file)?;
            name(&fork.name)?;
        }
        Ok(())
    }

    /// What a save ID stands for. A stage key is not part of it, since every
    /// retry takes a fresh one.
    pub(crate) fn payload(
        &self,
        actor: &Actor,
        content: Option<(&[u8], i64)>,
    ) -> Result<Vec<u8>, Error> {
        let bound = serde_json::to_vec(&(&actor.member, self, content))
            .map_err(|_| Error::Invalid("command"))?;
        Ok(Sha256::digest(bound).to_vec())
    }
}

impl<S: ObjectStore> Files<S> {
    /// Commit a stage row for these bytes. Nothing is uploaded yet.
    pub async fn stage(
        &self,
        actor: &Actor,
        command: &Command,
        bytes: &[u8],
    ) -> Result<Staged, Error> {
        command.validate()?;
        if bytes.len() > self.policy.max_bytes {
            return Err(Error::Invalid("file is too large"));
        }
        let staged = Staged {
            key: format!("o/{:032x}", rand::random::<u128>()),
            file: command
                .fork()
                .map_or(command.file(), |f| &f.file)
                .to_owned(),
            digest: Sha256::digest(bytes).to_vec(),
            length: bytes.len() as i64,
        };
        tx::retry(|| self.insert_stage(actor, command, &staged, bytes)).await?;
        self.probe("staged").await;
        Ok(staged)
    }

    async fn insert_stage(
        &self,
        actor: &Actor,
        command: &Command,
        staged: &Staged,
        bytes: &[u8],
    ) -> Result<(), Error> {
        let mut db = tx::serializable(&self.pool).await?;
        tx::gate(&mut db).await?;
        // Authorize before judging the content, which would reveal the type.
        let format = match command {
            Command::Create(c) => actor.live(&mut db, true).await.map(|_| c.format)?,
            _ => actor.editor(&mut db, command.file(), true).await?.format,
        };
        format.check(bytes).map_err(Error::Invalid)?;
        sqlx::query(
            "INSERT INTO objects(key,file_id,member,save_id,digest,length,state,lease_until)
             VALUES ($1,$2,$3,$4,$5,$6,'staged',$7)",
        )
        .bind(&staged.key)
        .bind(&staged.file)
        .bind(&actor.member)
        .bind(command.save())
        .bind(&staged.digest)
        .bind(staged.length)
        .bind(self.clock.now_ms() + self.policy.lease_ms)
        .execute(&mut *db)
        .await?;
        db.commit().await?;
        Ok(())
    }

    /// Extend a live lease. An expired or claimed one stays lost.
    pub async fn renew(&self, actor: &Actor, staged: &Staged) -> Result<(), Error> {
        let mut db = self.pool.begin().await?;
        tx::gate(&mut db).await?;
        actor.live(&mut db, true).await?;
        let now = self.clock.now_ms();
        let renewed = sqlx::query(
            "UPDATE objects SET lease_until=$1 WHERE key=$2 AND member=$3
             AND state IN ('staged','verified') AND lease_until>$4",
        )
        .bind(now + self.policy.lease_ms)
        .bind(&staged.key)
        .bind(&actor.member)
        .bind(now)
        .execute(&mut *db)
        .await?;
        if renewed.rows_affected() == 0 {
            return Err(Error::StageLost);
        }
        db.commit().await?;
        Ok(())
    }

    /// Encrypt, upload, read back and mark the stage verified.
    pub async fn upload(&self, staged: &Staged, bytes: &[u8]) -> Result<(), Error> {
        let binding = crypto::Binding {
            key: &staged.key,
            file: &staged.file,
            digest: &staged.digest,
        };
        let (envelope, version) = crypto::seal(&*self.keys, &binding, bytes)?;
        self.store.put(&staged.key, envelope).await?;
        self.probe("uploaded").await;
        let stored = self
            .load(&staged.key, &staged.file, &staged.digest, staged.length)
            .await?;
        drop(stored);
        let marked = sqlx::query(
            "UPDATE objects SET state='verified', key_version=$1
             WHERE key=$2 AND state='staged' AND lease_until>$3",
        )
        .bind(i64::from(version))
        .bind(&staged.key)
        .bind(self.clock.now_ms())
        .execute(&self.pool)
        .await?;
        if marked.rows_affected() == 0 {
            return Err(Error::StageLost);
        }
        self.probe("verified").await;
        Ok(())
    }

    /// Fetch and authenticate an object, and check its length and digest.
    pub(crate) async fn load(
        &self,
        key: &str,
        file: &str,
        digest: &[u8],
        length: i64,
    ) -> Result<Vec<u8>, Error> {
        let max = usize::try_from(length).map_err(|_| Error::Altered)? + crypto::OVERHEAD;
        let envelope = match self.store.get(key, max).await {
            Err(StoreError::TooLarge) => return Err(Error::Altered),
            found => found?.ok_or(Error::Missing)?,
        };
        let binding = crypto::Binding { key, file, digest };
        let plaintext = crypto::open(&*self.keys, &binding, &envelope)?;
        if plaintext.len() as i64 != length || Sha256::digest(&plaintext)[..] != *digest {
            return Err(Error::Altered);
        }
        Ok(plaintext)
    }
}
