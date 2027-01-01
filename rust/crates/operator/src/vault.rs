//! The bundled Vault: a root key that the disk with the data doesn't hold in
//! the clear. Whoever has both `.env` and `vault-unseal.json` still has the
//! key, so the second file belongs somewhere else.
use crate::{
    check,
    env_file::{EnvFile, write_private},
    host::{Folder, Machine},
    install::random_key,
    key,
    update::Updater,
};
use anyhow::{Context, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::time::Duration;

const POLICY: &str = "aulora";
const VERSION: &str = "AULORA_ENCRYPTION_KEY_VERSION";
/// Where the bundled one is. Any other address is a Vault that somebody else looks after.
pub const ADDRESS: &str = "http://vault:8200";
/// What a root key in here needs, and gets new values in [`setup`].
const CHANGED: [&str; 7] = [
    "AULORA_EKM_PROVIDER",
    "AULORA_EKM_KEY_ID",
    "AULORA_KEK_WRAPPED",
    "VAULT_ADDR",
    "VAULT_TOKEN",
    "VAULT_TRANSIT_MOUNT",
    "VAULT_NAMESPACE",
];

struct Vault<'a> {
    machine: &'a dyn Machine,
}

impl Vault<'_> {
    /// Tokens and keys go in through standard input, never as arguments.
    fn shell(&self, script: &str, input: &str) -> anyhow::Result<String> {
        self.machine.docker(
            &["compose", "exec", "-T", "vault", "sh", "-euc", script],
            Some(input),
        )
    }

    fn status(&self) -> anyhow::Result<Value> {
        // It exits with 2 while it is sealed, which is an answer too.
        let script = "vault status -format=json || [ $? = 2 ]";
        for _ in 0..30 {
            if let Ok(text) = self.shell(script, "")
                && let Ok(status) = serde_json::from_str(&text)
            {
                return Ok(status);
            }
            self.machine.pause(Duration::from_secs(1));
        }
        bail!("Vault doesn't answer. See: docker compose logs vault")
    }

    fn unseal(&self, key: &str) -> anyhow::Result<()> {
        // `vault operator unseal` insists on a terminal or an argument.
        self.shell("vault write sys/unseal key=- > /dev/null", key)
            .map(drop)
    }

    fn as_root(&self, token: &str, script: &str, input: &str) -> anyhow::Result<String> {
        let script = format!("read -r VAULT_TOKEN; export VAULT_TOKEN; {script}");
        self.shell(&script, &format!("{token}\n{input}"))
    }
}

fn unseal_file(folder: &Folder) -> std::path::PathBuf {
    folder.path().join("vault-unseal.json")
}

/// Whether this installation has the bundled Vault.
pub fn is_on(env: &EnvFile) -> bool {
    let profiles = env.get("COMPOSE_PROFILES").unwrap_or_default();
    profiles.split(',').any(|profile| profile.trim() == "vault")
}

/// Whether a root key of this installation, the one of now or an older one, is in the bundled Vault.
/// The list of services doesn't say so: somebody can have written another one since.
pub fn is_needed(env: &EnvFile) -> bool {
    let is_in = |provider: Option<&str>, address: Option<&str>| {
        provider == Some("vault")
            && address.is_some_and(|address| address.trim_end_matches('/') == ADDRESS)
    };
    let provider = env.get("AULORA_EKM_PROVIDER");
    let address = env.get("VAULT_ADDR");
    // Whatever else is wrong with the older ones, the check of the settings or the server says so.
    let older = key::retired(env).unwrap_or_default();
    is_in(provider, address)
        || older.values().any(|entry| {
            // It only has what differs from the settings.
            let own = |name: &str| entry[name].as_str();
            is_in(
                own("AULORA_EKM_PROVIDER").or(provider),
                own("VAULT_ADDR").or(address),
            )
        })
}

/// Puts the bundled Vault back into the services if a key is in it. Says whether it was missing.
pub fn keep(env: &mut EnvFile) -> bool {
    let is_missing = !is_on(env) && is_needed(env);
    if is_missing {
        add_profile(env, "vault");
    }
    is_missing
}

