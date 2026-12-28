use crate::{Error, Result, codec::Writer};
use ring::digest;
use std::fmt;

/// One signed-in account on one server. It never shares a store or a key.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Account {
    origin: String,
    id: String,
}

impl Account {
    /// `origin` is a scheme, host and optional port. Equivalent spellings of
    /// one origin name the same account.
    pub fn new(origin: &str, id: &str) -> Result<Self> {
        const ORIGIN: Error = Error::Invalid("server origin");
        let origin = origin.trim_end_matches('/').to_ascii_lowercase();
        let (scheme, host) = origin.split_once("://").ok_or(ORIGIN)?;
        let port = match scheme {
            "https" => ":443",
            "http" => ":80",
            _ => return Err(ORIGIN),
        };
        let host = host.strip_suffix(port).unwrap_or(host);
        let valid = |b: u8| b.is_ascii_alphanumeric() || b"-.:[]".contains(&b);
        if host.is_empty() || host.len() > 255 || !host.bytes().all(valid) {
            return Err(ORIGIN);
        }
        if id.is_empty() || id.len() > 256 || id.contains('\0') {
            return Err(Error::Invalid("account ID"));
        }
        Ok(Self {
            origin: format!("{scheme}://{host}"),
            id: id.to_owned(),
        })
    }

    pub fn origin(&self) -> &str {
        &self.origin
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// Bound into every key and record.
    pub(crate) fn context(&self) -> [u8; 32] {
        let mut out = Writer::default();
        out.str("aulora storage account v1");
        out.str(&self.origin);
        out.str(&self.id);
        let mut context = [0; 32];
        context.copy_from_slice(digest::digest(&digest::SHA256, &out.finish()).as_ref());
        context
    }

    /// A stable name for files and secure-storage entries. It doesn't contain
    /// the origin or ID, but someone who guesses both can confirm the guess.
    pub fn storage_name(&self) -> String {
        self.context()[..16]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

impl fmt::Debug for Account {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Account({})", self.storage_name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equivalent_origins_share_a_store_and_others_never_do() {
        let name = |origin, id| Account::new(origin, id).unwrap().storage_name();
        let base = name("https://chat.test", "mira");
        assert_eq!(base, name("HTTPS://Chat.test:443/", "mira"));
        for (origin, id) in [
            ("https://chat.test:8443", "mira"),
            ("http://chat.test", "mira"),
            ("https://chat.test", "theo"),
            ("https://chat.tes", "tmira"),
        ] {
            assert_ne!(base, name(origin, id));
        }
        for origin in [
            "chat.test",
            "ftp://chat.test",
            "https://",
            "https://a.test/path",
            "https://user@a.test",
        ] {
            assert!(Account::new(origin, "mira").is_err(), "{origin}");
        }
        assert!(!format!("{:?}", Account::new("https://chat.test", "mira")).contains("mira"));
    }
}
