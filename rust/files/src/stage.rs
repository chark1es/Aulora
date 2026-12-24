//! Commands, and the stage that holds their bytes until they are published.

use crate::{Actor, Error, Files, Format, ObjectStore, tx, upload::authorize};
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

/// A file ID is 128 random bits that the caller mints: nobody can guess one.
fn file_id(text: &str) -> Result<(), Error> {
    let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    if text.len() == 32 && text.bytes().all(hex) {
        Ok(())
    } else {
        Err(Error::Invalid("file IDs are 32 lowercase hex digits"))
    }
}

fn save_id(text: &str) -> Result<(), Error> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    if (1..=64).contains(&text.len()) && text.bytes().all(plain) {
        Ok(())
    } else {
        Err(Error::Invalid(
            "save IDs are 1 to 64 letters, digits, - or _",
        ))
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
        file_id(self.file())?;
        save_id(self.save())?;
        if let Self::Create(c) = self {
            name(&c.name)?;
        }
        if let Some(fork) = self.fork() {
            file_id(&fork.file)?;
            name(&fork.name)?;
        }
        Ok(())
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
        // Authorize before judging the content, which would reveal the type.
        let format = tx::retry(|| self.stage_format(actor, command)).await?;
        check(format, bytes).await?;
        let staged = Staged {
            key: format!("o/{:032x}", rand::random::<u128>()),
            file: command
                .fork()
                .map_or(command.file(), |f| &f.file)
                .to_owned(),
            digest: Sha256::digest(bytes).to_vec(),
            length: bytes.len() as i64,
        };
        tx::retry(|| self.insert_stage(actor, command, &staged)).await?;
        self.probe("staged").await;
        Ok(staged)
    }

    async fn stage_format(&self, actor: &Actor, command: &Command) -> Result<Format, Error> {
        let mut db = tx::serializable(&self.pool).await?;
        tx::gate(&mut db).await?;
        let format = match command {
            Command::Create(c) => actor.live(&mut db, true).await.map(|_| c.format)?,
            _ => actor.editor(&mut db, command.file(), true).await?.format,
        };
        db.commit().await?;
        Ok(format)
    }

    async fn insert_stage(
        &self,
        actor: &Actor,
        command: &Command,
        staged: &Staged,
    ) -> Result<(), Error> {
        let mut db = tx::serializable(&self.pool).await?;
        tx::gate(&mut db).await?;
        // The grant the stage needs, and keeps needing: none for a new file.
        let needs = match command {
            Command::Create(_) => None,
            _ => Some(command.file()),
        };
        authorize(&mut db, actor, needs).await?;
        sqlx::query(
            "INSERT INTO objects(key,file_id,member,save_id,access_file,payload,digest,length,
             state,lease_until) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,'staged',$9)",
        )
        .bind(&staged.key)
        .bind(&staged.file)
        .bind(&actor.member)
        .bind(command.save())
        .bind(needs)
        .bind(command.payload(actor, command.content(Some(staged))))
        .bind(&staged.digest)
        .bind(staged.length)
        .bind(self.clock.now_ms() + self.policy.lease_ms)
        .execute(&mut *db)
        .await?;
        db.commit().await?;
        Ok(())
    }
}

/// Parsing is CPU work on untrusted bytes: off the runtime, and in no
/// transaction.
async fn check(format: Format, bytes: &[u8]) -> Result<(), Error> {
    let owned = bytes.to_vec();
    tokio::task::spawn_blocking(move || format.check(&owned))
        .await
        .map_err(|_| Error::Invalid("content could not be checked"))?
        // The main part's name is for the editors, which come later.
        .map(drop)
        .map_err(Error::Invalid)
}
