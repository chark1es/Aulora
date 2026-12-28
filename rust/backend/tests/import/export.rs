//! Builds synthetic exports that follow `bridge-export.md`: the archive, the
//! manifest and the envelopes of 1.x. Nothing here uses the importer's code.
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use ring::{aead, hkdf};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{File, OpenOptions},
    io::{self, Cursor, Write},
    path::Path,
};
use zip::{ZipWriter, write::SimpleFileOptions};

pub const USER: &str = "_components/betterAuth/user";
pub const ACCOUNT: &str = "_components/betterAuth/account";
pub const TWO_FACTOR: &str = "_components/betterAuth/twoFactor";
pub const VERSION: &str = "1.12.0";
pub const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";
/// 16 December 2026 at noon, when everything was frozen.
pub const FROZEN: i64 = 1_797_422_400_000;

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn sha256(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// Adds to an export that is written already what is too large to hold in memory. Returns
/// its new digest.
pub fn extend(directory: &Path, add: impl FnOnce(&mut ZipWriter<File>, &mut Value)) -> String {
    let (path, list) = (
        directory.join("convex.zip"),
        directory.join("manifest.json"),
    );
    let mut manifest: Value = serde_json::from_slice(&std::fs::read(&list).unwrap()).unwrap();
    let archive = OpenOptions::new().read(true).write(true).open(&path);
    let mut zip = ZipWriter::new_append(archive.unwrap()).unwrap();
    add(&mut zip, &mut manifest);
    zip.finish().unwrap();
    let mut hash = Sha256::new();
    let bytes = io::copy(&mut File::open(&path).unwrap(), &mut hash).unwrap();
    manifest["artifacts"]["snapshot"] = json!({
        "file": "convex.zip", "bytes": bytes, "sha256": hex(&hash.finalize()),
    });
    let text = manifest.to_string();
    std::fs::write(&list, &text).unwrap();
    sha256(text.as_bytes())
}

fn derive(input: &[u8], salt: &str, info: &str) -> [u8; 32] {
    let mut key = [0; 32];
    hkdf::Salt::new(hkdf::HKDF_SHA256, salt.as_bytes())
        .extract(input)
        .expand(&[info.as_bytes()], hkdf::HKDF_SHA256)
        .unwrap()
        .fill(&mut key)
        .unwrap();
    key
}

/// The root key of a 1.x server, sealing as `lib/sse.ts` did.
#[derive(Clone)]
pub struct Root([u8; 32]);

impl Root {
    fn new(input: &[u8]) -> Self {
        Self(derive(input, "aulora/ekm/local", "aulora/ekm/master/v1"))
    }
    pub fn key(base64: &str) -> Self {
        Self::new(&STANDARD.decode(base64).unwrap())
    }
    pub fn instance_secret(secret: &str) -> Self {
        Self::new(secret.as_bytes())
    }

    fn encrypt(&self, version: &str, scope: &str, record: &str, plain: &[u8]) -> (String, Vec<u8>) {
        let key = derive(
            &self.0,
            "default",
            &format!("aulora/sse/v1/{version}/{scope}"),
        );
        let bound = format!("aulora-sse-v1|{scope}|{version}|{record}");
        // The same input always gives the same envelope. Only tests may do that.
        let seed = Sha256::digest([bound.as_bytes(), plain].concat());
        let iv: [u8; 12] = seed[..12].try_into().unwrap();
        let mut data = plain.to_vec();
        let key = aead::UnboundKey::new(&aead::AES_256_GCM, &key).unwrap();
        aead::LessSafeKey::new(key)
            .seal_in_place_append_tag(
                aead::Nonce::assume_unique_for_key(iv),
                aead::Aad::from(bound.as_bytes()),
                &mut data,
            )
            .unwrap();
        (URL_SAFE_NO_PAD.encode(iv), data)
    }

    pub fn seal(&self, version: &str, scope: &str, record: &str, text: &str) -> String {
        let (iv, data) = self.encrypt(version, scope, record, text.as_bytes());
        format!(
            "aulora-sse-v1.{version}.{iv}.{}",
            URL_SAFE_NO_PAD.encode(data)
        )
    }

    pub fn seal_file(&self, version: &str, upload: &str, bytes: &[u8]) -> Vec<u8> {
        let (iv, data) = self.encrypt(version, "file.bytes", upload, bytes);
        let header = json!({"v": 1, "kv": version, "a": "AES-256-GCM", "i": iv}).to_string();
        let length = u32::try_from(header.len()).unwrap().to_be_bytes();
        [&length[..], header.as_bytes(), &data].concat()
    }
}

/// What a 1.x server held when it was frozen.
pub struct Export {
    tables: BTreeMap<String, Vec<String>>,
    pub objects: BTreeMap<String, Vec<u8>>,
    /// Key versions with their status, and the active one.
    pub versions: Vec<(&'static str, &'static str)>,
    pub active: &'static str,
    pub providers: Value,
    rows: i64,
}

/// The archive and the tables in it, just before they are written.
pub struct Package {
    pub tables: BTreeMap<String, Vec<u8>>,
    pub objects: BTreeMap<String, Vec<u8>>,
}

impl Export {
    /// A frozen server without anything else.
    pub fn empty() -> Self {
        let mut export = Self {
            tables: BTreeMap::new(),
            objects: BTreeMap::new(),
            versions: vec![("1", "active")],
            active: "1",
            providers: json!([]),
            rows: 0,
        };
        export.row(
            "bridgeFreeze",
            "freeze1",
            json!({"phase": "frozen", "drainingAt": FROZEN - 60_000, "frozenAt": FROZEN}),
        );
        export
    }

    /// Adds a row. Convex adds the ID and a creation time with a fraction.
    pub fn row(&mut self, table: &str, id: &str, fields: Value) {
        self.rows += 1;
        let mut row = Map::new();
        row.insert("_id".into(), id.into());
        let at = (FROZEN - 1_000_000 + self.rows) as f64 + 0.25;
        row.insert("_creationTime".into(), json!(at));
        row.extend(fields.as_object().unwrap().clone());
        self.line(table, &Value::from(row).to_string());
    }

    /// Adds a line as it is, also if it isn't a row.
    pub fn line(&mut self, table: &str, line: &str) {
        self.tables
            .entry(table.into())
            .or_default()
            .push(line.into());
    }

    /// The first line that names this ID.
    pub fn line_of(&self, table: &str, id: &str) -> String {
        let wanted = format!("\"_id\":\"{id}\"");
        let mut lines = self.tables[table].iter();
        lines.find(|line| line.contains(&wanted)).unwrap().clone()
    }

    /// Changes one row that is there already.
    pub fn change(&mut self, table: &str, id: &str, edit: impl Fn(&mut Value)) {
        for line in self.tables.get_mut(table).unwrap() {
            let mut row: Value = serde_json::from_str(line).unwrap();
            if row["_id"] == id {
                edit(&mut row);
                *line = row.to_string();
            }
        }
    }

    fn package(&self) -> Package {
        let mut tables: BTreeMap<String, Vec<u8>> = self
            .tables
            .iter()
            .map(|(name, lines)| {
                let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
                (name.clone(), text.into_bytes())
            })
            .collect();
        let mut stored = String::new();
        for (id, bytes) in &self.objects {
            let digest = STANDARD.encode(Sha256::digest(bytes));
            let row = json!({
                "_id": id, "_creationTime": FROZEN as f64, "sha256": digest,
                "size": bytes.len() as f64, "contentType": "application/octet-stream",
            });
            stored.push_str(&format!("{row}\n"));
        }
        tables.insert("_storage".into(), stored.into_bytes());
        // Convex gives every component one, also if it never stored a file.
        tables.insert("_components/betterAuth/_storage".into(), Vec::new());
        let names: BTreeSet<&str> = tables
            .keys()
            .map(String::as_str)
            .filter(|name| !name.starts_with('_'))
            .collect();
        let list: String = names
            .iter()
            .enumerate()
            .map(|(id, name)| format!("{}\n", json!({"id": id as f64, "name": name})))
            .collect();
        tables.insert("_tables".into(), list.into_bytes());
        Package {
            tables,
            objects: self.objects.clone(),
        }
    }

    fn manifest(&self, package: &Package) -> Value {
        let mut tables = Map::new();
        let mut used: BTreeSet<String> = BTreeSet::new();
        for (name, bytes) in &package.tables {
            let text = String::from_utf8_lossy(bytes);
            let rows = text.lines().filter(|line| !line.trim().is_empty()).count();
            tables.insert(
                name.clone(),
                json!({"rows": rows, "bytes": bytes.len(), "sha256": sha256(bytes)}),
            );
            for part in text.split("aulora-sse-v1.").skip(1) {
                used.insert(part.split('.').next().unwrap().to_owned());
            }
        }
        // Tables that Convex never made are listed as empty.
        for name in ["noteTags", "backups", "messages", "files", "webhooks"] {
            let empty = json!({"rows": 0, "bytes": 0, "sha256": sha256(b"")});
            tables.entry(name).or_insert(empty);
        }
        let rows = |table: &str| -> Vec<Value> {
            let lines = self.tables.get(table).into_iter().flatten();
            lines
                .filter_map(|line| serde_json::from_str(line).ok())
                .collect()
        };
        for file in rows("files") {
            used.insert(file["keyVersion"].as_str().unwrap().to_owned());
        }
        let mut accounts: BTreeMap<String, u64> = BTreeMap::new();
        for account in rows(ACCOUNT) {
            let provider = account["providerId"].as_str().unwrap_or("?").to_owned();
            *accounts.entry(provider).or_default() += 1;
        }
        let owners = rows("server")
            .first()
            .map_or(json!([]), |server| server["ownerIds"].clone());
        let mut secrets = vec!["AULORA_ENCRYPTION_KEY"];
        if !rows(TWO_FACTOR).is_empty() {
            secrets.push("BETTER_AUTH_SECRET");
        }
        let list: String = package
            .objects
            .iter()
            .map(|(id, bytes)| format!("{id} {} {}\n", sha256(bytes), bytes.len()))
            .collect();
        let registered: Vec<Value> = self
            .versions
            .iter()
            .map(|(version, status)| {
                json!({
                    "keyVersion": version, "provider": "local", "kekId": "aulora-kek",
                    "status": status,
                })
            })
            .collect();
        let used: Vec<Value> = used
            .iter()
            .map(|version| json!({"keyVersion": version, "envelopes": 1, "files": 0}))
            .collect();
        json!({
            "format": "aulora-bridge-export",
            "formatVersion": 1,
            "createdAt": FROZEN + 1000,
            "source": {
                "version": VERSION, "revision": REVISION, "released": true, "apiVersion": 1,
                "engine": format!("ghcr.io/get-convex/convex-backend@sha256:{}", sha256(b"e")),
                "engineReported": "synthetic", "dependencies": {"convex": "1.0.0"},
            },
            "freeze": {"id": "freeze1", "drainingAt": FROZEN - 60_000, "frozenAt": FROZEN},
            "migrations": {
                "applied": ["restrict-kanban-editing", "grant-scheduled-calls-view"],
                "progress": [],
                "backfills": {
                    "memberRoles": true, "attachmentScopes": true, "memberCount": true,
                    "instanceCounters": true, "ownerIds": true, "ownerDeletions": true,
                    "setupMigrations": true, "encryptionKey": true,
                },
            },
            "encryption": {
                "algorithm": "AES-256-GCM", "provider": "local", "kekId": "aulora-kek",
                "activeKeyVersion": self.active, "registered": registered, "used": used,
                "keyMaterialIncluded": false, "requiredSecrets": secrets,
            },
            "identity": {
                "users": rows(USER).len(), "owners": owners, "twoFactor": rows(TWO_FACTOR).len(),
                "accounts": accounts, "usersWithoutSignIn": 0, "membersWithoutUser": 0,
                "orphanedAccounts": 0, "providers": self.providers,
            },
            "artifacts": {},
            "tables": tables,
            "storage": {
                "objects": package.objects.len(),
                "bytes": package.objects.values().map(Vec::len).sum::<usize>(),
                "sha256": sha256(list.as_bytes()), "unreferenced": 0, "missing": [],
            },
            "externalObjects": [],
            "objectStore": null,
            "jobs": {"held": {}, "refused": {}},
        })
    }

    /// Writes the export and returns the digest that the operator notes down.
    pub fn write(&self, directory: &Path) -> String {
        self.write_with(directory, |_, _| {})
    }

    /// The same, after damage to the archive or the manifest. Both files still
    /// have the digests that they should.
    pub fn write_with(
        &self,
        directory: &Path,
        edit: impl FnOnce(&mut Package, &mut Value),
    ) -> String {
        let mut package = self.package();
        let mut manifest = self.manifest(&package);
        edit(&mut package, &mut manifest);
        let archive = package.zip();
        manifest["artifacts"] = json!({
            "snapshot": {
                "file": "convex.zip", "bytes": archive.len(), "sha256": sha256(&archive),
            },
            // For the old stack only. The operator needn't copy it.
            "postgres": {"file": "postgres.dump", "bytes": 1, "sha256": sha256(b"p")},
        });
        let text = format!("{}\n", serde_json::to_string_pretty(&manifest).unwrap());
        std::fs::create_dir_all(directory).unwrap();
        std::fs::write(directory.join("convex.zip"), archive).unwrap();
        std::fs::write(directory.join("manifest.json"), &text).unwrap();
        sha256(text.as_bytes())
    }
}

impl Package {
    /// As `convex export --include-file-storage` lays it out.
    fn zip(&self) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default();
        let mut add = |name: &str, bytes: &[u8]| {
            zip.start_file(name, options).unwrap();
            zip.write_all(bytes).unwrap();
        };
        add("README.md", b"A snapshot.");
        for (table, bytes) in &self.tables {
            add(&format!("{table}/documents.jsonl"), bytes);
            if !table.starts_with('_') {
                add(&format!("{table}/generated_schema.jsonl"), b"\"any\"\n");
            }
        }
        for (id, bytes) in &self.objects {
            add(&format!("_storage/{id}.bin"), bytes);
        }
        zip.finish().unwrap().into_inner()
    }
}
