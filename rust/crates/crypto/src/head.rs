use crate::{
    Error, encoding,
    envelope::{ALGORITHM, decode_iv, with_length},
    key::IV_BYTES,
};
use serde_json::Value;

/// Far above any header either format writes. It bounds what a reader buffers.
const MAX_HEADER: usize = 4096;
pub(crate) const CHUNK_BYTES: usize = 64 * 1024;
const CHUNK_RANGE: std::ops::RangeInclusive<u64> = 1024..=1024 * 1024;

/// The clear header at the start of a sealed file. It names the format and key
/// version, and is authenticated only once the content opens.
#[derive(Clone, Debug)]
pub enum FileHead {
    /// 1.x: one tag over the whole file. Read it with [`crate::WholeVerifier`].
    Whole(WholeHead),
    /// 2.0: a tag per chunk. Read it with [`crate::ChunkOpener`].
    Chunked(ChunkedHead),
}

#[derive(Clone, Debug)]
pub struct WholeHead {
    pub(crate) version: String,
    pub(crate) iv: [u8; IV_BYTES],
}

#[derive(Clone, Debug)]
pub struct ChunkedHead {
    pub(crate) version: String,
    pub(crate) salt: [u8; 32],
    pub(crate) chunk: usize,
    /// The length prefix and header as stored, which every chunk authenticates.
    pub(crate) raw: Vec<u8>,
}

impl FileHead {
    /// Parses the header from the first bytes of a file and returns where the
    /// content starts. `None` asks for more bytes. At the end of the file it
    /// means that the file is damaged.
    pub fn parse(prefix: &[u8]) -> Result<Option<(Self, usize)>, Error> {
        let Some((length, rest)) = prefix.split_first_chunk::<4>() else {
            return Ok(None);
        };
        let length = u32::from_be_bytes(*length) as usize;
        if length == 0 || length > MAX_HEADER {
            return Err(Error::Malformed("invalid header length"));
        }
        let Some(header) = rest.get(..length) else {
            return Ok(None);
        };
        let end = 4 + length;
        let fields: Value =
            serde_json::from_slice(header).map_err(|_| Error::Malformed("header is not JSON"))?;
        if !fields.is_object() {
            return Err(Error::Malformed("header is not an object"));
        }
        // JavaScript has one number type, so 1.x read `1.0` as version 1 too.
        let format = fields["v"].as_f64();
        if format != Some(1.0) && format != Some(2.0) {
            return Err(Error::UnknownFormat);
        }
        if fields["a"] != ALGORITHM {
            return Err(Error::Malformed("unsupported algorithm"));
        }
        let version = text(&fields, "kv")?.to_owned();
        let head = if format == Some(1.0) {
            let iv = decode_iv(text(&fields, "i")?)?;
            Self::Whole(WholeHead { version, iv })
        } else {
            let chunk = fields["c"]
                .as_u64()
                .filter(|size| CHUNK_RANGE.contains(size))
                .ok_or(Error::Malformed("invalid chunk size"))?;
            Self::Chunked(ChunkedHead {
                version,
                salt: encoding::decode(text(&fields, "s")?)
                    .and_then(|salt| salt.try_into().ok())
                    .ok_or(Error::Malformed("invalid salt"))?,
                chunk: chunk as usize,
                raw: prefix[..end].to_vec(),
            })
        };
        Ok(Some((head, end)))
    }

    /// The key version that sealed the file.
    pub fn version(&self) -> &str {
        match self {
            Self::Whole(head) => &head.version,
            Self::Chunked(head) => &head.version,
        }
    }
}

impl ChunkedHead {
    pub(crate) fn new(version: &str, salt: [u8; 32]) -> Result<Self, Error> {
        let header = format!(
            r#"{{"v":2,"kv":{},"a":"{ALGORITHM}","c":{CHUNK_BYTES},"s":"{}"}}"#,
            encoding::json(version),
            encoding::encode_url(&salt)
        );
        Ok(Self {
            version: version.to_owned(),
            salt,
            chunk: CHUNK_BYTES,
            raw: with_length(&header)?,
        })
    }
}

fn text<'a>(fields: &'a Value, name: &str) -> Result<&'a str, Error> {
    fields[name]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or(Error::Malformed("header field is missing"))
}
