//! Copies a stored file of 1.x without ever holding all of it.
//!
//! 1.x sealed a file with one tag at its end. So the export is read twice: the first
//! time to check its digest and that tag, and the second time to open it. What comes out
//! is sealed again in parts, as an upload is, so that a large file can be served later
//! without holding it either.
use super::{
    content,
    storage::{Fault, Storage},
    store,
};
use crate::{
    Error, Result,
    import::{Source, Target},
};
use anyhow::{anyhow, ensure};
use aulora_api::{
    Id,
    attachments::{PART, Variant},
};
use aulora_crypto::{Context, FileHead, Keyring, WholeOpener, WholeVerifier};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Write},
    sync::Arc,
    time::Duration,
};
use tokio::{sync::mpsc, task::JoinHandle};

/// How long to wait before each try to store a part.
const PAUSES: [u64; 5] = [0, 1, 5, 15, 30];

/// One stored file, and what it becomes.
#[derive(Clone)]
pub(super) struct Wanted {
    pub storage: String,
    /// From the export's list of stored files.
    pub sha256: [u8; 32],
    pub attachment: Id,
    pub variant: Variant,
    /// What the seal is bound to. None if 1.x never sealed it.
    pub record: Option<String>,
}

pub(super) enum Found {
    Whole {
        size: u64,
        detected: Option<&'static str>,
    },
    /// These are the bytes of 1.x, and its own key doesn't open them.
    Damaged,
}

type CryptoError = aulora_crypto::Error;

/// Whether this says something about the key, and not about the file.
fn about_the_key(e: &CryptoError) -> bool {
    matches!(
        e,
        CryptoError::UnknownVersion(_)
            | CryptoError::NotConfigured(_)
            | CryptoError::KeyUnavailable { .. }
            | CryptoError::WrongKey(_)
            | CryptoError::Unproven(_)
            | CryptoError::Unauthentic {
                key_proven: false,
                ..
            }
    )
}

enum Seal {
    /// 1.x left it open.
    None,
    /// The clear start of the file, as far as it has come.
    Head(Vec<u8>),
    Body(Box<WholeVerifier>),
    Broken(CryptoError),
}

/// The first reading.
struct First {
    keys: Arc<Keyring>,
    context: Option<Context>,
    hash: Sha256,
    /// Where the content starts.
    start: usize,
    seal: Seal,
}

impl First {
    fn new(keys: Arc<Keyring>, record: Option<&str>) -> Self {
        Self {
            keys,
            context: record.map(Context::file),
            hash: Sha256::new(),
            start: 0,
            seal: match record {
                Some(_) => Seal::Head(Vec::new()),
                None => Seal::None,
            },
        }
    }

    /// Looks at the start once enough of it is here.
    fn head(&mut self, head: &[u8]) -> Result<Option<WholeVerifier>, CryptoError> {
        let Some((found, start)) = FileHead::parse(head)? else {
            return Ok(None);
        };
        let (FileHead::Whole(found), Some(context)) = (found, &self.context) else {
            // 1.x never wrote the newer form.
            return Err(CryptoError::UnknownFormat);
        };
        let mut verifier = WholeVerifier::new(&self.keys, context, &found)?;
        verifier.update(&head[start..])?;
        self.start = start;
        Ok(Some(verifier))
    }

    fn finish(self) -> ([u8; 32], Result<Option<WholeOpener>, CryptoError>) {
        let opener = match self.seal {
            Seal::None => Ok(None),
            Seal::Head(_) => Err(CryptoError::Truncated),
            Seal::Body(verifier) => verifier.finish().map(Some),
            Seal::Broken(e) => Err(e),
        };
        (self.hash.finalize().into(), opener)
    }
}

