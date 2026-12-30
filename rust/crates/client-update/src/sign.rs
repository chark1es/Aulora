//! Whether a package is from us. The key is that of 1.x, and the form that of minisign.
use crate::Problem;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use sha2::{Digest as _, Sha256};
use std::io::Read;

/// The public half of the key that signs every update since 1.x. The same is in
/// `apps/desktop/src-tauri/tauri.conf.json`, with a line of comment.
pub const KEY: &str = "RWRIqFIZVKI7vu2A5704hMdO4Gunv++6HxNOuEMKddk7Az7e56/b8w40";

fn read(signature: &str) -> Result<Signature, Problem> {
    let text = STANDARD.decode(signature.trim()).ok();
    let text = text.and_then(|text| String::from_utf8(text).ok());
    let signature = text.and_then(|text| Signature::decode(&text).ok());
    signature.ok_or(Problem::Forged)
}

/// What the comment of a signature says. It is only true once the signature was checked.
fn field<'a>(signature: &'a Signature, what: &str) -> Option<&'a str> {
    let mut fields = signature.trusted_comment().split('\t');
    fields.find_map(|field| field.strip_prefix(what))
}

/// The version that a signature claims to be for.
pub(crate) fn claimed(signature: &str) -> Result<Version, Problem> {
    let signature = read(signature)?;
    let version = field(&signature, "version:").and_then(|version| Version::parse(version).ok());
    version.ok_or(Problem::Forged)
}

/// Fails unless exactly this file was signed with `key`, for this version and under this
/// name. The name says for which system and processor a package is, and in which form.
/// Without both, whoever can change the feed could hand out an old release as a new one, or
/// the package of another computer.
///
/// It gives back the SHA-256 of exactly the bytes that it has looked at.
pub fn check(
    mut file: impl Read,
    signature: &str,
    version: &Version,
    name: &str,
    key: &str,
) -> Result<String, Problem> {
    let forged = |_| Problem::Forged;
    let signature = read(signature)?;
    let named = version.to_string();
    if field(&signature, "version:") != Some(named.as_str())
        || field(&signature, "file:") != Some(name)
    {
        return Err(Problem::Forged);
    }
    let key = PublicKey::from_base64(key).map_err(forged)?;
    let mut verifier = key.verify_stream(&signature).map_err(forged)?;
    let mut digest = Sha256::new();
    let mut part = vec![0; 64 * 1024];
    loop {
        match file.read(&mut part)? {
            0 => break,
            length => {
                digest.update(&part[..length]);
                verifier.update(&part[..length]);
            }
        }
    }
    // The comment counts only now that it is signed too.
    verifier.finalize().map_err(forged)?;
    Ok(format!("{:x}", digest.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Made for these tests. Its private half is gone.
    const TEST_KEY: &str = "RWR0ZXN0a2V5MStZvcbgkp11wHYTwkwkKPBrC3sECJBSCUQNg7YHkQs0";
    /// Of `a package`, for version 2.0.1. The file was called `a`.
    const GOOD: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1hZGUgZm9yIGEgdGVzdApSVVIwWlhOMGEyVjVNZno1NTQ1WkZ0MXAzUnlkTGNSL1VzOVhuT1hxM3VLTVdyZnVqdnJhM080SmlDS1o3SW11NEQ2R1U5OFl4WE5laVo4Ukd0Y25iMUNrUUE4bjlqMElLUUk9CnRydXN0ZWQgY29tbWVudDogdGltZXN0YW1wOjEJZmlsZTphCXZlcnNpb246Mi4wLjEKRmVZMTdFVDU0Um1UM2lZUXdTWGVRQVlkZ1BUeEt1Y253anNLbmtlNWVWOWgyMWhoMGt1RHJMNmFEOTFCMldicWJlc1pFVXdFTk0yYlFVeFBrWVhvQnc9PQo=";
    /// The same without a version.
    const PLAIN: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1hZGUgZm9yIGEgdGVzdApSVVIwWlhOMGEyVjVNZno1NTQ1WkZ0MXAzUnlkTGNSL1VzOVhuT1hxM3VLTVdyZnVqdnJhM080SmlDS1o3SW11NEQ2R1U5OFl4WE5laVo4Ukd0Y25iMUNrUUE4bjlqMElLUUk9CnRydXN0ZWQgY29tbWVudDogdGltZXN0YW1wOjEJZmlsZTphCno3em94SE5Nbm0yVGJpdzVPV0JjZzFzT0xWVjlNYkY1TGM5Mlc1Sm5qZ1BWN09TTXhvY0tab2p2ajVLNWRVTys0RkR3ZDdwVER1bFg0RTg1SmszdUFnPT0K";

    #[test]
    fn only_the_signed_file_of_the_named_version_is_good() {
        let version = Version::new(2, 0, 1);
        let check = |file: &str, signature: &str, version: &Version, key| {
            check(file.as_bytes(), signature, version, "a", key)
        };
        let digest = format!("{:x}", Sha256::digest("a package"));
        assert_eq!(check("a package", GOOD, &version, TEST_KEY), Ok(digest));
        let next = Version::new(2, 0, 2);
        for (file, signature, version, key) in [
            ("A package", GOOD, &version, TEST_KEY),
            ("a package", PLAIN, &version, TEST_KEY),
            // An old package that somebody calls a new one.
            ("a package", GOOD, &next, TEST_KEY),
            ("a package", GOOD, &version, KEY),
            ("a package", "", &version, TEST_KEY),
            ("a package", "bm90IGEgc2lnbmF0dXJl", &version, TEST_KEY),
        ] {
            assert_eq!(check(file, signature, version, key), Err(Problem::Forged));
        }
        // Somebody writes another version into the comment. That is signed too.
        let text = STANDARD.decode(GOOD).unwrap();
        let text = String::from_utf8(text).unwrap();
        let changed = STANDARD.encode(text.replace("version:2.0.1", "version:2.0.2"));
        let forged = check("a package", &changed, &next, TEST_KEY);
        assert_eq!(forged, Err(Problem::Forged));
    }

    #[test]
    fn a_genuine_package_of_another_kind_is_refused() {
        let version = Version::new(2, 0, 1);
        let check = |name| check(&b"a package"[..], GOOD, &version, name, TEST_KEY);
        assert!(check("a").is_ok());
        for other in ["Aulora_2.0.1_amd64.deb", "b", "A", ""] {
            assert_eq!(check(other), Err(Problem::Forged), "{other}");
        }
    }

    #[test]
    fn a_signature_claims_one_version_or_none() {
        assert_eq!(claimed(GOOD), Ok(Version::new(2, 0, 1)));
        for none in [PLAIN, "", "bm90IGEgc2lnbmF0dXJl"] {
            assert_eq!(claimed(none), Err(Problem::Forged));
        }
    }

    #[test]
    fn the_key_is_that_of_1x() {
        let settings = include_str!("../../../../apps/desktop/src-tauri/tauri.conf.json");
        let settings: serde_json::Value = serde_json::from_str(settings).unwrap();
        let key = settings["plugins"]["updater"]["pubkey"].as_str().unwrap();
        let key = String::from_utf8(STANDARD.decode(key).unwrap()).unwrap();
        assert_eq!(key.lines().nth(1), Some(KEY));
        assert!(PublicKey::from_base64(KEY).is_ok());
    }
}
