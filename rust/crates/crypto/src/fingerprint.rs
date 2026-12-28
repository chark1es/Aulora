//! Keyed digests, to recognize a value without storing it.
use crate::{Error, Keyring, encoding, key::VersionKey};
use hmac::{Hmac, Mac};
use sha2::Sha256;

const PREFIX: &str = "aulora-mac-v1";

fn mac(key: &VersionKey, purpose: &str, data: &[u8]) -> Hmac<Sha256> {
    let key = key.fingerprint_key(purpose);
    let mut mac =
        Hmac::<Sha256>::new_from_slice(key.as_slice()).expect("HMAC takes any key length");
    mac.update(data);
    mac
}

impl Keyring {
    /// A digest of `data` that nobody can compute from a copy of the database,
    /// so it doesn't confirm a guess. It names the key version that made it.
    ///
    /// Equal data gives equal digests for as long as the active version stays.
    /// To compare after that, use [`Self::matches`]. Put into `data` what the
    /// value belongs to, or equal digests tell that two values are equal.
    pub fn fingerprint(&self, purpose: &'static str, data: &[u8]) -> Result<String, Error> {
        let key = self.active_key()?;
        let tag = mac(&key, purpose, data).finalize().into_bytes();
        let tag = encoding::encode_url(&tag);
        Ok(format!("{PREFIX}.{}.{tag}", key.version))
    }

    /// Whether `data` gave this digest, whichever version was active then. If
    /// that version's key is missing, this is an error and not a no.
    pub fn matches(
        &self,
        purpose: &'static str,
        data: &[u8],
        fingerprint: &str,
    ) -> Result<bool, Error> {
        let mut parts = fingerprint.split('.');
        let (Some(PREFIX), Some(version), Some(tag), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(Error::Malformed("not a fingerprint"));
        };
        let tag = encoding::decode(tag).ok_or(Error::Malformed("not a fingerprint"))?;
        let key = self.key(version)?;
        if !key.is_proven() {
            return Err(Error::Unproven(version.to_owned()));
        }
        Ok(mac(&key, purpose, data).verify_slice(&tag).is_ok())
    }
}