impl Write for First {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.hash.update(bytes);
        self.seal = match std::mem::replace(&mut self.seal, Seal::None) {
            Seal::Head(mut head) => {
                head.extend_from_slice(bytes);
                match self.head(&head) {
                    Ok(None) => Seal::Head(head),
                    Ok(Some(verifier)) => Seal::Body(Box::new(verifier)),
                    Err(e) => Seal::Broken(e),
                }
            }
            Seal::Body(mut verifier) => match verifier.update(bytes) {
                Ok(()) => Seal::Body(verifier),
                Err(e) => Seal::Broken(e),
            },
            other => other,
        };
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The second reading. It gives the content away in parts.
struct Second {
    skip: usize,
    opener: Option<WholeOpener>,
    /// Only for what wasn't sealed. The opener checks the rest by itself.
    hash: Sha256,
    content: Vec<u8>,
    parts: mpsc::Sender<Vec<u8>>,
}

impl Second {
    fn give(&mut self, all: bool) -> io::Result<()> {
        let part = PART as usize;
        while self.content.len() >= part || (all && !self.content.is_empty()) {
            let rest = self.content.split_off(part.min(self.content.len()));
            let ready = std::mem::replace(&mut self.content, rest);
            let gone = |_| io::Error::other("nobody wants the rest");
            self.parts.blocking_send(ready).map_err(gone)?;
        }
        Ok(())
    }

