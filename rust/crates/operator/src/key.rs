//! Older versions of the root key: whether the server still needs them, and taking one
//! out of the settings once it doesn't.
use crate::{
    env_file::{EnvFile, write_private},
    host::{Folder, Machine},
    settings::{ENCRYPTION, SETTINGS},
    update::Updater,
};
use anyhow::{Context, bail, ensure};
use serde_json::{Map, Value, json};

const VERSION: &str = "AULORA_ENCRYPTION_KEY_VERSION";
const RETIRED: &str = "AULORA_RETIRED_KEYS";
const PROVIDER: &str = "AULORA_EKM_PROVIDER";
/// What only the `local` provider reads, the second if there is no first.
const LOCAL: [&str; 2] = ["AULORA_ENCRYPTION_KEY", "INSTANCE_SECRET"];

fn server(machine: &dyn Machine, args: &[&str]) -> anyhow::Result<String> {
    let exec = ["compose", "exec", "-T", "server", "/aulora"];
    machine.docker(&[&exec[..], args].concat(), None)
}

pub fn status(machine: &dyn Machine, folder: &Folder) -> anyhow::Result<()> {
    folder.load()?;
    machine.say(&server(machine, &["keys"])?);
    Ok(())
}

/// The backups here and off site from before that moment, which need the old key. It is
/// written like the name of a backup, and names sort by time.
fn older_backups(machine: &dyn Machine, since: &str) -> anyhow::Result<Vec<String>> {
    let run = ["compose", "run", "--rm", "-T", "operator", "backup", "list"];
    let list = machine.docker(&run, None)?;
    let names = list.lines().map(str::trim).filter(|line| !line.is_empty());
    Ok(names
        .filter(|line| line.split_whitespace().next() < Some(since))
        .map(str::to_owned)
        .collect())
}

fn retired(env: &EnvFile) -> anyhow::Result<Map<String, Value>> {
    let Some(text) = env.get(RETIRED) else {
        return Ok(Map::new());
    };
    serde_json::from_str(text).with_context(|| format!("{RETIRED} isn't a JSON object"))
}

/// Everything that this version's key is made from, whatever else the settings say
/// later. It has the form of an entry in `AULORA_RETIRED_KEYS`.
fn whole(env: &EnvFile, entry: &Value) -> Value {
    let settings = SETTINGS.iter().filter(|setting| {
        setting.group == ENCRYPTION && setting.name != VERSION && setting.name != RETIRED
    });
    let value = |name: &str| match entry[name].as_str() {
        Some(own) => own.to_owned(),
        // Empty unsets it, also where a later setting has a value.
        None => env.get(name).unwrap_or_default().to_owned(),
    };
    Value::Object(
        settings
            .map(|setting| (setting.name.to_owned(), json!(value(setting.name))))
            .collect(),
    )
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
    let known: Value = serde_json::from_str(&server(machine, &["keys", "--json"])?)
        .context("the server gave an unexpected answer. Update it first")?;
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
    machine.say(&format!(
        "Nothing on this server needs key version {version} any more. BACKUPS FROM BEFORE STILL \
         DO: without this key none of them can be opened, and nobody can help with that."
    ));
    if let Some(since) = since {
        match older_backups(machine, since) {
            Ok(list) if list.is_empty() => {
                machine.say("There is no such backup here or off site. Think of copies elsewhere.");
            }
            Ok(list) => machine.say(&format!("These need it:\n  {}", list.join("\n  "))),
            Err(e) => machine.say(&format!(
                "The backups can't be listed ({e:#}). Every one with a name before {since} needs it."
            )),
        }
    }
    machine.say(&format!(
        "The key will be in {}. Keep that file away from this machine for as long as you keep one \
         of those backups. To restore one, put its content into {RETIRED} first.",
        file.display()
    ));
    ensure!(agreed()?, "nothing was changed");

    // First of all, so that no moment has the key in no place.
    if !file.exists() {
        let saved = json!({version: whole(&env, &entry)});
        write_private(&file, saved.to_string().as_bytes())?;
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
        ] {
            assert!(said.contains(needs), "{needs}: {said}");
        }
        assert!(!said.contains("20270116T030000Z"));
        // The entry works by itself, whatever the settings are then.
        let entry = &saved(&place)["1"];
        assert_eq!(entry["AULORA_ENCRYPTION_KEY"], "old-key");
        assert_eq!(entry[PROVIDER], "local");
        let env = place.0.load().unwrap();
        assert_eq!(env.get(RETIRED), None);
        assert_eq!(env.get("AULORA_ENCRYPTION_KEY"), None);
        assert_eq!(env.get("VAULT_TOKEN"), Some("server-token"));
        assert!(fake.position("remove-key 1") < fake.position("compose up -d"));
        let calls = fake.calls.borrow().join("\n");
        assert!(!calls.contains("old-key") && !said.contains("server-token"));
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
