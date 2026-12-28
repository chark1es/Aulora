//! XChaCha20-Poly1305 over the whole object. The envelope is
//! `"AUF1" | key version | nonce | ciphertext and tag`.

use crate::Error;
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce, aead::Aead, aead::Payload};
use zeroize::Zeroizing;

pub trait KeyProvider: Send + Sync + 'static {
    /// The version new objects are written with.
    fn current(&self) -> u32;
    fn key(&self, version: u32) -> Option<Zeroizing<[u8; 32]>>;
    /// Keys every digest that is stored. It is another key than those above, and it
    /// never changes: with a new one no save would be recognized any more, and no
    /// stored file would open.
    fn digest_key(&self) -> Zeroizing<[u8; 32]>;
}

/// What an object is bound to: it opens nowhere else.
pub struct Binding<'a> {
    pub key: &'a str,
    pub file: &'a str,
    pub digest: &'a [u8],
}

const MAGIC: &[u8; 4] = b"AUF1";
const NONCE: usize = 24;
pub(crate) const OVERHEAD: usize = 4 + 4 + NONCE + 16;

fn associated(binding: &Binding, version: u32) -> Vec<u8> {
    let mut data = b"aulora-file-v1".to_vec();
    for part in [
        binding.key.as_bytes(),
        binding.file.as_bytes(),
        binding.digest,
    ] {
        data.extend((part.len() as u64).to_be_bytes());
        data.extend(part);
    }
    data.extend(version.to_be_bytes());
    data
}

fn cipher(keys: &dyn KeyProvider, version: u32) -> Result<XChaCha20Poly1305, Error> {
    let key = keys.key(version).ok_or(Error::NoKey(version))?;
    Ok(XChaCha20Poly1305::new((&*key).into()))
}

pub fn seal(
    keys: &dyn KeyProvider,
    binding: &Binding,
    plaintext: &[u8],
) -> Result<(Vec<u8>, u32), Error> {
    let version = keys.current();
    let nonce = rand::random::<[u8; NONCE]>();
    let payload = Payload {
        msg: plaintext,
        aad: &associated(binding, version),
    };
    let sealed = cipher(keys, version)?
        .encrypt(&XNonce::from(nonce), payload)
        .map_err(|_| Error::Invalid("too large to encrypt"))?;
    let envelope = [MAGIC, &version.to_be_bytes()[..], &nonce, &sealed].concat();
    Ok((envelope, version))
}

pub fn open(
    keys: &dyn KeyProvider,
    binding: &Binding,
    envelope: &[u8],
) -> Result<(Vec<u8>, u32), Error> {
    let (magic, rest) = envelope.split_first_chunk::<4>().ok_or(Error::Altered)?;
    let (version, rest) = rest.split_first_chunk::<4>().ok_or(Error::Altered)?;
    let (nonce, sealed) = rest.split_first_chunk::<NONCE>().ok_or(Error::Altered)?;
    if magic != MAGIC {
        return Err(Error::Altered);
    }
    let version = u32::from_be_bytes(*version);
    let payload = Payload {
        msg: sealed,
        aad: &associated(binding, version),
    };
    let plaintext = cipher(keys, version)?
        .decrypt(&XNonce::from(*nonce), payload)
        .map_err(|_| Error::Altered)?;
    Ok((plaintext, version))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Keys(u32);

    impl KeyProvider for Keys {
        fn current(&self) -> u32 {
            self.0
        }

        // Synthetic: each version is a different, public test key.
        fn key(&self, version: u32) -> Option<Zeroizing<[u8; 32]>> {
            (version <= self.0).then(|| Zeroizing::new([version as u8; 32]))
        }

        fn digest_key(&self) -> Zeroizing<[u8; 32]> {
            Zeroizing::new([7; 32])
        }
    }

    fn binding<'a>(key: &'a str, file: &'a str, digest: &'a [u8]) -> Binding<'a> {
        Binding { key, file, digest }
    }

    #[test]
    fn bound_to_key_file_and_digest() {
        let bound = binding("o/1", "file", b"digest");
        let (sealed, version) = seal(&Keys(1), &bound, b"synthetic plaintext").unwrap();
        assert_eq!(version, 1);
        assert!(!sealed.windows(9).any(|w| w == b"synthetic"));
        assert_eq!(sealed.len(), b"synthetic plaintext".len() + OVERHEAD);
        // An older version still opens after rotation.
        let (opened, sealed_by) = open(&Keys(2), &bound, &sealed).unwrap();
        assert_eq!((&opened[..], sealed_by), (&b"synthetic plaintext"[..], 1));
        for wrong in [
            binding("o/2", "file", b"digest"),
            binding("o/1", "other", b"digest"),
            binding("o/1", "file", b"changed"),
        ] {
            assert!(matches!(
                open(&Keys(1), &wrong, &sealed),
                Err(Error::Altered)
            ));
        }
    }

    #[test]
    fn refuses_a_changed_envelope() {
        let bound = binding("o/1", "file", b"digest");
        let (sealed, _) = seal(&Keys(2), &bound, b"bytes").unwrap();
        for index in [0, 7, 8, sealed.len() - 1] {
            let mut changed = sealed.clone();
            changed[index] ^= 1;
            assert!(open(&Keys(3), &bound, &changed).is_err(), "byte {index}");
        }
        assert!(matches!(
            open(&Keys(1), &bound, &sealed),
            Err(Error::NoKey(2))
        ));
        assert!(open(&Keys(2), &bound, b"AUF1").is_err());
    }
}
