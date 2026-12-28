//! Compares the `.env` of a 1.x server with this installation, before its data
//! moves in. It names settings and never shows a value, because most of them
//! are secrets. It changes nothing without a question.
use crate::{
    check,
    env_file::EnvFile,
    host::{Folder, Machine},
    push_relay,
    settings::{
        self, CALLS, CHAT, CONNECTED, ENCRYPTION, LICENSE, MAIL, MOVE, OBJECTS, PUSH, SETTINGS,
        SIGN_IN, Setting,
    },
};
use anyhow::{Context, ensure};
use std::{collections::BTreeSet, path::Path};
use url::Url;

/// Asks a question that only a yes answers.
pub type Ask<'a> = &'a dyn Fn(&str) -> bool;

const SITE: &str = "AULORA_SITE_URL";
const LEGACY: &str = "AULORA_LEGACY_ORIGIN";
const LEGACY_HOSTS: &str = "AULORA_LEGACY_HOSTS";
const KEY: &str = "AULORA_ENCRYPTION_KEY";
const OLDEST_KEY: &str = "INSTANCE_SECRET";

/// What matters after a move. The database, the storage and the versions of this
/// installation are its own. `settings-1.9.1.txt` says for each name of 1.x whether it is
/// compared, and why not.
const GROUPS: [&str; 8] = [
    MAIL, SIGN_IN, CHAT, MOVE, ENCRYPTION, PUSH, CONNECTED, LICENSE,
];

/// Names in 2.0 and in 1.x, where they aren't the same.
const RENAMED: [(&str, &str); 3] = [
    (SITE, "SITE_URL"),
    (LEGACY, "CONVEX_CLOUD_ORIGIN"),
    ("AULORA_MAX_UPLOAD", "NGINX_CLIENT_MAX_BODY_SIZE"),
];

/// A bucket somewhere else. The bundled storage has a password of its own.
const STORAGE: [(&str, &str); 4] = [
    ("S3_ENDPOINT_URL", "S3_ENDPOINT_URL"),
    ("S3_REGION", "AWS_REGION"),
    ("S3_ACCESS_KEY", "MINIO_ROOT_USER"),
    ("S3_SECRET_KEY", "MINIO_ROOT_PASSWORD"),
];

/// `VAPID_SUBJECT` as every 1.x installation got it.
const PLACEHOLDER: &str = "mailto:owner@example.com";

