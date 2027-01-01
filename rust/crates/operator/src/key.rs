//! Older versions of the root key: whether the server still needs them, and taking one
//! out of the settings once it doesn't.
use crate::{
    env_file::{EnvFile, write_private},
    host::{Folder, Machine},
    update::Updater,
};
use anyhow::{Context, bail, ensure};
use serde_json::{Map, Value, json};

const VERSION: &str = "AULORA_ENCRYPTION_KEY_VERSION";
const RETIRED: &str = "AULORA_RETIRED_KEYS";
const PROVIDER: &str = "AULORA_EKM_PROVIDER";
/// What only the `local` provider reads, the second if there is no first.
const LOCAL: [&str; 2] = ["AULORA_ENCRYPTION_KEY", "INSTANCE_SECRET"];
/// What each provider reads to get a root key, as in `config.rs` of the crypto crate. The first
/// one of each has to be there.
const INPUTS: [(&str, &[&str]); 5] = [
    ("local", &LOCAL),
    (
        "vault",
        &[
            "AULORA_KEK_WRAPPED",
            "AULORA_EKM_KEY_ID",
            "VAULT_ADDR",
            "VAULT_TOKEN",
            "VAULT_TRANSIT_MOUNT",
            "VAULT_NAMESPACE",
        ],
    ),
    (
        "http",
        &[
            "AULORA_KEK_WRAPPED",
            "AULORA_EKM_KEY_ID",
            "EKM_PROXY_URL",
            "EKM_PROXY_TOKEN",
        ],
    ),
    (
        "gcp-kms",
        &["AULORA_KEK_WRAPPED", "GCP_KMS_KEY_NAME", "EKM_PROXY_TOKEN"],
    ),
    (
        "aws-kms",
        &[
            "AULORA_KEK_WRAPPED",
            "AWS_REGION",
            "AWS_KMS_KEY_ID",
            "AWS_ACCESS_KEY_ID",
            "AWS_SECRET_ACCESS_KEY",
            "AWS_SESSION_TOKEN",
        ],
    ),
];

/// How a key that `remove` has saved comes back. Only that one version is in its file, so whoever
/// puts the file in the place of the setting loses the keys of all others.
pub const MERGE: &str = "merge the one entry in old-key-<version>.json into the JSON object in \
    AULORA_RETIRED_KEYS, and keep every other version that is there. If that version is there \
    already with something else in it, stop, and find out first which of the two is right";

/// What `aulora backup list` says of a backup in the place of another server.
pub const OF_ANOTHER: &str = "of another server";

fn server(machine: &dyn Machine, args: &[&str]) -> anyhow::Result<String> {
    let exec = ["compose", "exec", "-T", "server", "/aulora"];
    machine.docker(&[&exec[..], args].concat(), None)
}

pub fn status(machine: &dyn Machine, folder: &Folder) -> anyhow::Result<()> {
    folder.load()?;
    machine.say(&server(machine, &["keys"])?);
    Ok(())
}

/// The backups here and off site from before that moment: first those of this server, which need
/// the old key, and then those in the places of others. One of these can be this server at an
/// earlier address, and nobody can tell from its name. The moment is written like the name of a
/// backup, and names sort by time. Both only have seconds, so the same second counts.
fn older_backups(machine: &dyn Machine, since: &str) -> anyhow::Result<(Vec<String>, Vec<String>)> {
    let run = ["compose", "run", "--rm", "-T", "operator", "backup", "list"];
    let list = machine.docker(&run, None)?;
    let names = list.lines().map(str::trim).filter(|line| !line.is_empty());
    let older = names.filter(|line| {
        // `<place>/<name>` if it is in the place of another server.
        let called = line.split_whitespace().next().unwrap_or_default();
        called.rsplit('/').next() <= Some(since)
    });
    let is_ours = |line: &String| !line.contains(OF_ANOTHER);
    Ok(older.map(str::to_owned).partition(is_ours))
}

/// What the server says about its keys: which one is active, and the older ones.
fn known(machine: &dyn Machine) -> anyhow::Result<Value> {
    serde_json::from_str(&server(machine, &["keys", "--json"])?)
        .context("the server gave an unexpected answer. Update it first")
}

/// The versions that the server still reads. The settings needn't name all of them, because
/// every version of a local key can have the same root key.
pub(crate) fn versions(machine: &dyn Machine) -> anyhow::Result<Vec<String>> {
    let known = known(machine)?;
    let older = known["older"].as_array().into_iter().flatten();
    let older = older.map(|key| &key["version"]);
    let all = std::iter::once(&known["active"]).chain(older);
    Ok(all.filter_map(Value::as_str).map(str::to_owned).collect())
}

