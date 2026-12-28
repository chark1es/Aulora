//! Everything that must be right before the first write. It reads the whole
//! export once and lists every problem, so that an operator can fix all of them
//! in one go.
use super::{
    OPEN_REHEARSAL, Options,
    meter::{Counted, Meter},
    sealed::{sealed, version},
    source::{
        Archive, MANIFEST, Manifest, SNAPSHOT, STORAGE, Source, TableInfo, digest as digest_of, hex,
    },
    tables::{Plan, known},
    wants_rehearsal,
};
use crate::{Settings, attachments, keys};
use anyhow::{Context as _, anyhow};
use aulora_crypto::{
    Context, FactorError, FileHead, KeyState, Keyring, LegacyFactor, ProviderKind, Providers,
    Secret, Status, VersionRecord, WholeVerifier,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    fs::File,
    io::Read,
    path::Path,
    sync::Arc,
};

const FORMAT: &str = "aulora-bridge-export";
const FORMAT_VERSION: u64 = 1;
/// What `bridge.ts` reports. One that is missing counts as unfinished.
const BACKFILLS: [&str; 8] = [
    "memberRoles",
    "attachmentScopes",
    "memberCount",
    "instanceCounters",
    "ownerIds",
    "ownerDeletions",
    "setupMigrations",
    "encryptionKey",
];
/// Sign-in methods that 2.0 can continue.
const METHODS: [&str; 6] = [
    "credential",
    "github",
    "google",
    "microsoft",
    "apple",
    "oidc",
];
/// How many values may fail before a key counts as wrong. One damaged value
/// must not stop an import, and a wrong key must not cost a try of each value.
const TRIES: usize = 1000;
const FILE_TRIES: usize = 20;

/// Why an import can't start, all at once.
#[derive(Debug, Default)]
pub struct Problems(pub Vec<String>);

impl Problems {
    fn add(&mut self, problem: impl Into<String>) {
        self.0.push(problem.into());
    }
}

impl fmt::Display for Problems {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "The import can't start. Nothing from the export was written."
        )?;
        for problem in &self.0 {
            write!(f, "\n- {problem}")?;
        }
        Ok(())
    }
}
impl std::error::Error for Problems {}

pub(super) struct Checked {
    pub source: Source,
    pub providers: Providers,
}

/// The one digest that comes from outside the export.
fn read_manifest(directory: &Path, expected: &str) -> anyhow::Result<(String, Vec<u8>)> {
    let path = directory.join(MANIFEST);
    let bytes = std::fs::read(&path).with_context(|| format!("can't read {}", path.display()))?;
    let digest = hex(&Sha256::digest(&bytes));
    let expected = expected.trim().to_lowercase();
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(anyhow!(
            "the digest must be the 64 hexadecimal digits that \"bridge export\" printed"
        ));
    }
    if digest != expected {
        return Err(anyhow!(
            "{MANIFEST} is not the one that \"bridge export\" printed the digest of. Copy the \
             export again, and compare the digest with the one that you wrote down"
        ));
    }
    Ok((digest, bytes))
}

fn parse(bytes: &[u8]) -> anyhow::Result<Manifest> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|_| anyhow!("{MANIFEST} isn't JSON"))?;
    if value["format"] != FORMAT || value["formatVersion"] != FORMAT_VERSION {
        return Err(anyhow!(
            "this isn't an export that this version of Aulora reads. It needs the format \
             {FORMAT}, version {FORMAT_VERSION}, which \"bridge export\" of the last 1.x release \
             writes"
        ));
    }
    serde_json::from_value(value).map_err(|e| anyhow!("{MANIFEST} is incomplete: {e}"))
}

