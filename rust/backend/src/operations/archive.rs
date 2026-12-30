//! What a backup looks like on disk and off site.
//!
//! ```text
//! runs/20261228T030000Z/postgres.dump
//! runs/20261228T030000Z/vault.tar        only with the bundled Vault, see `vault.rs`
//! runs/20261228T030000Z/manifest.json    written last, so it marks a whole run
//! objects/ab/abcd…                       each stored file once, by its SHA-256
//! ```
//!
//! Off site the same stands in a place for each server, see `off_site.rs`.
use super::{
    store::{Digested, digest_file},
    vault,
};
use anyhow::{Context, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub(super) const FORMAT: u32 = 1;
const HOUR_MS: i64 = 60 * 60 * 1000;
const DAY_MS: i64 = 24 * HOUR_MS;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Manifest {
    pub format: u32,
    pub name: String,
    pub created_at: i64,
    pub server_version: String,
    pub origin: String,
    /// Whose backup it is. The ID outlives a restore and an import, and an empty server has
    /// none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// The newest migration of the database.
    pub migration: i64,
    /// A digest of all its migrations, see `installation::fingerprint`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<String>,
    pub dump: File,
    /// The storage of the bundled Vault, from after the dump. It is closed, and holds the root
    /// key that the data needs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault: Option<File>,
    /// A key that the data needs is in the bundled Vault, and its storage couldn't be copied. So
    /// this backup can be read only for as long as that Vault is there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub without_vault: bool,
    /// Every object of the bucket by its key.
    pub objects: BTreeMap<String, Object>,
    /// Objects that the database names and the bucket didn't have.
    pub missing: Vec<String>,
    /// Objects whose bytes weren't the ones that the database recorded.
    #[serde(default)]
    pub altered: Vec<String>,
    /// Which keys a restore needs. Never the keys themselves.
    pub keys: Vec<Key>,
}

impl Manifest {
    /// Whether anything in it was sealed with a key that is in a Vault.
    pub fn needs_vault(&self) -> bool {
        let mut used = self.keys.iter().filter(|key| key.status != "pending");
        used.any(|key| key.provider == "vault")
    }

    /// The files that the backup doesn't have as the database knows them.
    pub fn lost(&self) -> BTreeSet<&str> {
        let lost = self.missing.iter().chain(&self.altered);
        lost.map(String::as_str).collect()
    }

    /// What it takes by itself. Several keys can share one file.
    pub fn bytes(&self) -> u64 {
        let objects = self.objects.values();
        let sizes: BTreeMap<&str, u64> = objects
            .map(|object| (object.sha256.as_str(), object.bytes))
            .collect();
        self.dump.bytes + sizes.values().sum::<u64>()
    }

    /// Fails if it can't be the manifest of this run.
    pub fn of(self, name: &str) -> anyhow::Result<Self> {
        ensure!(
            self.format == FORMAT,
            "backup {name} was written by a newer version"
        );
        let mut digests = self.objects.values().map(|object| &object.sha256);
        let sound = self.name == name && digests.all(|sha256| is_digest(sha256));
        ensure!(sound, "backup {name} is damaged");
        Ok(self)
    }

    /// Whether both are of the same run, however damaged one of them is.
    pub fn is_same_run(&self, other: &Self) -> bool {
        self.name == other.name
            && self.created_at == other.created_at
            && self.workspace == other.workspace
            && self.origin == other.origin
    }
}

/// What retention has to know about a run.
#[derive(Clone, Debug, Default)]
pub(super) struct Run {
    pub name: String,
    /// Whether this server made it. Several may share a store.
    pub ours: bool,
    /// With all that somebody needs to open it on another machine.
    pub readable: bool,
    /// Also without lost files.
    pub whole: bool,
    /// `auloractl rollback` needs it.
    pub pinned: bool,
}

/// The part of a manifest that says so, without its long list of files.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Head {
    #[serde(default)]
    workspace: Option<String>,
    #[serde(default)]
    without_vault: bool,
    missing: Vec<String>,
    #[serde(default)]
    altered: Vec<String>,
}

impl Run {
    /// Fails for a manifest that can't be read.
    pub fn read(
        name: &str,
        manifest: impl std::io::Read,
        workspace: Option<&str>,
        pinned: bool,
    ) -> anyhow::Result<Self> {
        let head: Head = serde_json::from_reader(std::io::BufReader::new(manifest))?;
        Ok(Self {
            name: name.into(),
            ours: workspace.is_some() && head.workspace.as_deref() == workspace,
            readable: !head.without_vault,
            whole: !head.without_vault && head.missing.is_empty() && head.altered.is_empty(),
            pinned,
        })
    }
}