    fn finish(mut self) -> anyhow::Result<[u8; 32]> {
        if let Some(opener) = self.opener.take() {
            opener.finish(&mut self.content)?;
        }
        self.give(true)?;
        Ok(self.hash.finalize().into())
    }
}

impl Write for Second {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let skipped = self.skip.min(bytes.len());
        self.skip -= skipped;
        let rest = &bytes[skipped..];
        match &mut self.opener {
            Some(opener) => opener
                .update(rest, &mut self.content)
                .map_err(io::Error::other)?,
            None => {
                self.hash.update(rest);
                self.content.extend_from_slice(rest);
            }
        }
        self.give(false)?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Reads a file on this thread, which may block. Says whether it is whole.
fn read(
    source: &Source,
    keys: Arc<Keyring>,
    wanted: &Wanted,
    parts: mpsc::Sender<Vec<u8>>,
) -> anyhow::Result<bool> {
    let id = &wanted.storage;
    let changed = || {
        anyhow!("the stored file {id} changed after the import checked it. Copy the export again")
    };
    let mut first = First::new(keys, wanted.record.as_deref());
    source.copy_object(id, &mut first)?.ok_or_else(changed)?;
    let start = first.start;
    let (sha256, opener) = first.finish();
    ensure!(sha256 == wanted.sha256, changed());
    let opener = match opener {
        Ok(opener) => opener,
        Err(e) if about_the_key(&e) => return Err(e.into()),
        Err(_) => return Ok(false),
    };
    let bare = opener.is_none();
    let mut second = Second {
        skip: start,
        opener,
        hash: Sha256::new(),
        content: Vec::new(),
        parts,
    };
    source.copy_object(id, &mut second)?.ok_or_else(changed)?;
    let sha256 = second.finish()?;
    ensure!(!bare || sha256 == wanted.sha256, changed());
    Ok(true)
}

/// Starts to read a file. At most two parts of it are ready and not taken.
fn start(
    to: &Target,
    wanted: &Wanted,
) -> (mpsc::Receiver<Vec<u8>>, JoinHandle<anyhow::Result<bool>>) {
    let (send, receive) = mpsc::channel(1);
    let (source, keys, wanted) = (to.source(), to.keys(), wanted.clone());
    let reading = tokio::task::spawn_blocking(move || read(&source, keys, &wanted, send));
    (receive, reading)
}

/// The same for the same part in every run on this database, and for nothing else.
fn name(salt: &str, wanted: &Wanted, index: i32) -> String {
    let text = format!(
        "{salt}\n{}\n{}\n{}\n{index}",
        wanted.storage,
        wanted.attachment,
        wanted.variant.as_str()
    );
    let digest = Sha256::digest(text);
    let name: String = digest[..20].iter().map(|b| format!("{b:02x}")).collect();
    format!("a/{name}")
}

async fn put(storage: &Storage, key: &str, sealed: &[u8]) -> Result<()> {
    for pause in PAUSES {
        tokio::time::sleep(Duration::from_secs(pause)).await;
        let mut done = storage.put(key, sealed.to_vec()).await;
        if done == Err(Fault::Exists) {
            // From a run that ended here, or whose answer was lost. No row names it, and
            // its seal is another one.
            let _ = storage.delete(key).await;
            done = storage.put(key, sealed.to_vec()).await;
        }
        if done.is_ok() {
            return Ok(());
        }
    }
    Err(Fault::Failed.into())
}

/// Stores a file as the parts of an attachment. The caller's transaction names them.
pub(super) async fn copy(to: &mut Target, storage: &Storage, wanted: &Wanted) -> Result<Found> {
    let (mut parts, reading) = start(to, wanted);
    let kept = keep(to, storage, wanted, &mut parts).await?;
    // Only this says that all of it came. An error undoes the rows.
    let whole = reading.await.map_err(anyhow::Error::from)??;
    Ok(if whole { kept } else { Found::Damaged })
}

/// All of a stored file that 1.x didn't seal, if it isn't larger than `most`.
pub(super) async fn small(
    to: &mut Target,
    wanted: &Wanted,
    most: usize,
) -> Result<Option<Vec<u8>>> {
    let (mut parts, reading) = start(to, wanted);
    let mut content = Vec::new();
    while let Some(part) = parts.recv().await {
        if content.len() + part.len() > most {
            return Ok(None);
        }
        content.extend_from_slice(&part);
    }
    let whole = reading.await.map_err(anyhow::Error::from)??;
    Ok(whole.then_some(content))
}

/// Stores something else in the place of a file, such as a picture made of it.
pub(super) async fn replace(
    to: &mut Target,
    storage: &Storage,
    wanted: &Wanted,
    content: &[u8],
) -> Result<Found> {
    let pieces = content.chunks(PART as usize);
    let (send, mut parts) = mpsc::channel(pieces.len().max(1));
    for piece in pieces {
        send.try_send(piece.to_vec()).map_err(anyhow::Error::from)?;
    }
    drop(send);
    keep(to, storage, wanted, &mut parts).await
}

async fn keep(
    to: &mut Target,
    storage: &Storage,
    wanted: &Wanted,
    parts: &mut mpsc::Receiver<Vec<u8>>,
) -> Result<Found> {
    let salt: String = sqlx::query_scalar("SELECT salt FROM attachment_import_name")
        .fetch_one(to.db())
        .await?;
    let now = to.now();
    let (id, variant) = (wanted.attachment.as_str(), wanted.variant.as_str());
    let (mut size, mut detected, mut index) = (0, None, 0i32);
    while let Some(part) = parts.recv().await {
        if index == 0 {
            detected = content::detect(&part);
        }
        let length = part.len() as i64;
        let record = format!("{id}:{variant}:{index}");
        let (keys, context) = (to.keys(), Context::file(record.clone()));
        let sealed = tokio::task::spawn_blocking(move || keys.seal_bytes(&context, &part));
        let sealed = sealed.await.map_err(anyhow::Error::from)?;
        let sealed = sealed.map_err(anyhow::Error::from)?;
        let key = name(&salt, wanted, index);
        put(storage, &key, &sealed).await?;
        sqlx::query(
            "INSERT INTO attachment_objects (key, record, size, state, sha256, bytes, changed_at,
                key_version) VALUES ($1, $2, $3, 'stored', $4, $5, $6, $7)",
        )
        .bind(&key)
        .bind(&record)
        .bind(length)
        .bind(Sha256::digest(&sealed).to_vec())
        .bind(sealed.len() as i64)
        .bind(now)
        .bind(super::reseal::version(&sealed))
        .execute(to.db())
        .await?;
        sqlx::query("INSERT INTO attachment_parts VALUES ($1, $2, $3, $4)")
            .bind(id)
            .bind(variant)
            .bind(index)
            .bind(&key)
            .execute(to.db())
            .await?;
        size += length;
        index += 1;
    }
    Ok(Found::Whole {
        size: size.unsigned_abs(),
        detected,
    })
}

const CHANGED: &str = "a part of its content was changed";

/// A stored part, or what is wrong with it.
async fn opened(
    to: &mut Target,
    storage: &Storage,
    part: store::Part,
) -> Result<Result<Vec<u8>, &'static str>> {
    let bytes = usize::try_from(part.bytes).unwrap_or_default();
    let sealed = match storage.get(&part.key, bytes).await {
        Ok(Some(sealed)) => sealed,
        Ok(None) => return Ok(Err("a part of its content isn't in the storage")),
        Err(Fault::TooLarge) => return Ok(Err(CHANGED)),
        // The storage failed, which says nothing about the file.
        Err(e) => return Err(e.into()),
    };
    let digest: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT sha256 FROM attachment_objects WHERE key = $1")
            .bind(&part.key)
            .fetch_one(to.db())
            .await?;
    if digest.as_deref() != Some(&Sha256::digest(&sealed)[..]) {
        return Ok(Err(CHANGED));
    }
    let (keys, context) = (to.keys(), Context::file(part.record));
    let content = tokio::task::spawn_blocking(move || keys.open_bytes(&context, &sealed));
    let content = content.await.map_err(anyhow::Error::from)?;
    Ok(content.map_err(|_| CHANGED))
}

