//! Signed releases. A release names every image by its digest, so whoever can
//! change a registry or a download page still can't change what runs.
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt};

use crate::{check::has_profile, env_file::EnvFile};

/// Where servers look for the newest version. Not under `releases/latest`: that is
/// always a release of 1.x, because its servers and apps look there.
pub const MANIFEST_URL: &str =
    "https://github.com/chark1es/Aulora/releases/download/server-stable/aulora-server.json";
/// The same for servers that take previews too. The newest of both kinds is here, because the
/// numbers of releases only go up.
pub const BETA_URL: &str =
    "https://github.com/chark1es/Aulora/releases/download/server-beta/aulora-server.json";
/// The images of a release. Each name becomes a setting, so it has only lowercase letters.
pub const IMAGES: [&str; 5] = ["proxy", "push", "server", "speech", "tools"];
/// Those that only some deployments need, each with its profile in the Compose file.
const OPTIONAL: [(&str, &str); 2] = [("push", "push-relay"), ("speech", "transcriber")];
const FORMAT: u32 = 1;
/// What a release can ask of the program that installs it, in [`Release::needs`]. Nothing yet.
const KNOWN: [&str; 0] = [];

/// A field that an older program doesn't know is left out by it, because programs are older
/// than the releases that they install. One that it must not leave out also gets a word in
/// `needs`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    pub format: u32,
    pub version: String,
    /// The source, for deployments that check it out.
    pub commit: String,
    pub published_at: String,
    #[serde(default)]
    pub notes: String,
    pub images: BTreeMap<String, String>,
    /// Whoever doesn't know one of these words can't install this release.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    NoKey,
    Signature,
    Contents,
    Newer,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoKey => {
                "This build knows no release key, so it can't tell a real release from a false \
                 one. Set AULORA_RELEASE_PUBLIC_KEY to the published key."
            }
            Self::Signature => {
                "The release isn't signed with a key that this server trusts. Nothing was changed."
            }
            Self::Contents => "The release is signed, but this version can't read it.",
            Self::Newer => {
                "This release can only be installed by a newer auloractl. Take the new install.sh \
                 from the release page, on Windows install.ps1, and run it in the same folder. On \
                 Coolify, the guide for operators says how to deploy it by hand."
            }
        })
    }
}
impl std::error::Error for Refused {}

/// Where a server with these settings looks: at the operator's `own` address, or at the page
/// of its channel. As in 1.x, everything but `beta` is the stable one.
pub fn address<'a>(own: Option<&'a str>, channel: Option<&str>) -> &'a str {
    let takes_previews = channel.is_some_and(|name| name.trim().eq_ignore_ascii_case("beta"));
    own.unwrap_or(if takes_previews {
        BETA_URL
    } else {
        MANIFEST_URL
    })
}

/// The setting that names this image.
pub fn variable(image: &str) -> String {
    format!("AULORA_{}_IMAGE", image.to_uppercase())
}

/// Whether a server with these settings runs something of this image.
pub fn is_needed(image: &str, env: &EnvFile) -> bool {
    let profile = OPTIONAL.iter().find(|(name, _)| *name == image);
    profile.is_none_or(|(_, profile)| has_profile(env, profile))
}

