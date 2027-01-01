//! The second copy of each backup, in a store that several servers may share.
//!
//! ```text
//! servers/team.example.com-0123456789abcdef/runs/20261228T030000Z/…
//! servers/team.example.com-0123456789abcdef/objects/ab/abcd…
//! ```
//!
//! Everything of a server is in its own place. So two of them never write the same key, and none
//! removes a file that another is only just sending, before any manifest names it.
//!
//! The first previews wrote `runs/` and `objects/` at the top, all servers together. What is there
//! can still be fetched. Nothing is written there any more, and a server removes only its own
//! runs, with the files that they named and nobody else's do.
use super::{
    archive::{self, Archive, Manifest, Run, object_path, surplus},
    store::{Store, hex},
    vault,
};
use anyhow::{Context, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

const SERVERS: &str = "servers/";
/// The top, where all servers were together.
const TOP: &str = "";
/// What a run consists of, the manifest last. Not each has Vault's storage.
const FILES: [&str; 3] = ["postgres.dump", vault::FILE, "manifest.json"];

/// The host of the public address, for people who look into the store.
fn label(site: &str) -> String {
    let host = url::Url::parse(site).ok();
    let host = host.as_ref().and_then(|url| url.host_str());
    let plain = |c: char| match c.to_ascii_lowercase() {
        c if c.is_ascii_alphanumeric() || c == '.' => c,
        _ => '-',
    };
    host.unwrap_or("server")
        .chars()
        .take(100)
        .map(plain)
        .collect()
}

/// Where the server of this workspace at this address keeps its backups. A copy that goes live at
/// another address is another server, although it has the same workspace.
fn place_of(site: &str, workspace: &str) -> String {
    let digest = hex(&Sha256::digest(format!("{workspace}\n{site}")));
    format!("{SERVERS}{}-{}/", label(site), &digest[..16])
}

/// A whole run in the store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Found {
    /// With a slash at its end, or empty for the top.
    place: String,
    pub name: String,
    /// Whether it can be this server's. Without an owner it doesn't know its workspace yet, and
    /// then its address decides.
    pub ours: bool,
}

impl Found {
    /// How somebody asks for it: by its name, or with the place if it is another server's.
    pub fn called(&self) -> String {
        if self.ours {
            self.name.clone()
        } else {
            self.path()
        }
    }

    /// Which one it is, whoever asks.
    fn path(&self) -> String {
        let place = self.place.strip_prefix(SERVERS).unwrap_or_default();
        format!("{place}{}", self.name)
    }
}

pub(super) struct OffSite<'a> {
    store: &'a Store,
    site: &'a str,
    workspace: Option<&'a str>,
}

impl<'a> OffSite<'a> {
    pub fn new(store: &'a Store, site: &'a str, workspace: Option<&'a str>) -> Self {
        Self {
            store,
            site,
            workspace,
        }
    }

    fn own(&self) -> anyhow::Result<String> {
        let workspace = self.workspace.context("this server has no owner yet")?;
        Ok(place_of(self.site, workspace))
    }

    fn is_ours(&self, place: &str) -> bool {
        match self.workspace {
            _ if place == TOP => true,
            Some(workspace) => place == place_of(self.site, workspace),
            None => {
                let name = place.trim_start_matches(SERVERS);
                name.rsplit_once('-')
                    .is_some_and(|(host, _)| host == label(self.site))
            }
        }
    }

    /// Whole runs in this place, the oldest first.
    async fn names(&self, place: &str) -> anyhow::Result<Vec<String>> {
        let runs = format!("{place}runs/");
        let keys = self.store.list(&runs).await?;
        let mut names: Vec<String> = keys
            .iter()
            .filter_map(|(key, _)| {
                let name = key.strip_prefix(&runs)?.strip_suffix("/manifest.json")?;
                archive::is_name(name).then(|| name.to_owned())
            })
            .collect();
        names.sort();
        Ok(names)
    }

