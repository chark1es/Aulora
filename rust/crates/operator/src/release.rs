//! Signed releases. A release names every image by its digest, so whoever can
//! change a registry or a download page still can't change what runs.
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt};

/// Where servers look for the newest version. Not under `releases/latest`: that is
/// always a release of 1.x, because its servers and apps look there.
pub const MANIFEST_URL: &str =
    "https://github.com/chark1es/Aulora/releases/download/server-stable/aulora-server.json";
/// The same for servers that take previews too. The newest of both kinds is here, because the
/// numbers of releases only go up.
pub const BETA_URL: &str =
    "https://github.com/chark1es/Aulora/releases/download/server-beta/aulora-server.json";
/// The images that every deployment needs.
pub const IMAGES: [&str; 3] = ["proxy", "server", "tools"];
const FORMAT: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Release {
    pub format: u32,
    pub version: String,
    /// The source, for deployments that check it out.
    pub commit: String,
    pub published_at: String,
    #[serde(default)]
    pub notes: String,
    pub images: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    NoKey,
    Signature,
    Contents,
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
    let release: Release = serde_json::from_slice(manifest).map_err(|_| Refused::Contents)?;
    if release.is_sound() {
        Ok(release)
    } else {
        Err(Refused::Contents)
    }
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

    /// The settings that select this release.
    pub fn variables(&self) -> Vec<(String, String)> {
        let images = self.images.iter().map(|(name, image)| {
            (
                format!("AULORA_{}_IMAGE", name.to_uppercase()),
                image.clone(),
            )
        });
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
    }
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
                "AULORA_SERVER_IMAGE",
                "AULORA_TOOLS_IMAGE"
            ]
        );
    }
}
