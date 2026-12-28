//! The 1.x envelopes, still used for every new value except large files.
//!
//! Text: `aulora-sse-v1.<version>.<iv>.<ciphertext and tag>`, unpadded base64url.
//! Bytes: a big-endian `u32` length, a JSON header, then ciphertext and tag.
use crate::{
    ChunkOpener, Context, Error, FileHead, Keyring, encoding,
    key::{IV_BYTES, VersionKey, random},
};

pub(crate) const PREFIX: &str = "aulora-sse-v1";
const FAMILY: &str = "aulora-sse-";
pub(crate) const ALGORITHM: &str = "AES-256-GCM";

/// Whether a stored column looks like an envelope of any version. False means
/// a legacy value that was never sealed.
pub fn is_sealed(value: &str) -> bool {
    value.starts_with(FAMILY)
}

pub(crate) struct TextEnvelope<'a> {
    pub(crate) version: &'a str,
    iv: [u8; IV_BYTES],
    data: Vec<u8>,
}

pub(crate) fn parse_text(sealed: &str) -> Result<TextEnvelope<'_>, Error> {
    if !is_sealed(sealed) {
        return Err(Error::NotSealed);
    }
    let mut parts = sealed.split('.');
    if parts.next() != Some(PREFIX) {
        return Err(Error::UnknownFormat);
    }
    let (Some(version), Some(iv), Some(data), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Error::Malformed("expected four parts"));
    };
    if version.is_empty() || iv.is_empty() || data.is_empty() {
        return Err(Error::Malformed("empty part"));
    }
    Ok(TextEnvelope {
        version,
        iv: decode_iv(iv)?,
        data: encoding::decode(data).ok_or(Error::Malformed("ciphertext is not base64url"))?,
    })
}

pub(crate) fn decode_iv(value: &str) -> Result<[u8; IV_BYTES], Error> {
    encoding::decode(value)
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or(Error::Malformed("invalid IV"))
}

pub(crate) fn seal_text(
    key: &VersionKey,
    context: &Context,
    iv: &[u8; IV_BYTES],
    plaintext: &str,
) -> Result<String, Error> {
    let data = key.seal(context, iv, plaintext.as_bytes())?;
    Ok(format!(
        "{PREFIX}.{}.{}.{}",
        key.version,
        encoding::encode_url(iv),
        encoding::encode_url(&data)
    ))
}

pub(crate) fn open_text(
    key: &VersionKey,
    context: &Context,
    envelope: TextEnvelope<'_>,
) -> Result<String, Error> {
    let bytes = key.open(context, &envelope.iv, envelope.data)?;
    let mut text =
        String::from_utf8(bytes).map_err(|_| Error::Malformed("plaintext is not UTF-8"))?;
    // 1.x decoded with TextDecoder, which drops one leading byte order mark.
    if text.starts_with('\u{feff}') {
        text.drain(..'\u{feff}'.len_utf8());
    }
    Ok(text)
}

pub(crate) fn seal_blob(
    key: &VersionKey,
    context: &Context,
    iv: &[u8; IV_BYTES],
    plaintext: &[u8],
) -> Result<Vec<u8>, Error> {
    let header = format!(
        r#"{{"v":1,"kv":{},"a":"{ALGORITHM}","i":"{}"}}"#,
        encoding::json(&key.version),
        encoding::encode_url(iv)
    );
    let data = key.seal(context, iv, plaintext)?;
    let mut sealed = with_length(&header)?;
    sealed.extend_from_slice(&data);
    Ok(sealed)
}

pub(crate) fn with_length(header: &str) -> Result<Vec<u8>, Error> {
    let length = u32::try_from(header.len()).map_err(|_| Error::TooLarge)?;
    let mut bytes = length.to_be_bytes().to_vec();
    bytes.extend_from_slice(header.as_bytes());
    Ok(bytes)
}

impl Keyring {
    /// Seals text under the active version.
    pub fn seal_string(&self, context: &Context, plaintext: &str) -> Result<String, Error> {
        let key = self.active_key()?;
        seal_text(&key, context, &random()?, plaintext)
    }

    /// Opens text under the version its envelope names.
    pub fn open_string(&self, context: &Context, sealed: &str) -> Result<String, Error> {
        let envelope = parse_text(sealed)?;
        let key = self.key(envelope.version)?;
        open_text(&key, context, envelope)
    }

    /// Seals a small blob, such as a thumbnail, in the 1.x layout. It holds the
    /// whole value in memory. Use [`crate::ChunkSealer`] for attachments.
    pub fn seal_bytes(&self, context: &Context, plaintext: &[u8]) -> Result<Vec<u8>, Error> {
        let key = self.active_key()?;
        seal_blob(&key, context, &random()?, plaintext)
    }

    /// Opens a blob of either file format that is already in memory.
    pub fn open_bytes(&self, context: &Context, sealed: &[u8]) -> Result<Vec<u8>, Error> {
        let Some((head, start)) = FileHead::parse(sealed)? else {
            return Err(Error::Malformed("the header is incomplete"));
        };
        let body = &sealed[start..];
        match head {
            FileHead::Whole(head) => {
                if body.is_empty() {
                    return Err(Error::Malformed("no ciphertext"));
                }
                self.key(&head.version)?
                    .open(context, &head.iv, body.to_vec())
            }
            FileHead::Chunked(head) => {
                let mut plaintext = Vec::with_capacity(body.len());
                let mut opener = ChunkOpener::new(self, context, head)?;
                opener.update(body, &mut plaintext)?;
                opener.finish(&mut plaintext)?;
                Ok(plaintext)
            }
        }
    }

    /// Explains why `sealed` does not open under `expected`, or returns `None`
    /// if it does. AES-GCM alone cannot separate a wrong record from altered
    /// bytes, so the caller names the contexts it might belong to instead.
    /// [`Error::Tampered`] therefore means that none of those opens it either.
    pub fn diagnose(&self, expected: &Context, sealed: &str, others: &[Context]) -> Option<Error> {
        diagnose(expected, others, |context| {
            self.open_string(context, sealed).map(drop)
        })
    }

    /// [`Self::diagnose`] for file bytes.
    pub fn diagnose_bytes(
        &self,
        expected: &Context,
        sealed: &[u8],
        others: &[Context],
    ) -> Option<Error> {
        diagnose(expected, others, |context| {
            self.open_bytes(context, sealed).map(drop)
        })
    }
}

fn diagnose(
    expected: &Context,
    others: &[Context],
    open: impl Fn(&Context) -> Result<(), Error>,
) -> Option<Error> {
    match open(expected) {
        Ok(()) => None,
        Err(Error::Unauthentic {
            version,
            key_proven,
        }) => Some(if others.iter().any(|other| open(other).is_ok()) {
            Error::WrongContext(version)
        } else if key_proven {
            Error::Tampered(version)
        } else {
            Error::Unauthentic {
                version,
                key_proven,
            }
        }),
        Err(error) => Some(error),
    }
}