    /// Every run of every server, this one's last.
    pub async fn copies(&self) -> anyhow::Result<Vec<Found>> {
        let mut places = self.store.folders(SERVERS).await?;
        places.push(TOP.to_owned());
        let mut found = Vec::new();
        for place in places {
            let ours = self.is_ours(&place);
            for name in self.names(&place).await? {
                let place = place.clone();
                found.push(Found { place, name, ours });
            }
        }
        found.sort_by(|a, b| (a.ours, &a.name).cmp(&(b.ours, &b.name)));
        Ok(found)
    }

    /// Finds what somebody named as [`Found::called`] says it.
    async fn find(&self, called: &str) -> anyhow::Result<Found> {
        let (place, name) = match called.rsplit_once('/') {
            Some((place, name)) => (Some(format!("{SERVERS}{place}/")), name),
            None => (None, called),
        };
        ensure!(
            archive::is_name(name),
            "a backup is named like 20261228T030000Z"
        );
        let mut found = self.copies().await?;
        found.retain(|copy| copy.name == name);
        match place {
            Some(place) => found.retain(|copy| copy.place == place),
            None => {
                if found.iter().any(|copy| copy.ours) {
                    found.retain(|copy| copy.ours);
                }
                // The place of its own goes before the top.
                if found.iter().any(|copy| copy.place != TOP) {
                    found.retain(|copy| copy.place != TOP);
                }
            }
        }
        match &found[..] {
            [] => bail!("there is no backup {called} off site"),
            [one] => Ok(one.clone()),
            several => {
                let several: Vec<String> = several.iter().map(Found::path).collect();
                bail!(
                    "several servers have a backup {called}. Name one of these: {}",
                    several.join(", ")
                )
            }
        }
    }

    /// Sends a run, the manifest last, and prunes there too. `files` is the server's own bucket,
    /// which is never the same one, whatever the addresses say.
    pub async fn upload_apart(
        &self,
        files: Option<&Store>,
        archive: &Archive,
        manifest: &Manifest,
        keep: usize,
    ) -> anyhow::Result<()> {
        if let Some(files) = files {
            self.store.create().await?;
            let mark = format!("{}apart", self.own()?);
            self.store.apart_from(files, &mark).await?;
        }
        self.upload(archive, manifest, keep).await
    }

    async fn upload(
        &self,
        archive: &Archive,
        manifest: &Manifest,
        keep: usize,
    ) -> anyhow::Result<()> {
        self.store.create().await?;
        self.send_objects(archive, manifest).await?;
        self.send_run(archive, manifest).await?;
        self.prune(archive, keep).await
    }

    async fn send_objects(&self, archive: &Archive, manifest: &Manifest) -> anyhow::Result<()> {
        let (own, to) = (self.own()?, self.store);
        let there = to.list(&format!("{own}objects/")).await?;
        let there: BTreeMap<String, u64> = there.into_iter().collect();
        let objects = manifest.objects.values();
        let objects: BTreeMap<&str, u64> = objects
            .map(|object| (object.sha256.as_str(), object.bytes))
            .collect();
        for (sha256, bytes) in objects {
            let key = format!("{own}{}", object_path(sha256));
            let mut good = there.get(&key) == Some(&bytes);
            if good && archive::looks_at(manifest.created_at, sha256) {
                let read = to.digest(&key).await?;
                good = read.is_some_and(|read| read.sha256 == sha256);
            }
            if !good {
                to.send(&key, &archive.object(sha256)).await?;
            }
        }
        Ok(())
    }

    async fn send_run(&self, archive: &Archive, manifest: &Manifest) -> anyhow::Result<()> {
        let own = self.own()?;
        let folder = archive.run(&manifest.name);
        for file in FILES {
            if file == vault::FILE && manifest.vault.is_none() {
                continue;
            }
            let key = format!("{own}runs/{}/{file}", manifest.name);
            self.store.send(&key, &folder.join(file)).await?;
        }
        Ok(())
    }

