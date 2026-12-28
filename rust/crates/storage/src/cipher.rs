//! AES-256-GCM per record. HKDF derives an independent key per table, so one
//! table's random 96-bit nonces never count against another's limit.
use crate::{
    Account, Error, Result,
    backend::{Address, Table, Tag},
    codec::Writer,
    keys::DataKey,
};
use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    hkdf, hmac,
    rand::{SecureRandom, SystemRandom},
};

/// Every record starts with the schema version that wrote it, which is
/// authenticated, and its nonce.
const HEADER: usize = 4 + NONCE_LEN;

pub(crate) struct Cipher {
    context: [u8; 32],
    root: hkdf::Prk,
    tags: hmac::Key,
}

pub(crate) fn random(out: &mut [u8]) -> Result<()> {
    SystemRandom::new()
        .fill(out)
        .map_err(|_| Error::Storage("no system randomness".into()))
}

/// Uniform enough for retry jitter.
pub(crate) fn jitter(below: u64) -> u64 {
    let mut bytes = [0; 8];
    // Losing jitter only makes retries line up.
    let _ = random(&mut bytes);
    u64::from_be_bytes(bytes) % below.max(1)
}

impl Cipher {
    pub fn new(account: &Account, key: &DataKey) -> Self {
        let context = account.context();
        let root = hkdf::Salt::new(hkdf::HKDF_SHA256, &context).extract(key.bytes());
        let tags = root
            .expand(&[b"aulora storage lookup v1"], hmac::HMAC_SHA256)
            .expect("one block")
            .into();
        Self {
            context,
            root,
            tags,
        }
    }

    fn key(&self, table: Table) -> LessSafeKey {
        let info: [&[u8]; 2] = [b"aulora storage record v1", &[table.0]];
        let key = self.root.expand(&info, &AES_256_GCM).expect("one block");
        LessSafeKey::new(UnboundKey::from(key))
    }

    fn context(&self, at: &Address, position: i64, version: u32) -> Aad<Vec<u8>> {
        // Every field has a fixed length, so no two contexts share an encoding.
        let mut out = Vec::with_capacity(96);
        out.extend(b"aulora cell");
        out.extend(self.context);
        out.extend(version.to_be_bytes());
        out.push(at.table.0);
        out.extend(at.scope);
        out.extend(at.key);
        out.extend(position.to_be_bytes());
        Aad::from(out)
    }

    pub fn seal(&self, at: &Address, position: i64, version: u32, text: &[u8]) -> Result<Vec<u8>> {
        let mut nonce = [0; NONCE_LEN];
        random(&mut nonce)?;
        let mut out = Vec::with_capacity(HEADER + text.len() + AES_256_GCM.tag_len());
        out.extend(version.to_be_bytes());
        out.extend(nonce);
        out.extend(text);
        let tag = self
            .key(at.table)
            .seal_in_place_separate_tag(
                Nonce::assume_unique_for_key(nonce),
                self.context(at, position, version),
                &mut out[HEADER..],
            )
            .map_err(|_| Error::Invalid("record size"))?;
        out.extend(tag.as_ref());
        Ok(out)
    }

    /// Returns the plaintext and the schema version that wrote it.
    pub fn open(&self, at: &Address, position: i64, sealed: &[u8]) -> Result<(u32, Vec<u8>)> {
        const FAILED: Error = Error::Damaged("record failed authentication");
        let (header, text) = sealed.split_at_checked(HEADER).ok_or(FAILED)?;
        let version = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        let nonce = Nonce::try_assume_unique_for_key(&header[4..]).map_err(|_| FAILED)?;
        let mut text = text.to_vec();
        let length = self
            .key(at.table)
            .open_in_place(nonce, self.context(at, position, version), &mut text)
            .map_err(|_| FAILED)?
            .len();
        text.truncate(length);
        Ok((version, text))
    }

    /// A keyed lookup value. Without the key it can't be tied to its name.
    pub fn tag(&self, purpose: &str, parts: &[&str]) -> Tag {
        let mut out = Writer::default();
        out.str(purpose);
        for part in parts {
            out.str(part);
        }
        let mut tag = [0; 16];
        tag.copy_from_slice(&hmac::sign(&self.tags, &out.finish()).as_ref()[..16]);
        tag
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cipher(id: &str, key: &DataKey) -> Cipher {
        Cipher::new(&Account::new("https://fixture.test", id).unwrap(), key)
    }

    #[test]
    fn every_part_of_the_context_is_authenticated() -> Result<()> {
        let key = DataKey::generate()?;
        let mira = cipher("mira", &key);
        let at = Address {
            table: Table(40),
            scope: [1; 16],
            key: [2; 16],
        };
        let sealed = mira.seal(&at, 7, 1, b"private")?;
        assert_eq!(mira.open(&at, 7, &sealed)?, (1, b"private".to_vec()));
        assert!(!sealed.windows(7).any(|w| w == b"private"));
        // Same key, another account.
        assert!(cipher("theo", &key).open(&at, 7, &sealed).is_err());
        assert!(
            cipher("mira", &DataKey::generate()?)
                .open(&at, 7, &sealed)
                .is_err()
        );
        let table = Table(41);
        for moved in [
            Address { table, ..at },
            Address {
                scope: [9; 16],
                ..at
            },
            Address { key: [9; 16], ..at },
        ] {
            assert!(mira.open(&moved, 7, &sealed).is_err());
        }
        assert!(mira.open(&at, 8, &sealed).is_err());
        for index in 0..sealed.len() {
            let mut edited = sealed.clone();
            edited[index] ^= 1;
            assert!(mira.open(&at, 7, &edited).is_err(), "byte {index}");
            assert!(mira.open(&at, 7, &sealed[..index]).is_err());
        }
        assert_ne!(sealed, mira.seal(&at, 7, 1, b"private")?);
        Ok(())
    }

    #[test]
    fn lookup_values_depend_on_the_key_and_field_boundaries() -> Result<()> {
        let mira = cipher("mira", &DataKey::generate()?);
        assert_eq!(mira.tag("a", &["b", "c"]), mira.tag("a", &["b", "c"]));
        assert_ne!(mira.tag("a", &["b", "c"]), mira.tag("a", &["bc"]));
        assert_ne!(mira.tag("a", &["b", "c"]), mira.tag("ab", &["", "c"]));
        let other = cipher("mira", &DataKey::generate()?);
        assert_ne!(mira.tag("a", &["b"]), other.tag("a", &["b"]));
        Ok(())
    }
}
