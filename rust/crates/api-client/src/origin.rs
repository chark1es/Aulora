//! The address of a server, as one canonical origin.

use aulora_api::SYNC;
use std::fmt;

use serde::{Deserialize, Serialize};
use url::{Host, Url};

/// For example `https://chat.example.org`, without a path or a slash at the end.
/// Accounts and their local data are named by it, so two ways to write one server must
/// give the same text.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Origin(String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadAddress {
    Empty,
    /// Nothing that can name a server.
    Unreadable,
    /// `http` would send the password in the clear.
    NotEncrypted,
}

impl BadAddress {
    /// Safe to show.
    pub fn message(self) -> &'static str {
        match self {
            Self::Empty => "Enter your server’s address.",
            Self::Unreadable => "That isn’t a server address. Try something like chat.example.org.",
            Self::NotEncrypted => "The address has to start with https://.",
        }
    }
}

impl Origin {
    /// Reads what someone typed or pasted. Without a scheme it means `https`. A path
    /// is dropped, because people copy addresses from their browser.
    pub fn parse(typed: &str) -> Result<Self, BadAddress> {
        let typed = typed.trim();
        if typed.is_empty() {
            return Err(BadAddress::Empty);
        }
        let text = if typed.contains("://") {
            typed.to_owned()
        } else {
            format!("https://{typed}")
        };
        let url = Url::parse(&text).map_err(|_| BadAddress::Unreadable)?;
        let host = url.host().ok_or(BadAddress::Unreadable)?;
        // Someone could hide the real host behind a familiar name before an `@`.
        if !url.username().is_empty() || url.password().is_some() {
            return Err(BadAddress::Unreadable);
        }
        match url.scheme() {
            "https" => {}
            "http" if is_this_device(&host) => {}
            "http" => return Err(BadAddress::NotEncrypted),
            _ => return Err(BadAddress::Unreadable),
        }
        Ok(Self(url.origin().ascii_serialization()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Where the socket of the live connection opens.
    pub fn socket(&self) -> String {
        // `http` becomes `ws`, and `https` becomes `wss`.
        self.0.replacen("http", "ws", 1) + SYNC
    }
}

/// Nothing leaves the device then, so it needs no encryption.
fn is_this_device(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(name) => *name == "localhost",
        Host::Ipv4(address) => address.is_loopback(),
        Host::Ipv6(address) => address.is_loopback(),
    }
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for Origin {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let origin = Self::parse(&text).map_err(BadAddress::message)?;
        if origin.0 == text {
            Ok(origin)
        } else {
            Err("not a canonical origin")
        }
    }
}

impl From<Origin> for String {
    fn from(origin: Origin) -> Self {
        origin.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_way_to_write_a_server_gives_one_origin() {
        for typed in [
            "chat.example.org",
            "  https://chat.example.org  ",
            "HTTPS://Chat.Example.ORG/",
            "https://chat.example.org:443/c/general?x=1#y",
        ] {
            let origin = Origin::parse(typed).unwrap();
            assert_eq!(origin.as_str(), "https://chat.example.org", "{typed}");
        }
        let other = Origin::parse("chat.example.org:8443").unwrap();
        assert_eq!(other.as_str(), "https://chat.example.org:8443");
        assert_eq!(other.socket(), "wss://chat.example.org:8443/v2/sync");
        let local = Origin::parse("http://localhost:38200").unwrap();
        assert_eq!(local.socket(), "ws://localhost:38200/v2/sync");
        assert_eq!(
            Origin::parse("bücher.example").unwrap().as_str(),
            "https://xn--bcher-kva.example"
        );
    }

    #[test]
    fn only_this_device_may_go_without_encryption() {
        for typed in [
            "http://localhost:38200",
            "http://127.0.0.1:1",
            "http://[::1]:1",
        ] {
            assert_eq!(Origin::parse(typed).unwrap().as_str(), typed);
        }
        for typed in [
            "http://chat.example.org",
            "http://10.0.0.5",
            "http://localhost.example",
        ] {
            assert_eq!(
                Origin::parse(typed),
                Err(BadAddress::NotEncrypted),
                "{typed}"
            );
        }
    }

    #[test]
    fn what_is_not_a_server_is_refused() {
        assert_eq!(Origin::parse("  "), Err(BadAddress::Empty));
        for typed in [
            "two words",
            "ftp://chat.example.org",
            "javascript://chat.example.org",
            "https://chat.example.org@evil.example",
            "https://user:password@chat.example.org",
            "https://",
        ] {
            assert_eq!(Origin::parse(typed), Err(BadAddress::Unreadable), "{typed}");
        }
        // Stored text has to be canonical already.
        for text in ["\"chat.example.org\"", "\"https://chat.example.org/\""] {
            assert!(serde_json::from_str::<Origin>(text).is_err(), "{text}");
        }
    }
}