/// Which runs may go. What stays: every run of somebody else, every pinned one, the newest
/// `keep` whole ones, the newest whole one of each of the last `keep` days that have any, so
/// that many backups on one day don't push out the days before, and the newest `keep` of
/// those that lost files, if nothing whole came after them. Those that nobody could open on
/// another machine count last: they push out nothing, and the newest `keep` stay until a better
/// one follows.
pub(super) fn surplus(runs: &[Run], keep: usize) -> Vec<String> {
    let mut runs: Vec<&Run> = runs.iter().filter(|run| run.ours && !run.pinned).collect();
    runs.sort_by(|a, b| b.name.cmp(&a.name));
    let (mut whole, mut lossy, mut closed, mut days) = (0, 0, 0, BTreeSet::new());
    let goes = |run: &&Run| {
        if run.whole {
            whole += 1;
            let of_its_day = days.len() < keep && days.insert(run.name[..8].to_owned());
            whole > keep && !of_its_day
        } else if run.readable {
            lossy += 1;
            whole > 0 || lossy > keep
        } else {
            closed += 1;
            whole + lossy > 0 || closed > keep
        }
    };
    let gone = runs.into_iter().filter(goes);
    gone.map(|run| run.name.clone()).collect()
}

/// Beside the manifest of a run that retention leaves alone.
pub(super) const PIN: &str = "pinned";
/// So much stays free, because the database is often on the same disk.
pub(super) const SPARE: u64 = 100 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct File {
    pub sha256: String,
    pub bytes: u64,
}

