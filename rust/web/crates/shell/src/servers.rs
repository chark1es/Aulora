//! Other servers that someone uses, as links. They are only names and addresses in
//! this browser: this page never asks another server for anything, and its policy
//! wouldn't let it.
use serde_json::{Value, json};

/// Enough for a tip and a list.
const LONGEST: usize = 60;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    pub name: String,
    /// `https://chat.example.org`, without a path.
    pub address: String,
}

/// One line without anything that changes how it is read.
pub fn tidy_name(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|letter: char| letter.is_whitespace() || letter.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    let name: String = words.join(" ").chars().take(LONGEST).collect();
    name.trim_end().to_owned()
}

/// Two letters that stand for a server, such as `RS` for Ridgeline Studio.
pub fn initials(name: &str) -> String {
    let words = name.split(|letter: char| !letter.is_alphanumeric());
    let mut words = words.filter(|word| !word.is_empty());
    let letters: String = match (words.next(), words.next()) {
        (Some(first), Some(second)) => {
            let both = first.chars().take(1).chain(second.chars().take(1));
            both.collect()
        }
        (Some(only), None) => only.chars().take(2).collect(),
        _ => "?".into(),
    };
    letters.to_uppercase()
}

/// Reads a stored list, this client's or the one of 1.x, whose entries have
/// `baseUrl` and much that isn't needed. `tidy` gives an address its one spelling, or
/// nothing for what is no address of a server. `own` stays out.
pub fn read(stored: &str, own: &str, tidy: impl Fn(&str) -> Option<String>) -> Vec<Server> {
    let mut servers: Vec<Server> = vec![];
    let stored: Value = serde_json::from_str(stored).unwrap_or_default();
    for one in stored.as_array().into_iter().flatten() {
        let text = |key: &str| one.get(key).and_then(Value::as_str);
        let address = text("address").or_else(|| text("baseUrl")).and_then(&tidy);
        let Some(address) = address else { continue };
        if address == own || servers.iter().any(|known| known.address == address) {
            continue;
        }
        let name = tidy_name(text("name").unwrap_or_default());
        servers.push(Server {
            name: if name.is_empty() {
                host(&address).to_owned()
            } else {
                name
            },
            address,
        });
    }
    servers
}

pub fn written(servers: &[Server]) -> String {
    let servers = servers.iter();
    let all: Vec<Value> = servers
        .map(|server| json!({"name": server.name, "address": server.address}))
        .collect();
    Value::Array(all).to_string()
}

/// Whether somebody can have meant this as an address. Chromium takes white space in
/// a host and writes it as `%20`, where others refuse it.
#[cfg(any(target_family = "wasm", test))]
fn can_be_address(typed: &str) -> bool {
    !typed.is_empty()
        && !typed.contains(|letter: char| letter.is_whitespace() || letter.is_control())
}

/// Whether what a browser made of an address names a server. No host has a `%`: that
/// stands for a letter that can't be in one.
#[cfg(any(target_family = "wasm", test))]
fn is_host(name: &str) -> bool {
    !name.is_empty() && !name.contains('%')
}

/// What people call an address.
pub fn host(address: &str) -> &str {
    address.split_once("://").map_or(address, |(_, host)| host)
}

#[cfg(target_family = "wasm")]
pub use page::Servers;

#[cfg(target_family = "wasm")]
mod page {
    use super::{Server, can_be_address, host, is_host, read, tidy_name, written};
    use crate::Shared;
    use leptos::prelude::*;
    use web_sys::Url;

    const KEY: &str = "aulora.servers";
    /// Where 1.x keeps its servers. It stays there: people can go back to 1.x.
    const OF_1X: &str = "aulora.profiles.v1";

    /// The page has one.
    #[derive(Clone, Copy)]
    pub struct Servers {
        others: Shared<Vec<Server>>,
        own: Shared<String>,
    }

    fn stored(key: &str) -> Option<String> {
        window().local_storage().ok()??.get_item(key).ok()?
    }

    fn here() -> String {
        window().location().origin().unwrap_or_default()
    }

    /// The browser reads the address, so a name in foreign letters works too.
    fn tidy(typed: &str) -> Option<String> {
        let typed = typed.trim();
        if !can_be_address(typed) {
            return None;
        }
        let whole = if typed.contains("://") {
            typed.to_owned()
        } else {
            format!("https://{typed}")
        };
        let url = Url::new(&whole).ok()?;
        let plain = url.username().is_empty() && url.password().is_empty();
        let web = matches!(url.protocol().as_str(), "https:" | "http:");
        (plain && web && is_host(&url.hostname())).then(|| url.origin())
    }

    fn load() -> Vec<Server> {
        let text = stored(KEY).or_else(|| stored(OF_1X)).unwrap_or_default();
        read(&text, &here(), tidy)
    }

    impl Servers {
        pub(crate) fn new() -> Self {
            Self {
                others: Shared::new(load()),
                own: Shared::new(host(&here()).to_owned()),
            }
        }

        pub fn others(&self) -> Signal<Vec<Server>> {
            self.others.signal()
        }

        /// What this server is called, for the rail. Its host until that is known.
        pub fn own(&self) -> Signal<String> {
            self.own.signal()
        }

