//! The key pair by which browsers know this server (VAPID, RFC 8292). Each
//! browser registers for exactly one public key, so with another one everyone's
//! notifications end, and nothing says so.
use crate::env_file::EnvFile;
use anyhow::{Context, anyhow, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::{
    rand::SystemRandom,
    signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair},
};

pub const PUBLIC: &str = "VAPID_PUBLIC_KEY";
pub const PRIVATE: &str = "VAPID_PRIVATE_KEY";
const SUBJECT: &str = "VAPID_SUBJECT";

/// A new public and private key, both in base64url as 1.x wrote them.
pub fn new_keys() -> anyhow::Result<(String, String)> {
    let random = SystemRandom::new();
    let kind = &ECDSA_P256_SHA256_FIXED_SIGNING;
    let failed = |_| anyhow!("the system has no randomness");
    let document = EcdsaKeyPair::generate_pkcs8(kind, &random).map_err(failed)?;
    let document = document.as_ref();
    let pair = EcdsaKeyPair::from_pkcs8(kind, document, &random)
        .map_err(|_| anyhow!("the new key can't be read"))?;
    // `ring` gives the private key only inside of this document, where it always
    // has the same place. The check below would notice if that changed.
    let scalar = document.get(36..68).context("the new key is too short")?;
    let public = URL_SAFE_NO_PAD.encode(pair.public_key());
    let private = URL_SAFE_NO_PAD.encode(scalar);
    ensure!(belong_together(&public, &private), "the new keys don't fit");
    Ok((public, private))
}

pub fn belong_together(public: &str, private: &str) -> bool {
    // Some generators add padding.
    let decode = |text: &str| URL_SAFE_NO_PAD.decode(text.trim_end_matches('='));
    let (Ok(point), Ok(scalar)) = (decode(public), decode(private)) else {
        return false;
    };
    EcdsaKeyPair::from_private_key_and_public_key(
        &ECDSA_P256_SHA256_FIXED_SIGNING,
        &scalar,
        &point,
        &SystemRandom::new(),
    )
    .is_ok()
}

/// Only a server that moves here has any of these.
fn comes_from_1x(env: &EnvFile) -> bool {
    [
        "AULORA_LEGACY_ORIGIN",
        "AULORA_LEGACY_HOSTS",
        "BETTER_AUTH_SECRET",
        "INSTANCE_SECRET",
    ]
    .iter()
    .any(|name| env.get(name).is_some())
}

/// Makes the keys of a new server. One that comes from 1.x needs its old pair,
/// which [`problems`] says, unless the operator wants a new one.
pub fn fill_in(env: &mut EnvFile, renew: bool) -> anyhow::Result<()> {
    let none = env.get(PUBLIC).is_none() && env.get(PRIVATE).is_none();
    if renew || (none && !comes_from_1x(env)) {
        let (public, private) = new_keys()?;
        env.set(PUBLIC, &public);
        env.set(PRIVATE, &private);
    }
    // Push services want to know whom to ask. The site says enough, and unlike
    // a mail address it is nobody's personal data.
    if env.get(SUBJECT).is_none() {
        let site = env.get("AULORA_SITE_URL").unwrap_or_default().to_owned();
        if site.starts_with("https://") {
            env.set(SUBJECT, &site);
        }
    }
    Ok(())
}

/// What to say if browsers knew the server by another key until now.
pub fn changed(old: &EnvFile, new: &EnvFile) -> Option<&'static str> {
    let before = old.get(PUBLIC)?;
    (new.get(PUBLIC) != Some(before)).then_some(
        "WARNING: VAPID_PUBLIC_KEY is another one now. Browsers that registered for the old key \
         get no notifications any more, until people turn them on again",
    )
}

pub fn problems(env: &EnvFile) -> Vec<String> {
    let mut problems = Vec::new();
    match (env.get(PUBLIC), env.get(PRIVATE)) {
        (Some(public), Some(private)) if belong_together(public, private) => {}
        (Some(_), Some(_)) => problems.push(
            "VAPID_PUBLIC_KEY and VAPID_PRIVATE_KEY don't belong together, so browsers would get \
             no notifications"
                .into(),
        ),
        (None, None) if comes_from_1x(env) => problems.push(
            "VAPID_PUBLIC_KEY and VAPID_PRIVATE_KEY are missing. This server comes from 1.x, and \
             its browsers know it by the old pair. Copy both from the old server's .env. If it \
             had none, run auloractl install --new-push-keys"
                .into(),
        ),
        (None, None) => {}
        _ => problems.push(
            "VAPID_PUBLIC_KEY and VAPID_PRIVATE_KEY belong together, and one is missing".into(),
        ),
    }
    let contact = env.get(SUBJECT);
    if contact.is_some_and(|text| !text.starts_with("mailto:") && !text.starts_with("https://")) {
        problems.push("VAPID_SUBJECT must start with mailto: or https://".into());
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(values: &[(&str, &str)]) -> EnvFile {
        let mut env = EnvFile::default();
        for (name, value) in values {
            env.set(name, value);
        }
        env
    }

    #[test]
    fn new_keys_are_a_pair_and_never_the_same() {
        let (one, other) = (new_keys().unwrap(), new_keys().unwrap());
        assert_eq!((one.0.len(), one.1.len()), (87, 43));
        assert!(belong_together(&one.0, &one.1));
        assert!(belong_together(&format!("{}=", one.0), &one.1));
        assert!(!belong_together(&one.0, &other.1));
        assert!(!belong_together("not a key", &one.1));
    }

    #[test]
    fn a_new_server_gets_keys_once() {
        let mut env = of(&[("AULORA_SITE_URL", "https://team.example")]);
        fill_in(&mut env, false).unwrap();
        assert!(problems(&env).is_empty());
        assert_eq!(env.get(SUBJECT), Some("https://team.example"));
        let first = env.clone();
        fill_in(&mut env, false).unwrap();
        assert_eq!(env.get(PUBLIC), first.get(PUBLIC));
        assert_eq!(changed(&first, &env), None);
        fill_in(&mut env, true).unwrap();
        assert!(changed(&first, &env).unwrap().contains("WARNING"));
        assert_eq!(changed(&EnvFile::default(), &env), None);
    }

    #[test]
    fn a_server_from_1x_needs_its_old_keys() {
        let mut env = of(&[("AULORA_LEGACY_ORIGIN", "https://convex.example")]);
        fill_in(&mut env, false).unwrap();
        assert_eq!(env.get(PUBLIC), None);
        assert!(problems(&env)[0].contains("the old server's .env"));
        let (public, private) = new_keys().unwrap();
        env.set(PUBLIC, &public);
        assert!(problems(&env)[0].contains("one is missing"));
        env.set(PRIVATE, &new_keys().unwrap().1);
        assert!(problems(&env)[0].contains("don't belong together"));
        env.set(PRIVATE, &private);
        assert!(problems(&env).is_empty());
        env.set(SUBJECT, "me@example.com");
        assert!(problems(&env)[0].contains("mailto:"));
        // It never had any, and the operator says so.
        let mut none = of(&[("AULORA_LEGACY_HOSTS", "convex.example")]);
        fill_in(&mut none, true).unwrap();
        assert!(problems(&none).is_empty());
    }
}