impl From<Digested> for File {
    fn from(from: Digested) -> Self {
        Self {
            sha256: from.sha256,
            bytes: from.bytes,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Object {
    pub sha256: String,
    pub bytes: u64,
    /// Whether the database names it. Others are uploads that never finished.
    pub referenced: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Key {
    pub version: String,
    pub provider: String,
    pub id: String,
    pub status: String,
}

#[derive(Clone, Debug)]
pub(super) struct Archive(PathBuf);

impl Archive {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self(root.into())
    }
    pub fn runs(&self) -> PathBuf {
        self.0.join("runs")
    }
    pub fn run(&self, name: &str) -> PathBuf {
        self.runs().join(name)
    }
    /// The digest is hexadecimal here, because it was computed or checked.
    pub fn object(&self, sha256: &str) -> PathBuf {
        self.0.join(object_path(sha256))
    }

    /// Whole runs, oldest first.
    pub fn names(&self) -> anyhow::Result<Vec<String>> {
        let mut names = Vec::new();
        let entries = match std::fs::read_dir(self.runs()) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(names),
            Err(e) => return Err(e).context("the backup folder can't be read"),
        };
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_name(&name) && entry.path().join("manifest.json").is_file() {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }

    pub fn pinned(&self, name: &str) -> bool {
        self.run(name).join(PIN).exists()
    }

    /// Pins these runs and no others.
    pub fn pin(&self, names: &[&str]) -> anyhow::Result<()> {
        for name in self.names()? {
            let file = self.run(&name).join(PIN);
            if names.contains(&name.as_str()) {
                std::fs::write(file, "")?;
            } else if file.exists() {
                std::fs::remove_file(file)?;
            }
        }
        Ok(())
    }

    /// What all backups take together, and what is free on their disk.
    pub fn space(&self) -> anyhow::Result<(u64, Option<u64>)> {
        let (mut bytes, mut folders) = (0, vec![self.runs(), self.0.join("objects")]);
        while let Some(folder) = folders.pop() {
            let Ok(entries) = std::fs::read_dir(folder) else {
                continue;
            };
            for entry in entries {
                let entry = entry?;
                let meta = entry.metadata()?;
                if meta.is_dir() {
                    folders.push(entry.path());
                } else {
                    bytes += meta.len();
                }
            }
        }
        Ok((bytes, free(&self.0)))
    }

    /// Fails if so much more doesn't fit on the disk. A full one would stop the database too.
    pub fn room(&self, bytes: u64) -> anyhow::Result<()> {
        let mb = |bytes: u64| bytes.div_ceil(1024 * 1024);
        if let Some(free) = free(&self.0) {
            ensure!(
                free >= bytes.saturating_add(SPARE),
                "there isn't enough room for this backup. It needs about {} MB more, and {} MB \
                 are free. Lower BACKUP_RETENTION, or put BACKUP_PATH on a larger disk",
                mb(bytes),
                mb(free)
            );
        }
        Ok(())
    }

    pub fn manifest(&self, name: &str) -> anyhow::Result<Manifest> {
        ensure!(is_name(name), "a backup is named like 20261228T030000Z");
        let path = self.run(name).join("manifest.json");
        let file =
            std::fs::File::open(&path).with_context(|| format!("there is no backup {name}"))?;
        let manifest: Manifest = serde_json::from_reader(std::io::BufReader::new(file))
            .with_context(|| format!("backup {name} is damaged"))?;
        manifest.of(name)
    }

    /// The storage of Vault in this run, which is small.
    pub async fn vault(&self, manifest: &Manifest) -> anyhow::Result<Vec<u8>> {
        let name = &manifest.name;
        let file = manifest.vault.as_ref();
        let file = file.with_context(|| format!("backup {name} doesn't have Vault's storage"))?;
        let path = self.run(name).join(vault::FILE);
        ensure!(
            holds(&path, &file.sha256, file.bytes).await?,
            "Vault's storage in backup {name} is missing or altered"
        );
        Ok(tokio::fs::read(path).await?)
    }

    /// Reads every byte again. Returns what is missing or altered.
    pub async fn damage(&self, manifest: &Manifest) -> anyhow::Result<Vec<String>> {
        let mut damage = Vec::new();
        let dump = self.run(&manifest.name).join("postgres.dump");
        if !holds(&dump, &manifest.dump.sha256, manifest.dump.bytes).await? {
            damage.push("the database dump is missing or altered".into());
        }
        if manifest.vault.is_some() && self.vault(manifest).await.is_err() {
            damage.push("the storage of Vault is missing or altered".into());
        }
        // Several keys can share one file.
        let mut checked: BTreeMap<&str, bool> = BTreeMap::new();
        for (key, object) in &manifest.objects {
            let good = match checked.get(object.sha256.as_str()) {
                Some(good) => *good,
                None => {
                    let path = self.object(&object.sha256);
                    let good = holds(&path, &object.sha256, object.bytes).await?;
                    checked.insert(&object.sha256, good);
                    good
                }
            };
            if !good {
                damage.push(format!("the stored file {key} is missing or altered"));
            }
        }
        Ok(damage)
    }

    /// Removes what crashed runs left behind. Only the holder of the backup lock may call it.
    pub fn sweep(&self) -> anyhow::Result<()> {
        let whole = self.names()?;
        let entries = match std::fs::read_dir(self.runs()) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            entries => entries?,
        };
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if !whole.contains(&name) && (is_name(&name) || name.ends_with(".partial")) {
                std::fs::remove_dir_all(entry.path())?;
            }
        }
        Ok(())
    }

    /// Removes this server's [`surplus`] and every stored file that no remaining run names.
    /// Only the holder of the backup lock may call it.
    pub fn prune(&self, keep: usize, workspace: Option<&str>) -> anyhow::Result<Vec<String>> {
        let mut names = self.names()?;
        let mut runs = Vec::new();
        for name in &names {
            let pinned = self.pinned(name);
            let file = std::fs::File::open(self.run(name).join("manifest.json"))?;
            // One that can't be read is hardly whole, and nobody else writes here.
            let run = Run::read(name, file, workspace, pinned).unwrap_or_else(|_| Run {
                name: name.clone(),
                ours: workspace.is_some(),
                readable: false,
                whole: false,
                pinned,
            });
            runs.push(run);
        }
        let old = surplus(&runs, keep);
        names.retain(|name| !old.contains(name));
        for name in &old {
            // The manifest goes first, so that half a run never looks whole.
            std::fs::remove_file(self.run(name).join("manifest.json"))?;
            std::fs::remove_dir_all(self.run(name))?;
        }
        // With an unreadable manifest nobody knows what is still needed.
        let mut wanted = Some(BTreeSet::new());
        for name in &names {
            match self.manifest(name) {
                Ok(manifest) => {
                    if let Some(wanted) = &mut wanted {
                        let objects = manifest.objects.into_values();
                        wanted.extend(objects.map(|object| object.sha256));
                    }
                }
                Err(e) => {
                    eprintln!("{e:#}. No stored file is removed while it stays");
                    wanted = None;
                }
            }
        }
        self.sweep()?;
        let folders = std::fs::read_dir(self.0.join("objects"));
        let (Some(wanted), Ok(folders)) = (wanted, folders) else {
            return Ok(old);
        };
        for folder in folders {
            for entry in std::fs::read_dir(folder?.path())? {
                let entry = entry?;
                if !wanted.contains(&*entry.file_name().to_string_lossy()) {
                    std::fs::remove_file(entry.path())?;
                }
            }
        }
        Ok(old)
    }
}

/// Free bytes on the disk of this folder, where the system can tell.
fn free(folder: &Path) -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let disk = rustix::fs::statvfs(folder).ok()?;
        Some(disk.f_bavail.saturating_mul(disk.f_frsize))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = folder;
        None
    }
}