    async fn prune(&self, archive: &Archive, keep: usize) -> anyhow::Result<()> {
        let scratch = archive.runs().join("off-site.partial");
        let own = Shelf::read(self, archive, self.own()?, &scratch.join("own")).await?;
        let top = Shelf::read(self, archive, TOP.into(), &scratch.join("top")).await?;
        // Both count together, so that a server which moves to its own place keeps no more
        // than before.
        let runs: Vec<Run> = own.runs.iter().chain(&top.runs).cloned().collect();
        let old = surplus(&runs, keep);
        own.remove(self.store, &old).await?;
        top.remove(self.store, &old).await?;
        // With an unreadable manifest nobody knows what is still needed.
        if let Some(wanted) = own.wanted(&|name| !old.contains(name))? {
            for (key, _) in self.store.list(&format!("{}objects/", own.place)).await? {
                if !wanted.contains(&key) {
                    self.store.delete(&key).await?;
                }
            }
        }
        // Here others may be sending files that no manifest names yet, so only what a removed
        // run named goes.
        let gone = |name: &String| old.contains(name) && top.is_ours(name);
        if top.names.iter().any(gone)
            && let Some(wanted) = top.wanted(&|name| !gone(name))?
            && let Some(named) = top.wanted(&gone)?
        {
            for key in named.difference(&wanted) {
                self.store.delete(key).await?;
            }
        }
        Ok(tokio::fs::remove_dir_all(scratch).await?)
    }

    /// Brings one run back, for a machine that lost its own.
    pub async fn bring(&self, archive: &Archive, called: &str) -> anyhow::Result<()> {
        let Found { place, name, ours } = self.find(called).await?;
        let there = self.store;
        archive.sweep()?;
        let partial = archive.run(&format!("{name}.partial"));
        tokio::fs::create_dir_all(&partial).await?;
        let damaged = || format!("the second copy of {name} is damaged");
        let fetch = async |file: &str| {
            let key = format!("{place}runs/{name}/{file}");
            there.fetch(&key, &partial.join(file)).await
        };
        ensure!(fetch("manifest.json").await?.is_some(), damaged());
        let manifest = read_manifest(&partial.join("manifest.json"))
            .and_then(|manifest| manifest.of(&name))
            .with_context(damaged)?;
        // The name is only a time, and another server can have made one in the same second.
        if archive.run(&name).join("manifest.json").exists() {
            let here = archive.manifest(&name);
            let is_it = match &here {
                Ok(here) => here.is_same_run(&manifest),
                // Nobody can say what it was, unless it had to be this server's own.
                Err(_) => ours,
            };
            ensure!(
                is_it,
                "there is another backup {name} on this machine, and it stays as it is. To fetch \
                 this one, set BACKUP_PATH to an empty folder first"
            );
            if here.is_ok_and(|here| here == manifest)
                && archive.damage(&manifest).await?.is_empty()
            {
                archive.sweep()?;
                println!("{name} is here already, and whole");
                return Ok(());
            }
        }
        let dump = fetch("postgres.dump").await?;
        let mut whole = dump.is_some_and(|dump| archive::File::from(dump) == manifest.dump);
        if let Some(wanted) = &manifest.vault {
            let storage = fetch(vault::FILE).await?;
            whole &= storage.is_some_and(|storage| archive::File::from(storage) == *wanted);
        }
        ensure!(whole, damaged());
        let mut lost = 0;
        let incoming = partial.join("object");
        for object in manifest.objects.values() {
            let to = archive.object(&object.sha256);
            if archive::holds(&to, &object.sha256, object.bytes).await? {
                continue;
            }
            let key = format!("{place}{}", object_path(&object.sha256));
            let fetched = there.fetch(&key, &incoming).await?;
            if fetched.is_none_or(|fetched| fetched.sha256 != object.sha256) {
                // The rest is still worth having.
                lost += 1;
                continue;
            }
            if let Some(folder) = to.parent() {
                tokio::fs::create_dir_all(folder).await?;
            }
            tokio::fs::rename(&incoming, to).await?;
        }
        if incoming.exists() {
            tokio::fs::remove_file(&incoming).await?;
        }
        let run = archive.run(&name);
        if archive.pinned(&name) {
            tokio::fs::write(partial.join(archive::PIN), "").await?;
        }
        if run.exists() {
            // It was damaged here, or why would somebody fetch it?
            tokio::fs::remove_dir_all(&run).await?;
        }
        tokio::fs::rename(&partial, run).await?;
        if lost > 0 {
            eprintln!(
                "{lost} stored files are missing or damaged in the second copy too. `auloractl \
                 restore {name}` names them"
            );
        }
        Ok(())
    }
}