/// Set by an operator who wanted something that 2.0 does otherwise.
const GONE: &[(&[&str], &str)] = &[
    (
        &["AULORA_ICE_SERVERS"],
        "TURN_URLS and TURN_SECRET name the relay, and LIVEKIT_STUN_SERVERS other servers",
    ),
    (
        &["TRUSTED_ORIGINS"],
        "a server has one address, AULORA_SITE_URL",
    ),
    (
        &["TURN_EXTERNAL_IP"],
        "NODE_IP is this machine's own address",
    ),
    (
        &["TURN_PORT", "TURN_TLS_PORT"],
        "the relay always listens on 3478, and on 5349 with TLS",
    ),
    (
        &["TURN_TLS_CERT", "TURN_TLS_KEY"],
        "the relay takes the certificate in AULORA_TLS_DIR",
    ),
    (
        &[
            "INVITE_RATE_LIMIT",
            "INVITE_RATE_WINDOW_MS",
            "INVITE_PENDING_LIMIT",
            "INVITE_REDEEM_RATE_LIMIT",
            "INVITE_REDEEM_RATE_WINDOW_MS",
        ],
        "the limits of invites are fixed, and as 1.x had them without a setting",
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Missing,
    Different,
    /// 1.x let Compose replace a `$` in it, so only a person can tell.
    Unclear,
}

struct Found {
    setting: &'static Setting,
    value: String,
    state: State,
}

fn host(address: &str) -> Option<String> {
    // `turn:` addresses have no `//`.
    let address = address.split(['?', ',']).next().unwrap_or_default();
    let address = match address.split_once(':') {
        Some(("turn" | "turns" | "stun", rest)) => format!("turn://{rest}"),
        _ => address.to_owned(),
    };
    Some(Url::parse(&address).ok()?.host_str()?.to_owned())
}

/// A transcriber that isn't the one next to the old server.
fn own_transcriber(old: &EnvFile) -> bool {
    let site = old.get("SITE_URL").and_then(host);
    let host = old.get("TRANSCRIBER_URL").and_then(host);
    host.is_some_and(|host| host != "transcriber" && Some(host) != site)
}

/// Whether the old server's phones were woken by a relay on another machine. That one goes on.
fn relay_elsewhere(old: &EnvFile) -> bool {
    let site = old.get("SITE_URL").and_then(host);
    let own = [
        "push-relay",
        "localhost",
        "127.0.0.1",
        "host.docker.internal",
    ];
    old.get(push_relay::URL)
        .and_then(host)
        .is_some_and(|host| !own.contains(&host.as_str()) && Some(host) != site)
}

/// Two ways to write the same thing are no difference.
fn plain(name: &str, value: &str) -> String {
    let value = value.trim();
    match name {
        SITE => check::site_url(value).unwrap_or_else(|_| value.to_owned()),
        _ if name.starts_with("VAPID_") => value.trim_end_matches('=').to_owned(),
        // An issuer has to be the same to the letter.
        "OIDC_ISSUER" => value.to_owned(),
        _ if value.starts_with("http") => value.trim_end_matches('/').to_owned(),
        _ => value.to_owned(),
    }
}

/// Every pair of names to compare, and only those that say something here.
fn pairs(old: &EnvFile) -> Vec<(&'static str, &'static str)> {
    let site = old.get("SITE_URL").and_then(host);
    // The old server's own LiveKit and relay stay behind with it.
    let elsewhere = |name: &str| {
        old.get(name)
            .and_then(host)
            .is_some_and(|h| Some(h) != site)
    };
    let (livekit, relay) = (elsewhere("LIVEKIT_URL"), elsewhere("TURN_URLS"));
    let transcriber = own_transcriber(old);
    // The keys of a relay that ran next to the old server, if this one can read them.
    let pushed_from_afar = relay_elsewhere(old);
    let (apple, google) = match pushed_from_afar {
        true => (false, false),
        false => push_relay::usable(old),
    };
    let amazon = old.get("AULORA_EKM_PROVIDER") == Some("aws-kms");
    // No backup would be made here with a number that 1.x alone put up with.
    let within = |name: &str, range: std::ops::RangeInclusive<u32>| {
        let number = old.get(name).and_then(|value| value.parse::<u32>().ok());
        number.is_some_and(|number| range.contains(&number))
    };
    let mut pairs = RENAMED.to_vec();
    for setting in SETTINGS {
        let name = setting.name;
        let wanted = match name {
            // In 1.x it was also the region of the storage.
            "AWS_REGION" => amazon,
            // Only a server without a key of its own used it for the content.
            OLDEST_KEY => check::root_key(old) == Some(OLDEST_KEY),
            "BACKUP_HOUR_UTC" => within(name, 0..=23),
            "BACKUP_RETENTION" => within(name, 1..=3650),
            "AULORA_AUTO_UPDATE" | "AULORA_UPDATE_CHANNEL" => true,
            "TRANSCRIBER_URL" | "TRANSCRIBER_TOKEN" => transcriber,
            push_relay::URL => pushed_from_afar,
            push_relay::TOKEN => pushed_from_afar || apple || google,
            // On is what this server does anyway. 1.x had it on only with `1`.
            "UNIFIEDPUSH_ENABLED" => old.get(name) != Some("1"),
            _ if name.starts_with("APNS_") => apple,
            _ if name.starts_with("FCM_") => google,
            // They say something only about a server that wrote transcripts.
            _ if name.starts_with("TRANSCRIBER_") => old.get("TRANSCRIBER_TOKEN").is_some(),
            _ if name.starts_with("LIVEKIT_") => livekit,
            _ if name.starts_with("TURN_") => relay,
            _ => {
                GROUPS.contains(&setting.group)
                    || setting.group == CALLS
                    || name.starts_with("UPLOAD_")
            }
        };
        if wanted {
            pairs.push((name, name));
        }
    }
    let bucket = old.get("S3_ENDPOINT_URL").and_then(host);
    if bucket.is_some_and(|host| host != "minio") {
        pairs.extend(STORAGE);
    }
    pairs
}

fn compare(old: &EnvFile, new: &EnvFile) -> Vec<Found> {
    let mut found = Vec::new();
    for (name, before) in pairs(old) {
        let (Some(value), Some(setting)) = (old.exact(before), settings::find(name)) else {
            continue;
        };
        if value.trim() == PLACEHOLDER {
            continue;
        }
        let same = |other: &str| plain(name, other) == plain(name, value);
        let state = match new.exact(name) {
            Some(here) if same(here) => continue,
            None if same(setting.default) => continue,
            _ if value.contains('$') => State::Unclear,
            Some(_) => State::Different,
            // With both, 2.0 would take the newer one.
            None if name == OLDEST_KEY && new.get(KEY).is_some() => State::Different,
            None => State::Missing,
        };
        found.push(Found {
            setting,
            value: value.to_owned(),
            state,
        });
    }
    found
}

fn names<'a>(found: impl IntoIterator<Item = &'a Found>) -> String {
    let names: Vec<_> = found.into_iter().map(|f| f.setting.name).collect();
    names.join(", ")
}

