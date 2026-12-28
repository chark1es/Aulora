//! The push relay: an optional program that wakes phones through Apple and Google. It
//! needs keys of whoever published the apps, so most servers use one that runs elsewhere.
//!
//! It is the program of 1.9.1. That one sends a wake for UnifiedPush to any address that a
//! member's app names, also into this network. So here it gets only the keys of Apple and
//! Google, whose addresses are fixed. Phones with UnifiedPush are woken by the server itself.
use crate::{
    check::has_profile,
    env_file::EnvFile,
    host::{Folder, Machine, download},
    install,
    transcriber::ready,
    vault::{add_profile, remove_profile},
};
use anyhow::{bail, ensure};
use serde_json::Value;

pub const PROFILE: &str = "push-relay";
/// Where the server reaches it.
const HERE: &str = "http://push-relay:8790";
pub(crate) const URL: &str = "PUSH_RELAY_URL";
/// Server and relay share it.
pub(crate) const TOKEN: &str = "PUSH_RELAY_TOKEN";
const APPLE: [&str; 3] = ["APNS_KEY_ID", "APNS_TEAM_ID", "APNS_KEY_P8"];
const GOOGLE: [&str; 2] = ["FCM_PROJECT_ID", "FCM_SERVICE_ACCOUNT_JSON"];

/// What is wrong with the settings of one of the two. `None` if it isn't set up at all.
fn judge(env: &EnvFile, names: &[&str]) -> Option<Result<(), String>> {
    let (set, missing): (Vec<&str>, Vec<&str>) = names
        .iter()
        .copied()
        .partition(|name| env.get(name).is_some());
    if set.is_empty() {
        return None;
    }
    if !missing.is_empty() {
        let (set, missing) = (set.join(", "), missing.join(", "));
        return Some(Err(format!("{set} also needs {missing}")));
    }
    // With a value that it can't read, the relay ends at each start, or each wake fails.
    let key = env.get("APNS_KEY_P8").filter(|_| names == APPLE);
    if key.is_some_and(|text| !text.contains("PRIVATE KEY")) {
        return Some(Err(
            "APNS_KEY_P8 must be the whole text of the .p8 file from Apple".into(),
        ));
    }
    let account = env.get(GOOGLE[1]).filter(|_| names == GOOGLE);
    let readable = |text: &str| {
        let account = serde_json::from_str::<Value>(text).unwrap_or_default();
        ["client_email", "private_key"]
            .iter()
            .all(|name| account[name].is_string())
    };
    if account.is_some_and(|text| !readable(text)) {
        return Some(Err(
            "FCM_SERVICE_ACCOUNT_JSON must be the whole text of the service account's file from \
             Google"
                .into(),
        ));
    }
    Some(Ok(()))
}

/// Whether these settings are enough for Apple's phones, and for Google's.
pub(crate) fn usable(env: &EnvFile) -> (bool, bool) {
    let works = |names: &[&str]| matches!(judge(env, names), Some(Ok(())));
    (works(&APPLE), works(&GOOGLE))
}

/// Why the relay can't run with these settings. It says nothing while the relay is off.
pub(crate) fn problems(env: &EnvFile) -> Vec<String> {
    if !has_profile(env, PROFILE) {
        return Vec::new();
    }
    let mut problems = Vec::new();
    if env.get(TOKEN).is_none() || env.get(URL).is_none() {
        problems.push(format!(
            "the push relay is on, and {URL} or {TOKEN} is missing. Run auloractl push-relay on"
        ));
    }
    let judged = [judge(env, &APPLE), judge(env, &GOOGLE)];
    if judged.iter().all(Option::is_none) {
        problems.push(format!(
            "the push relay is on without a key, so it can wake no phone. Set {} for iPhones, or \
             {} for Android",
            APPLE.join(", "),
            GOOGLE.join(" and ")
        ));
    }
    let wrong = judged.into_iter().flatten().filter_map(Result::err);
    problems.extend(wrong.map(|why| format!("the push relay is on, and {why}")));
    problems
}

/// Whether this server uses a relay that isn't the bundled one.
pub(crate) fn elsewhere(env: &EnvFile) -> bool {
    env.get(URL)
        .is_some_and(|url| url.trim_end_matches('/') != HERE)
}

/// Writes down that it runs here.
pub(crate) fn add(env: &mut EnvFile) -> anyhow::Result<()> {
    ensure!(
        !elsewhere(env),
        "{URL} leads to a relay that runs elsewhere. Remove it from .env to use the bundled one"
    );
    env.set(URL, HERE);
    if env.get(TOKEN).is_none() {
        env.set(TOKEN, &install::password()?);
    }
    add_profile(env, PROFILE);
    Ok(())
}

/// Starts it. The caller holds the lock.
pub fn on(machine: &dyn Machine, folder: &Folder) -> anyhow::Result<()> {
    let mut env = folder.load()?;
    let updater = ready(machine, folder)?;
    add(&mut env)?;
    let problems = problems(&env);
    if !problems.is_empty() {
        bail!("{}", problems.join("\n"));
    }
    machine.say("Downloading the push relay");
    let pull = ["compose", "--profile", PROFILE, "pull", "--quiet", PROFILE];
    download(machine, &pull)?;
    env.save(&folder.env())?;
    // The server starts again too, because it gets the address and the token.
    let started = machine.show(&["compose", "up", "-d"]);
    started.map_err(|e| updater.explained(e))?;
    updater.gate()?;
    let phones = match usable(&env) {
        (true, true) => "iPhones and Android phones",
        (true, false) => "iPhones. For Android it needs a key of Google's",
        _ => "Android phones. For iPhones it needs a key of Apple's",
    };
    machine.say(&format!(
        "The push relay runs, and wakes {phones}. auloractl check says whether the server reaches it"
    ));
    Ok(())
}