/// Makes this version's entry say what it only has from the settings of now, before those get
/// other values for these names.
pub(crate) fn pin(env: &EnvFile, entry: &mut Value, names: &[&str]) {
    let Some(entry) = entry.as_object_mut() else {
        return;
    };
    let own = entry.get(PROVIDER).and_then(Value::as_str);
    let local = is_local(own.or(env.get(PROVIDER)));
    for name in names {
        if entry.contains_key(*name) || (local && *name != PROVIDER) {
            continue;
        }
        let value = env.get(name).unwrap_or_default();
        let value = if *name == PROVIDER && value.is_empty() {
            "local"
        } else {
            value
        };
        entry.insert((*name).into(), json!(value));
    }
}

pub(crate) fn retired(env: &EnvFile) -> anyhow::Result<Map<String, Value>> {
    let Some(text) = env.get(RETIRED) else {
        return Ok(Map::new());
    };
    serde_json::from_str(text).with_context(|| format!("{RETIRED} isn't a JSON object"))
}

/// Everything that this version's key is made from, whatever else the settings say later, and
/// nothing else, because it leaves this machine. It has the form of an entry in
/// `AULORA_RETIRED_KEYS`.
fn whole(env: &EnvFile, entry: &Value) -> anyhow::Result<Value> {
    let value = |name: &str| {
        let own = entry[name].as_str().map(str::trim);
        own.unwrap_or_else(|| env.get(name).unwrap_or_default())
    };
    let provider = match value(PROVIDER) {
        "" => "local",
        name => name,
    };
    let inputs = INPUTS.iter().find(|(name, _)| *name == provider);
    let (_, inputs) = inputs.with_context(|| format!("{PROVIDER} can't be {provider}"))?;
    let mut whole = Map::new();
    whole.insert(PROVIDER.into(), json!(provider));
    for name in *inputs {
        // Empty unsets it, also where a later setting has a value.
        whole.insert((*name).into(), json!(value(name)));
        if provider == "local" && !value(name).is_empty() {
            // The second one isn't read then, and can be the key of another version.
            break;
        }
    }
    let has = |name: &str| whole.get(name).is_some_and(|value| value != "");
    ensure!(
        has(inputs[0]) || has(LOCAL[1]),
        "the settings don't have the key of this version"
    );
    Ok(Value::Object(whole))
}

fn is_local(provider: Option<&str>) -> bool {
    provider.is_none_or(|name| name.is_empty() || name == "local")
}

/// Whether a version in the settings still takes its root key from `.env` itself.
fn reads_local(env: &EnvFile, others: &Map<String, Value>) -> bool {
    let current = env.get(PROVIDER);
    is_local(current)
        || others.values().any(|entry| {
            let provider = entry[PROVIDER].as_str().or(current);
            is_local(provider) && entry[LOCAL[0]].as_str().is_none_or(str::is_empty)
        })
}

