//! Digests that say nothing without the host's key. Whoever has only a copy of the
//! database can't confirm with them that a file is a certain known document.

use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::sync::Arc;
use zeroize::Zeroizing;

#[derive(Clone)]
pub struct Digests(Arc<Zeroizing<[u8; 32]>>);

impl Digests {
    pub(crate) fn new(key: Zeroizing<[u8; 32]>) -> Self {
        Self(Arc::new(key))
    }

    /// HMAC-SHA-256. The purpose keeps two uses of the key apart.
    pub fn tag(&self, purpose: &str, bytes: &[u8]) -> Vec<u8> {
        let mut mac =
            Hmac::<Sha256>::new_from_slice(&self.0[..]).expect("a key of any length is taken");
        mac.update(&(purpose.len() as u64).to_be_bytes());
        mac.update(purpose.as_bytes());
        mac.update(bytes);
        mac.finalize().into_bytes().to_vec()
    }

    /// Of a file's bytes.
    pub fn content(&self, bytes: &[u8]) -> Vec<u8> {
        self.tag("content", bytes)
    }
}

// Never the key.
impl std::fmt::Debug for Digests {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Digests")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digests(key: u8) -> Digests {
        Digests::new(Zeroizing::new([key; 32]))
    }

    #[test]
    fn a_digest_never_changes_and_needs_its_key() {
        let made = digests(7).content(b"synthetic");
        let hex: String = made.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "89464b644700859499ab369b43f70bd6f48b95af8f094e44be1c0bb10c8b56af"
        );
        assert_ne!(made, digests(8).content(b"synthetic"));
        assert_ne!(made, digests(7).tag("other", b"synthetic"));
    }
}