fn read_manifest(file: &Path) -> anyhow::Result<Manifest> {
    let file = std::io::BufReader::new(std::fs::File::open(file)?);
    Ok(serde_json::from_reader(file)?)
}

/// The runs of one place, with their manifests in a folder here.
struct Shelf {
    place: String,
    folder: std::path::PathBuf,
    names: Vec<String>,
    /// Without those whose manifest can't be read.
    runs: Vec<Run>,
}

impl Shelf {
    async fn read(
        of: &OffSite<'_>,
        archive: &Archive,
        place: String,
        folder: &Path,
    ) -> anyhow::Result<Self> {
        tokio::fs::create_dir_all(folder).await?;
        let names = of.names(&place).await?;
        let mut runs = Vec::new();
        for name in &names {
            let key = format!("{place}runs/{name}/manifest.json");
            let file = folder.join(name);
            let fetched = of.store.fetch(&key, &file).await?;
            fetched.context("a run vanished")?;
            let text = std::fs::File::open(&file)?;
            match Run::read(name, text, of.workspace, archive.pinned(name)) {
                Ok(run) => runs.push(run),
                Err(_) => eprintln!(
                    "the second copy of {name} is damaged. No stored file is removed there while \
                     it stays"
                ),
            }
        }
        Ok(Self {
            place,
            folder: folder.to_owned(),
            names,
            runs,
        })
    }

    fn is_ours(&self, name: &str) -> bool {
        self.runs.iter().any(|run| run.ours && run.name == name)
    }

    /// Removes those of this server that are in the list.
    async fn remove(&self, store: &Store, old: &[String]) -> anyhow::Result<()> {
        for name in old.iter().filter(|name| self.is_ours(name)) {
            // The manifest goes first, so that half a run never looks whole.
            for file in FILES.iter().rev() {
                store
                    .delete(&format!("{}runs/{name}/{file}", self.place))
                    .await?;
            }
        }
        Ok(())
    }

    /// The keys of all files that these runs name. `None` if a manifest can't be read.
    fn wanted(&self, which: &dyn Fn(&String) -> bool) -> anyhow::Result<Option<BTreeSet<String>>> {
        if self.runs.len() < self.names.len() {
            return Ok(None);
        }
        let mut wanted = BTreeSet::new();
        for name in self.names.iter().filter(|name| which(name)) {
            let manifest = read_manifest(&self.folder.join(name))
                .with_context(|| format!("the second copy of {name} is damaged"))?;
            let objects = manifest.objects.into_values();
            wanted.extend(
                objects.map(|object| format!("{}{}", self.place, object_path(&object.sha256))),
            );
        }
        Ok(Some(wanted))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Env,
        operations::{
            archive::{FORMAT, File, Key, Object},
            backup::with_vault,
            store::digest_file,
        },
    };
    use axum::{
        body::Bytes,
        extract::{RawQuery, State},
        http::{Method, StatusCode, Uri},
        response::IntoResponse,
    };
    use std::sync::{Arc, Mutex};

    type Objects = Arc<Mutex<BTreeMap<String, Bytes>>>;

