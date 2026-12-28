//! The export itself: its manifest, and the archive read piece by piece.
//! `docs/rust-redesign/bridge-export.md` on the bridge's branch is the contract.
use crate::Settings;
use anyhow::{Context as _, anyhow, bail};
use aulora_crypto::{Keyring, Secret};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};
use tokio::sync::mpsc;
use zip::ZipArchive;

pub(super) const MANIFEST: &str = "manifest.json";
/// The only file that the importer reads. The manifest can't name another.
pub(super) const SNAPSHOT: &str = "convex.zip";
const DOCUMENTS: &str = "/documents.jsonl";
pub(super) const STORAGE: &str = "_storage";
const CHUNK: usize = 64 * 1024;
/// Far above what Convex stores in one document.
const MAX_LINE: usize = 32 * 1024 * 1024;
pub(super) const BATCH_ROWS: usize = 500;
const BATCH_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub source: SourceInfo,
    pub freeze: Freeze,
    pub migrations: Migrations,
    pub encryption: Encryption,
    pub identity: Identity,
    pub artifacts: Artifacts,
    pub tables: BTreeMap<String, TableInfo>,
    pub storage: Storage,
    pub external_objects: Vec<Value>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceInfo {
    pub version: String,
    /// Missing in a build that nobody published.
    pub revision: Option<String>,
    pub released: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Freeze {
    pub id: String,
    pub frozen_at: i64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Migrations {
    pub backfills: BTreeMap<String, bool>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Encryption {
    pub active_key_version: String,
    pub registered: Vec<KeyVersion>,
    pub used: Vec<UsedVersion>,
    pub required_secrets: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyVersion {
    pub key_version: String,
    pub provider: String,
    pub kek_id: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsedVersion {
    pub key_version: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Identity {
    pub owners: Vec<String>,
    /// Sign-in methods by provider, such as `credential` or `oidc`.
    pub accounts: BTreeMap<String, u64>,
    /// What 1.x offered beside passwords.
    pub providers: Vec<Provider>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Provider {
    pub id: String,
    pub issuer: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Artifacts {
    pub snapshot: Artifact,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Artifact {
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct TableInfo {
    pub rows: u64,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Storage {
    pub objects: u64,
    pub bytes: u64,
    pub sha256: String,
    /// Accepted by the operator during the export.
    pub missing: Vec<MissingObject>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MissingObject {
    pub table: String,
    pub id: String,
    pub column: String,
}

impl Manifest {
    /// What one table must look like. A table without an entry was never made.
    pub fn rows(&self, table: &str) -> u64 {
        self.tables.get(table).map_or(0, |table| table.rows)
    }
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Reads until the end or a full buffer. `Read` may return less at any time.
fn fill(from: &mut impl Read, buffer: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match from.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

/// The size and digest of whatever is left to read.
pub(super) fn digest(mut from: impl Read) -> std::io::Result<(u64, String)> {
    let (mut hash, mut bytes) = (Sha256::new(), 0u64);
    let mut buffer = vec![0; CHUNK];
    loop {
        let count = fill(&mut from, &mut buffer)?;
        if count == 0 {
            return Ok((bytes, hex(&hash.finalize())));
        }
        hash.update(&buffer[..count]);
        bytes += count as u64;
    }
}

/// `convex.zip`, opened once. Entries are found by name and never unpacked.
pub(super) struct Archive {
    zip: ZipArchive<BufReader<File>>,
    /// Table name to entry.
    pub tables: BTreeMap<String, usize>,
    /// ID of a stored file to entry.
    pub objects: BTreeMap<String, usize>,
}

impl Archive {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let file = File::open(path).with_context(|| format!("can't open {}", path.display()))?;
        let zip = ZipArchive::new(BufReader::new(file))
            .map_err(|e| anyhow!("{SNAPSHOT} is not a readable ZIP archive: {e}"))?;
        if zip.has_duplicate_names() {
            bail!("{SNAPSHOT} holds two entries with one name");
        }
        let (mut tables, mut objects) = (BTreeMap::new(), BTreeMap::new());
        for index in 0..zip.len() {
            let name = match zip.name_for_index(index) {
                Some(name) => name.map_err(|e| anyhow!("{SNAPSHOT} is damaged: {e}"))?,
                None => continue,
            };
            if let Some(table) = name.strip_suffix(DOCUMENTS) {
                tables.insert(table.to_owned(), index);
            } else if let Some(file) = name.strip_prefix("_storage/")
                && !file.is_empty()
                && !file.ends_with(".jsonl")
            {
                let id = file.split('.').next().unwrap_or(file).to_owned();
                if objects.insert(id, index).is_some() {
                    bail!("{SNAPSHOT} holds one stored file twice");
                }
            }
        }
        Ok(Self {
            zip,
            tables,
            objects,
        })
    }

    /// Hands every line of a table that isn't blank to `visit`, with its number
    /// from zero. Returns what the manifest says about a table.
    pub fn read_table(
        &mut self,
        table: &str,
        visit: &mut dyn FnMut(u64, &str) -> anyhow::Result<()>,
    ) -> anyhow::Result<TableInfo> {
        let index = *self
            .tables
            .get(table)
            .ok_or_else(|| anyhow!("table {table} is not in the archive"))?;
        let damaged = |e: &dyn std::fmt::Display| anyhow!("table {table} can't be read: {e}");
        let mut entry = self.zip.by_index(index).map_err(|e| damaged(&e))?;
        let (mut hash, mut bytes, mut rows) = (Sha256::new(), 0u64, 0u64);
        let mut rest: Vec<u8> = Vec::new();
        let mut buffer = vec![0; CHUNK];
        let mut line = |line: &[u8]| -> anyhow::Result<()> {
            let text = String::from_utf8_lossy(line);
            if !text.trim().is_empty() {
                visit(rows, &text)?;
                rows += 1;
            }
            Ok(())
        };
        loop {
            let count = fill(&mut entry, &mut buffer).map_err(|e| damaged(&e))?;
            if count == 0 {
                break;
            }
            hash.update(&buffer[..count]);
            bytes += count as u64;
            let mut chunk = &buffer[..count];
            while let Some(end) = chunk.iter().position(|byte| *byte == b'\n') {
                rest.extend_from_slice(&chunk[..end]);
                line(&rest)?;
                rest.clear();
                chunk = &chunk[end + 1..];
            }
            rest.extend_from_slice(chunk);
            if rest.len() > MAX_LINE {
                bail!("table {table} has a line that is too long");
            }
        }
        line(&rest)?;
        Ok(TableInfo {
            rows,
            bytes,
            sha256: hex(&hash.finalize()),
        })
    }

    /// The sealed bytes of one stored file. `None` if the archive lacks it.
    pub fn object(&mut self, id: &str) -> anyhow::Result<Option<impl Read + '_>> {
        let Some(index) = self.objects.get(id) else {
            return Ok(None);
        };
        let entry = self.zip.by_index(*index);
        entry
            .map(Some)
            .map_err(|e| anyhow!("stored file {id} can't be read: {e}"))
    }
}

/// Some rows of a table, in the order of the export.
pub(super) struct Batch {
    /// The number of each line, and its text.
    pub lines: Vec<(u64, String)>,
}

/// A checked export, with the keys that open it.
pub struct Source {
    path: PathBuf,
    pub(super) digest: String,
    pub(super) manifest: Manifest,
    pub(super) keys: Arc<Keyring>,
    pub(super) auth_secret: Option<Secret>,
    pub(super) settings: Settings,
    objects: Mutex<Archive>,
}

impl Source {
    pub(super) fn new(
        directory: &Path,
        digest: String,
        manifest: Manifest,
        keys: Arc<Keyring>,
        settings: Settings,
    ) -> anyhow::Result<Self> {
        let path = directory.join(SNAPSHOT);
        Ok(Self {
            objects: Mutex::new(Archive::open(&path)?),
            path,
            digest,
            manifest,
            keys,
            auth_secret: settings.env.get("BETTER_AUTH_SECRET").map(Secret::from),
            settings,
        })
    }

    pub(super) fn replace_keys(self, keys: Arc<Keyring>) -> Self {
        Self { keys, ..self }
    }

    /// Copies the sealed bytes of a stored file and returns their number, or
    /// `None` if the export lost it. It blocks, so call it from a blocking
    /// thread. One copy runs at a time.
    pub fn copy_object(&self, id: &str, to: &mut dyn Write) -> anyhow::Result<Option<u64>> {
        let mut archive = self.objects.lock().unwrap_or_else(PoisonError::into_inner);
        match archive.object(id)? {
            Some(mut object) => Ok(Some(std::io::copy(&mut object, to)?)),
            None => Ok(None),
        }
    }

    /// Reads a table on a thread of its own, from line `skip`, in batches of `rows`. The
    /// digest is checked again, so a changed archive ends in an error.
    pub(super) fn batches(
        &self,
        table: &str,
        skip: u64,
        rows: usize,
    ) -> mpsc::Receiver<anyhow::Result<Batch>> {
        let (send, receive) = mpsc::channel(2);
        let expected = self.manifest.tables.get(table).cloned();
        let (path, table) = (self.path.clone(), table.to_owned());
        tokio::task::spawn_blocking(move || {
            let result = read_batches(&path, &table, skip, rows, expected, &send);
            if let Err(e) = result {
                // The reader may be gone already, and then nobody needs this.
                drop(send.blocking_send(Err(e)));
            }
        });
        receive
    }
}

fn read_batches(
    path: &Path,
    table: &str,
    skip: u64,
    rows: usize,
    expected: Option<TableInfo>,
    send: &mpsc::Sender<anyhow::Result<Batch>>,
) -> anyhow::Result<()> {
    let Some(expected) = expected else {
        return Ok(());
    };
    let mut archive = Archive::open(path)?;
    if expected.rows == 0 && !archive.tables.contains_key(table) {
        return Ok(());
    }
    let gone = || anyhow!("the reader stopped");
    let (mut lines, mut size) = (Vec::new(), 0);
    let found = archive.read_table(table, &mut |number, text| {
        if number < skip {
            return Ok(());
        }
        size += text.len();
        lines.push((number, text.to_owned()));
        if lines.len() == rows || size >= BATCH_BYTES {
            let batch = Batch {
                lines: std::mem::take(&mut lines),
            };
            size = 0;
            send.blocking_send(Ok(batch)).map_err(|_| gone())?;
        }
        Ok(())
    })?;
    if found != expected {
        bail!("table {table} changed after the import checked it. Copy the export again");
    }
    if !lines.is_empty() {
        send.blocking_send(Ok(Batch { lines }))
            .map_err(|_| gone())?;
    }
    Ok(())
}
