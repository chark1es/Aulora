//! The 2.0 file format: 64 KiB chunks, each with its own tag.
//!
//! 1.x put one tag at the end of the file, so nothing can be released safely
//! until all of it has been read. Here each chunk is authenticated on its own.
//! The nonce holds the chunk's index and a final flag, so chunks can't be
//! reordered, repeated, dropped or cut off. The key is derived for one file.
use crate::{
    Context, Error, Keyring,
    head::ChunkedHead,
    key::{IV_BYTES, TAG_BYTES, VersionKey, random},
};
use aes_gcm::{AeadInPlace, Aes256Gcm, KeyInit, Nonce};
use std::sync::Arc;
use zeroize::Zeroizing;

struct Chunks {
    key: Arc<VersionKey>,
    cipher: Aes256Gcm,
    aad: Vec<u8>,
    index: u64,
}

impl Chunks {
    fn new(key: Arc<VersionKey>, context: &Context, head: &ChunkedHead) -> Self {
        let file = key.file_key(context, &head.salt);
        // Length prefixes keep the fields apart whatever they contain.
        let mut aad = b"aulora-sse-v2".to_vec();
        for field in [
            context.workspace.as_bytes(),
            context.scope.as_bytes(),
            context.record.as_bytes(),
            &head.raw,
        ] {
            aad.extend_from_slice(&(field.len() as u64).to_be_bytes());
            aad.extend_from_slice(field);
        }
        Self {
            cipher: Aes256Gcm::new(file.as_slice().into()),
            key,
            aad,
            index: 0,
        }
    }

    fn nonce(&self, last: bool) -> [u8; IV_BYTES] {
        let mut nonce = [0; IV_BYTES];
        nonce[3..11].copy_from_slice(&self.index.to_be_bytes());
        nonce[11] = last.into();
        nonce
    }

    fn seal(&mut self, chunk: &mut [u8], last: bool, out: &mut Vec<u8>) -> Result<(), Error> {
        let nonce = self.nonce(last);
        let tag = self
            .cipher
            .encrypt_in_place_detached(Nonce::from_slice(&nonce), &self.aad, chunk)
            .map_err(|_| Error::TooLarge)?;
        out.extend_from_slice(chunk);
        out.extend_from_slice(&tag);
        self.index += 1;
        Ok(())
    }

    /// Decrypts in place. On failure the chunk still holds its ciphertext.
    fn open(&self, chunk: &mut [u8], last: bool) -> Result<usize, Error> {
        let length = chunk.len().checked_sub(TAG_BYTES).ok_or(Error::Truncated)?;
        let (data, tag) = chunk.split_at_mut(length);
        self.cipher
            .decrypt_in_place_detached(
                Nonce::from_slice(&self.nonce(last)),
                &self.aad,
                data,
                (&*tag).into(),
            )
            .map_err(|_| self.key.unauthentic())?;
        self.key.prove();
        Ok(length)
    }
}

/// Seals a file as it arrives, holding at most one chunk.
pub struct ChunkSealer {
    chunks: Chunks,
    size: usize,
    buffer: Zeroizing<Vec<u8>>,
}

impl ChunkSealer {
    /// Starts a file under the active version and writes its header to `out`.
    pub fn new(ring: &Keyring, context: &Context, out: &mut Vec<u8>) -> Result<Self, Error> {
        let key = ring.active_key()?;
        let head = ChunkedHead::new(&key.version, random()?)?;
        out.extend_from_slice(&head.raw);
        Ok(Self {
            chunks: Chunks::new(key, context, &head),
            size: head.chunk,
            buffer: Zeroizing::new(Vec::with_capacity(head.chunk)),
        })
    }

    /// Appends the ciphertext that is ready to `out`.
    pub fn update(&mut self, mut input: &[u8], out: &mut Vec<u8>) -> Result<(), Error> {
        while !input.is_empty() {
            // A full chunk waits until more input shows that it isn't the last.
            if self.buffer.len() == self.size {
                self.chunks.seal(&mut self.buffer, false, out)?;
                self.buffer.clear();
            }
            input = fill(&mut self.buffer, self.size, input);
        }
        Ok(())
    }

    /// Writes the final chunk. A file without it does not open.
    pub fn finish(mut self, out: &mut Vec<u8>) -> Result<(), Error> {
        self.chunks.seal(&mut self.buffer, true, out)
    }
}

/// Opens a chunked file as it arrives. Everything written to `out` has been
/// authenticated, but the file is complete only once [`Self::finish`] succeeds.
/// Abort the response if it doesn't.
pub struct ChunkOpener {
    chunks: Chunks,
    size: usize,
    buffer: Zeroizing<Vec<u8>>,
    failed: Option<Error>,
}

impl ChunkOpener {
    pub fn new(ring: &Keyring, context: &Context, head: ChunkedHead) -> Result<Self, Error> {
        let size = head.chunk + TAG_BYTES;
        Ok(Self {
            chunks: Chunks::new(ring.key(&head.version)?, context, &head),
            size,
            buffer: Zeroizing::new(Vec::with_capacity(size)),
            failed: None,
        })
    }

    /// Feeds bytes that follow the header.
    pub fn update(&mut self, mut input: &[u8], out: &mut Vec<u8>) -> Result<(), Error> {
        while !input.is_empty() {
            if self.buffer.len() == self.size {
                self.open(false, out)?;
                self.chunks.index += 1;
                self.buffer.clear();
            }
            input = fill(&mut self.buffer, self.size, input);
        }
        Ok(())
    }

    pub fn finish(mut self, out: &mut Vec<u8>) -> Result<(), Error> {
        match self.open(true, out) {
            // A last chunk that is authentic as a middle one was cut off after it.
            Err(Error::Unauthentic { .. }) if self.chunks.open(&mut self.buffer, false).is_ok() => {
                Err(Error::Truncated)
            }
            result => result,
        }
    }

    fn open(&mut self, last: bool, out: &mut Vec<u8>) -> Result<(), Error> {
        // After a failure nothing later in the file may be released.
        if let Some(error) = &self.failed {
            return Err(error.clone());
        }
        match self.chunks.open(&mut self.buffer, last) {
            Ok(length) => {
                out.extend_from_slice(&self.buffer[..length]);
                Ok(())
            }
            Err(error) => {
                self.failed = Some(error.clone());
                Err(error)
            }
        }
    }
}

/// Moves input into the buffer up to `size` and returns the rest.
pub(crate) fn fill<'a>(buffer: &mut Vec<u8>, size: usize, input: &'a [u8]) -> &'a [u8] {
    let (now, later) = input.split_at(input.len().min(size - buffer.len()));
    buffer.extend_from_slice(now);
    later
}
