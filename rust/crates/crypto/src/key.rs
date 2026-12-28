use crate::{Context, Error, Secret, encoding, envelope};
use aes_gcm::{AeadInPlace, Aes256Gcm, KeyInit};
use hkdf::Hkdf;
use sha2::Sha256;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

pub(crate) const IV_BYTES: usize = 12;
pub(crate) const TAG_BYTES: usize = 16;
const ROOT_BYTES: usize = 32;
/// A scope per kind of record and one workspace, so this is never reached in
/// normal use. It bounds the cache if a caller passes arbitrary contexts.
const CACHED_CIPHERS: usize = 256;

pub(crate) fn hkdf32(input: &[u8], salt: &[u8], info: &[&[u8]]) -> Zeroizing<[u8; 32]> {
    let mut output = Zeroizing::new([0; 32]);
    Hkdf::<Sha256>::new(Some(salt), input)
        .expand_multi_info(info, output.as_mut_slice())
        .expect("32 bytes is a valid HKDF-SHA256 length");
    output
}

pub(crate) fn random<const N: usize>() -> Result<[u8; N], Error> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|_| Error::Random)?;
    Ok(bytes)
}

/// The key that every data key of one version is derived from.
#[derive(Clone, Debug)]
pub struct RootKey(Secret);

impl RootKey {
    /// A key as an external manager returned it. 1.x used those bytes directly
    /// and accepted any length, so any nonempty key can be read with. Rotation
    /// refuses to activate one that isn't 32 bytes.
    pub fn from_manager(bytes: Vec<u8>) -> Option<Self> {
        (!bytes.is_empty()).then(|| Self(Secret::new(bytes)))
    }

    /// From a base64 `AULORA_ENCRYPTION_KEY`, which must hold 32 bytes.
    pub fn from_encryption_key(value: &str) -> Option<Self> {
        let input = Zeroizing::new(encoding::decode(value)?);
        (input.len() == ROOT_BYTES).then(|| Self::derive(&input))
    }

    /// From a legacy `INSTANCE_SECRET`, used as UTF-8 text.
    pub fn from_instance_secret(value: &str) -> Option<Self> {
        (!value.is_empty()).then(|| Self::derive(value.as_bytes()))
    }

    fn derive(input: &[u8]) -> Self {
        let root = hkdf32(input, b"aulora/ekm/local", &[b"aulora/ekm/master/v1"]);
        Self(Secret::new(root.to_vec()))
    }

    pub(crate) fn full_strength(&self) -> bool {
        self.0.expose().len() == ROOT_BYTES
    }

    #[cfg(test)]
    pub(crate) fn expose(&self) -> &[u8] {
        self.0.expose()
    }
}

/// One key version: its root and the data keys derived so far.
pub(crate) struct VersionKey {
    pub(crate) version: String,
    root: RootKey,
    /// Set once this root has opened something that was sealed with it.
    proven: AtomicBool,
    ciphers: Mutex<HashMap<(String, String), Arc<Aes256Gcm>>>,
}

impl VersionKey {
    pub(crate) fn new(version: String, root: RootKey) -> Self {
        Self {
            version,
            root,
            proven: AtomicBool::new(false),
            ciphers: Mutex::default(),
        }
    }

    pub(crate) fn is_proven(&self) -> bool {
        self.proven.load(Ordering::Acquire)
    }

    pub(crate) fn prove(&self) {
        self.proven.store(true, Ordering::Release);
    }

    pub(crate) fn same_root(&self, other: &Self) -> bool {
        self.root.0.expose().ct_eq(other.root.0.expose()).into()
    }

    pub(crate) fn full_strength(&self) -> bool {
        self.root.full_strength()
    }

    /// The 1.x data key of a scope. The record is authenticated, not derived.
    pub(crate) fn data_key(&self, context: &Context) -> Zeroizing<[u8; 32]> {
        hkdf32(
            self.root.0.expose(),
            context.workspace.as_bytes(),
            &[
                b"aulora/sse/v1/",
                self.version.as_bytes(),
                b"/",
                context.scope.as_bytes(),
            ],
        )
    }

    /// The key of one chunked file, unique through its random salt.
    pub(crate) fn file_key(&self, context: &Context, salt: &[u8; 32]) -> Zeroizing<[u8; 32]> {
        hkdf32(
            self.root.0.expose(),
            context.workspace.as_bytes(),
            &[
                b"aulora/sse/v2/",
                self.version.as_bytes(),
                b"/",
                context.scope.as_bytes(),
                b"/",
                salt,
            ],
        )
    }

    /// The key of the digests for one purpose. It opens and seals nothing.
    pub(crate) fn fingerprint_key(&self, purpose: &str) -> Zeroizing<[u8; 32]> {
        hkdf32(
            self.root.0.expose(),
            b"aulora/fingerprint",
            &[
                b"aulora/fingerprint/v1/",
                self.version.as_bytes(),
                b"/",
                purpose.as_bytes(),
            ],
        )
    }

    fn cipher(&self, context: &Context) -> Arc<Aes256Gcm> {
        let id = (context.workspace.to_string(), context.scope.to_string());
        let mut ciphers = self.ciphers.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(cipher) = ciphers.get(&id) {
            return cipher.clone();
        }
        if ciphers.len() >= CACHED_CIPHERS {
            ciphers.clear();
        }
        let key = self.data_key(context);
        let cipher = Arc::new(Aes256Gcm::new((&*key).into()));
        ciphers.insert(id, cipher.clone());
        cipher
    }

    pub(crate) fn aad(&self, context: &Context) -> Vec<u8> {
        format!(
            "{}|{}|{}|{}",
            envelope::PREFIX,
            context.scope,
            self.version,
            context.record
        )
        .into_bytes()
    }

    /// Ciphertext and tag in the 1.x layout.
    pub(crate) fn seal(
        &self,
        context: &Context,
        iv: &[u8; IV_BYTES],
        plaintext: &[u8],
    ) -> Result<Vec<u8>, Error> {
        // Room for the tag, so that appending it can't reallocate plaintext.
        let mut data = Vec::with_capacity(plaintext.len() + TAG_BYTES);
        data.extend_from_slice(plaintext);
        self.cipher(context)
            .encrypt_in_place(iv.into(), &self.aad(context), &mut data)
            .map_err(|_| Error::TooLarge)?;
        Ok(data)
    }

    pub(crate) fn open(
        &self,
        context: &Context,
        iv: &[u8; IV_BYTES],
        mut data: Vec<u8>,
    ) -> Result<Vec<u8>, Error> {
        self.cipher(context)
            .decrypt_in_place(iv.into(), &self.aad(context), &mut data)
            .map_err(|_| self.unauthentic())?;
        self.prove();
        Ok(data)
    }

    pub(crate) fn unauthentic(&self) -> Error {
        Error::Unauthentic {
            version: self.version.clone(),
            key_proven: self.is_proven(),
        }
    }
}