    /// As much of S3 as a backup needs.
    async fn answer(
        State(objects): State<Objects>,
        method: Method,
        uri: Uri,
        RawQuery(query): RawQuery,
        body: Bytes,
    ) -> axum::response::Response {
        let key = uri
            .path()
            .trim_start_matches("/copies")
            .trim_start_matches('/');
        let mut objects = objects.lock().unwrap();
        match method {
            Method::HEAD => StatusCode::OK.into_response(),
            Method::PUT => {
                objects.insert(key.into(), body);
                StatusCode::OK.into_response()
            }
            Method::DELETE => {
                objects.remove(key);
                StatusCode::NO_CONTENT.into_response()
            }
            _ if key.is_empty() => {
                let query = query.unwrap_or_default();
                let find = |name: &str| {
                    let mut pairs = url::form_urlencoded::parse(query.as_bytes());
                    let found = pairs.find(|(key, _)| key == name);
                    found.map(|(_, value)| value.into_owned())
                };
                let prefix = find("prefix").unwrap_or_default();
                let (mut listed, mut folders) = (String::new(), BTreeSet::new());
                for (key, bytes) in objects.iter() {
                    let Some(rest) = key.strip_prefix(&prefix) else {
                        continue;
                    };
                    if let (Some(_), Some((folder, _))) = (find("delimiter"), rest.split_once('/'))
                    {
                        folders.insert(format!("{prefix}{folder}/"));
                    } else {
                        listed.push_str(&format!(
                            "<Contents><Key>{key}</Key><Size>{}</Size></Contents>",
                            bytes.len()
                        ));
                    }
                }
                for folder in folders {
                    listed.push_str(&format!(
                        "<CommonPrefixes><Prefix>{folder}</Prefix></CommonPrefixes>"
                    ));
                }
                format!(
                    "<ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\
                     <IsTruncated>false</IsTruncated>{listed}</ListBucketResult>"
                )
                .into_response()
            }
            _ => match objects.get(key) {
                Some(bytes) => bytes.clone().into_response(),
                None => StatusCode::NOT_FOUND.into_response(),
            },
        }
    }

    async fn store() -> (Store, Objects) {
        let objects = Objects::default();
        let router = axum::Router::new()
            .fallback(answer)
            .with_state(objects.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let store = Store::new(&address, "copies", "us-east-1", "synthetic", "synthetic");
        (store.unwrap(), objects)
    }

    /// The backups of one server on its own disk.
    struct Server {
        archive: Archive,
        root: std::path::PathBuf,
        workspace: &'static str,
        site: &'static str,
    }

    impl Server {
        fn new(workspace: &'static str, site: &'static str) -> Self {
            let root = std::env::temp_dir().join(format!("aulora-{:032x}", rand::random::<u128>()));
            std::fs::create_dir_all(&root).unwrap();
            Self {
                archive: Archive::new(&root),
                root,
                workspace,
                site,
            }
        }

        fn off_site<'a>(&self, store: &'a Store) -> OffSite<'a> {
            OffSite::new(store, self.site, Some(self.workspace))
        }

        async fn back_up(&self, name: &str, files: &[&str]) -> Manifest {
            let run = self.archive.run(name);
            std::fs::create_dir_all(&run).unwrap();
            let write = async |file: &str, text: String| {
                std::fs::write(run.join(file), text).unwrap();
                digest_file(&run.join(file)).await.unwrap()
            };
            let mut objects = BTreeMap::new();
            for text in files {
                let digest = write("new", (*text).to_owned()).await;
                let to = self.archive.object(&digest.sha256);
                std::fs::create_dir_all(to.parent().unwrap()).unwrap();
                std::fs::rename(run.join("new"), to).unwrap();
                let object = Object {
                    sha256: digest.sha256,
                    bytes: digest.bytes,
                    referenced: true,
                };
                objects.insert(format!("a/{text}"), object);
            }
            let dump = write("postgres.dump", format!("{} {name}", self.workspace)).await;
            let vault = write(vault::FILE, format!("closed {}", self.workspace)).await;
            let manifest = Manifest {
                format: FORMAT,
                name: name.into(),
                created_at: 0,
                server_version: "2.0.0".into(),
                origin: self.site.into(),
                workspace: Some(self.workspace.into()),
                migration: 1,
                shape: None,
                dump: File::from(dump),
                vault: Some(File::from(vault)),
                without_vault: false,
                objects,
                missing: vec![],
                altered: vec![],
                keys: vec![],
            };
            let text = serde_json::to_vec(&manifest).unwrap();
            std::fs::write(run.join("manifest.json"), text).unwrap();
            manifest
        }

