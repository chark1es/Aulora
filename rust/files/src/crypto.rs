//! XChaCha20-Poly1305 over an object in segments, so that a reader needs only one of them in
//! memory. The envelope is `"AUF2" | key version | start of the nonces | segments`, and a
//! segment is the ciphertext of [`SEGMENT`] bytes and its tag. Only the last one is shorter.
//!
//! Each segment's nonce ends with its number and with whether it is the last. So none opens in
//! another place, and an object that was cut off doesn't open as a shorter one.
//!
//! Before that, `"AUF1" | key version | nonce | ciphertext and tag` was one piece. No release
//! ever wrote it. It is still read for test servers with files from then, and has to go before
//! 2.0 is released, once none of them needs it: here [`WHOLE`] with what asks for it, and
//! `Body::Whole` in `read.rs`.

use crate::Error;
use chacha20poly1305::{KeyInit, Tag, XChaCha20Poly1305, XNonce, aead::AeadInPlace};
use std::ops::Range;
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

const WHOLE: &[u8; 4] = b"AUF1";
const SEGMENTS: &[u8; 4] = b"AUF2";
/// The magic and the version of the key.
const KIND: usize = 4 + 4;
const NONCE: usize = 24;
/// What all nonces of an object have in common. The rest is a number and a flag.
const START: usize = NONCE - 4 - 1;
const TAG: usize = 16;
/// Before the first segment.
pub(crate) const HEADER: usize = KIND + START;
/// Bytes of the file in each segment but the last.
pub(crate) const SEGMENT: usize = 1024 * 1024;

/// An empty object has one too, or nothing would be authenticated.
fn segments(length: usize) -> usize {
    length.div_ceil(SEGMENT).max(1)
}

/// The most that an object of this many bytes takes, in either format.
pub(crate) fn largest(length: usize) -> usize {
    KIND + NONCE + length + segments(length) * TAG
}