pub(super) fn object_path(sha256: &str) -> String {
    format!("objects/{}/{sha256}", &sha256[..2])
}

/// Whether today is the day on which the second copy of this file is read back. Each has one
/// in thirty, so that damage there is found within a month without paying for all of it each
/// night.
pub(super) fn looks_at(now: i64, sha256: &str) -> bool {
    let part = i64::from_str_radix(&sha256[..2], 16).unwrap_or(0);
    part % 30 == now.div_euclid(DAY_MS) % 30
}

pub(super) fn is_digest(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(super) async fn holds(path: &Path, sha256: &str, bytes: u64) -> anyhow::Result<bool> {
    match std::fs::metadata(path) {
        Ok(meta) if meta.len() == bytes => Ok(digest_file(path).await?.sha256 == sha256),
        Ok(_) => Ok(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// `20261228T030000Z`, so that names sort by time.
pub(super) fn is_name(text: &str) -> bool {
    text.len() == 16
        && text.bytes().enumerate().all(|(i, byte)| match i {
            8 => byte == b'T',
            15 => byte == b'Z',
            _ => byte.is_ascii_digit(),
        })
}

pub(super) fn name(now: i64) -> String {
    let (days, ms) = (now.div_euclid(DAY_MS), now.rem_euclid(DAY_MS));
    // Days to a date in the Gregorian calendar, by eras of 400 years.
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day = shifted.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let of_year = day - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let date = of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    let seconds = ms / 1000;
    format!(
        "{year:04}{month:02}{date:02}T{:02}{:02}{:02}Z",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// The last time that the nightly backup was due.
pub(super) fn due(now: i64, hour: i64) -> i64 {
    let today = now.div_euclid(DAY_MS) * DAY_MS + hour * HOUR_MS;
    if today <= now { today } else { today - DAY_MS }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_times_and_sort() {
        assert_eq!(name(0), "19700101T000000Z");
        assert_eq!(name(951_782_400_000), "20000229T000000Z");
        assert_eq!(name(1_798_426_799_999), "20261228T025959Z");
        assert_eq!(name(1_830_297_600_000), "20280101T000000Z");
        assert!(is_name(&name(1_798_426_799_999)));
        for bad in [
            "../../etc/passwd",
            "20261228T025959",
            "20261228T025959Z.partial",
        ] {
            assert!(!is_name(bad), "{bad}");
        }
    }

    #[test]
    fn every_second_copy_is_read_once_in_thirty_days() {
        for part in 0..=255 {
            let digest = format!("{part:02x}{:062}", 0);
            let days = (20_000..20_030).filter(|day| looks_at(day * DAY_MS, &digest));
            assert_eq!(days.count(), 1, "{digest}");
        }
    }

    #[test]
    fn a_missed_night_is_still_due() {
        let day = 20_000 * DAY_MS;
        assert_eq!(due(day + 3 * HOUR_MS, 3), day + 3 * HOUR_MS);
        assert_eq!(due(day + 23 * HOUR_MS, 3), day + 3 * HOUR_MS);
        assert_eq!(due(day + 3 * HOUR_MS - 1, 3), day - 21 * HOUR_MS);
    }

    fn folder() -> PathBuf {
        let path = std::env::temp_dir().join(format!("aulora-{:032x}", rand::random::<u128>()));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    async fn write(archive: &Archive, name: &str, files: &[(&str, &[u8])]) -> Manifest {
        std::fs::create_dir_all(archive.run(name)).unwrap();
        let dump = archive.run(name).join("postgres.dump");
        std::fs::write(&dump, name).unwrap();
        let mut objects = BTreeMap::new();
        for (key, bytes) in files {
            let file = archive.run(name).join("new");
            std::fs::write(&file, bytes).unwrap();
            let digest = digest_file(&file).await.unwrap();
            let to = archive.object(&digest.sha256);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::rename(file, to).unwrap();
            objects.insert(
                key.to_string(),
                Object {
                    sha256: digest.sha256,
                    bytes: digest.bytes,
                    referenced: true,
                },
            );
        }
        let manifest = Manifest {
            format: FORMAT,
            name: name.into(),
            created_at: 0,
            server_version: "2.0.0".into(),
            origin: "https://team.example".into(),
            workspace: Some("ours".into()),
            migration: 1601,
            shape: None,
            dump: digest_file(&dump).await.unwrap().into(),
            vault: None,
            without_vault: false,
            objects,
            missing: vec![],
            altered: vec![],
            keys: vec![],
        };
        let text = serde_json::to_vec(&manifest).unwrap();
        std::fs::write(archive.run(name).join("manifest.json"), text).unwrap();
        manifest
    }

    #[tokio::test]
    async fn only_a_key_in_vault_that_was_used_needs_it() {
        let root = folder();
        let mut manifest = write(&Archive::new(&root), "20261228T030000Z", &[]).await;
        assert!(!manifest.needs_vault());
        for (provider, status, needs) in [
            ("local", "active", false),
            ("aws-kms", "active", false),
            ("vault", "pending", false),
            ("vault", "retired", true),
            ("vault", "active", true),
        ] {
            let key = |version: &str, provider: &str, status: &str| Key {
                version: version.into(),
                provider: provider.into(),
                id: "synthetic".into(),
                status: status.into(),
            };
            manifest.keys = vec![key("1", "local", "retired"), key("2", provider, status)];
            assert_eq!(manifest.needs_vault(), needs, "{provider} {status}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn a_night_without_vault_never_takes_the_last_backup_with_it() {
        let root = folder();
        let archive = Archive::new(&root);
        let days = ["20261226T030000Z", "20261227T030000Z", "20261228T030000Z"];
        for name in days {
            let mut manifest = write(&archive, name, &[]).await;
            manifest.without_vault = name != days[0];
            let text = serde_json::to_vec(&manifest).unwrap();
            std::fs::write(archive.run(name).join("manifest.json"), text).unwrap();
            assert_eq!(archive.manifest(name).unwrap(), manifest);
        }
        assert_eq!(archive.prune(1, Some("ours")).unwrap(), [days[1]]);
        assert_eq!(archive.names().unwrap(), [days[0], days[2]]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn damage_is_found_and_named() {
        let root = folder();
        let archive = Archive::new(&root);
        let name = "20261228T030000Z";
        let manifest = write(
            &archive,
            name,
            &[("a", b"one"), ("b", b"two"), ("c", b"two")],
        )
        .await;
        assert_eq!(archive.manifest(name).unwrap(), manifest);
        assert!(archive.damage(&manifest).await.unwrap().is_empty());
        // The same length, so only the digest can tell.
        std::fs::write(archive.object(&manifest.objects["b"].sha256), b"twO").unwrap();
        let damage = archive.damage(&manifest).await.unwrap();
        assert_eq!(damage.len(), 2, "{damage:?}");
        std::fs::remove_file(archive.run(name).join("postgres.dump")).unwrap();
        assert_eq!(archive.damage(&manifest).await.unwrap().len(), 3);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// `*` is whole, `-` lost files, `v` has no Vault, `P` is pinned, `x` belongs to somebody else.
    fn runs(list: &[(&str, char)]) -> Vec<Run> {
        let run = |(name, kind): &(&str, char)| Run {
            name: format!("202612{name}0000Z"),
            ours: *kind != 'x',
            readable: *kind != 'v',
            whole: !matches!(kind, '-' | 'v'),
            pinned: *kind == 'P',
        };
        list.iter().map(run).collect()
    }

    #[test]
    fn retention_never_takes_the_last_whole_backup() {
        let gone = |keep, list: &[(&str, char)]| {
            let gone = surplus(&runs(list), keep);
            let short = gone.iter().map(|name| name[6..11].to_owned());
            short.collect::<Vec<_>>().join(" ")
        };
        let five = [
            ("01T03", '*'),
            ("02T03", '*'),
            ("03T03", '*'),
            ("04T03", '*'),
            ("05T03", '*'),
        ];
        assert_eq!(gone(3, &five), "02T03 01T03");
        assert_eq!(gone(9, &five), "");
        // The last whole one stays for as long as nothing whole follows.
        let lossy = [
            ("01T03", '*'),
            ("02T03", '*'),
            ("03T03", '-'),
            ("04T03", '-'),
            ("05T03", '-'),
        ];
        assert_eq!(gone(1, &lossy), "04T03 03T03 01T03");
        assert_eq!(gone(2, &lossy), "03T03");
        let healed = [("01T03", '*'), ("02T03", '-'), ("03T03", '*')];
        assert_eq!(gone(1, &healed), "02T03 01T03");
        // What only this machine's Vault can open pushes out nothing, also nothing that lost files.
        let closed = [
            ("01T03", '*'),
            ("02T03", '-'),
            ("03T03", 'v'),
            ("04T03", 'v'),
        ];
        assert_eq!(gone(1, &closed), "03T03");
        assert_eq!(gone(1, &closed[1..]), "03T03");
        let copied_again = [("01T03", '*'), ("02T03", 'v'), ("03T03", '*')];
        assert_eq!(gone(1, &copied_again), "02T03 01T03");
        // Many on one day don't cost the days before.
        let busy = [
            ("01T03", '*'),
            ("02T03", '*'),
            ("03T03", '*'),
            ("04T01", '*'),
            ("04T02", '*'),
            ("04T03", '*'),
            ("04T04", '*'),
        ];
        assert_eq!(gone(3, &busy), "04T01 01T03");
        // What an update needs and what others own doesn't count.
        let mixed = [
            ("01T03", 'P'),
            ("02T03", 'x'),
            ("03T03", '*'),
            ("04T03", '*'),
            ("05T03", 'x'),
        ];
        assert_eq!(gone(1, &mixed), "03T03");
    }

    #[tokio::test]
    async fn a_server_without_an_owner_and_other_servers_backups_remove_nothing() {
        let root = folder();
        let archive = Archive::new(&root);
        for day in 1..=4 {
            write(&archive, &format!("2026120{day}T030000Z"), &[]).await;
        }
        assert!(archive.prune(1, None).unwrap().is_empty());
        assert!(archive.prune(1, Some("another")).unwrap().is_empty());
        archive.pin(&["20261201T030000Z"]).unwrap();
        let gone = ["20261203T030000Z", "20261202T030000Z"];
        assert_eq!(archive.prune(1, Some("ours")).unwrap(), gone);
        archive.pin(&[]).unwrap();
        let gone = ["20261201T030000Z"];
        assert_eq!(archive.prune(1, Some("ours")).unwrap(), gone);
        // The dump is the run's name, and nothing else has a content of its own.
        assert!(archive.space().unwrap().0 > 16);
        assert!(archive.room(1).is_ok());
        // Only Linux says how much is free, and the server runs nowhere else. Without an
        // answer nothing is refused.
        let is_known = cfg!(target_os = "linux");
        assert_eq!(archive.room(u64::MAX / 2).is_err(), is_known);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn pruning_keeps_what_a_remaining_run_needs() {
        let root = folder();
        let archive = Archive::new(&root);
        let old = write(
            &archive,
            "20261226T030000Z",
            &[("a", b"one"), ("b", b"two")],
        )
        .await;
        let kept = write(&archive, "20261227T030000Z", &[("b", b"two")]).await;
        std::fs::create_dir_all(archive.runs().join("20261228T030000Z.partial")).unwrap();
        assert_eq!(
            archive.prune(1, Some("ours")).unwrap(),
            ["20261226T030000Z"]
        );
        assert_eq!(archive.names().unwrap(), ["20261227T030000Z"]);
        assert!(archive.damage(&kept).await.unwrap().is_empty());
        assert!(!archive.object(&old.objects["a"].sha256).exists());
        assert!(!archive.runs().join("20261228T030000Z.partial").exists());
        // A damaged manifest must not cost the files that it named.
        let damaged = archive.run("20261227T030000Z").join("manifest.json");
        std::fs::write(damaged, "{").unwrap();
        archive.prune(1, Some("ours")).unwrap();
        assert!(archive.object(&kept.objects["b"].sha256).exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