/// The keys that were built in, or the operator's own instead of them.
pub fn keys(own: Option<&str>) -> Vec<String> {
    own.or(option_env!("AULORA_RELEASE_KEYS"))
        .unwrap_or_default()
        .split([',', ' '])
        .filter(|key| !key.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Checks the signature over the exact bytes before it reads any of them.
pub fn verify(manifest: &[u8], signature: &[u8], keys: &[String]) -> Result<Release, Refused> {
    if keys.is_empty() {
        return Err(Refused::NoKey);
    }
    let signature = std::str::from_utf8(signature)
        .ok()
        .and_then(|text| STANDARD.decode(text.trim()).ok())
        .ok_or(Refused::Signature)?;
    let trusted = keys.iter().any(|key| {
        STANDARD.decode(key).is_ok_and(|key| {
            UnparsedPublicKey::new(&ED25519, key)
                .verify(manifest, &signature)
                .is_ok()
        })
    });
    if !trusted {
        return Err(Refused::Signature);
    }
    // First of all, because the rest can have any form then.
    #[derive(Deserialize)]
    struct Asks {
        format: u32,
        #[serde(default)]
        needs: Vec<String>,
    }
    let asks: Asks = serde_json::from_slice(manifest).map_err(|_| Refused::Contents)?;
    let is_known = |need: &String| KNOWN.contains(&need.as_str());
    if asks.format > FORMAT || !asks.needs.iter().all(is_known) {
        return Err(Refused::Newer);
    }
    let release: Release = serde_json::from_slice(manifest).map_err(|_| Refused::Contents)?;
    if release.is_sound() {
        Ok(release)
    } else {
        Err(Refused::Contents)
    }
}

/// The bytes that prove a release. Whoever keeps them can ask again later whether that key still
/// counts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signed {
    manifest: String,
    signature: String,
}

impl Signed {
    pub fn new(manifest: Vec<u8>, signature: Vec<u8>) -> Result<Self, Refused> {
        // Nobody signs anything but text.
        let text = |bytes| String::from_utf8(bytes).map_err(|_| Refused::Signature);
        Ok(Self {
            manifest: text(manifest)?,
            signature: text(signature)?,
        })
    }

    pub fn verify(&self, keys: &[String]) -> Result<Release, Refused> {
        verify(self.manifest.as_bytes(), self.signature.as_bytes(), keys)
    }
}

/// What a release page offers, after its signature was checked.
#[derive(Clone, Debug)]
pub struct Offer {
    pub release: Release,
    pub signed: Signed,
}

fn is_hex(text: &str, length: usize) -> bool {
    text.len() == length && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `registry/name@sha256:…`, without anything that Compose would interpret.
fn is_pinned(image: &str) -> bool {
    image.split_once("@sha256:").is_some_and(|(name, digest)| {
        // It is an argument of `docker pull`, where a dash would begin an option.
        name.starts_with(|c: char| c.is_ascii_alphanumeric())
            && is_hex(digest, 64)
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_./:".contains(&b))
    })
}

impl Release {
    fn is_sound(&self) -> bool {
        self.format == FORMAT
            && Version::parse(&self.version).is_ok()
            && is_hex(&self.commit, 40)
            && self.images.values().all(|image| is_pinned(image))
            && self
                .images
                .keys()
                .all(|name| name.bytes().all(|b| b.is_ascii_lowercase()))
            && IMAGES.iter().all(|name| self.images.contains_key(*name))
    }

    /// An unreadable current version counts as older.
    pub fn is_newer_than(&self, current: &str) -> bool {
        match (Version::parse(&self.version), Version::parse(current)) {
            (Ok(new), Ok(old)) => new > old,
            (Ok(_), Err(_)) => true,
            _ => false,
        }
    }

    /// Writes this release into the settings. Whoever runs another image in place of one that
    /// is optional keeps it.
    pub fn select(&self, env: &mut EnvFile) {
        let repository = |image: &str| image.split_once('@').map(|(name, _)| name.to_owned());
        for (name, value) in self.variables() {
            let optional = OPTIONAL.iter().any(|(image, _)| variable(image) == name);
            // One without a digest was built here for a trial, and isn't meant to stay.
            let own = env.get(&name).and_then(repository);
            if !(optional && own.is_some() && own != repository(&value)) {
                env.set(&name, &value);
            }
        }
    }

    /// The settings that select this release.
    pub fn variables(&self) -> Vec<(String, String)> {
        let images = self.images.iter();
        let images = images.map(|(name, image)| (variable(name), image.clone()));
        std::iter::once(("AULORA_VERSION".to_owned(), self.version.clone()))
            .chain(images)
            .collect()
    }
}

/// A new key pair for whoever publishes releases: private, then public.
pub fn new_key() -> anyhow::Result<(String, String)> {
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new())
        .map_err(|_| anyhow::anyhow!("the system has no randomness"))?;
    let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref())
        .map_err(|_| anyhow::anyhow!("the new key is unusable"))?;
    Ok((
        STANDARD.encode(pkcs8.as_ref()),
        STANDARD.encode(pair.public_key().as_ref()),
    ))
}