fn associated(name: &[u8], binding: &Binding, version: u32) -> Vec<u8> {
    let mut data = name.to_vec();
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

/// Seals and opens the segments of one object.
pub(crate) struct Segments {
    cipher: XChaCha20Poly1305,
    start: [u8; START],
    associated: Vec<u8>,
    /// Of the whole file.
    length: usize,
}

impl Segments {
    fn new(
        keys: &dyn KeyProvider,
        binding: &Binding,
        version: u32,
        start: [u8; START],
        length: usize,
    ) -> Result<Self, Error> {
        Ok(Self {
            cipher: cipher(keys, version)?,
            start,
            associated: associated(b"aulora-file-v2", binding, version),
            length,
        })
    }

    /// For an object that begins with these bytes and holds this many. `None` if it is one
    /// piece.
    pub fn of(
        keys: &dyn KeyProvider,
        binding: &Binding,
        envelope: &[u8],
        length: usize,
    ) -> Result<Option<Self>, Error> {
        let (magic, version, rest) = kind(envelope)?;
        if magic == *WHOLE {
            return Ok(None);
        }
        let (start, _) = rest.split_first_chunk::<START>().ok_or(Error::Altered)?;
        Self::new(keys, binding, version, *start, length).map(Some)
    }

    fn nonce(&self, index: usize) -> Result<XNonce, Error> {
        let number = u32::try_from(index).map_err(|_| Error::Invalid("too large to encrypt"))?;
        let mut nonce = [0; NONCE];
        nonce[..START].copy_from_slice(&self.start);
        nonce[START..NONCE - 1].copy_from_slice(&number.to_be_bytes());
        nonce[NONCE - 1] = u8::from(index + 1 == segments(self.length));
        Ok(XNonce::from(nonce))
    }

    /// Where a segment's bytes are in the file.
    fn place(&self, index: usize) -> Range<usize> {
        let from = (index * SEGMENT).min(self.length);
        from..self.length.min(from + SEGMENT)
    }

    /// Where a segment is in the object, with its tag.
    pub fn stored(&self, index: usize) -> Range<usize> {
        let from = HEADER + index * (SEGMENT + TAG);
        from..from + self.place(index).len() + TAG
    }

    /// Turns a sealed segment into its bytes, in the same memory. Nothing of them may be used
    /// if it fails.
    fn open_in(&self, index: usize, sealed: &mut [u8]) -> Result<(), Error> {
        let (bytes, tag) = sealed.split_last_chunk_mut::<TAG>().ok_or(Error::Altered)?;
        if bytes.len() != self.place(index).len() {
            return Err(Error::Altered);
        }
        let nonce = self.nonce(index)?;
        self.cipher
            .decrypt_in_place_detached(&nonce, &self.associated, bytes, &Tag::from(*tag))
            .map_err(|_| Error::Altered)
    }

    /// The bytes of one segment, as [`stored`](Self::stored) named it.
    pub fn open(&self, index: usize, mut sealed: Vec<u8>) -> Result<Vec<u8>, Error> {
        self.open_in(index, &mut sealed)?;
        sealed.truncate(sealed.len() - TAG);
        Ok(sealed)
    }
}

/// The magic, the version of the key, and what follows.
fn kind(envelope: &[u8]) -> Result<([u8; 4], u32, &[u8]), Error> {
    let (magic, rest) = envelope.split_first_chunk::<4>().ok_or(Error::Altered)?;
    let (version, rest) = rest.split_first_chunk::<4>().ok_or(Error::Altered)?;
    if magic != WHOLE && magic != SEGMENTS {
        return Err(Error::Altered);
    }
    Ok((*magic, u32::from_be_bytes(*version), rest))
}

pub fn seal(
    keys: &dyn KeyProvider,
    binding: &Binding,
    plaintext: &[u8],
) -> Result<(Vec<u8>, u32), Error> {
    let version = keys.current();
    let start = rand::random::<[u8; START]>();
    let object = Segments::new(keys, binding, version, start, plaintext.len())?;
    let count = segments(plaintext.len());
    // All of it at once, because a file can be large and growing would copy it.
    let mut envelope = Vec::with_capacity(HEADER + plaintext.len() + count * TAG);
    envelope.extend_from_slice(SEGMENTS);
    envelope.extend_from_slice(&version.to_be_bytes());
    envelope.extend_from_slice(&start);
    for index in 0..count {
        let from = envelope.len();
        envelope.extend_from_slice(&plaintext[object.place(index)]);
        let nonce = object.nonce(index)?;
        let tag = object
            .cipher
            .encrypt_in_place_detached(&nonce, &object.associated, &mut envelope[from..])
            .map_err(|_| Error::Invalid("too large to encrypt"))?;
        envelope.extend_from_slice(&tag);
    }
    Ok((envelope, version))
}

pub fn open(
    keys: &dyn KeyProvider,
    binding: &Binding,
    envelope: &[u8],
) -> Result<(Vec<u8>, u32), Error> {
    open_all(keys, binding, envelope.to_vec())
}

/// The same in the memory of the envelope, because a file can be large.
pub(crate) fn open_all(
    keys: &dyn KeyProvider,
    binding: &Binding,
    mut envelope: Vec<u8>,
) -> Result<(Vec<u8>, u32), Error> {
    let (magic, version, rest) = kind(&envelope)?;
    if magic == *WHOLE {
        let (nonce, _) = rest.split_first_chunk::<NONCE>().ok_or(Error::Altered)?;
        let nonce = XNonce::from(*nonce);
        let sealed = &mut envelope[KIND + NONCE..];
        let (bytes, tag) = sealed.split_last_chunk_mut::<TAG>().ok_or(Error::Altered)?;
        let associated = associated(b"aulora-file-v1", binding, version);
        cipher(keys, version)?
            .decrypt_in_place_detached(&nonce, &associated, bytes, &Tag::from(*tag))
            .map_err(|_| Error::Altered)?;
        envelope.truncate(envelope.len() - TAG);
        envelope.drain(..KIND + NONCE);
        return Ok((envelope, version));
    }
    // How much it holds follows from its size. If that is wrong, the last one doesn't open.
    let sealed = envelope.len().checked_sub(HEADER).ok_or(Error::Altered)?;
    let count = sealed.div_ceil(SEGMENT + TAG).max(1);
    let length = sealed.checked_sub(count * TAG).ok_or(Error::Altered)?;
    let object = Segments::of(keys, binding, &envelope, length)?.ok_or(Error::Altered)?;
    if segments(length) != count {
        return Err(Error::Altered);
    }
    for index in 0..count {
        let stored = object.stored(index);
        object.open_in(index, &mut envelope[stored.clone()])?;
        // To where it belongs, without the header and the tags before it.
        let bytes = stored.start..stored.end - TAG;
        envelope.copy_within(bytes, object.place(index).start);
    }
    envelope.truncate(length);
    Ok((envelope, version))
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
        assert_eq!(sealed.len(), HEADER + b"synthetic plaintext".len() + TAG);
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
        for short in [&b"AUF1"[..], b"AUF2", b"AUF2\0\0\0\x01", &sealed[..HEADER]] {
            assert!(open(&Keys(2), &bound, short).is_err());
        }
    }

    /// Bytes that differ from one segment to the next.
    fn long(length: usize) -> Vec<u8> {
        (0..length)
            .map(|at| (at / 7 + at / SEGMENT) as u8)
            .collect()
    }

    #[test]
    fn every_length_comes_back_whole_and_in_parts() {
        let bound = binding("o/1", "file", b"digest");
        for length in [
            0,
            1,
            SEGMENT - 1,
            SEGMENT,
            SEGMENT + 1,
            2 * SEGMENT,
            2 * SEGMENT + 9,
        ] {
            let plain = long(length);
            let (sealed, _) = seal(&Keys(1), &bound, &plain).unwrap();
            assert!(sealed.len() <= largest(length));
            assert!(
                open(&Keys(1), &bound, &sealed).unwrap().0 == plain,
                "{length}"
            );
            let object = Segments::of(&Keys(1), &bound, &sealed[..HEADER], length);
            let object = object.unwrap().unwrap();
            let mut all = Vec::new();
            for index in 0..segments(length) {
                let part = sealed[object.stored(index)].to_vec();
                all.extend(object.open(index, part).unwrap());
            }
            assert!(all == plain, "{length}");
        }
    }

    #[test]
    fn no_segment_opens_elsewhere_and_none_can_be_missing() {
        let bound = binding("o/1", "file", b"digest");
        let length = 3 * SEGMENT;
        let (sealed, _) = seal(&Keys(1), &bound, &long(length)).unwrap();
        let object = Segments::of(&Keys(1), &bound, &sealed, length)
            .unwrap()
            .unwrap();
        let part = |index| sealed[object.stored(index)].to_vec();
        assert!(object.open(1, part(1)).is_ok());
        for (index, other) in [(0, 1), (1, 0), (1, 2), (2, 1)] {
            assert!(matches!(
                object.open(index, part(other)),
                Err(Error::Altered)
            ));
        }
        assert!(matches!(object.open(1, vec![]), Err(Error::Altered)));
        // Cut after a segment, it looks like a shorter object that is whole.
        let cut = &sealed[..object.stored(2).start];
        assert!(matches!(open(&Keys(1), &bound, cut), Err(Error::Altered)));
        let shorter = Segments::of(&Keys(1), &bound, cut, 2 * SEGMENT)
            .unwrap()
            .unwrap();
        assert!(shorter.open(0, part(0)).is_ok());
        assert!(matches!(shorter.open(1, part(1)), Err(Error::Altered)));
        // Two in each other's place.
        let mut swapped = sealed.clone();
        let (first, second) = (object.stored(0), object.stored(1));
        swapped[first].copy_from_slice(&part(1));
        swapped[second].copy_from_slice(&part(0));
        assert!(matches!(
            open(&Keys(1), &bound, &swapped),
            Err(Error::Altered)
        ));
    }

    #[test]
    fn an_object_in_one_piece_still_opens() {
        use chacha20poly1305::aead::{Aead, Payload};
        let bound = binding("o/1", "file", b"digest");
        let nonce = [3; NONCE];
        let payload = Payload {
            msg: b"from before",
            aad: &associated(b"aulora-file-v1", &bound, 1),
        };
        let cipher = cipher(&Keys(1), 1).unwrap();
        let sealed = cipher.encrypt(&XNonce::from(nonce), payload).unwrap();
        let mut envelope = [&WHOLE[..], &1_u32.to_be_bytes(), &nonce, &sealed].concat();
        assert!(envelope.len() <= largest(b"from before".len()));
        let (opened, version) = open(&Keys(2), &bound, &envelope).unwrap();
        assert_eq!((&opened[..], version), (&b"from before"[..], 1));
        assert!(
            Segments::of(&Keys(2), &bound, &envelope, 11)
                .unwrap()
                .is_none()
        );
        *envelope.last_mut().unwrap() ^= 1;
        assert!(matches!(
            open(&Keys(2), &bound, &envelope),
            Err(Error::Altered)
        ));
    }
}
