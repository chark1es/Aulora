//! Bounded-memory reading of 1.x files.
//!
//! Their only tag comes last, so the file is read twice. [`WholeVerifier`]
//! checks the tag without releasing anything and records a SHA-256 digest of
//! each segment. [`WholeOpener`] then decrypts a second read, and releases a
//! segment only if it still matches its digest. Memory is one segment plus 32
//! bytes for each MiB of file.
use crate::{
    Context, Error, Keyring,
    chunked::fill,
    head::WholeHead,
    key::{TAG_BYTES, VersionKey},
};
use aes::{
    Aes256,
    cipher::{BlockEncrypt, KeyInit, KeyIvInit, StreamCipher},
};
use ctr::Ctr32BE;
use ghash::{GHash, universal_hash::UniversalHash};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

/// A multiple of the AES block, so that every full segment hashes unpadded.
const SEGMENT: usize = 1024 * 1024;
/// The most that one 96-bit IV may encrypt, from NIST SP 800-38D.
const MAX_BYTES: u64 = (1 << 36) - 32;

/// First pass over a 1.x file, starting after its header.
pub struct WholeVerifier {
    key: Arc<VersionKey>,
    hash: GHash,
    mask: [u8; TAG_BYTES],
    keystream: Ctr32BE<Aes256>,
    aad_bytes: u64,
    bytes: u64,
    digests: Vec<[u8; 32]>,
    buffer: Vec<u8>,
}

impl WholeVerifier {
    pub fn new(ring: &Keyring, context: &Context, head: &WholeHead) -> Result<Self, Error> {
        let key = ring.key(&head.version)?;
        let data_key = key.data_key(context);
        let mut subkey = Zeroizing::new([0u8; TAG_BYTES]);
        Aes256::new(data_key.as_slice().into()).encrypt_block(subkey.as_mut_slice().into());
        let mut hash = GHash::new(subkey.as_slice().into());
        let aad = key.aad(context);
        hash.update_padded(&aad);
        // Counter 1 masks the tag. The data starts at counter 2.
        let mut counter = [0u8; 16];
        counter[..head.iv.len()].copy_from_slice(&head.iv);
        counter[15] = 1;
        let mut keystream = Ctr32BE::<Aes256>::new(data_key.as_slice().into(), &counter.into());
        let mut mask = [0u8; TAG_BYTES];
        keystream.apply_keystream(&mut mask);
        Ok(Self {
            key,
            hash,
            mask,
            keystream,
            aad_bytes: aad.len() as u64,
            bytes: 0,
            digests: Vec::new(),
            buffer: Vec::with_capacity(SEGMENT + TAG_BYTES),
        })
    }

    pub fn update(&mut self, mut input: &[u8]) -> Result<(), Error> {
        while !input.is_empty() {
            // The last 16 bytes seen so far may be the tag.
            if self.buffer.len() == SEGMENT + TAG_BYTES {
                self.absorb(SEGMENT)?;
                self.buffer.drain(..SEGMENT);
            }
            input = fill(&mut self.buffer, SEGMENT + TAG_BYTES, input);
        }
        Ok(())
    }

    fn absorb(&mut self, length: usize) -> Result<(), Error> {
        let segment = &self.buffer[..length];
        self.bytes += length as u64;
        if self.bytes > MAX_BYTES {
            return Err(Error::TooLarge);
        }
        self.hash.update_padded(segment);
        self.digests.push(Sha256::digest(segment).into());
        Ok(())
    }

    /// Checks the tag. Only then can the file be opened with a second read.
    pub fn finish(mut self) -> Result<WholeOpener, Error> {
        let length = self
            .buffer
            .len()
            .checked_sub(TAG_BYTES)
            .ok_or(Error::Truncated)?;
        self.absorb(length)?;
        let mut lengths = [0u8; 16];
        lengths[..8].copy_from_slice(&(self.aad_bytes * 8).to_be_bytes());
        lengths[8..].copy_from_slice(&(self.bytes * 8).to_be_bytes());
        self.hash.update(&[lengths.into()]);
        let mut tag: [u8; TAG_BYTES] = self.hash.finalize().into();
        for (byte, mask) in tag.iter_mut().zip(self.mask) {
            *byte ^= mask;
        }
        if !bool::from(tag.ct_eq(&self.buffer[length..])) {
            return Err(self.key.unauthentic());
        }
        self.key.prove();
        self.buffer.clear();
        Ok(WholeOpener {
            keystream: self.keystream,
            bytes: self.bytes,
            digests: self.digests.into_iter(),
            buffer: Zeroizing::new(self.buffer),
        })
    }
}

/// Second pass over a verified 1.x file, starting after its header.
pub struct WholeOpener {
    keystream: Ctr32BE<Aes256>,
    bytes: u64,
    digests: std::vec::IntoIter<[u8; 32]>,
    buffer: Zeroizing<Vec<u8>>,
}

impl WholeOpener {
    /// Size of the plaintext, known once the file is verified.
    pub fn plaintext_bytes(&self) -> u64 {
        self.bytes
    }

    /// Appends verified plaintext to `out`, or fails with [`Error::Changed`].
    pub fn update(&mut self, mut input: &[u8], out: &mut Vec<u8>) -> Result<(), Error> {
        while !input.is_empty() {
            if self.buffer.len() == SEGMENT + TAG_BYTES {
                self.release(SEGMENT, out)?;
                self.buffer.drain(..SEGMENT);
            }
            input = fill(&mut self.buffer, SEGMENT + TAG_BYTES, input);
        }
        Ok(())
    }

    pub fn finish(mut self, out: &mut Vec<u8>) -> Result<(), Error> {
        let length = self
            .buffer
            .len()
            .checked_sub(TAG_BYTES)
            .ok_or(Error::Changed)?;
        self.release(length, out)?;
        if self.digests.next().is_some() {
            return Err(Error::Changed);
        }
        Ok(())
    }

    fn release(&mut self, length: usize, out: &mut Vec<u8>) -> Result<(), Error> {
        let segment = &mut self.buffer[..length];
        // A mismatch consumes its digest, so no later segment can match either.
        if self.digests.next() != Some(Sha256::digest(&*segment).into()) {
            self.digests = Vec::new().into_iter();
            return Err(Error::Changed);
        }
        self.keystream
            .try_apply_keystream(segment)
            .map_err(|_| Error::TooLarge)?;
        out.extend_from_slice(segment);
        Ok(())
    }
}