/// Takes an older version out of the server and the settings. Its key goes into a file
/// first, because backups from before still need it. `agreed` asks the operator, who
/// has read by then which ones those are.
pub fn remove(
    machine: &dyn Machine,
    folder: &Folder,
    version: &str,
    agreed: &dyn Fn() -> anyhow::Result<bool>,
) -> anyhow::Result<()> {
    let mut env = folder.load()?;
    let current = env.get(VERSION).unwrap_or("1").to_owned();
    ensure!(
        version != current,
        "version {version} is the one in {VERSION}. New data is sealed with it"
    );
    let known = known(machine)?;
    ensure!(
        known["active"] == current.as_str(),
        "the server still seals with another version than {current}. Run: docker compose exec \
         server /aulora rotate-key"
    );
    let list = known["older"].as_array().map(Vec::as_slice);
    let key = list
        .unwrap_or_default()
        .iter()
        .find(|key| key["version"] == version);
    let mut others = retired(&env)?;
    // An earlier run may have come only this far.
    let since = match key {
        Some(key) => Some(key["backupsBefore"].as_str().with_context(|| {
            format!(
                "the server still needs version {version}. It seals everything again by itself. \
                 See: auloractl key status"
            )
        })?),
        None if others.contains_key(version) => None,
        None => bail!("the server knows no older key with the version {version}"),
    };

    let entry = others.remove(version).unwrap_or(json!({}));
    let file = folder.path().join(format!("old-key-{version}.json"));
    let whole = whole(&env, &entry).with_context(|| format!("key version {version}"))?;
    let export = json!({version: whole});
    let is_there = match std::fs::read(&file) {
        Ok(text) => {
            let saved: Value = serde_json::from_slice(&text).unwrap_or_default();
            ensure!(
                saved == export,
                "{} is there already, and it has something else in it than key version {version} \
                 alone, maybe secrets of today. Nothing was changed. Look at it, and move it \
                 somewhere else first. Then this writes a new one",
                file.display()
            );
            true
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(e).with_context(|| format!("{} can't be read", file.display())),
    };
    // The settings here can have been changed since the server started, and then this is another
    // key. Only the server knows, because it has something that the right one opens.
    let prove = [
        "compose",
        "exec",
        "-T",
        "server",
        "/aulora",
        "prove-key",
        version,
    ];
    let proven = machine.docker(&prove, Some(&export.to_string()));
    proven.with_context(|| {
        format!(
            "what {} says about key version {version} doesn't open what that version sealed, so \
             nothing was changed. The server may still have the right key: docker compose exec \
             server /aulora keys. Add it to {RETIRED} first, beside the other versions. If the version was removed before \
             and only a restore brought it back, run docker compose exec server /aulora remove-key \
             {version}",
            folder.env().display()
        )
    })?;
    machine.say(&format!(
        "Nothing on this server needs key version {version} any more. BACKUPS FROM BEFORE STILL \
         DO: without this key none of them can be opened, and nobody can help with that."
    ));
    if let Some(since) = since {
        match older_backups(machine, since) {
            Ok((ours, others)) => {
                if !ours.is_empty() {
                    machine.say(&format!("These need it:\n  {}", ours.join("\n  ")));
                }
                if !others.is_empty() {
                    machine.say(&format!(
                        "These are in the place of another server. If this one had another address \
                         before, that is its old place, and then they need it too:\n  {}",
                        others.join("\n  ")
                    ));
                }
                if ours.is_empty() && others.is_empty() {
                    machine.say(
                        "There is no such backup here or off site. Think of copies elsewhere.",
                    );
                }
            }
            Err(e) => machine.say(&format!(
                "The backups can't be listed ({e:#}). Every one with a name up to {since} needs it."
            )),
        }
    }
    let kept = known["kept"].as_array().into_iter().flatten();
    let kept: Vec<&str> = kept.filter_map(Value::as_str).collect();
    if !kept.is_empty() {
        machine.say(&format!(
            "These databases from before a restore or an update are still here, and may need it \
             too:\n  {}\nWithout this key `auloractl restore --undo` can't go back to them. Once \
             nobody wants that, `auloractl restore --forget` removes them.",
            kept.join("\n  ")
        ));
    }
    machine.say(&format!(
        "The key will be in {}. Keep that file away from this machine for as long as you keep one \
         of those backups, or a database from before a restore. To go back to one, first {MERGE}.",
        file.display()
    ));
    ensure!(agreed()?, "nothing was changed");

    // First of all, so that no moment has the key in no place.
    if !is_there {
        write_private(&file, export.to_string().as_bytes())?;
    }
    if key.is_some() {
        server(machine, &["remove-key", version])?;
    }
    if others.is_empty() {
        env.set(RETIRED, "");
    } else {
        env.set(RETIRED, &Value::Object(others.clone()).to_string());
    }
    if !reads_local(&env, &others) {
        // The key of the version that has just gone, and of nothing else.
        for name in LOCAL {
            if env.get(name).is_some() {
                env.set(name, "");
            }
        }
    }
    env.save(&folder.env())?;
    // An update by an earlier version left a copy of all settings.
    Updater {
        machine,
        folder,
        progress: &|_| {},
    }
    .tidy()?;
    machine.show(&["compose", "up", "-d"])?;
    machine.say(&format!(
        "Key version {version} is out of the settings. Move {} to another machine now.",
        file.display()
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::fake::{Fake, Temporary};

    const KEYS: &str = r#"{"active": "2", "older": [
        {"version": "1", "unusedSince": 1800000000000, "backupsBefore": "20270115T080000Z"},
        {"version": "0", "unusedSince": null, "backupsBefore": null}]}"#;

    fn server() -> Fake {
        Fake::new(|call| {
            Ok(if call.contains("keys --json") {
                KEYS.into()
            } else if call.contains("backup list") {
                "20270101T030000Z\n20270115T075959Z\n20270116T030000Z\n20270102T030000Z (off site)"
                    .into()
            } else {
                String::new()
            })
        })
    }

    fn place(settings: &[(&str, &str)]) -> Temporary {
        let place = Temporary::create();
        let mut env = EnvFile::default();
        for (name, value) in settings {
            env.set(name, value);
        }
        env.save(&place.0.env()).unwrap();
        std::fs::write(place.0.compose(), "").unwrap();
        place
    }

    /// What it says about the backups if this is the list.
    fn told_of(list: &'static str) -> String {
        let place = place(&[
            (VERSION, "2"),
            ("AULORA_ENCRYPTION_KEY", "new-key"),
            (RETIRED, r#"{"1":{"AULORA_ENCRYPTION_KEY":"old-key"}}"#),
        ]);
        let fake = Fake::new(move |call| {
            Ok(if call.contains("keys --json") {
                KEYS.into()
            } else if call.contains("backup list") {
                list.into()
            } else {
                String::new()
            })
        });
        assert!(remove(&fake, &place.0, "1", &|| Ok(false)).is_err());
        fake.said.borrow().join("\n")
    }

    /// The server had another address, and its backups from then are in the place of that.
    #[test]
    fn a_backup_under_an_earlier_address_is_named_before_the_key_goes() {
        let old =
            "team.example.com-0123456789abcdef/20261220T030000Z (off site, of another server)";
        let said = told_of(
            "20270116T030000Z\n\
             team.example.com-0123456789abcdef/20261220T030000Z (off site, of another server)\n\
             team.example.com-0123456789abcdef/20270116T030000Z (off site, of another server)",
        );
        assert!(said.contains(old), "{said}");
        assert!(said.contains("had another address"), "{said}");
        assert!(!said.contains("There is no such backup") && !said.contains("These need it"));
        assert!(!said.contains("20270116T030000Z"), "{said}");
    }

    #[test]
    fn a_backup_from_the_same_second_counts() {
        let said = told_of("20270115T080000Z\n20270115T080001Z");
        assert!(
            said.contains("These need it:\n  20270115T080000Z"),
            "{said}"
        );
        assert!(!said.contains("20270115T080001Z"), "{said}");
        let said = told_of("20270115T080001Z");
        assert!(said.contains("There is no such backup"), "{said}");
    }

    /// The way back from a restore is no backup, and is in no list of them.
    #[test]
    fn a_database_from_before_a_restore_is_named_before_the_key_goes() {
        let place = place(&[
            (VERSION, "2"),
            ("AULORA_ENCRYPTION_KEY", "new-key"),
            (RETIRED, r#"{"1":{"AULORA_ENCRYPTION_KEY":"old-key"}}"#),
        ]);
        let mut known: Value = serde_json::from_str(KEYS).unwrap();
        known["kept"] = json!(["aulora_before_20270101t000000z"]);
        let known = known.to_string();
        let fake = Fake::new(move |call| {
            Ok(if call.contains("keys --json") {
                known.clone()
            } else {
                String::new()
            })
        });
        assert!(remove(&fake, &place.0, "1", &|| Ok(false)).is_err());
        let said = fake.said.borrow().join("\n");
        for part in [
            "There is no such backup",
            "aulora_before_20270101t000000z",
            "--undo",
        ] {
            assert!(said.contains(part), "{part}: {said}");
        }
    }

    fn saved(place: &Temporary) -> Value {
        let file = place.0.path().join("old-key-1.json");
        serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
    }

    #[test]
    fn a_key_goes_only_after_its_backups_were_named_and_it_was_saved() {
        // `auloractl vault setup` leaves the settings like this.
        let place = place(&[
            ("AULORA_ENCRYPTION_KEY", "old-key"),
            (VERSION, "2"),
            (PROVIDER, "vault"),
            ("VAULT_TOKEN", "server-token"),
            (RETIRED, r#"{"1":{"AULORA_EKM_PROVIDER":"local"}}"#),
        ]);
        let before = std::fs::read(place.0.env()).unwrap();
        let fake = server();
        let no = remove(&fake, &place.0, "1", &|| Ok(false));
        assert!(no.is_err());
        assert_eq!(std::fs::read(place.0.env()).unwrap(), before);
        assert_eq!(fake.count("remove-key"), 0);
        assert!(!place.0.path().join("old-key-1.json").exists());

        let file = place.0.path().join("old-key-1.json");
        let fake = Fake::new(move |call| {
            if call.contains("remove-key 1") {
                assert!(file.exists(), "the key wasn't saved yet");
            }
            Ok(if call.contains("keys --json") {
                KEYS.into()
            } else if call.contains("backup list") {
                "20270101T030000Z\n20270115T075959Z\n20270116T030000Z\n20270102T030000Z (off site)"
                    .into()
            } else {
                String::new()
            })
        });
        remove(&fake, &place.0, "1", &|| Ok(true)).unwrap();
        let said = fake.said.borrow().join("\n");
        for needs in [
            "BACKUPS FROM BEFORE STILL DO",
            "20270101T030000Z",
            "20270115T075959Z",
            "20270102T030000Z (off site)",
            // The file has one version, and the setting can have others.
            "keep every other version",
            "stop, and find out first",
        ] {
            assert!(said.contains(needs), "{needs}: {said}");
        }
        assert!(!said.contains("20270116T030000Z"));
        // The entry works by itself, whatever the settings are then.
        // And it has nothing of today's in it, because it leaves this machine.
        let entry = json!({PROVIDER: "local", "AULORA_ENCRYPTION_KEY": "old-key"});
        assert_eq!(saved(&place), json!({"1": entry}));
        let env = place.0.load().unwrap();
        assert_eq!(env.get(RETIRED), None);
        assert_eq!(env.get("AULORA_ENCRYPTION_KEY"), None);
        assert_eq!(env.get("VAULT_TOKEN"), Some("server-token"));
        assert!(fake.position("remove-key 1") < fake.position("compose up -d"));
        let calls = fake.calls.borrow().join("\n");
        assert!(!calls.contains("old-key") && !said.contains("server-token"));
    }

    #[test]
    fn a_file_that_is_there_has_to_have_this_key_in_it() {
        let before = [
            ("AULORA_ENCRYPTION_KEY", "key-2"),
            (VERSION, "2"),
            (RETIRED, r#"{"1":{"AULORA_ENCRYPTION_KEY":"key-1"}}"#),
        ];
        let good = r#"{"1":{"AULORA_EKM_PROVIDER":"local","AULORA_ENCRYPTION_KEY":"key-1"}}"#;
        for (text, is_good) in [
            (good, true),
            // The right key with more, as earlier previews wrote it. That could be secrets of
            // today, and a value that is no text would make the whole file useless.
            (
                r#"{"1":{"AULORA_EKM_PROVIDER":"local","AULORA_ENCRYPTION_KEY":"key-1","VAULT_TOKEN":"x"}}"#,
                false,
            ),
            (
                r#"{"1":{"AULORA_EKM_PROVIDER":"local","AULORA_ENCRYPTION_KEY":"key-1","x":7}}"#,
                false,
            ),
            (
                r#"{"0":{},"1":{"AULORA_EKM_PROVIDER":"local","AULORA_ENCRYPTION_KEY":"key-1"}}"#,
                false,
            ),
            (r#"{"1":{"AULORA_ENCRYPTION_KEY":"another"}}"#, false),
            (r#"{"7":{"AULORA_ENCRYPTION_KEY":"key-1"}}"#, false),
            (&good[..40], false),
            ("", false),
        ] {
            let place = place(&before);
            let file = place.0.path().join("old-key-1.json");
            std::fs::write(&file, text).unwrap();
            let settings = std::fs::read(place.0.env()).unwrap();
            let fake = server();
            let done = remove(&fake, &place.0, "1", &|| Ok(true));
            assert_eq!(done.is_ok(), is_good, "{text}");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
            assert_eq!(fake.count("remove-key"), usize::from(is_good), "{text}");
            if let Err(e) = done {
                assert!(e.to_string().contains("there already"), "{e}");
                assert_eq!(std::fs::read(place.0.env()).unwrap(), settings);
            }
        }
    }

    /// The server runs with the first key, and somebody has put an older `.env` back.
    #[test]
    fn a_key_that_opens_nothing_is_never_the_one_that_is_kept() {
        let place = place(&[("AULORA_ENCRYPTION_KEY", "key-2"), (VERSION, "2")]);
        let before = std::fs::read(place.0.env()).unwrap();
        let fake = Fake::new(|call| {
            ensure!(!call.contains("prove-key 1"), "it doesn't open version 1");
            Ok(if call.contains("keys --json") {
                KEYS.into()
            } else {
                String::new()
            })
        });
        let error = remove(&fake, &place.0, "1", &|| panic!("it asks before it knows"));
        let error = format!("{:#}", error.unwrap_err());
        assert!(error.contains("doesn't open") && error.contains("nothing was changed"));
        assert_eq!(fake.count("remove-key"), 0);
        assert_eq!(fake.count("compose up"), 0);
        assert_eq!(std::fs::read(place.0.env()).unwrap(), before);
        assert!(!place.0.path().join("old-key-1.json").exists());
        // What was asked about is what would have been in the file, and no argument shows it.
        let asked: Value = serde_json::from_str(&fake.told.borrow()[0]).unwrap();
        let entry = json!({PROVIDER: "local", "AULORA_ENCRYPTION_KEY": "key-2"});
        assert_eq!(asked, json!({"1": entry}));
        assert!(!fake.calls.borrow().join("\n").contains("key-2"));
    }

    #[test]
    fn a_saved_key_has_what_its_provider_reads_and_nothing_else() {
        let env = |settings: &[(&str, &str)]| {
            let mut env = EnvFile::default();
            for (name, value) in settings {
                env.set(name, value);
            }
            env
        };
        let now = env(&[
            (PROVIDER, "vault"),
            ("AULORA_KEK_WRAPPED", "today"),
            ("VAULT_ADDR", "http://vault:8200"),
            ("VAULT_TOKEN", "today's"),
            ("INSTANCE_SECRET", "the first"),
        ]);
        // The oldest root key of a server from 1.x. A later one in the settings must not count.
        let first = whole(&now, &json!({PROVIDER: "local"})).unwrap();
        assert_eq!(
            first,
            json!({PROVIDER: "local", "AULORA_ENCRYPTION_KEY": "", "INSTANCE_SECRET": "the first"})
        );
        let amazon = json!({PROVIDER: "aws-kms", "AULORA_KEK_WRAPPED": "a", "AWS_REGION": "r"});
        let amazon = whole(&now, &amazon).unwrap().to_string();
        assert!(!amazon.contains("today") && amazon.contains(r#""AWS_SESSION_TOKEN":"""#));
        // Its own Vault is the one of now.
        let other = whole(&now, &json!({"AULORA_KEK_WRAPPED": "a"})).unwrap();
        assert_eq!(
            (&other["VAULT_TOKEN"], &other["AULORA_KEK_WRAPPED"]),
            (&json!("today's"), &json!("a"))
        );
        for nothing in [
            json!({PROVIDER: "http", "AULORA_KEK_WRAPPED": ""}),
            json!({PROVIDER: "x"}),
        ] {
            assert!(whole(&now, &nothing).is_err(), "{nothing}");
        }
        assert!(whole(&env(&[]), &json!({})).is_err());

        // Every setting about keys belongs to one of them.
        use crate::settings::{ENCRYPTION, SETTINGS};
        let all: Vec<&str> = SETTINGS
            .iter()
            .filter(|s| s.group == ENCRYPTION)
            .map(|s| s.name)
            .collect();
        let read = |name: &&str| INPUTS.iter().any(|(_, inputs)| inputs.contains(name));
        assert!(
            all.iter()
                .all(|name| [VERSION, RETIRED, PROVIDER].contains(name) || read(name))
        );
        assert!(
            INPUTS
                .iter()
                .flat_map(|(_, inputs)| *inputs)
                .all(|name| all.contains(name))
        );
    }

    #[test]
    fn what_another_version_needs_stays() {
        let retired =
            r#"{"0":{"AULORA_ENCRYPTION_KEY":"key-0"},"1":{"AULORA_ENCRYPTION_KEY":"key-1"}}"#;
        let place = place(&[
            ("AULORA_ENCRYPTION_KEY", "key-2"),
            (VERSION, "2"),
            (RETIRED, retired),
        ]);
        let fake = server();
        // In use, active, and unknown.
        for (version, why) in [("0", "still needs"), ("2", "New data"), ("7", "knows no")] {
            let refused = remove(&fake, &place.0, version, &|| Ok(true)).unwrap_err();
            assert!(refused.to_string().contains(why), "{refused}");
        }
        assert_eq!(fake.count("remove-key"), 0);
        remove(&fake, &place.0, "1", &|| Ok(true)).unwrap();
        assert_eq!(saved(&place)["1"]["AULORA_ENCRYPTION_KEY"], "key-1");
        let env = place.0.load().unwrap();
        assert_eq!(
            env.get(RETIRED),
            Some(r#"{"0":{"AULORA_ENCRYPTION_KEY":"key-0"}}"#)
        );
        assert_eq!(env.get("AULORA_ENCRYPTION_KEY"), Some("key-2"));
    }
}