pub(super) async fn check(
    directory: &Path,
    settings: &Settings,
    options: &Options,
    plan: &Plan,
) -> anyhow::Result<Checked> {
    // Nothing in an export with the wrong digest is worth a second look.
    let alone = |e: anyhow::Error| Problems(vec![format!("{e:#}")]);
    let (digest, bytes) = read_manifest(directory, &options.digest).map_err(alone)?;
    let manifest = parse(&bytes).map_err(alone)?;

    let mut problems = Problems::default();
    if !options.rehearsal && wants_rehearsal(settings) {
        problems.add(format!(
            "{OPEN_REHEARSAL}=1 is set, and --rehearsal is missing. Add --rehearsal to try the \
             move. For the real move, take {OPEN_REHEARSAL} out of the settings"
        ));
    }
    release(&manifest, options, &mut problems);
    complete(&manifest, &mut problems);
    unclaimed(&manifest, options, plan, &mut problems);
    sign_in(&manifest, settings, &mut problems);
    if manifest.storage.objects > 0
        && plan.steps.iter().any(|entry| entry.table == STORAGE)
        && let Some(problem) = attachments::import_problem(settings).await
    {
        problems.add(problem);
    }
    let keyed = open_keys(&manifest, settings, &mut problems).await;

    let path = directory.join(SNAPSHOT);
    let auth_secret = settings.env.get("BETTER_AUTH_SECRET").map(Secret::from);
    let mut scan = Scan {
        manifest: manifest.clone(),
        auth_secret,
        unproven: match &keyed {
            Some(_) => used(&manifest).map(|v| (v.to_owned(), 0)).collect(),
            // The keys have a problem of their own already.
            None => BTreeMap::new(),
        },
        ring: keyed.as_ref().map(|(_, ring)| ring.clone()),
        files: BTreeMap::new(),
        factors: Vec::new(),
        problems,
    };
    let problems = tokio::task::spawn_blocking(move || {
        scan.run(&path);
        scan.problems
    })
    .await?;
    let Some((providers, ring)) = keyed.filter(|_| problems.0.is_empty()) else {
        return Err(problems.into());
    };
    Ok(Checked {
        source: Source::new(directory, digest, manifest, ring, settings.clone())?,
        providers,
    })
}

/// Only the last 1.x release may be imported, apart from rehearsals.
fn release(manifest: &Manifest, options: &Options, problems: &mut Problems) {
    let source = &manifest.source;
    let parts: Vec<_> = source.version.split('.').collect();
    if parts.len() != 3 || parts.iter().any(|part| part.parse::<u32>().is_err()) {
        problems.add("the manifest doesn't say which 1.x release made the export");
    }
    if options.rehearsal {
        return;
    }
    if !source.released {
        problems.add(
            "the export comes from a build that was never released. Export with the published \
             backup image, or add --rehearsal to try it out",
        );
    }
    match &options.release {
        Some(release) => {
            let revision = source.revision.as_deref();
            if source.version != release.version || revision != Some(&*release.revision) {
                problems.add(format!(
                    "the export comes from {} ({}). This version of Aulora only imports {} ({}). \
                     Update the old server to that release first",
                    source.version,
                    revision.unwrap_or("unknown revision"),
                    release.version,
                    release.revision
                ));
            }
        }
        None => problems.add(
            "this build of Aulora doesn't know the last 1.x release yet, so it can only rehearse. \
             Add --rehearsal to try it out",
        ),
    }
}

fn complete(manifest: &Manifest, problems: &mut Problems) {
    let backfills = &manifest.migrations.backfills;
    let names: BTreeSet<&str> = BACKFILLS
        .into_iter()
        .chain(backfills.keys().map(String::as_str))
        .collect();
    for name in names {
        if backfills.get(name) != Some(&true) {
            problems.add(format!(
                "the upgrade step {name} hadn't finished on the old server. Run \"bridge prepare\" \
                 there and export again"
            ));
        }
    }
    if !manifest.external_objects.is_empty() {
        problems.add(format!(
            "{} stored files are outside the export, and this version can't fetch them",
            manifest.external_objects.len()
        ));
    }
    if manifest.identity.owners.is_empty() {
        problems.add("the export names no owner");
    }
}

/// Nothing may be left out because nobody thought of it. An empty table has nothing to
/// lose, so the report only names it.
fn unclaimed(manifest: &Manifest, options: &Options, plan: &Plan, problems: &mut Problems) {
    for table in manifest.tables.keys() {
        if !known(table) && manifest.rows(table) > 0 {
            problems.add(format!(
                "this version of Aulora doesn't know the table {table}, so its {} rows would be \
                 lost",
                manifest.rows(table)
            ));
        }
    }
    if options.rehearsal || plan.missing.is_empty() {
        return;
    }
    let mut missing: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (feature, table) in &plan.missing {
        let rows = manifest.rows(table);
        missing
            .entry(feature)
            .or_default()
            .push(format!("{table} ({rows} rows)"));
    }
    for (feature, tables) in missing {
        problems.add(format!(
            "this version of Aulora can't import {feature} yet: {}",
            tables.join(", ")
        ));
    }
}