        pub fn call_own(&self, name: &str) {
            let name = tidy_name(name);
            if !name.is_empty() {
                self.own.set(name);
            }
        }

        /// Another tab can have changed the list, so this begins with what is stored.
        fn change(&self, change: impl FnOnce(&mut Vec<Server>)) -> Result<(), String> {
            let mut servers = load();
            change(&mut servers);
            let kept = window().local_storage().ok().flatten();
            let kept = kept.map(|storage| storage.set_item(KEY, &written(&servers)));
            self.others.set(servers);
            match kept {
                Some(Ok(())) => Ok(()),
                _ => Err(
                    "This browser can't store the list. It lasts until you close the page.".into(),
                ),
            }
        }

        /// The message says what is wrong with the address.
        pub fn add(&self, name: &str, typed: &str) -> Result<(), String> {
            let Some(address) = tidy(typed) else {
                return Err(
                    "That isn't a server address. Try something like chat.example.org.".into(),
                );
            };
            if address == here() {
                return Err("That is the server you are on.".into());
            }
            if self
                .others
                .with_untracked(|all| all.iter().any(|one| one.address == address))
            {
                return Err("This server is in the list already.".into());
            }
            let name = tidy_name(name);
            let name = if name.is_empty() {
                host(&address).to_owned()
            } else {
                name
            };
            self.change(|servers| servers.push(Server { name, address }))
        }

        pub fn rename(&self, address: &str, name: &str) -> Result<(), String> {
            let name = tidy_name(name);
            if name.is_empty() {
                return Err("Enter a name.".into());
            }
            self.change(|servers| {
                for server in servers.iter_mut().filter(|one| one.address == address) {
                    server.name.clone_from(&name);
                }
            })
        }

        pub fn remove(&self, address: &str) -> Result<(), String> {
            self.change(|servers| servers.retain(|one| one.address != address))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: &str = "https://ridgeline.example.org";

    /// Near enough to what a browser does.
    fn tidy(typed: &str) -> Option<String> {
        let (scheme, rest) = typed.split_once("://")?;
        let host = rest.split('/').next()?;
        let good = matches!(scheme, "https" | "http") && !host.is_empty() && !host.contains('@');
        good.then(|| format!("{scheme}://{}", host.to_lowercase()))
    }

    #[test]
    fn the_list_of_1x_is_taken_over() {
        // As `webLocalStorageStore` in packages/core/src/profiles.ts writes it.
        let stored = json!([
            {"id": OWN, "baseUrl": OWN, "name": "Ridgeline", "iconSeed": "r", "version": "1.9.1",
             "apiVersion": 1, "convexUrl": OWN, "siteUrl": OWN, "addedAt": 1,
             "auth": {"local": {"enabled": true, "signup": false}, "providers": []}},
            {"id": "x", "baseUrl": "https://north.example.org", "name": "North  Bay\n", "iconSeed": "n"},
            {"baseUrl": "https://north.example.org/", "name": "The same again"},
            {"baseUrl": "http://192.168.1.4:8080", "name": ""},
        ]);
        let servers = read(&stored.to_string(), OWN, tidy);
        let found: Vec<(&str, &str)> = servers
            .iter()
            .map(|server| (server.name.as_str(), server.address.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                ("North Bay", "https://north.example.org"),
                ("192.168.1.4:8080", "http://192.168.1.4:8080"),
            ]
        );
        assert_eq!(read(&written(&servers), OWN, tidy), servers);
    }

    #[test]
    fn what_is_no_server_becomes_no_link() {
        for bad in [
            "javascript:alert(1)",
            "data:text/html,x",
            "file:///etc/passwd",
            "https://team@evil.example.org",
            "",
        ] {
            let stored = json!([{"baseUrl": bad, "name": "x"}, {"name": "y"}, 5, null]);
            assert!(read(&stored.to_string(), OWN, tidy).is_empty(), "{bad}");
        }
        for text in ["", "null", "{}", "[", "\"https://a.example.org\""] {
            assert!(read(text, OWN, tidy).is_empty(), "{text}");
        }
    }

    #[test]
    fn an_address_has_no_white_space_and_no_host_a_percent_sign() {
        for bad in [
            "",
            "not an address",
            "a b.example.org",
            "https://a\tb",
            "a\u{a0}b",
            "a\u{0}b",
        ] {
            assert!(!can_be_address(bad), "{bad:?}");
        }
        assert!(can_be_address("trail.example.org:8443/chat"));
        for bad in ["", "not%20an%20address", "a%00b"] {
            assert!(!is_host(bad), "{bad}");
        }
        for good in [
            "trail.example.org",
            "xn--mnchen-3ya.example",
            "[::1]",
            "192.168.1.4",
        ] {
            assert!(is_host(good), "{good}");
        }
    }

    #[test]
    fn a_name_is_one_short_line_and_has_initials() {
        assert_eq!(tidy_name(" Open\u{7}\n Trail "), "Open Trail");
        assert_eq!(tidy_name(&"x".repeat(200)).chars().count(), LONGEST);
        for (name, letters) in [
            ("Ridgeline Studio", "RS"),
            ("north bay hikers", "NB"),
            ("trail", "TR"),
            ("chat.example.org", "CE"),
            ("Ü", "Ü"),
            ("—", "?"),
        ] {
            assert_eq!(initials(name), letters);
        }
    }
}