/// Whether the bundled Vault runs and has to be opened.
pub fn is_closed(machine: &dyn Machine, env: &EnvFile) -> bool {
    is_on(env)
        && Vault { machine }
            .status()
            .is_ok_and(|status| status["sealed"] == true)
}

/// Opens Vault again if Compose has just replaced it, as after an update or on a
/// machine that started. The server waits for it.
pub fn reopen(machine: &dyn Machine, folder: &Folder) {
    let env = folder.load();
    if !env.is_ok_and(|env| is_closed(machine, &env)) {
        return;
    }
    if unseal(machine, folder, None).is_err() {
        machine.say(
            "Vault is closed, and its key isn't here. Run auloractl vault unseal --ask in another \
             window. The server waits for that",
        );
    }
}

/// Whether the root key is in a bundled Vault that has nothing in it, because this is another
/// machine than the one where it was made. It starts that Vault to ask it.
pub fn is_lost(machine: &dyn Machine, env: &EnvFile) -> anyhow::Result<bool> {
    let is_here = is_on(env) || is_needed(env);
    if !is_here || env.get("AULORA_EKM_PROVIDER") != Some("vault") {
        return Ok(false);
    }
    machine.docker(&["compose", "up", "-d", "vault"], None)?;
    Ok(Vault { machine }.status()?["initialized"] == false)
}

/// Whether the newest backup has Vault's storage in it. Without that, nothing of it could be
/// read on another machine.
pub fn in_backups(machine: &dyn Machine) -> anyhow::Result<()> {
    let ask = [
        "compose", "run", "--rm", "-T", "operator", "backup", "vault",
    ];
    machine.docker(&ask, None).map(drop).context(
        "if this machine is lost, nobody can read the backups, because Vault's storage isn't in \
         the newest one",
    )
}

/// Vault's volume, for one command as root. It never touches one that was set up.
const UNPACK: &str = "[ ! -e /vault/file/core/_seal-config ] || { echo 'this Vault has a key \
    already' >&2; exit 1; }; base64 -d | tar -x -f - -C /vault/file; \
    chown -R vault:vault /vault/file";

/// Brings Vault's storage back from a backup, if the one here is empty. That comes before
/// everything else of a restore, because the data can't be checked without the key.
///
/// It comes back closed, as it was copied. `vault-unseal.json` opens it, or the operator does.
pub fn bring_back(machine: &dyn Machine, folder: &Folder, backup: &str) -> anyhow::Result<()> {
    if !is_lost(machine, &folder.load()?)? {
        return Ok(());
    }
    let ask = [
        "compose", "run", "--rm", "-T", "operator", "backup", "vault", backup,
    ];
    let storage = machine.docker(&ask, None).context(
        "the root key of this server is in Vault, and the Vault here is empty. So the backup has \
         to bring it back",
    )?;
    machine.say("Bringing back Vault's storage");
    machine.docker(&["compose", "stop", "vault"], None)?;
    let run = [
        "compose",
        "run",
        "--rm",
        "-T",
        "--no-deps",
        "--entrypoint",
        "/bin/sh",
        "vault",
        "-euc",
        UNPACK,
    ];
    machine.docker(&run, Some(&storage))?;
    machine.docker(&["compose", "up", "-d", "vault"], None)?;
    unseal(machine, folder, None).with_context(|| {
        format!(
            "Vault's storage is back, and it is closed. Put vault-unseal.json into {}, or run \
             auloractl vault unseal --ask. Then run the same command again",
            folder.path().display()
        )
    })
}