/// People must find the sign-in methods that they used.
fn sign_in(manifest: &Manifest, settings: &Settings, problems: &mut Problems) {
    let identity = &manifest.identity;
    for (method, people) in &identity.accounts {
        if !METHODS.contains(&method.as_str()) {
            problems.add(format!(
                "{people} accounts sign in with \"{method}\", which 2.0 doesn't have"
            ));
        }
    }
    // An owner's saved value wins over the environment, so whether the two
    // servers agree only shows after the import.
    let known = oidc_issuer(manifest).is_some() || settings.env.get("OIDC_ISSUER").is_some();
    if identity.accounts.contains_key("oidc") && !known {
        problems.add(
            "people signed in with SSO, but the old server no longer had a provider for it. Set \
             OIDC_ISSUER to the issuer that they used",
        );
    }
}

/// The issuer that 1.x had for its generic provider.
pub(super) fn oidc_issuer(manifest: &Manifest) -> Option<&str> {
    let mut providers = manifest.identity.providers.iter();
    providers.find(|p| p.id == "oidc")?.issuer.as_deref()
}

fn used(manifest: &Manifest) -> impl Iterator<Item = &str> {
    let used = manifest.encryption.used.iter();
    used.map(|version| version.key_version.as_str())
}

/// The registry of 1.x, for the versions that sealed something.
pub(super) fn records(manifest: &Manifest) -> Vec<VersionRecord> {
    let encryption = &manifest.encryption;
    let used: BTreeSet<&str> = used(manifest).collect();
    encryption
        .registered
        .iter()
        .filter(|key| used.contains(key.key_version.as_str()))
        .map(|key| VersionRecord {
            version: key.key_version.clone(),
            // 1.x treated a provider that it didn't know as a local key.
            provider: ProviderKind::parse(&key.provider).unwrap_or(ProviderKind::Local),
            kek_id: key.kek_id.clone(),
            status: if key.key_version == encryption.active_key_version {
                Status::Active
            } else {
                Status::Retired
            },
            check: None,
        })
        .collect()
}

/// Fetches the key of every version. `None` if there is no point in going on.
async fn open_keys(
    manifest: &Manifest,
    settings: &Settings,
    problems: &mut Problems,
) -> Option<(Providers, Arc<Keyring>)> {
    let encryption = &manifest.encryption;
    let set = |name: &str| settings.env.get(name).is_some();
    for name in &encryption.required_secrets {
        let found = match name.as_str() {
            // The oldest servers have no key of their own and use this instead.
            "AULORA_ENCRYPTION_KEY" => set(name) || set("INSTANCE_SECRET"),
            "AULORA_KEK_WRAPPED" | "BETTER_AUTH_SECRET" => set(name),
            _ => {
                problems.add(format!(
                    "the export needs the secret {name}, which this version doesn't know"
                ));
                continue;
            }
        };
        if !found {
            problems.add(format!(
                "{name} isn't set. Copy it from the configuration of the old server"
            ));
        }
    }
    let providers = match keys::providers(settings) {
        Ok(providers) => providers,
        Err(e) => {
            problems.add(format!("the encryption keys aren't configured: {e}"));
            return None;
        }
    };
    let active = &encryption.active_key_version;
    if providers.current_version() != active {
        problems.add(format!(
            "AULORA_ENCRYPTION_KEY_VERSION is {}, but the old server used {active}. Import with \
             the old value, and change the key afterwards",
            providers.current_version()
        ));
    }
    let records = records(manifest);
    for version in used(manifest) {
        if !records.iter().any(|record| record.version == version) {
            problems.add(format!(
                "content uses the encryption key version {version}, which the old server didn't \
                 register"
            ));
        }
    }
    let ring = Keyring::load(&providers, &records).await;
    let mut usable = true;
    for version in ring.readiness() {
        if let KeyState::Blocked(e) = version.state {
            problems.add(format!("an encryption key can't be used: {e}"));
            usable = false;
        }
    }
    usable.then(|| (providers, Arc::new(ring)))
}

struct Scan {
    manifest: Manifest,
    auth_secret: Option<Secret>,
    /// Missing if the keys aren't configured, which is reported already.
    ring: Option<Arc<Keyring>>,
    /// Key versions that have opened nothing yet, and how often they failed.
    unproven: BTreeMap<String, usize>,
    /// Some stored files of each unproven version, with what they are bound to.
    files: BTreeMap<String, Vec<(String, String)>>,
    /// Some second factors: person, secret and backup codes.
    factors: Vec<(String, String, String)>,
    problems: Problems,
}