fn take(env: &mut EnvFile, found: &Found) {
    let name = found.setting.name;
    env.set(name, &found.value);
    if name == OLDEST_KEY {
        env.set(KEY, "");
    }
    if name == LEGACY
        && let Some(host) = host(&found.value)
    {
        let hosts = env.get(LEGACY_HOSTS).unwrap_or_default().to_owned();
        if !hosts.split(' ').any(|known| known == host) {
            env.set(LEGACY_HOSTS, format!("{hosts} {host}").trim());
        }
    }
}

/// The proxy serves nothing but the old addresses at an old name. The API of most
/// 1.x servers had the name of the site and another port, and the site answers those
/// itself. Only after everything was taken over is it certain what its name is.
fn keep_own_name(env: &mut EnvFile) {
    let (Some(site), Some(hosts)) = (env.get(SITE).and_then(host), env.get(LEGACY_HOSTS)) else {
        return;
    };
    let old = hosts.split_whitespace();
    let old: Vec<_> = old.filter(|name| !check::same_host(name, &site)).collect();
    let old = old.join(" ");
    if old != hosts {
        env.set(LEGACY_HOSTS, &old);
    }
}

/// What people get here instead of what the old server allowed. Nobody can tell from a name
/// that they soon send 30 messages in a burst and no more.
fn instead(found: &Found) -> Option<String> {
    let Setting {
        name,
        default,
        help,
        ..
    } = *found.setting;
    let number = default.starts_with(|c: char| c.is_ascii_digit()) && !default.contains(' ');
    let known = number || ["true", "false"].contains(&default);
    (found.state == State::Missing && known)
        .then(|| format!("{name} is {default} here if you don't take it over. {help}"))
}

/// Phones that the old server's own relay woke, and that nothing wakes here.
fn silent_phones(old: &EnvFile) -> Vec<String> {
    if relay_elsewhere(old) {
        return Vec::new();
    }
    let mut remarks = Vec::new();
    let has = |name: &str| old.get(name).is_some();
    let (apple, google) = push_relay::usable(old);
    for (used, taken, phones, key) in [
        (has("APNS_KEY_ID"), apple, "iPhones", "APNS_KEY_P8"),
        (
            has("FCM_PROJECT_ID"),
            google,
            "Android phones",
            "FCM_SERVICE_ACCOUNT_JSON",
        ),
    ] {
        if used && !taken {
            remarks.push(format!(
                "the old server had a push relay of its own for {phones}, and its key can't be \
                 taken over, for example because it was in a file. Put the whole text of the key \
                 into {key} here, the other settings next to it, and run auloractl push-relay on. \
                 Until then these phones aren't woken"
            ));
        }
    }
    // This server needs no relay for UnifiedPush.
    let only_unified = old.get("UNIFIEDPUSH_ENABLED") == Some("1");
    let keyless = !has("APNS_KEY_ID") && !has("FCM_PROJECT_ID");
    if has(push_relay::URL) && keyless && !only_unified {
        remarks.push(format!(
            "the old server's {} leads to the old machine. Without a push relay no phone is \
             woken through Apple or Google. Name one that goes on running, or see auloractl \
             push-relay on",
            push_relay::URL
        ));
    }
    remarks
}