/// Starts Vault, makes its key, and moves this installation's root key there.
pub fn setup(machine: &dyn Machine, folder: &Folder) -> anyhow::Result<()> {
    let mut env = folder.load()?;
    ensure!(
        env.get("AULORA_EKM_PROVIDER").is_none_or(|p| p == "local"),
        "this server's key is already in a key manager"
    );
    // Everything that this server still reads has to be readable afterwards too.
    let mut retired = key::retired(&env)?;
    let mut versions: Vec<String> = retired.keys().cloned().collect();
    if check::root_key(&env).is_some() {
        versions.extend(key::versions(machine).context(
            "the server has to run, because only it knows which keys it still needs. Run \
             auloractl install first",
        )?);
        versions.push(env.get(VERSION).unwrap_or("1").to_owned());
    }
    let vault = Vault { machine };
    machine.show(&["compose", "--profile", "vault", "up", "-d", "vault"])?;
    let status = vault.status()?;
    ensure!(
        status["initialized"] == false,
        "this Vault was set up before. Remove its volume first if nothing uses it"
    );
    let script = "vault operator init -key-shares=1 -key-threshold=1 -format=json";
    let made: Value = serde_json::from_str(&vault.shell(script, "")?)?;
    let unseal = made["unseal_keys_b64"][0]
        .as_str()
        .context("Vault gave no key")?;
    let root = made["root_token"].as_str().context("Vault gave no token")?;
    // First of all, because without it the Vault can never be opened again.
    let saved = json!({"unsealKey": unseal, "rootToken": root}).to_string();
    write_private(&unseal_file(folder), saved.as_bytes())?;
    vault.unseal(unseal)?;
    vault.as_root(
        root,
        "vault secrets enable transit > /dev/null; \
         vault write -f transit/keys/aulora-kek > /dev/null",
        "",
    )?;
    let policy = r#"path "transit/decrypt/aulora-kek" { capabilities = ["update"] }"#;
    let write = format!("cat | vault policy write {POLICY} - > /dev/null");
    vault.as_root(root, &write, policy)?;
    let token = vault.as_root(
        root,
        &format!("vault token create -orphan -policy={POLICY} -period=87600h -field=token"),
        "",
    )?;
    // A new root key under a new version. The old one stays for old data.
    let wrapped = vault.as_root(
        root,
        "vault write -field=ciphertext transit/encrypt/aulora-kek plaintext=-",
        &random_key()?,
    )?;
    ensure!(wrapped.starts_with("vault:"), "Vault sealed nothing");
    if !versions.is_empty() {
        let numbers = versions.iter().filter_map(|name| name.parse::<u32>().ok());
        let new = numbers.max().unwrap_or(0) + 1;
        for version in versions {
            // An entry has only what differs from the settings, and those change below.
            let entry = retired.entry(version).or_insert_with(|| json!({}));
            key::pin(&env, entry, &CHANGED);
        }
        env.set("AULORA_RETIRED_KEYS", &Value::Object(retired).to_string());
        env.set(VERSION, &new.to_string());
    }
    env.set("AULORA_EKM_PROVIDER", "vault");
    env.set("AULORA_EKM_KEY_ID", "aulora-kek");
    env.set("AULORA_KEK_WRAPPED", &wrapped);
    env.set("VAULT_ADDR", ADDRESS);
    env.set("VAULT_TOKEN", token.trim());
    // Of another Vault, which an older key can still be in.
    for name in ["VAULT_TRANSIT_MOUNT", "VAULT_NAMESPACE"] {
        if env.get(name).is_some() {
            env.set(name, "");
        }
    }
    add_profile(&mut env, "vault");
    env.save(&folder.env())?;
    machine.say("Vault holds the new key. Starting the server with both keys");
    take_over(machine, folder).context(
        "the new key is ready, and new data still gets the old one. Once the server runs again, \
         run docker compose exec server /aulora rotate-key and docker compose restart server",
    )?;
    machine.say(&format!(
        "New data gets the new key. Move {} to another machine: together with .env it opens \
         everything. After each restart of Vault run auloractl vault unseal.\n\
         Vault's storage goes into every backup from now on, and no earlier one has it. So run \
         auloractl backup now.\n\
         The server seals everything again with the new key. auloractl key status says when the \
         old one isn't needed any more",
        unseal_file(folder).display()
    ));
    Ok(())
}