/// Signs a manifest and refuses one that no server would accept.
pub fn sign(manifest: &[u8], private: &str) -> anyhow::Result<String> {
    let pkcs8 = STANDARD
        .decode(private.trim())
        .map_err(|_| anyhow::anyhow!("the private key isn't base64"))?;
    let pair = Ed25519KeyPair::from_pkcs8(&pkcs8)
        .map_err(|_| anyhow::anyhow!("the private key is unusable"))?;
    let signature = STANDARD.encode(pair.sign(manifest).as_ref());
    let public = STANDARD.encode(pair.public_key().as_ref());
    verify(manifest, signature.as_bytes(), &[public])?;
    Ok(signature)
}

/// A made-up release for tests.
#[doc(hidden)]
pub fn example(version: &str) -> Release {
    let image = |name: &&str| {
        let digest = "ab".repeat(32);
        let image = format!("registry.example/aulora-{name}@sha256:{digest}");
        (name.to_string(), image)
    };
    Release {
        format: FORMAT,
        version: version.into(),
        commit: "0123456789abcdef0123456789abcdef01234567".into(),
        published_at: "2026-12-28T00:00:00Z".into(),
        notes: "Example".into(),
        images: IMAGES.iter().map(image).collect(),
        needs: Vec::new(),
    }
}

/// The key of all offers in tests: private, then public.
#[cfg(test)]
pub(crate) fn example_key() -> &'static (String, String) {
    static KEY: std::sync::OnceLock<(String, String)> = std::sync::OnceLock::new();
    KEY.get_or_init(|| new_key().unwrap())
}