/// A drawing isn't in the export. So this looks whether the SVG is, and whether what was
/// made of it is there as it was stored.
async fn drawn(
    to: &mut Target,
    storage: &Storage,
    wanted: &Wanted,
    stored: Vec<store::Part>,
) -> Result<Option<&'static str>> {
    let (mut parts, reading) = start(to, wanted);
    while parts.recv().await.is_some() {}
    let whole = reading.await.map_err(anyhow::Error::from)??;
    let (mut size, mut picture) = (0, false);
    for (index, part) in stored.into_iter().enumerate() {
        size += part.size;
        match opened(to, storage, part).await? {
            Ok(content) if index == 0 => {
                picture = content::detect(&content) == Some("image/png");
            }
            Ok(_) => {}
            Err(what) => return Ok(Some(what)),
        }
    }
    let recorded: Option<i64> = sqlx::query_scalar("SELECT size FROM attachments WHERE id = $1")
        .bind(wanted.attachment.as_str())
        .fetch_optional(to.db())
        .await?;
    let same = whole && picture && recorded == Some(size);
    Ok((!same).then_some("the picture that was drawn of it isn't there"))
}

/// Reads the export and the bucket side by side. Says what is different, if anything.
pub(super) async fn compare(
    to: &mut Target,
    storage: &Storage,
    wanted: &Wanted,
    state: &str,
) -> Result<Option<&'static str>> {
    let stored = store::parts(to.db(), &wanted.attachment, wanted.variant).await?;
    if state == "drawn" {
        return drawn(to, storage, wanted, stored).await;
    }
    let (mut parts, reading) = start(to, wanted);
    let mut stored = stored.into_iter();
    let mut size = 0;
    while let Some(expected) = parts.recv().await {
        let Some(part) = stored.next() else {
            return Ok(Some("a part of its content is missing"));
        };
        size += part.size;
        match opened(to, storage, part).await? {
            Ok(content) if content == expected => {}
            Ok(_) => return Ok(Some(CHANGED)),
            Err(what) => return Ok(Some(what)),
        }
    }
    let whole = reading.await.map_err(anyhow::Error::from)??;
    if stored.next().is_some() || whole != (state == "copied") {
        return Ok(Some("its content isn't the same"));
    }
    let column: Option<i64> = match wanted.variant {
        Variant::Original => {
            sqlx::query_scalar("SELECT size FROM attachments WHERE id = $1")
                .bind(wanted.attachment.as_str())
                .fetch_optional(to.db())
                .await?
        }
        Variant::Thumbnail => {
            sqlx::query_scalar("SELECT coalesce(thumbnail_size, 0) FROM attachments WHERE id = $1")
                .bind(wanted.attachment.as_str())
                .fetch_optional(to.db())
                .await?
        }
    };
    if whole && column != Some(size) {
        return Ok(Some("it has another size"));
    }
    Ok(None)
}

/// Whether the storage can be used, before anything is written.
pub(crate) async fn problem(settings: &crate::Settings) -> Option<String> {
    let missing: Vec<&str> = ["S3_ENDPOINT_URL", "S3_ACCESS_KEY", "S3_SECRET_KEY"]
        .into_iter()
        .filter(|name| settings.env.get(name).is_none())
        .collect();
    if !missing.is_empty() {
        let missing = missing.join(", ");
        return Some(format!(
            "the export has stored files, and {missing} isn't set. Set up the file storage first"
        ));
    }
    let listed = match Storage::new(settings) {
        Ok(storage) => storage.list("aulora-import/").await.map_err(Error::from),
        Err(e) => Err(e),
    };
    listed.err().map(|_| {
        "the export has stored files, and the file storage at S3_ENDPOINT_URL doesn't answer or \
         has no bucket S3_BUCKET"
            .into()
    })
}