impl Scan {
    fn run(&mut self, path: &Path) {
        if let Err(e) = self.read(path) {
            self.problems.add(format!("{e:#}"));
        }
    }

    fn read(&mut self, path: &Path) -> anyhow::Result<()> {
        let expected = self.manifest.artifacts.snapshot.clone();
        let file = File::open(path).with_context(|| format!("can't open {}", path.display()))?;
        let mut meter = Meter::new("checking the export", 0, expected.bytes);
        let file = Counted {
            from: file,
            meter: &mut meter,
        };
        let (bytes, digest) =
            digest_of(file).with_context(|| format!("can't read {}", path.display()))?;
        if (bytes, digest) != (expected.bytes, expected.sha256) {
            // What follows would only repeat this for each table.
            return Err(anyhow!(
                "{SNAPSHOT} is damaged or incomplete: its digest isn't the one in the manifest. \
                 Copy the export again"
            ));
        }
        let mut archive = Archive::open(path)?;
        let mut stored = BTreeMap::new();
        let mut frozen = false;
        for (table, info) in self.manifest.tables.clone() {
            self.table(&mut archive, &table, &info, &mut stored, &mut frozen)?;
        }
        for table in archive.tables.keys() {
            if !self.manifest.tables.contains_key(table) {
                self.problems.add(format!(
                    "the archive has a table {table} that the manifest doesn't list"
                ));
            }
        }
        if !frozen {
            self.problems.add(
                "the export wasn't taken while the old server was frozen. Run \"bridge freeze\" \
                 there and export again",
            );
        }
        self.storage(&mut archive, &stored)?;
        self.keys(&mut archive);
        Ok(())
    }

    fn table(
        &mut self,
        archive: &mut Archive,
        table: &str,
        info: &TableInfo,
        stored: &mut BTreeMap<String, (u64, String)>,
        frozen: &mut bool,
    ) -> anyhow::Result<()> {
        if !archive.tables.contains_key(table) {
            if info.rows != 0 {
                self.problems.add(format!(
                    "the table {table} is missing from the archive, with {} rows",
                    info.rows
                ));
            }
            return Ok(());
        }
        let found = archive.read_table(table, &mut |_, text| {
            // Most rows are of no interest here, and parsing them all is slow.
            let sealed = !self.unproven.is_empty() && text.contains("aulora-sse-v1.");
            let known = matches!(
                table,
                STORAGE | "bridgeFreeze" | "files" | "_components/betterAuth/twoFactor"
            );
            if (sealed || known)
                && let Ok(row) = serde_json::from_str::<Value>(text)
            {
                self.prove(table, &row);
                self.remember(table, &row, stored, frozen);
            }
            Ok(())
        })?;
        if found != *info {
            self.problems.add(format!(
                "the table {table} doesn't match the manifest: {} rows instead of {}, or other \
                 content",
                found.rows, info.rows
            ));
        }
        Ok(())
    }

    /// Opens what the row holds, for key versions that haven't opened anything.
    fn prove(&mut self, table: &str, row: &Value) {
        let Some(ring) = self.ring.clone().filter(|_| !self.unproven.is_empty()) else {
            return;
        };
        for (context, value) in sealed(table, row) {
            let Some(version) = version(value) else {
                continue;
            };
            let Some(failed) = self.unproven.get_mut(version) else {
                continue;
            };
            if *failed >= TRIES {
                continue;
            }
            if ring.open_string(&context, value).is_ok() {
                self.unproven.remove(version);
            } else {
                *failed += 1;
            }
        }
    }

    fn remember(
        &mut self,
        table: &str,
        row: &Value,
        stored: &mut BTreeMap<String, (u64, String)>,
        frozen: &mut bool,
    ) {
        let text = |name: &str| row[name].as_str().map(str::to_owned);
        match table {
            STORAGE => {
                let digest = text("sha256").and_then(|digest| STANDARD.decode(digest).ok());
                if let (Some(id), Some(digest), Some(size)) =
                    (text("_id"), digest, row["size"].as_f64())
                {
                    stored.insert(id, (size as u64, hex(&digest)));
                } else {
                    self.problems
                        .add("the list of stored files has an entry that can't be read");
                }
            }
            "bridgeFreeze" => {
                *frozen |= row["_id"] == *self.manifest.freeze.id
                    && row["phase"] == "frozen"
                    && row["frozenAt"].as_f64() == Some(self.manifest.freeze.frozen_at as f64);
            }
            "files" => {
                if let (Some(version), Some(id), Some(upload)) = (
                    text("keyVersion"),
                    text("storageId"),
                    text("sealedStorageId"),
                ) && self.unproven.contains_key(&version)
                {
                    let files = self.files.entry(version).or_default();
                    if files.len() < FILE_TRIES {
                        files.push((id, upload));
                    }
                }
            }
            "_components/betterAuth/twoFactor" => {
                if self.factors.len() < TRIES
                    && let (Some(user), Some(secret), Some(codes)) =
                        (text("userId"), text("secret"), text("backupCodes"))
                {
                    self.factors.push((user, secret, codes));
                }
            }
            _ => {}
        }
    }