/// The server first has to know both keys, and reads which one is in use only when
/// it starts.
fn take_over(machine: &dyn Machine, folder: &Folder) -> anyhow::Result<()> {
    let updater = Updater {
        machine,
        folder,
        progress: &|_| {},
    };
    let started = machine.show(&["compose", "up", "-d"]);
    started.map_err(|e| updater.explained(e))?;
    updater.gate()?;
    let rotate = ["compose", "exec", "-T", "server", "/aulora", "rotate-key"];
    machine.docker(&rotate, None)?;
    machine.docker(&["compose", "restart", "server"], None)?;
    updater.gate()
}

pub fn add_profile(env: &mut EnvFile, name: &str) {
    let old = env.get("COMPOSE_PROFILES").unwrap_or_default().to_owned();
    if !old.split(',').any(|profile| profile.trim() == name) {
        let new = if old.is_empty() {
            name.to_owned()
        } else {
            format!("{old},{name}")
        };
        env.set("COMPOSE_PROFILES", &new);
    }
}

pub fn remove_profile(env: &mut EnvFile, name: &str) {
    let old = env.get("COMPOSE_PROFILES").unwrap_or_default();
    let others = old.split(',').filter(|profile| profile.trim() != name);
    let others = others.collect::<Vec<_>>().join(",");
    env.set("COMPOSE_PROFILES", &others);
}