/// What the old server had and nothing here takes over.
fn remarks(old: &EnvFile, new: &EnvFile) -> Vec<String> {
    let mut remarks = Vec::new();
    let has = |name: &str| old.get(name).is_some();
    if (has("LIVEKIT_URL") || has("LIVEKIT_API_KEY")) && new.get("LIVEKIT_URL").is_none() {
        remarks.push("the old server had calls. Add them with auloractl install --calls".into());
    }
    if has("TURN_URLS") && new.get("TURN_URLS").is_none() {
        remarks.push("the old server had a call relay. See auloractl install --relay".into());
    }
    let port = |name: &str| Url::parse(old.get(name)?).ok()?.port_or_known_default();
    let (site, api) = (port("SITE_URL"), port("CONVEX_CLOUD_ORIGIN"));
    if api.is_some() && api != site {
        remarks.push(
            "the old server's API had a port of its own. Apps of 1.x learn only there that they \
             must update, so after the move this proxy has to have that port too. Add it under \
             ports in compose.override.yaml"
                .into(),
        );
    }
    if has("TRANSCRIBER_TOKEN") && !own_transcriber(old) && new.get("TRANSCRIBER_TOKEN").is_none() {
        remarks.push(
            "the old server could write transcripts. If people used that, run auloractl \
             transcriber on after the move"
                .into(),
        );
    }
    remarks.extend(silent_phones(old));
    if old.get("BOT_RUNNER_ENABLED") != Some("false") && has("BOT_RUNNER_TOKEN") {
        remarks.push(
            "the old server could run bots that people wrote in it. This one runs none, and it \
             isn't decided yet whether 2.0 will. Such bots move with the rest and stand still. Bots \
             that run elsewhere go on"
                .into(),
        );
    }
    const LOG: &str = "AUDIT_LOG_RETENTION_DAYS";
    if !has(LOG) && new.get(LOG).is_none() {
        remarks.push(format!(
            "the old server kept its audit log for 180 days. This one keeps it until an owner \
             decides. For the same as before, set {LOG}=180"
        ));
    }
    const NIGHTLY: &str = "BACKUP_ENABLED";
    if old.get(NIGHTLY).is_some_and(|value| value != "true") && new.get(NIGHTLY) != Some("false") {
        remarks.push(format!(
            "the old server made no backup at night, and this one does. {NIGHTLY}=false turns \
             that off"
        ));
    }
    if old.get("AULORA_ENCRYPTION_ENABLED") == Some("false") {
        remarks.push("the old server stored content unencrypted. This one always encrypts".into());
    }
    for (names, why) in GONE {
        let set: Vec<_> = names.iter().copied().filter(|name| has(name)).collect();
        if !set.is_empty() {
            remarks.push(format!("2.0 has no {}: {why}", set.join(", ")));
        }
    }
    remarks
}