/// Stops it. The keys stay in `.env`.
pub fn off(machine: &dyn Machine, folder: &Folder) -> anyhow::Result<()> {
    let mut env = folder.load()?;
    let updater = ready(machine, folder)?;
    ensure!(
        has_profile(&env, PROFILE),
        "the bundled push relay isn't on"
    );
    remove_profile(&mut env, PROFILE);
    env.set(URL, "");
    env.set(TOKEN, "");
    env.save(&folder.env())?;
    let remove = [
        "compose",
        "--profile",
        PROFILE,
        "rm",
        "--stop",
        "--force",
        PROFILE,
    ];
    machine.docker(&remove, None)?;
    machine.docker(&["compose", "up", "-d", "server"], None)?;
    updater.gate()?;
    machine.say("The push relay is off. Phones get no notifications while they sleep, unless they use UnifiedPush");
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::host::fake::{Fake, Temporary};

    /// As Apple and Google give them, without a key in them.
    pub const KEY: &str = "-----BEGIN PRIVATE KEY-----\nsynthetic\n-----END PRIVATE KEY-----";
    pub const ACCOUNT: &str =
        r#"{"client_email": "a@example.com", "private_key": "synthetic\nlines"}"#;

    fn place(values: &[(&str, &str)]) -> Temporary {
        let place = Temporary::create();
        let mut env = EnvFile::default();
        env.set("COMPOSE_PROFILES", "calls");
        for (name, value) in values {
            env.set(name, value);
        }
        env.save(&place.0.env()).unwrap();
        std::fs::write(place.0.compose(), "").unwrap();
        place
    }

    fn quiet() -> Fake {
        Fake::new(|_| Ok(String::new()))
    }

    #[test]
    fn on_and_off_again() {
        let google = [
            ("FCM_PROJECT_ID", "p"),
            ("FCM_SERVICE_ACCOUNT_JSON", ACCOUNT),
        ];
        let (place, fake) = (place(&google), quiet());
        on(&fake, &place.0).unwrap();
        let env = place.0.load().unwrap();
        assert_eq!(env.get("COMPOSE_PROFILES"), Some("calls,push-relay"));
        assert_eq!(env.get(URL), Some(HERE));
        let token = env.get(TOKEN).unwrap().to_owned();
        let said = fake.said.borrow().join("\n");
        assert!(!said.contains(&token) && !said.contains("synthetic"));
        assert!(said.contains("wakes Android phones"), "{said}");
        assert!(fake.position("pull") < fake.position("compose up -d"));
        // The file keeps the account as Google wrote it.
        assert_eq!(env.get("FCM_SERVICE_ACCOUNT_JSON"), Some(ACCOUNT));
        // Once more changes nothing.
        on(&fake, &place.0).unwrap();
        assert_eq!(place.0.load().unwrap(), env);

        off(&fake, &place.0).unwrap();
        let env = place.0.load().unwrap();
        assert_eq!(env.get("COMPOSE_PROFILES"), Some("calls"));
        assert_eq!((env.get(URL), env.get(TOKEN)), (None, None));
        assert_eq!(env.get("FCM_PROJECT_ID"), Some("p"));
        assert_eq!(fake.count("rm --stop --force push-relay"), 1);
        assert!(off(&fake, &place.0).is_err());
    }

    #[test]
    fn it_says_what_is_missing_and_starts_nothing() {
        let apple = [("APNS_KEY_ID", "k"), ("APNS_TEAM_ID", "t")];
        let with = |more: &[(&'static str, &'static str)]| [&apple[..], more].concat();
        for (values, part) in [
            (vec![], "without a key"),
            (
                with(&[]),
                "APNS_KEY_ID, APNS_TEAM_ID also needs APNS_KEY_P8",
            ),
            (
                with(&[("APNS_KEY_P8", "/keys/a.p8")]),
                "whole text of the .p8",
            ),
            (vec![("FCM_PROJECT_ID", "p")], "FCM_SERVICE_ACCOUNT_JSON"),
            (
                vec![("FCM_PROJECT_ID", "p"), ("FCM_SERVICE_ACCOUNT_JSON", "{}")],
                "service account's file",
            ),
            (vec![(URL, "https://push.example.com")], "runs elsewhere"),
        ] {
            let (place, fake) = (place(&values), quiet());
            let before = place.0.load().unwrap();
            let error = on(&fake, &place.0).unwrap_err().to_string();
            assert!(error.contains(part), "{part}: {error}");
            assert!(!error.contains("/keys/"), "{error}");
            assert_eq!(place.0.load().unwrap(), before);
            assert_eq!(fake.count("up -d"), 0);
        }
        let (place, fake) = (place(&with(&[("APNS_KEY_P8", KEY)])), quiet());
        on(&fake, &place.0).unwrap();
        assert!(fake.said.borrow().join("\n").contains("wakes iPhones"));
        assert_eq!(place.0.load().unwrap().get("APNS_KEY_P8"), Some(KEY));
    }
}
