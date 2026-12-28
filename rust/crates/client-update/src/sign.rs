//! Whether a package is from us. The key is that of 1.x, and the form that of minisign.
use crate::Problem;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use std::io::Read;

/// The public half of the key that signs every update since 1.x. The same is in
/// `apps/desktop/src-tauri/tauri.conf.json`, with a line of comment.
pub const KEY: &str = "RWRIqFIZVKI7vu2A5704hMdO4Gunv++6HxNOuEMKddk7Az7e56/b8w40";

/// Fails unless exactly this file was signed with `key`, and for this version. Without the
/// version, whoever can change the feed could hand out an old release as a new one.
pub fn check(
    mut file: impl Read,
    signature: &str,
    version: &Version,
    key: &str,
) -> Result<(), Problem> {
    let forged = |_| Problem::Forged;
    let text = STANDARD
        .decode(signature.trim())
        .map_err(|_| Problem::Forged)?;
    let text = String::from_utf8(text).map_err(|_| Problem::Forged)?;
    let signature = Signature::decode(&text).map_err(forged)?;
    let version = version.to_string();
    let signed = signature.trusted_comment().split('\t');
    let mut signed = signed.filter_map(|field| field.strip_prefix("version:"));
    if signed.next() != Some(version.as_str()) {
        return Err(Problem::Forged);
    }
    let key = PublicKey::from_base64(key).map_err(forged)?;
    let mut verifier = key.verify_stream(&signature).map_err(forged)?;
    let mut part = vec![0; 64 * 1024];
    loop {
        match file.read(&mut part)? {
            0 => break,
            length => verifier.update(&part[..length]),
        }
    }
    // The comment counts only now that it is signed too.
    verifier.finalize().map_err(forged)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Made for these tests. Its private half is gone.
    const TEST_KEY: &str = "RWR0ZXN0a2V5MStZvcbgkp11wHYTwkwkKPBrC3sECJBSCUQNg7YHkQs0";
    /// Of `a package`, for version 2.0.1.
    const GOOD: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1hZGUgZm9yIGEgdGVzdApSVVIwWlhOMGEyVjVNZno1NTQ1WkZ0MXAzUnlkTGNSL1VzOVhuT1hxM3VLTVdyZnVqdnJhM080SmlDS1o3SW11NEQ2R1U5OFl4WE5laVo4Ukd0Y25iMUNrUUE4bjlqMElLUUk9CnRydXN0ZWQgY29tbWVudDogdGltZXN0YW1wOjEJZmlsZTphCXZlcnNpb246Mi4wLjEKRmVZMTdFVDU0Um1UM2lZUXdTWGVRQVlkZ1BUeEt1Y253anNLbmtlNWVWOWgyMWhoMGt1RHJMNmFEOTFCMldicWJlc1pFVXdFTk0yYlFVeFBrWVhvQnc9PQo=";
    /// The same without a version.
    const PLAIN: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1hZGUgZm9yIGEgdGVzdApSVVIwWlhOMGEyVjVNZno1NTQ1WkZ0MXAzUnlkTGNSL1VzOVhuT1hxM3VLTVdyZnVqdnJhM080SmlDS1o3SW11NEQ2R1U5OFl4WE5laVo4Ukd0Y25iMUNrUUE4bjlqMElLUUk9CnRydXN0ZWQgY29tbWVudDogdGltZXN0YW1wOjEJZmlsZTphCno3em94SE5Nbm0yVGJpdzVPV0JjZzFzT0xWVjlNYkY1TGM5Mlc1Sm5qZ1BWN09TTXhvY0tab2p2ajVLNWRVTys0RkR3ZDdwVER1bFg0RTg1SmszdUFnPT0K";

    #[test]
    fn only_the_signed_file_of_the_named_version_is_good() {
        let version = Version::new(2, 0, 1);
        let check = |file: &str, signature: &str, version: &Version, key| {
            check(file.as_bytes(), signature, version, key)
        };
        assert_eq!(check("a package", GOOD, &version, TEST_KEY), Ok(()));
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
    fn the_key_is_that_of_1x() {
        let settings = include_str!("../../../../apps/desktop/src-tauri/tauri.conf.json");
        let settings: serde_json::Value = serde_json::from_str(settings).unwrap();
        let key = settings["plugins"]["updater"]["pubkey"].as_str().unwrap();
        let key = String::from_utf8(STANDARD.decode(key).unwrap()).unwrap();
        assert_eq!(key.lines().nth(1), Some(KEY));
        assert!(PublicKey::from_base64(KEY).is_ok());
    }
}