/// Opens Vault with the key from the file or, if that is elsewhere, `key`.
pub fn unseal(machine: &dyn Machine, folder: &Folder, key: Option<String>) -> anyhow::Result<()> {
    let vault = Vault { machine };
    if vault.status()?["sealed"] == false {
        machine.say("Vault is open already");
        return Ok(());
    }
    let key = match key {
        Some(key) => key,
        None => {
            let text = std::fs::read(unseal_file(folder))
                .context("vault-unseal.json isn't here. Add --ask to type the key")?;
            let saved: Value = serde_json::from_slice(&text)?;
            saved["unsealKey"]
                .as_str()
                .context("the file has no key")?
                .to_owned()
        }
    };
    ensure!(STANDARD.decode(key.trim()).is_ok(), "that isn't a key");
    vault.unseal(key.trim())?;
    machine.say("Vault is open");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::fake::{Fake, Temporary};

    /// A Vault that nobody has set up, and a server with these keys.
    fn empty(keys: &'static str) -> Fake {
        Fake::new(move |call| {
            Ok(if call.contains("keys --json") {
                keys.into()
            } else if call.contains("vault status") {
                r#"{"initialized": false, "sealed": true}"#.into()
            } else if call.contains("operator init") {
                r#"{"unseal_keys_b64": ["dW5zZWFs"], "root_token": "root-token"}"#.into()
            } else if call.contains("token create") {
                "server-token".into()
            } else if call.contains("transit/encrypt") {
                "vault:v1:sealed".into()
            } else {
                String::new()
            })
        })
    }

    #[test]
    fn every_older_key_stays_readable_too() {
        // The first has a key of its own, the second had the same as the one of now, and the
        // third is in a Vault elsewhere, of which the settings of now still say the rest.
        let fake = empty(
            r#"{"active": "5", "older": [{"version": "1"}, {"version": "2"},
            {"version": "3"}, {"version": "4"}]}"#,
        );
        let place = Temporary::create();
        let mut env = EnvFile::default();
        for (name, value) in [
            ("AULORA_ENCRYPTION_KEY", "key-5"),
            (VERSION, "5"),
            ("VAULT_ADDR", "https://elsewhere.example"),
            ("VAULT_TOKEN", "token-3"),
            ("VAULT_NAMESPACE", "synthetic"),
            (
                "AULORA_RETIRED_KEYS",
                r#"{"1":{"AULORA_ENCRYPTION_KEY":"key-1"},
                    "3":{"AULORA_EKM_PROVIDER":"vault","AULORA_KEK_WRAPPED":"vault:v1:3"}}"#,
            ),
        ] {
            env.set(name, value);
        }
        env.save(&place.0.env()).unwrap();
        std::fs::write(place.0.compose(), "").unwrap();
        setup(&fake, &place.0).unwrap();
        let env = place.0.load().unwrap();
        assert_eq!(env.get(VERSION), Some("6"));
        assert_eq!(env.get("VAULT_NAMESPACE"), None);
        let retired: Value = serde_json::from_str(env.get("AULORA_RETIRED_KEYS").unwrap()).unwrap();
        let local = json!({"AULORA_EKM_PROVIDER": "local"});
        assert_eq!(
            retired,
            json!({
                "1": {"AULORA_EKM_PROVIDER": "local", "AULORA_ENCRYPTION_KEY": "key-1"},
                "2": local,
                "3": {
                    "AULORA_EKM_PROVIDER": "vault", "AULORA_EKM_KEY_ID": "",
                    "AULORA_KEK_WRAPPED": "vault:v1:3",
                    "VAULT_ADDR": "https://elsewhere.example", "VAULT_TOKEN": "token-3",
                    "VAULT_NAMESPACE": "synthetic", "VAULT_TRANSIT_MOUNT": "",
                },
                "4": local,
                "5": local,
            })
        );
    }

    #[test]
    fn a_key_in_the_bundled_vault_keeps_it_among_the_services() {
        let after = |settings: &[(&str, &str)]| {
            let mut env = EnvFile::default();
            for (name, value) in settings {
                env.set(name, value);
            }
            let is_kept = keep(&mut env);
            let profiles = env.get("COMPOSE_PROFILES").unwrap_or_default().to_owned();
            (is_kept, profiles)
        };
        let provider = ("AULORA_EKM_PROVIDER", "vault");
        let bundled = ("VAULT_ADDR", "http://vault:8200/");
        let calls = ("COMPOSE_PROFILES", "calls");
        assert_eq!(
            after(&[provider, bundled, calls]),
            (true, "calls,vault".into())
        );
        assert_eq!(after(&[provider, bundled]), (true, "vault".into()));
        let on = ("COMPOSE_PROFILES", "calls, vault");
        assert_eq!(
            after(&[provider, bundled, on]),
            (false, "calls, vault".into())
        );
        // Only an older key is in there, and its entry says all of it or only what differs.
        for (older, address) in [
            (
                r#"{"1":{"AULORA_EKM_PROVIDER":"vault","VAULT_ADDR":"http://vault:8200"}}"#,
                "https://elsewhere.example",
            ),
            (
                r#"{"1":{"AULORA_EKM_PROVIDER":"vault"}}"#,
                "http://vault:8200",
            ),
        ] {
            let older = ("AULORA_RETIRED_KEYS", older);
            let found = after(&[older, ("VAULT_ADDR", address), calls]);
            assert_eq!(found, (true, "calls,vault".into()));
        }
        // Somebody else's Vault, an address that nothing uses any more, and no Vault at all.
        for settings in [
            &[provider, ("VAULT_ADDR", "https://elsewhere.example")][..],
            &[("AULORA_EKM_PROVIDER", "local"), bundled],
            &[("AULORA_ENCRYPTION_KEY", "key")],
        ] {
            assert_eq!(after(settings), (false, String::new()));
        }
    }

    #[test]
    fn a_server_that_does_not_say_which_keys_it_needs_keeps_its_own() {
        let fake = empty("");
        let place = Temporary::create();
        let mut env = EnvFile::default();
        env.set("AULORA_ENCRYPTION_KEY", "old-key");
        env.save(&place.0.env()).unwrap();
        std::fs::write(place.0.compose(), "").unwrap();
        let error = format!("{:#}", setup(&fake, &place.0).unwrap_err());
        assert!(error.contains("has to run"), "{error}");
        assert_eq!(place.0.load().unwrap(), env);
        assert_eq!(fake.count("operator init"), 0);
    }

    #[test]
    fn an_existing_key_stays_readable_and_no_secret_is_an_argument() {
        let fake = empty(r#"{"active": "1", "older": []}"#);
        let place = Temporary::create();
        let mut env = EnvFile::default();
        env.set("AULORA_ENCRYPTION_KEY", "old-key");
        env.set("COMPOSE_PROFILES", "calls");
        env.save(&place.0.env()).unwrap();
        std::fs::write(place.0.compose(), "").unwrap();
        setup(&fake, &place.0).unwrap();
        let env = place.0.load().unwrap();
        assert_eq!(env.get("AULORA_ENCRYPTION_KEY"), Some("old-key"));
        assert_eq!(env.get("AULORA_ENCRYPTION_KEY_VERSION"), Some("2"));
        assert_eq!(
            env.get("AULORA_RETIRED_KEYS"),
            Some(r#"{"1":{"AULORA_EKM_PROVIDER":"local"}}"#)
        );
        assert_eq!(env.get("VAULT_TOKEN"), Some("server-token"));
        assert_eq!(env.get("COMPOSE_PROFILES"), Some("calls,vault"));
        // The server knows both keys before the new one is used, and then reads it.
        let order = [
            "compose up -d",
            "health --open",
            "rotate-key",
            "restart server",
        ];
        assert!(order.map(|part| fake.position(part)).is_sorted());
        assert_eq!(fake.count("health --open"), 2);
        let calls = fake.calls.borrow().join("\n");
        for secret in ["old-key", "dW5zZWFs", "root-token", "server-token"] {
            assert!(!calls.contains(secret), "{secret}");
        }
        assert!(setup(&fake, &place.0).is_err());

        // Replaced by an update, it is opened with the key that is still here.
        let before = fake.count("sys/unseal");
        reopen(&fake, &place.0);
        assert_eq!(fake.count("sys/unseal"), before + 1);
        std::fs::remove_file(unseal_file(&place.0)).unwrap();
        reopen(&fake, &place.0);
        assert_eq!(fake.count("sys/unseal"), before + 1);
        assert!(fake.said.borrow().last().unwrap().contains("--ask"));
    }

    /// Another machine, with the `.env` of the one that is lost.
    #[test]
    fn a_new_machine_gets_its_vault_back_before_anything_else() {
        use std::{cell::Cell, rc::Rc};
        let (set_up, open) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
        let (is_set_up, is_open) = (set_up.clone(), open.clone());
        let fake = Fake::new(move |call| {
            if call.contains("base64 -d") {
                is_set_up.set(true);
            }
            if call.contains("sys/unseal") {
                is_open.set(true);
            }
            Ok(if call.contains("vault status") {
                format!(
                    r#"{{"initialized": {}, "sealed": {}}}"#,
                    is_set_up.get(),
                    !is_open.get()
                )
            } else if call.contains("backup vault 2026") {
                "c2VhbGVk".into()
            } else {
                String::new()
            })
        });
        let place = Temporary::create();
        let mut env = EnvFile::default();
        env.set("COMPOSE_PROFILES", "vault");
        env.set("AULORA_EKM_PROVIDER", "vault");
        env.save(&place.0.env()).unwrap();
        std::fs::write(place.0.compose(), "").unwrap();
        let updater = Updater {
            machine: &fake,
            folder: &place.0,
            progress: &|_| {},
        };
        // Its key is elsewhere. So it stops before it touches the database, and says what to do.
        let error = updater.restore("20261228T030000Z", false).unwrap_err();
        assert!(format!("{error:#}").contains("--ask"), "{error:#}");
        assert_eq!(fake.count("operator restore"), 0);
        assert!(!updater.interrupted().unwrap());
        assert_eq!(*fake.told.borrow(), ["", "c2VhbGVk", ""]);

        std::fs::write(unseal_file(&place.0), r#"{"unsealKey": "dW5zZWFs"}"#).unwrap();
        unseal(&fake, &place.0, None).unwrap();
        updater.restore("20261228T030000Z", false).unwrap();
        // Only once, because the Vault that is there now is the right one.
        assert_eq!(fake.count("base64 -d"), 1);
        assert!(fake.position("stop vault") < fake.position("base64 -d"));
        assert!(fake.position("sys/unseal") < fake.position("operator restore"));

        // With another key manager, or none, nothing of this happens.
        env.set("COMPOSE_PROFILES", "");
        assert!(!is_lost(&fake, &env).unwrap());
    }
}