        /// Another machine, on which nothing is left but this server's settings.
        async fn comes_back(&self, store: &Store, called: &str, manifest: &Manifest) {
            let fresh = Self::new(self.workspace, self.site);
            // It has no owner yet, so it doesn't know whose it is.
            let empty = OffSite::new(store, self.site, None);
            empty.bring(&fresh.archive, called).await.unwrap();
            assert_eq!(fresh.archive.manifest(&manifest.name).unwrap(), *manifest);
            let damage = fresh.archive.damage(manifest).await.unwrap();
            assert!(damage.is_empty(), "{damage:?}");
            std::fs::remove_dir_all(&fresh.root).unwrap();
        }
    }

    const NIGHT: &str = "20261228T030000Z";

    #[tokio::test]
    async fn two_servers_with_one_clock_never_touch_each_others_backups() {
        let (store, objects) = store().await;
        let one = Server::new("one", "https://team.example.com");
        let two = Server::new("two", "https://other.example.com");
        let (a, b) = (one.off_site(&store), two.off_site(&store));
        // Both begin in the same second, and one file is the same in both.
        let first = one.back_up(NIGHT, &["mine", "shared"]).await;
        let second = two.back_up(NIGHT, &["theirs", "shared"]).await;
        // The other one does all of its work, and tidies up, while this one is still sending.
        a.send_objects(&one.archive, &first).await.unwrap();
        b.upload(&two.archive, &second, 1).await.unwrap();
        a.send_run(&one.archive, &first).await.unwrap();
        a.prune(&one.archive, 1).await.unwrap();
        one.comes_back(&store, NIGHT, &first).await;
        two.comes_back(&store, NIGHT, &second).await;

        // Each keeps one of its own. So the night before goes, with its files, and only here.
        let night = "20261229T030000Z";
        let next = one.back_up(night, &["mine", "new"]).await;
        a.upload(&one.archive, &next, 1).await.unwrap();
        one.comes_back(&store, night, &next).await;
        two.comes_back(&store, NIGHT, &second).await;
        // The other's has the same name, and this one is gone off site. It stays here.
        let refused = a.bring(&one.archive, NIGHT).await.unwrap_err();
        assert!(refused.to_string().contains("another backup"), "{refused}");
        assert_eq!(one.archive.manifest(NIGHT).unwrap(), first);
        assert!(one.archive.damage(&first).await.unwrap().is_empty());
        let keys: Vec<String> = objects.lock().unwrap().keys().cloned().collect();
        let own = a.own().unwrap();
        let of = |part: &str| keys.iter().filter(|key| key.starts_with(part)).count();
        // Two files, and the dump, Vault's storage and the manifest of one run.
        assert_eq!((of(&own), of(&b.own().unwrap())), (5, 5), "{keys:?}");
        assert_eq!(keys.len(), 10);

        // The same workspace at another address is a copy that went live, and another server.
        assert_ne!(own, place_of("https://copy.example.com", "one"));
        for server in [one, two] {
            std::fs::remove_dir_all(server.root).unwrap();
        }
    }

    /// Somebody has written a list of services without Vault over the one that had it. Retention
    /// keeps a single backup, and the machine can be lost any day.
    #[tokio::test]
    async fn a_list_without_vault_costs_no_backup_that_has_its_storage() {
        let (store, _) = store().await;
        let one = Server::new("one", "https://team.example.com");
        let place = one.off_site(&store);
        let first = "20261227T030000Z";
        let good = one.back_up(first, &["mine"]).await;
        place.upload(&one.archive, &good, 1).await.unwrap();
        let env = Env::new([
            ("COMPOSE_PROFILES", "calls"),
            ("VAULT_ADDR", "http://vault:8200"),
        ]);
        let (nobody, short) = (one.root.join("nobody"), std::time::Duration::ZERO);
        let copies = vault::Copies::within(&env, nobody, short);
        let last = "20261229T030000Z";
        for name in [NIGHT, last] {
            let mut manifest = one.back_up(name, &["mine", "new"]).await;
            let run = one.archive.run(name);
            std::fs::remove_file(run.join(vault::FILE)).unwrap();
            manifest.vault = None;
            manifest.keys = vec![Key {
                version: "2".into(),
                provider: "vault".into(),
                id: "aulora-kek".into(),
                status: "active".into(),
            }];
            let why = with_vault(copies.as_ref(), 0, &run, &mut manifest).await;
            assert!(why.unwrap().contains("COMPOSE_PROFILES"));
            assert!(manifest.without_vault);
            let text = serde_json::to_vec(&manifest).unwrap();
            std::fs::write(run.join("manifest.json"), text).unwrap();
            one.archive.prune(1, Some("one")).unwrap();
            place.upload(&one.archive, &manifest, 1).await.unwrap();
        }
        // The newest of those that only this machine can open, and the one for another machine.
        assert_eq!(one.archive.names().unwrap(), [first, last]);
        let there = place.copies().await.unwrap();
        let there: Vec<String> = there.iter().map(Found::called).collect();
        assert_eq!(there, [first, last]);
        assert!(one.archive.damage(&good).await.unwrap().is_empty());
        one.comes_back(&store, first, &good).await;

        // Without any key in it, nobody misses the storage.
        let mut local = one.back_up("20261230T030000Z", &[]).await;
        local.vault = None;
        let run = one.archive.run("20261230T030000Z");
        assert_eq!(with_vault(copies.as_ref(), 0, &run, &mut local).await, None);
        assert!(!local.without_vault);
        std::fs::remove_dir_all(one.root).unwrap();
    }

    /// The settings have two names for one store, so only the store itself can tell.
    #[tokio::test]
    async fn nothing_is_sent_into_the_bucket_with_the_files() {
        let ((copies, objects), (files, theirs)) = (store().await, store().await);
        let one = Server::new("one", "https://team.example.com");
        let manifest = one.back_up(NIGHT, &["mine"]).await;
        let place = one.off_site(&copies);
        let same = place.upload_apart(Some(&copies), &one.archive, &manifest, 1);
        let refused = same.await.unwrap_err();
        assert!(
            refused.to_string().contains("for backups only"),
            "{refused}"
        );
        assert!(objects.lock().unwrap().is_empty(), "something stayed there");
        // What an attempt that was cut off left in the files says nothing.
        let mark = format!("{}apart", place.own().unwrap());
        theirs
            .lock()
            .unwrap()
            .insert(mark, Bytes::from_static(b"x"));
        let other = place.upload_apart(Some(&files), &one.archive, &manifest, 1);
        other.await.unwrap();
        one.comes_back(&copies, NIGHT, &manifest).await;
        std::fs::remove_dir_all(one.root).unwrap();
    }

    #[tokio::test]
    async fn what_a_preview_wrote_at_the_top_is_found_and_goes_in_its_time() {
        let (store, objects) = store().await;
        let one = Server::new("one", "https://team.example.com");
        let two = Server::new("two", "https://team.example.com:8443");
        // As the first previews sent it.
        let put = async |server: &Server, manifest: &Manifest| {
            for object in manifest.objects.values() {
                let file = server.archive.object(&object.sha256);
                let key = object_path(&object.sha256);
                store.send(&key, &file).await.unwrap();
            }
            for file in FILES {
                let key = format!("runs/{}/{file}", manifest.name);
                let from = server.archive.run(&manifest.name).join(file);
                store.send(&key, &from).await.unwrap();
            }
        };
        let old = one.back_up("20261226T030000Z", &["mine", "both"]).await;
        let others = two.back_up("20261227T030000Z", &["theirs", "both"]).await;
        put(&one, &old).await;
        put(&two, &others).await;
        // Another preview is just sending this, and no manifest names it yet.
        let coming = format!("objects/ab/{}", "ab".repeat(32));
        objects
            .lock()
            .unwrap()
            .insert(coming.clone(), Bytes::from_static(b"x"));
        one.comes_back(&store, "20261226T030000Z", &old).await;

        let place = one.off_site(&store);
        let new = one.back_up(NIGHT, &["mine"]).await;
        place.upload(&one.archive, &new, 2).await.unwrap();
        let names = async || {
            let copies = place.copies().await.unwrap();
            copies.iter().map(Found::called).collect::<Vec<_>>()
        };
        assert_eq!(names().await.len(), 3, "both of its own are kept");
        let next = one.back_up("20261229T030000Z", &["mine"]).await;
        place.upload(&one.archive, &next, 1).await.unwrap();
        assert_eq!(names().await, ["20261227T030000Z", "20261229T030000Z"]);
        let digest = |manifest: &Manifest, text: &str| {
            object_path(&manifest.objects[&format!("a/{text}")].sha256)
        };
        let there = |key: &str| objects.lock().unwrap().contains_key(key);
        assert!(!there(&digest(&old, "mine")), "nobody needs it any more");
        assert!(there(&digest(&old, "both")) && there(&digest(&others, "theirs")));
        assert!(there(&coming));
        two.comes_back(&store, "20261227T030000Z", &others).await;
        for server in [one, two] {
            std::fs::remove_dir_all(server.root).unwrap();
        }
    }

    #[tokio::test]
    async fn a_name_that_several_servers_have_needs_more_words() {
        let (store, _) = store().await;
        let one = Server::new("one", "https://team.example.com");
        let two = Server::new("two", "https://other.example.com");
        for server in [&one, &two] {
            let manifest = server.back_up(NIGHT, &["file"]).await;
            let place = server.off_site(&store);
            place.upload(&server.archive, &manifest, 7).await.unwrap();
        }
        // Somebody else, who only has the same store.
        let three = Server::new("three", "https://third.example.com");
        let place = three.off_site(&store);
        let error = place.bring(&three.archive, NIGHT).await.unwrap_err();
        let error = error.to_string();
        assert!(error.contains("team.example.com-") && error.contains("other.example.com-"));
        let copies = place.copies().await.unwrap();
        assert!(copies.iter().all(|copy| !copy.ours));
        // The one of the first server is here now, and the other's doesn't take its place.
        let (first, second) = (copies[0].called(), copies[1].called());
        place.bring(&three.archive, &first).await.unwrap();
        let here = three.archive.manifest(NIGHT).unwrap();
        assert!(place.bring(&three.archive, &second).await.is_err());
        assert_eq!(three.archive.manifest(NIGHT).unwrap(), here);
        // Fetched again it repairs what is damaged, and leaves alone what is whole.
        let dump = three.archive.run(NIGHT).join("postgres.dump");
        let written = |file: &Path| std::fs::metadata(file).unwrap().modified().unwrap();
        let before = written(&dump);
        place.bring(&three.archive, &first).await.unwrap();
        assert_eq!(written(&dump), before);
        std::fs::write(&dump, "damaged").unwrap();
        place.bring(&three.archive, &first).await.unwrap();
        assert!(three.archive.damage(&here).await.unwrap().is_empty());
        // With nothing readable here nobody can say whose it was.
        std::fs::write(three.archive.run(NIGHT).join("manifest.json"), "{").unwrap();
        assert!(place.bring(&three.archive, &first).await.is_err());
        assert!(place.bring(&three.archive, "../../x").await.is_err());
        assert!(
            place
                .bring(&three.archive, "20250101T030000Z")
                .await
                .is_err()
        );
        for server in [one, two, three] {
            std::fs::remove_dir_all(server.root).unwrap();
        }
    }
}
