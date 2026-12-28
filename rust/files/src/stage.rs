//! Commands, and the stage that holds their bytes until they are published.

use crate::{Actor, Error, Files, Format, ObjectStore, tx};
use serde::Serialize;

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

/// A revision read from a linked Drive file, appended off the link's common
/// base. Its identity is the remote revision, so it is imported once however
/// often it is read, whatever the base has become.
#[derive(Clone, Debug, Serialize)]
pub struct Import {
    pub file: String,
    /// `sync:` then lower-case letters and digits, which no caller's save ID can be.
    pub save: String,
    pub link: String,
    pub drive_file: String,
    pub remote_revision: String,
    /// The common Aulora revision. A head that moved past it makes a sibling.
    pub base: i64,
}

/// An older revision of a linked Drive file, recovered beside the log's head.
/// Like an import it is identified by the remote revision. Unlike one it never
/// moves the head: it always waits on a branch for a person.
#[derive(Clone, Debug, Serialize)]
pub struct Capture {
    pub file: String,
    /// `capture:` then lower-case letters and digits.
    pub save: String,
    pub link: String,
    pub drive_file: String,
    pub remote_revision: String,
    /// The push whose captures belong together. No other push's are extended.
    pub branch: String,
    /// Where the branch forks: what that push was made over.
    pub base: i64,
    /// The capture of the same branch that this one is proven to follow. Without
    /// one it forks at the base, beside whatever else does.
    pub after: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
pub enum Command {
    Create(Create),
    Save(Save),
    Resolve(Resolve),
    Import(Import),
    Capture(Capture),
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

/// A background job's ID, which no caller's save ID can be.
fn job_id(text: &str, prefix: &str) -> Result<(), Error> {
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    match text.strip_prefix(prefix) {
        Some(rest) if (1..=55).contains(&rest.len()) && rest.bytes().all(plain) => Ok(()),
        _ => Err(Error::Invalid(
            "import and capture IDs are their prefix and lower-case letters or digits",
        )),
    }
}

/// In bytes.
const LONGEST_NAME: usize = 255;

/// A name from elsewhere, such as Google Drive, as the log takes it: without control
/// characters, and no longer than it may be.
pub fn fitting_name(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    let name = name.trim();
    if name.is_empty() {
        return "File".into();
    }
    if name.len() <= LONGEST_NAME {
        return name.to_owned();
    }
    // The end says what it is, unless it is no ending at all.
    let (stem, end) = match name.rfind('.') {
        Some(at) if name.len() - at <= 16 => name.split_at(at),
        _ => (name, ""),
    };
    let mut most = LONGEST_NAME - end.len();
    while !stem.is_char_boundary(most) {
        most -= 1;
    }
    format!("{}{end}", stem[..most].trim_end())
}

fn name(text: &str) -> Result<(), Error> {
    if text.trim().is_empty() || text.len() > LONGEST_NAME || text.chars().any(char::is_control) {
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
            Self::Import(c) => &c.file,
            Self::Capture(c) => &c.file,
        }
    }

    pub(crate) fn save(&self) -> &str {
        match self {
            Self::Create(c) => &c.save,
            Self::Save(c) => &c.save,
            Self::Resolve(c) => &c.save,
            Self::Import(c) => &c.save,
            Self::Capture(c) => &c.save,
        }
    }

    pub(crate) fn epoch(&self) -> i64 {
        match self {
            Self::Create(c) => c.epoch,
            Self::Save(c) => c.epoch,
            Self::Resolve(c) => c.epoch,
            // Only a background job imports or captures, and it has no session.
            Self::Import(_) | Self::Capture(_) => 0,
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
            Self::Create(_) | Self::Save(_) | Self::Import(_) | Self::Capture(_) => true,
            Self::Resolve(r) => matches!(r.choice, Choice::Merged),
        }
    }

    pub(crate) fn validate(&self) -> Result<(), Error> {
        file_id(self.file())?;
        match self {
            Self::Import(_) => job_id(self.save(), "sync:")?,
            Self::Capture(_) => job_id(self.save(), "capture:")?,
            _ => save_id(self.save())?,
        }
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
            digest: self.digests.content(bytes),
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
            Command::Create(c) => self
                .host
                .live(&mut db, actor, true)
                .await
                .map(|_| c.format)?,
            _ => {
                self.editor(&mut db, actor, command.file(), true)
                    .await?
                    .format
            }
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
        self.authorize(&mut db, actor, needs).await?;
        self.host.reserve(&mut db, staged.length).await?;
        sqlx::query(
            "INSERT INTO file_objects(key,file_id,member,save_id,access_file,payload,digest,length,
             state,lease_until) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,'staged',$9)",
        )
        .bind(&staged.key)
        .bind(&staged.file)
        .bind(&actor.member)
        .bind(command.save())
        .bind(needs)
        .bind(command.payload(&self.digests, actor, command.content(Some(staged))))
        .bind(&staged.digest)
        .bind(staged.length)
        .bind(self.clock.now_ms() + self.policy.lease_ms)
        .execute(&mut *db)
        .await?;
        db.commit().await?;
        Ok(())
    }
}

/// What a new file is to be created as that somebody takes for `format`: see
/// [`Format::settled`]. The same bytes always give the same, so a repeat finds its save.
pub async fn settled(format: Format, bytes: &[u8]) -> Result<Format, Error> {
    let owned = bytes.to_vec();
    tokio::task::spawn_blocking(move || format.settled(&owned))
        .await
        .map_err(|_| Error::Invalid("content could not be checked"))
}

/// Parsing is CPU work on untrusted bytes: off the runtime, and in no
/// transaction.
async fn check(format: Format, bytes: &[u8]) -> Result<(), Error> {
    let owned = bytes.to_vec();
    tokio::task::spawn_blocking(move || format.check(&owned))
        .await
        .map_err(|_| Error::Invalid("content could not be checked"))?
        .map_err(Error::Invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_from_drive_fits_the_log_and_keeps_its_end() {
        assert_eq!(fitting_name(" Plan\u{7}\n.pdf "), "Plan.pdf");
        assert_eq!(fitting_name("\n \t"), "File");
        let long = fitting_name(&format!("{}.docx", "é".repeat(300)));
        assert!(long.len() <= LONGEST_NAME && long.len() > LONGEST_NAME - 3);
        assert!(long.ends_with("é.docx"));
        let odd = fitting_name(&format!("a.{}", "b".repeat(300)));
        assert_eq!(odd.len(), LONGEST_NAME);
    }
}