/// Says what is missing or differs, and takes over what `ask` allows.
pub fn run(
    machine: &dyn Machine,
    folder: &Folder,
    path: &Path,
    ask: Ask<'_>,
) -> anyhow::Result<()> {
    ensure!(path.is_file(), "there is no file {}", path.display());
    let old = EnvFile::load(path)?;
    ensure!(
        old.get("SITE_URL").is_some() || old.get("CONVEX_CLOUD_ORIGIN").is_some(),
        "{} isn't the .env of a 1.x server: it has no SITE_URL",
        path.display()
    );
    let mut env = folder
        .load()
        .context("write the settings first, with auloractl install --no-start")?;
    let found = compare(&old, &env);
    let of = |state: State| found.iter().filter(move |f| f.state == state);
    let mut lines = Vec::new();
    for (state, words) in [
        (State::Missing, "missing here"),
        (State::Different, "different here"),
        (
            State::Unclear,
            "to compare yourself, because of a $ that Compose may have replaced",
        ),
    ] {
        if of(state).next().is_some() {
            lines.push(format!("- {words}: {}", names(of(state))));
        }
    }
    let compared = match lines.is_empty() {
        true => "The old server's settings are all here".to_owned(),
        false => format!(
            "Compared with the old server's settings, by name only:\n{}",
            lines.join("\n")
        ),
    };
    machine.say(&compared);
    let mut notes: Vec<_> = found.iter().filter_map(instead).collect();
    notes.extend(remarks(&old, &env));
    if !notes.is_empty() {
        machine.say(&format!("Good to know:\n- {}", notes.join("\n- ")));
    }
    if found.is_empty() {
        return Ok(());
    }

    // Data that is already here was sealed with the keys of now.
    let ran = machine.docker(&["compose", "ps", "--all", "--quiet"], None);
    let fresh = ran.is_ok_and(|containers| containers.is_empty());
    let locked = |f: &Found| f.setting.group == ENCRYPTION && !fresh;
    if found.iter().any(locked) {
        machine.say(
            "The encryption keys stay as they are, because something has run here already. If this \
             server has no data yet, remove it with its volumes and install it again with the old \
             keys",
        );
    }
    let before = check::problems(&env);
    let mut taken = Vec::new();
    let missing: Vec<_> = of(State::Missing).filter(|&f| !locked(f)).collect();
    if !missing.is_empty()
        && ask(&format!(
            "Take over what is missing here ({})? yes or no",
            names(missing.iter().copied())
        ))
    {
        taken.extend(missing);
    }
    // A group belongs together, such as the two halves of a key.
    let different: Vec<_> = of(State::Different).filter(|&f| !locked(f)).collect();
    let mut groups = BTreeSet::new();
    for one in &different {
        let group = one.setting.group;
        if !groups.insert(group) {
            continue;
        }
        let ours: Vec<&Found> = different
            .iter()
            .copied()
            .filter(|f| f.setting.group == group)
            .collect();
        let warning = match group {
            OBJECTS => ". The server then uses that storage, with a bucket of its own",
            _ => "",
        };
        if ask(&format!(
            "{group}: replace {} here with the old server's{warning}? yes or no",
            names(ours.iter().copied())
        )) {
            taken.extend(ours);
        }
    }
    if taken.is_empty() {
        machine.say("No setting was changed");
        return Ok(());
    }
    for found in &taken {
        take(&mut env, found);
    }
    // Unless this server has been given another one already.
    let relay = !push_relay::elsewhere(&env)
        && taken.iter().any(|found| {
            let name = found.setting.name;
            name.starts_with("APNS_") || name.starts_with("FCM_")
        });
    if relay {
        push_relay::add(&mut env)?;
    }
    keep_own_name(&mut env);
    let mut problems = check::problems(&env);
    problems.retain(|problem| !before.contains(problem));
    ensure!(
        problems.is_empty(),
        "nothing was changed, because the settings wouldn't fit together:\n- {}",
        problems.join("\n- ")
    );
    env.save(&folder.env())?;
    machine.say(&format!("Took over {}", names(taken.iter().copied())));
    if relay {
        machine.say(
            "The push relay moves along. It starts with this server, and goes on waking phones",
        );
    }
    if !fresh {
        machine.say("What runs here has the old settings until you run auloractl install");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        host::fake::{Fake, Temporary},
        push,
    };

    const OLD: &str = "\
SITE_URL=https://team.example.com/
CONVEX_CLOUD_ORIGIN=https://convex.example.com
INSTANCE_SECRET=synthetic-instance
AULORA_ENCRYPTION_KEY=synthetic-root
BETTER_AUTH_SECRET=synthetic-auth
AULORA_EKM_PROVIDER=local
POSTGRES_PASSWORD=synthetic-postgres
MINIO_ROOT_PASSWORD=synthetic-minio
S3_ENDPOINT_URL=http://minio:9000
AWS_REGION=eu-central-1
OIDC_ISSUER=https://id.example.com/
SMTP_HOST=old-mail.example.com
SMTP_PASSWORD=synthetic$word
LIVEKIT_URL=wss://team.example.com/livekit
LIVEKIT_API_SECRET=synthetic-livekit
";

    fn installed(more: &[(&str, &str)]) -> Temporary {
        let place = Temporary::create();
        let mut env = EnvFile::default();
        for (name, value) in [
            (SITE, "https://team.example.com"),
            ("AULORA_EMAIL_FROM", "Aulora <a@example.com>"),
            ("SMTP_HOST", "mail.example.com"),
            (KEY, "synthetic-new"),
            ("POSTGRES_PASSWORD", "another"),
        ] {
            env.set(name, value);
        }
        for (name, value) in more {
            env.set(name, value);
        }
        env.save(&place.0.env()).unwrap();
        std::fs::write(place.0.compose(), "").unwrap();
        place
    }

    /// The list of settings with this state, by name.
    fn listed(old: &str, place: &Temporary, state: State) -> String {
        let found = compare(&EnvFile::parse(old), &place.0.load().unwrap());
        names(found.iter().filter(|f| f.state == state))
    }

    fn file(place: &Temporary, text: &str) -> std::path::PathBuf {
        let path = place.0.path().join("old.env");
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn it_lists_what_matters_and_nothing_of_the_old_machine() {
        let place = installed(&[("OIDC_ISSUER", "https://id.example.com/")]);
        assert_eq!(
            listed(OLD, &place, State::Missing),
            "AULORA_LEGACY_ORIGIN, BETTER_AUTH_SECRET"
        );
        assert_eq!(
            listed(OLD, &place, State::Different),
            format!("SMTP_HOST, {KEY}")
        );
        assert_eq!(listed(OLD, &place, State::Unclear), "SMTP_PASSWORD");
        // Storage and calls of someone else move along.
        let old = "SITE_URL=https://team.example.com\n\
                   S3_ENDPOINT_URL=https://s3.example.com\nMINIO_ROOT_USER=me\n\
                   MINIO_ROOT_PASSWORD=synthetic\nLIVEKIT_URL=wss://calls.example.com\n\
                   TURN_URLS=turn:relay.example.com:3478\nTURN_SECRET=synthetic\n";
        assert_eq!(
            listed(old, &place, State::Missing),
            "LIVEKIT_URL, TURN_URLS, TURN_SECRET, S3_ENDPOINT_URL, S3_ACCESS_KEY, S3_SECRET_KEY"
        );
    }

    /// Every setting of 1.x, with a reason after the names that aren't compared.
    const OLD_NAMES: &str = include_str!("settings-1.9.1.txt");

    #[test]
    fn every_setting_of_the_old_server_is_compared_or_has_a_reason() {
        let mut old = EnvFile::default();
        let names = OLD_NAMES.lines().filter(|line| !line.starts_with('#'));
        let names: Vec<_> = names
            .map(|line| match line.split_once(": ") {
                Some((name, why)) => (name, Some(why)),
                None => (line, None),
            })
            .collect();
        for (name, _) in &names {
            old.set(name, "9");
        }
        // Whatever depends on another setting counts here.
        for (name, value) in [
            ("SITE_URL", "https://team.example.com"),
            ("LIVEKIT_URL", "wss://calls.example.com"),
            ("TURN_URLS", "turn:relay.example.com:3478"),
            ("TRANSCRIBER_URL", "https://words.example.com"),
            ("S3_ENDPOINT_URL", "https://s3.example.com"),
            ("AULORA_EKM_PROVIDER", "aws-kms"),
            ("APNS_KEY_P8", push_relay::tests::KEY),
            ("FCM_SERVICE_ACCOUNT_JSON", push_relay::tests::ACCOUNT),
        ] {
            old.set(name, value);
        }
        let mut compared: BTreeSet<_> = pairs(&old).into_iter().map(|(_, old)| old).collect();
        old.set(KEY, "");
        old.set("AULORA_EKM_PROVIDER", "local");
        compared.extend(pairs(&old).into_iter().map(|(_, old)| old));
        // Either the address of a relay moves along, or its keys.
        old.set(push_relay::URL, "https://push.example.com");
        compared.extend(pairs(&old).into_iter().map(|(_, old)| old));
        for (name, why) in &names {
            assert_eq!(compared.contains(name), why.is_none(), "{name}");
        }
        for name in GONE.iter().flat_map(|(names, _)| *names) {
            assert!(names.iter().any(|(known, _)| known == name), "{name}");
        }
    }

    #[test]
    fn a_limit_that_people_would_notice_is_named_and_comes_over() {
        let place = installed(&[]);
        let old = format!(
            "{OLD}SEND_RATE_LIMIT=98765\nSEND_RATE_WINDOW_MS=10000\nBACKUP_HOUR_UTC=22\n\
             BACKUP_RETENTION=0\nBACKUP_ENABLED=false\nINVITE_PENDING_LIMIT=98765\n\
             TRANSCRIBER_THREADS=3\n"
        );
        // Equal to what this server has anyway, unusable here, and without a transcriber.
        assert_eq!(
            listed(&old, &place, State::Missing),
            "AULORA_LEGACY_ORIGIN, OIDC_ISSUER, SEND_RATE_LIMIT, BACKUP_HOUR_UTC, \
             BETTER_AUTH_SECRET"
        );
        let (public, private) = push::new_keys().unwrap();
        let old = format!("{old}VAPID_PUBLIC_KEY={public}\nVAPID_PRIVATE_KEY={private}\n");
        let path = file(&place, &old);
        let fake = Fake::new(|_| Ok(String::new()));
        run(&fake, &place.0, &path, &|question| {
            question.starts_with("Take")
        })
        .unwrap();
        let env = place.0.load().unwrap();
        assert_eq!(env.get("SEND_RATE_LIMIT"), Some("98765"));
        assert_eq!(env.get("BACKUP_HOUR_UTC"), Some("22"));
        let said = fake.said.borrow().join("\n");
        for part in [
            "Good to know:\n- SEND_RATE_LIMIT is 30 here if you don't take it over. How many",
            "BACKUP_HOUR_UTC is 3 here",
            "BACKUP_ENABLED=false turns that off",
            "2.0 has no INVITE_PENDING_LIMIT: ",
        ] {
            assert!(said.contains(part), "{part}: {said}");
        }
        assert!(!said.contains("98765"), "{said}");
    }

    #[test]
    fn no_value_is_shown_and_no_answer_changes_nothing() {
        let place = installed(&[]);
        let path = file(&place, OLD);
        let fake = Fake::new(|_| Ok(String::new()));
        let before = place.0.load().unwrap();
        let asked = std::cell::RefCell::new(Vec::new());
        let no = |question: &str| {
            asked.borrow_mut().push(question.to_owned());
            false
        };
        run(&fake, &place.0, &path, &no).unwrap();
        assert_eq!(place.0.load().unwrap(), before);
        assert_eq!(asked.borrow().len(), 3, "{asked:?}");
        let shown = fake.said.borrow().join("\n") + &asked.borrow().join("\n");
        for value in ["synthetic", "old-mail", "convex.example", "id.example"] {
            assert!(!shown.contains(value), "{shown}");
        }
        assert!(shown.contains("No setting was changed") && shown.contains("--calls"));
    }

    #[test]
    fn what_was_allowed_comes_over() {
        let place = installed(&[]);
        let (public, private) = push::new_keys().unwrap();
        let old = format!("{OLD}VAPID_PUBLIC_KEY={public}\nVAPID_PRIVATE_KEY={private}\n");
        let path = file(&place, &old);
        let fake = Fake::new(|_| Ok(String::new()));
        run(&fake, &place.0, &path, &|question| {
            !question.starts_with("Mail")
        })
        .unwrap();
        let env = place.0.load().unwrap();
        assert_eq!(env.get(KEY), Some("synthetic-root"));
        assert_eq!(env.get("BETTER_AUTH_SECRET"), Some("synthetic-auth"));
        assert_eq!(env.get(push::PUBLIC), Some(public.as_str()));
        assert_eq!(env.get(LEGACY_HOSTS), Some("convex.example.com"));
        assert_eq!(env.get("SMTP_HOST"), Some("mail.example.com"));
        assert_eq!(env.get("POSTGRES_PASSWORD"), Some("another"));
        assert_eq!(env.get(OLDEST_KEY), None);
        // Half a key pair would end everyone's notifications.
        let half = format!("{OLD}VAPID_PUBLIC_KEY={public}\n");
        let other = installed(&[]);
        let path = file(&other, &half);
        let error = run(&fake, &other.0, &path, &|_| true).unwrap_err();
        assert!(error.to_string().contains("nothing was changed"), "{error}");
        assert_eq!(other.0.load().unwrap().get(KEY), Some("synthetic-new"));
    }

    #[test]
    fn an_api_at_the_name_of_the_site_takes_nothing_away_from_it() {
        let (public, private) = push::new_keys().unwrap();
        let keys = format!("VAPID_PUBLIC_KEY={public}\nVAPID_PRIVATE_KEY={private}\n");
        let team = "https://team.example.com";
        for (site, api, before, after, port) in [
            // As every 1.x has it that nobody changed.
            (
                "http://localhost:8080",
                "http://localhost:3210",
                "",
                "",
                true,
            ),
            (team, "https://team.example.com:3210", "", "", true),
            (team, "https://TEAM.example.com/", "", "", false),
            (
                "https://203.0.113.7",
                "https://203.0.113.7:3210",
                "",
                "",
                true,
            ),
            (
                team,
                "https://convex.example.com",
                "",
                "convex.example.com",
                false,
            ),
            // The name of the site changes in the same go.
            (
                "http://localhost:8080",
                "http://localhost:3210",
                "localhost old.example.com",
                "old.example.com",
                true,
            ),
        ] {
            let place = installed(&[(LEGACY_HOSTS, before)]);
            let old = format!("SITE_URL={site}\nCONVEX_CLOUD_ORIGIN={api}\n{keys}");
            let path = file(&place, &old);
            let fake = Fake::new(|_| Ok(String::new()));
            run(&fake, &place.0, &path, &|_| true).unwrap();
            let env = place.0.load().unwrap();
            assert_eq!(
                env.get(LEGACY_HOSTS).unwrap_or_default(),
                after,
                "{site} {api}"
            );
            assert_eq!(env.get(LEGACY), Some(api));
            let said = fake.said.borrow().join("\n");
            assert_eq!(said.contains("a port of its own"), port, "{said}");
        }
    }

    #[test]
    fn keys_change_only_before_anything_ran() {
        let place = installed(&[]);
        let path = file(&place, OLD);
        let ran = Fake::new(|_| Ok("a-container".into()));
        let old = OLD.replace("SMTP_HOST", "UNUSED");
        std::fs::write(&path, old).unwrap();
        // The rest would need the pair of push keys, which this file lacks.
        run(&ran, &place.0, &path, &|question| {
            !question.starts_with("Take")
        })
        .unwrap();
        assert_eq!(place.0.load().unwrap().get(KEY), Some("synthetic-new"));
        assert!(ran.said.borrow().join("\n").contains("stay as they are"));
    }

    #[test]
    fn the_oldest_servers_had_no_key_but_a_secret() {
        let place = installed(&[]);
        let old = "SITE_URL=https://team.example.com\nINSTANCE_SECRET=synthetic-instance\n";
        assert_eq!(listed(old, &place, State::Different), OLDEST_KEY);
        let (public, private) = push::new_keys().unwrap();
        let old = format!("{old}VAPID_PUBLIC_KEY={public}\nVAPID_PRIVATE_KEY={private}\n");
        let path = file(&place, &old);
        let fake = Fake::new(|_| Ok(String::new()));
        run(&fake, &place.0, &path, &|_| true).unwrap();
        let env = place.0.load().unwrap();
        assert_eq!(check::root_key(&env), Some(OLDEST_KEY));
    }

    #[test]
    fn a_push_relay_moves_along_or_it_says_who_stays_asleep() {
        let (public, private) = push::new_keys().unwrap();
        let mut old = EnvFile::parse(&format!(
            "SITE_URL=https://team.example.com\nVAPID_PUBLIC_KEY={public}\n\
             VAPID_PRIVATE_KEY={private}\nPUSH_RELAY_TOKEN=synthetic-relay\n"
        ));
        let moved = |old: &EnvFile| {
            let place = installed(&[]);
            let path = file(&place, &old.text());
            let fake = Fake::new(|_| Ok(String::new()));
            run(&fake, &place.0, &path, &|_| true).unwrap();
            let said = fake.said.borrow().join("\n");
            assert!(!said.contains("synthetic"), "{said}");
            (place.0.load().unwrap(), said)
        };
        // One that runs elsewhere goes on, and nothing starts here.
        old.set(push_relay::URL, "https://push.example.com");
        old.set("APNS_KEY_ID", "k");
        let (env, said) = moved(&old);
        assert_eq!(env.get(push_relay::URL), Some("https://push.example.com"));
        assert!(!check::has_profile(&env, push_relay::PROFILE));
        assert!(!said.contains("woken") && env.get("APNS_KEY_ID").is_none());

        // The old server's own, with a key in a file that didn't come along.
        old.set(push_relay::URL, "http://push-relay:8790");
        old.set("APNS_TEAM_ID", "t");
        old.set("APNS_KEY_PATH", "/keys/a.p8");
        old.set("UNIFIEDPUSH_ENABLED", "1");
        let (env, said) = moved(&old);
        assert_eq!(env.get(push_relay::URL), None);
        assert!(!check::has_profile(&env, push_relay::PROFILE));
        for part in ["for iPhones", "APNS_KEY_P8"] {
            assert!(said.contains(part), "{part}: {said}");
        }
        // The server does that itself, as long as nobody has turned it off.
        assert!(!said.contains("UnifiedPush"), "{said}");
        assert_eq!(env.get("UNIFIEDPUSH_ENABLED"), None);

        // And with everything that it needs.
        old.set("APNS_KEY_P8", push_relay::tests::KEY);
        let (env, said) = moved(&old);
        assert_eq!(env.get(push_relay::URL), Some("http://push-relay:8790"));
        assert_eq!(env.get("PUSH_RELAY_TOKEN"), Some("synthetic-relay"));
        assert_eq!(env.get("APNS_KEY_P8"), Some(push_relay::tests::KEY));
        assert!(check::has_profile(&env, push_relay::PROFILE));
        assert!(said.contains("The push relay moves along") && !said.contains("for iPhones"));

        // A relay that had only UnifiedPush leaves nobody asleep.
        let mut old = EnvFile::parse(&format!(
            "SITE_URL=https://team.example.com\nVAPID_PUBLIC_KEY={public}\n\
             VAPID_PRIVATE_KEY={private}\nPUSH_RELAY_URL=http://push-relay:8790\n\
             UNIFIEDPUSH_ENABLED=1\nUNIFIEDPUSH_ALLOWED_HOSTS=ntfy.home:8080\n"
        ));
        let (env, said) = moved(&old);
        assert!(!said.contains("woken"), "{said}");
        assert_eq!(env.get("UNIFIEDPUSH_ALLOWED_HOSTS"), Some("ntfy.home:8080"));
        // Turned off stays turned off.
        old.set("UNIFIEDPUSH_ENABLED", "0");
        let (env, said) = moved(&old);
        assert_eq!(env.get("UNIFIEDPUSH_ENABLED"), Some("0"));
        assert!(said.contains("no phone is"), "{said}");
    }

    #[test]
    fn another_file_is_refused() {
        let place = installed(&[]);
        let path = file(&place, "A=1\n");
        let fake = Fake::new(|_| Ok(String::new()));
        assert!(run(&fake, &place.0, &path, &|_| true).is_err());
        assert!(run(&fake, &place.0, Path::new("nowhere"), &|_| true).is_err());
    }
}