    /// Compares every stored file with its size and digest.
    fn storage(
        &mut self,
        archive: &mut Archive,
        stored: &BTreeMap<String, (u64, String)>,
    ) -> anyhow::Result<()> {
        let expected = &self.manifest.storage;
        let (mut hash, mut total) = (Sha256::new(), 0);
        for (id, (size, digest)) in stored {
            hash.update(format!("{id} {digest} {size}\n"));
            total += size;
        }
        let listed = (stored.len() as u64, total, hex(&hash.finalize()));
        if listed != (expected.objects, expected.bytes, expected.sha256.clone()) {
            self.problems
                .add("the list of stored files doesn't match the manifest");
        }
        let mut meter = Meter::new("checking the stored files", 0, total);
        for (id, (size, digest)) in stored {
            let found = match archive.object(id)? {
                Some(object) => Some(
                    digest_of(Counted {
                        from: object,
                        meter: &mut meter,
                    })
                    .with_context(|| format!("stored file {id} can't be read"))?,
                ),
                None => None,
            };
            match found {
                None => self
                    .problems
                    .add(format!("the stored file {id} is missing from the archive")),
                Some((bytes, sha256)) if (&bytes, &sha256) != (size, digest) => self
                    .problems
                    .add(format!("the stored file {id} is damaged")),
                Some(_) => {}
            }
        }
        for id in archive.objects.keys() {
            if !stored.contains_key(id) {
                self.problems.add(format!(
                    "the archive has a stored file {id} that its list doesn't name"
                ));
            }
        }
        Ok(())
    }

    /// Every key version has to open something real, and so does the secret of
    /// the second factors.
    fn keys(&mut self, archive: &mut Archive) {
        let Some(ring) = self.ring.clone() else {
            return;
        };
        let waiting: Vec<String> = self.unproven.keys().cloned().collect();
        for version in waiting {
            let files = self.files.remove(&version).unwrap_or_default();
            let opened = files
                .iter()
                .any(|(id, upload)| opens(archive, &ring, id, upload).unwrap_or(false));
            if !opened {
                self.problems.add(format!(
                    "the key for version {version} opens none of its data. Check \
                     AULORA_ENCRYPTION_KEY, or INSTANCE_SECRET if the old server had no key of \
                     its own"
                ));
            }
        }
        let Some(secret) = &self.auth_secret else {
            return;
        };
        let opened = self.factors.iter().any(|(user, sealed, codes)| {
            let legacy = LegacyFactor {
                secret: sealed,
                backup_codes: codes,
            };
            // It opens both values before it seals anything.
            matches!(
                ring.convert_factor(secret, user, legacy),
                Ok(_) | Err(FactorError::Envelope(_))
            )
        });
        if !opened && !self.factors.is_empty() {
            self.problems.add(
                "BETTER_AUTH_SECRET opens none of the second factors. Copy it from the \
                 configuration of the old server",
            );
        }
    }
}

/// Whether a stored file opens. It reads the file in pieces.
fn opens(archive: &mut Archive, ring: &Keyring, id: &str, upload: &str) -> anyhow::Result<bool> {
    let Some(mut object) = archive.object(id)? else {
        return Ok(false);
    };
    let mut start = Vec::new();
    let head = loop {
        if let Some((head, length)) = FileHead::parse(&start)? {
            start.drain(..length);
            break head;
        }
        let mut more = [0; 512];
        let count = object.read(&mut more)?;
        if count == 0 {
            return Ok(false);
        }
        start.extend_from_slice(&more[..count]);
    };
    let FileHead::Whole(head) = head else {
        return Ok(false);
    };
    let mut verifier = WholeVerifier::new(ring, &Context::file(upload), &head)?;
    verifier.update(&start)?;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let count = object.read(&mut buffer)?;
        if count == 0 {
            return Ok(verifier.finish().is_ok());
        }
        verifier.update(&buffer[..count])?;
    }
}