#[cfg(test)]
pub(crate) fn example_offer(version: &str) -> Offer {
    let release = example(version);
    let manifest = serde_json::to_vec(&release).unwrap();
    let signature = sign(&manifest, &example_key().0).unwrap();
    let signed = Signed::new(manifest, signature.into_bytes()).unwrap();
    Offer { release, signed }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signed(release: &Release) -> (Vec<u8>, String, String) {
        let (private, public) = new_key().unwrap();
        let bytes = serde_json::to_vec(release).unwrap();
        let signature = sign(&bytes, &private).unwrap();
        (bytes, signature, public)
    }

    #[test]
    fn only_the_signed_bytes_and_a_trusted_key_pass() {
        let release = example("2.1.0");
        let (bytes, signature, public) = signed(&release);
        let keys = [public];
        let check = |bytes: &[u8], signature: &str, keys: &[String]| {
            verify(bytes, signature.as_bytes(), keys)
        };
        assert_eq!(check(&bytes, &signature, &keys), Ok(release.clone()));
        assert_eq!(check(&bytes, &format!("{signature}\n"), &keys), Ok(release));
        assert_eq!(check(&bytes, &signature, &[]), Err(Refused::NoKey));
        let (_, other) = new_key().unwrap();
        let wrong = Err(Refused::Signature);
        assert_eq!(check(&bytes, &signature, &[other]), wrong);
        let mut changed = bytes.clone();
        changed[20] ^= 1;
        assert_eq!(check(&changed, &signature, &keys), wrong);
        for bad in ["", "x", &STANDARD.encode([0; 64])] {
            assert_eq!(check(&bytes, bad, &keys), wrong, "{bad}");
        }
    }

    #[test]
    fn an_older_program_reads_what_it_knows_and_stops_where_it_must() {
        let read = |change: &dyn Fn(&mut serde_json::Value)| {
            let mut manifest = serde_json::to_value(example("2.1.0")).unwrap();
            change(&mut manifest);
            let bytes = serde_json::to_vec(&manifest).unwrap();
            let (private, public) = new_key().unwrap();
            let pair = STANDARD.decode(private).unwrap();
            let pair = Ed25519KeyPair::from_pkcs8(&pair).unwrap();
            let signature = STANDARD.encode(pair.sign(&bytes).as_ref());
            verify(&bytes, signature.as_bytes(), &[public])
        };
        let with = |name: &'static str, value: serde_json::Value| {
            read(&move |manifest: &mut serde_json::Value| manifest[name] = value.clone())
        };
        assert_eq!(with("later", "a new field".into()), Ok(example("2.1.0")));
        assert_eq!(with("needs", serde_json::json!([])), Ok(example("2.1.0")));
        let needed = serde_json::json!(["synthetic"]);
        assert_eq!(with("needs", needed), Err(Refused::Newer));
        assert_eq!(with("format", 2.into()), Err(Refused::Newer));
        assert_eq!(with("images", 1.into()), Err(Refused::Contents));
        // A release without the field is the same as before.
        assert!(
            !serde_json::to_string(&example("2.1.0"))
                .unwrap()
                .contains("needs")
        );
    }

    #[test]
    fn an_image_without_a_digest_is_never_signed() {
        let (private, _) = new_key().unwrap();
        for bad in [
            "ghcr.io/aulora/server:latest",
            "ghcr.io/aulora/server@sha256:abc",
            &format!("$(id)@sha256:{}", "ab".repeat(32)),
            &format!("--synthetic@sha256:{}", "ab".repeat(32)),
        ] {
            let mut release = example("2.1.0");
            release.images.insert("server".into(), bad.into());
            let bytes = serde_json::to_vec(&release).unwrap();
            assert!(sign(&bytes, &private).is_err(), "{bad}");
        }
        let mut release = example("2.1.0");
        release.images.remove("tools");
        let bytes = serde_json::to_vec(&release).unwrap();
        assert!(sign(&bytes, &private).is_err());
    }

    #[test]
    fn only_the_beta_channel_leads_to_previews() {
        for channel in [None, Some("stable"), Some(""), Some("nightly")] {
            assert_eq!(address(None, channel), MANIFEST_URL, "{channel:?}");
        }
        for channel in ["beta", " Beta "] {
            assert_eq!(address(None, Some(channel)), BETA_URL);
        }
        let own = "https://releases.example/a.json";
        assert_eq!(address(Some(own), Some("beta")), own);
        // Whoever goes back to finished versions keeps the preview until a newer one is out.
        let newer = |new: &str, old: &str| example(new).is_newer_than(old);
        assert!(!newer("2.0.1", "2.1.0-rc.1"));
        assert!(newer("2.1.0", "2.1.0-rc.1"));
    }

    #[test]
    fn versions_are_compared_as_versions() {
        let newer = |new: &str, old: &str| example(new).is_newer_than(old);
        assert!(newer("2.10.0", "2.9.1"));
        assert!(newer("2.0.0", "2.0.0-rc.1"));
        assert!(!newer("2.0.0", "2.0.0"));
        assert!(!newer("1.9.9", "2.0.0"));
        assert!(newer("2.0.0", "unknown"));
    }

    #[test]
    fn the_variables_select_every_image() {
        let names: Vec<String> = example("2.1.0")
            .variables()
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(
            names,
            [
                "AULORA_VERSION",
                "AULORA_PROXY_IMAGE",
                "AULORA_PUSH_IMAGE",
                "AULORA_SERVER_IMAGE",
                "AULORA_SPEECH_IMAGE",
                "AULORA_TOOLS_IMAGE"
            ]
        );
    }

    #[test]
    fn an_image_of_ones_own_stays_only_where_it_may() {
        let release = example("2.1.0");
        let own = format!("speech.example/another@sha256:{}", "cd".repeat(32));
        let mut env = EnvFile::default();
        for name in ["AULORA_SPEECH_IMAGE", "AULORA_SERVER_IMAGE"] {
            env.set(name, &own);
        }
        env.set("AULORA_PUSH_IMAGE", "aulora-push:trial");
        release.select(&mut env);
        assert_eq!(env.get("AULORA_SPEECH_IMAGE"), Some(own.as_str()));
        for image in ["push", "server"] {
            let value = env.get(&variable(image)).unwrap();
            assert_eq!(value, release.images[image], "{image}");
        }
        // The next release replaces what is of this one.
        let mut next = example("2.2.0");
        for image in next.images.values_mut() {
            *image = image.replace("ab", "ef");
        }
        next.select(&mut env);
        assert_eq!(env.get("AULORA_PUSH_IMAGE").unwrap(), next.images["push"]);
    }

    #[test]
    fn an_optional_image_is_needed_once_it_is_turned_on() {
        let mut env = EnvFile::default();
        assert!(is_needed("server", &env) && !is_needed("push", &env));
        env.set("COMPOSE_PROFILES", "calls,push-relay");
        assert!(is_needed("push", &env) && !is_needed("speech", &env));
    }
}
