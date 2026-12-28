//! What a backup looks like on disk and off site.
//!
//! ```text
//! runs/20261228T030000Z/postgres.dump
//! runs/20261228T030000Z/manifest.json    written last, so it marks a whole run
//! objects/ab/abcd…                       each stored file once, by its SHA-256
//! ```
use super::store::{Digested, digest_file};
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
    /// The newest migration of the database.
    pub migration: i64,
    pub dump: File,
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

    pub fn manifest(&self, name: &str) -> anyhow::Result<Manifest> {
        ensure!(is_name(name), "a backup is named like 20261228T030000Z");
        let path = self.run(name).join("manifest.json");
        let text = std::fs::read(&path).with_context(|| format!("there is no backup {name}"))?;
        let manifest: Manifest =
            serde_json::from_slice(&text).with_context(|| format!("backup {name} is damaged"))?;
        ensure!(
            manifest.format == FORMAT,
            "backup {name} was written by a newer version"
        );
        ensure!(manifest.name == name, "backup {name} is damaged");
        let sound = manifest.objects.values().all(|o| is_digest(&o.sha256));
        ensure!(sound, "backup {name} is damaged");
        Ok(manifest)
    }

    /// Reads every byte again. Returns what is missing or altered.
    pub async fn damage(&self, manifest: &Manifest) -> anyhow::Result<Vec<String>> {
        let mut damage = Vec::new();
        let dump = self.run(&manifest.name).join("postgres.dump");
        if !holds(&dump, &manifest.dump.sha256, manifest.dump.bytes).await? {
            damage.push("the database dump is missing or altered".into());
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

    /// Removes the oldest runs beyond `keep`, what crashed runs left behind,
    /// and every stored file that no remaining run names. Only the holder of
    /// the backup lock may call it.
    pub fn prune(&self, keep: usize) -> anyhow::Result<Vec<String>> {
        let mut names = self.names()?;
        let old: Vec<String> = names.drain(..names.len().saturating_sub(keep)).collect();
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
        for entry in std::fs::read_dir(self.runs())? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if !names.contains(&name) && (is_name(&name) || name.ends_with(".partial")) {
                std::fs::remove_dir_all(entry.path())?;
            }
        }
        let folders = std::fs::read_dir(self.0.join("objects"));
        let (Some(wanted), Ok(folders)) = (wanted, folders) else {
            return Ok(old);
        };
        for folder in folders {
            for entry in std::fs::read_dir(folder?.path())? {
                let entry = entry?;
                if !wanted.contains(entry.file_name().to_string_lossy().as_ref()) {
                    std::fs::remove_file(entry.path())?;
                }
            }
        }
        Ok(old)
    }
}

pub(super) fn object_path(sha256: &str) -> String {
    format!("objects/{}/{sha256}", &sha256[..2])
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
            migration: 1601,
            dump: digest_file(&dump).await.unwrap().into(),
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
        assert_eq!(archive.prune(1).unwrap(), ["20261226T030000Z"]);
        assert_eq!(archive.names().unwrap(), ["20261227T030000Z"]);
        assert!(archive.damage(&kept).await.unwrap().is_empty());
        assert!(!archive.object(&old.objects["a"].sha256).exists());
        assert!(!archive.runs().join("20261228T030000Z.partial").exists());
        // A damaged manifest must not cost the files that it named.
        let damaged = archive.run("20261227T030000Z").join("manifest.json");
        std::fs::write(damaged, "{").unwrap();
        archive.prune(1).unwrap();
        assert!(archive.object(&kept.objects["b"].sha256).exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
