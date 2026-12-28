//! Discovery and the version gate. Nothing else may run before it opens.
use aulora_api::{API_VERSION, CONFIG, Config, DISCOVERY, Discovery, SYNC};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

const LEGACY: &str = "/.well-known/aulora.json";
/// D13. The wording is the owner's.
pub const OLD_SERVER: &str = "This server runs Aulora 1.x. Ask its operator to upgrade to 2.0.";

#[derive(Clone, Debug, PartialEq)]
pub enum Gate {
    Open(Box<Config>),
    /// Show [`OLD_SERVER`]. Keep the profile and check again on reconnect.
    OldServer,
    /// The server refuses this client. A reload fetches the newer one.
    OldClient {
        minimum: String,
    },
    /// Nothing answered, or only a proxy whose server is away. Try again.
    Offline,
    /// Something answered, but no document says which version it runs.
    Unknown,
}

pub struct Reply {
    pub status: u16,
    pub body: String,
}

/// `GET` of a path on one server, which a page came from or someone typed as an
/// [`Origin`](crate::Origin). It must follow no redirect: that would lead a
/// password to a server that nobody named. `None` when nothing answered.
#[allow(async_fn_in_trait)]
pub trait Fetch {
    async fn get(&self, path: &str) -> Option<Reply>;
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Legacy {
    api_version: u32,
    version: String,
    name: String,
    convex_url: String,
}

/// Major, minor and patch of a [semantic version](https://semver.org). A
/// prerelease counts as its release, so that a release candidate can use a
/// server that asks for the release.
fn version(text: &str) -> Option<[u32; 3]> {
    let (text, build) = split(text, '+');
    let (core, before) = split(text, '-');
    let named = |part: &str| {
        !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    if ![before, build]
        .into_iter()
        .flatten()
        .all(|labels| labels.split('.').all(named))
    {
        return None;
    }
    let numbers: Option<Vec<u32>> = core.split('.').map(number).collect();
    numbers?.try_into().ok()
}

/// Whether a release comes after another one. False if either isn't a version.
pub fn is_newer(release: &str, than: &str) -> bool {
    version(release)
        .zip(version(than))
        .is_some_and(|(one, other)| one > other)
}

fn split(text: &str, mark: char) -> (&str, Option<&str>) {
    match text.split_once(mark) {
        Some((front, rest)) => (front, Some(rest)),
        None => (text, None),
    }
}

/// One spelling for each number, and no sign.
fn number(text: &str) -> Option<u32> {
    let number: u32 = text.parse().ok()?;
    (number.to_string() == text).then_some(number)
}

/// What the server says. A proxy in front of one that is starting again, such as during an
/// update, answers in its place with one of these, and that says nothing about the server.
async fn ask(fetch: &impl Fetch, path: &str) -> Option<Reply> {
    let reply = fetch.get(path).await?;
    (!matches!(reply.status, 502..=504)).then_some(reply)
}

/// Through [`Value`], as the web client reads everything else. The compiler writes a
/// reader again for each kind of input, and a page has to be downloaded.
fn read<T: DeserializeOwned>(body: &str) -> Option<T> {
    let value: Value = serde_json::from_slice(body.as_bytes()).ok()?;
    T::deserialize(&value).ok()
}

pub async fn check(fetch: &impl Fetch, client: &str) -> Gate {
    let Some(reply) = ask(fetch, DISCOVERY).await else {
        return Gate::Offline;
    };
    let discovery = (reply.status == 200)
        .then(|| read::<Discovery>(&reply.body))
        .flatten();
    // Fixed paths, so that a changed document can't send the client elsewhere.
    let supported = Discovery {
        api_version: API_VERSION,
        sync_path: SYNC.into(),
        config_path: CONFIG.into(),
    };
    if discovery.as_ref() != Some(&supported) {
        return legacy(fetch).await;
    }
    let Some(reply) = ask(fetch, CONFIG).await else {
        return Gate::Offline;
    };
    let config = (reply.status == 200)
        .then(|| read::<Config>(&reply.body))
        .flatten()
        .filter(|c| c.api_version == API_VERSION);
    let Some(config) = config else {
        return Gate::Unknown;
    };
    match (version(client), version(&config.min_client_version)) {
        (Some(client), Some(minimum)) if client >= minimum => Gate::Open(Box::new(config)),
        (Some(_), Some(_)) => Gate::OldClient {
            minimum: config.min_client_version,
        },
        _ => Gate::Unknown,
    }
}

/// A 2.x server keeps serving the old document with its own version, so only
/// a version that starts with 1 means an old server.
async fn legacy(fetch: &impl Fetch) -> Gate {
    let Some(reply) = ask(fetch, LEGACY).await else {
        return Gate::Offline;
    };
    let old = read::<Legacy>(&reply.body).is_some_and(|l| {
        l.api_version == 1
            && !l.name.trim().is_empty()
            && !l.convex_url.trim().is_empty()
            && version(&l.version).is_some_and(|v| v[0] == 1)
    });
    if reply.status == 200 && old {
        Gate::OldServer
    } else {
        Gate::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::RefCell,
        future::Future,
        pin::pin,
        task::{Context, Poll, Waker},
    };

    #[derive(Default)]
    struct Server {
        pages: Vec<(&'static str, u16, String)>,
        asked: RefCell<Vec<String>>,
        down: bool,
    }
    impl Fetch for Server {
        async fn get(&self, path: &str) -> Option<Reply> {
            self.asked.borrow_mut().push(path.into());
            if self.down {
                return None;
            }
            let page = self.pages.iter().find(|p| p.0 == path);
            Some(page.map_or(
                Reply {
                    status: 404,
                    body: String::new(),
                },
                |p| Reply {
                    status: p.1,
                    body: p.2.clone(),
                },
            ))
        }
    }
    fn run(server: &Server, client: &str) -> Gate {
        let mut future = pin!(check(server, client));
        match future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            Poll::Ready(gate) => gate,
            Poll::Pending => panic!("the fake never waits"),
        }
    }
    fn config(minimum: &str) -> String {
        serde_json::to_string(&Config {
            api_version: 2,
            version: "2.0.1".into(),
            min_client_version: minimum.into(),
            recommended_client_version: None,
            capabilities: vec!["chat".into()],
        })
        .unwrap()
    }
    fn modern(minimum: &str) -> Server {
        let discovery = serde_json::to_string(&Discovery::default()).unwrap();
        Server {
            pages: vec![(DISCOVERY, 200, discovery), (CONFIG, 200, config(minimum))],
            ..Server::default()
        }
    }
    fn old(version: &str, url: &str) -> Server {
        let body = serde_json::json!({
            "apiVersion": 1, "version": version, "name": "Ridgeline", "siteUrl": "https://a.test",
            "convexUrl": url, "auth": {"local": {"enabled": true, "signup": false}},
        });
        Server {
            pages: vec![(LEGACY, 200, body.to_string())],
            ..Server::default()
        }
    }

    #[test]
    fn opens_for_a_supported_client() {
        for client in [
            "2.0.0",
            "2.0.0-rc.1",
            "2.0.0-rc-1+build.7",
            "2.0.0+5-x",
            "2.10.0",
        ] {
            assert!(matches!(run(&modern("2.0.0"), client), Gate::Open(_)));
        }
    }

    #[test]
    fn an_old_server_is_named_and_never_asked_for_more() {
        let server = old("1.9.1", "https://convex.a.test");
        assert_eq!(run(&server, "2.0.0"), Gate::OldServer);
        assert_eq!(*server.asked.borrow(), [DISCOVERY, LEGACY]);
    }

    #[test]
    fn an_upgraded_server_with_broken_discovery_is_not_called_old() {
        for server in [
            old("2.0.0", "https://a.test"),
            old("1.9.1", " "),
            old("one", "https://a.test"),
            Server::default(),
        ] {
            assert_eq!(run(&server, "2.0.0"), Gate::Unknown);
        }
    }

    #[test]
    fn a_proxy_whose_server_is_away_says_nothing_about_it() {
        for status in [502, 503, 504] {
            for page in 0..2 {
                let mut server = modern("2.0.0");
                server.pages[page].1 = status;
                assert_eq!(run(&server, "2.0.0"), Gate::Offline);
            }
            let mut server = old("1.9.1", "https://convex.a.test");
            server.pages[0].1 = status;
            assert_eq!(run(&server, "2.0.0"), Gate::Offline);
        }
    }

    #[test]
    fn a_changed_discovery_document_leads_nowhere() {
        for body in [
            r#"{"apiVersion":3,"syncPath":"/v2/sync","configPath":"/v2/config"}"#,
            r#"{"apiVersion":2,"syncPath":"wss://evil.test/v2/sync","configPath":"/v2/config"}"#,
            "<!doctype html>",
        ] {
            let mut server = modern("2.0.0");
            server.pages[0].2 = body.into();
            assert_eq!(run(&server, "2.0.0"), Gate::Unknown);
            assert!(!server.asked.borrow().iter().any(|p| p == CONFIG));
        }
    }

    #[test]
    fn a_newer_release_is_told_from_an_older_one() {
        assert!(is_newer("2.10.0", "2.9.3") && is_newer("3.0.0", "2.9.3-rc.1"));
        for (release, than) in [("2.9.3", "2.9.3"), ("2.9.2", "2.9.3"), ("soon", "2.9.3")] {
            assert!(!is_newer(release, than), "{release}");
        }
        assert!(!is_newer("2.9.3", ""));
    }

    #[test]
    fn an_old_client_must_update_and_a_bad_minimum_opens_nothing() {
        let minimum = "2.1.0".to_owned();
        assert_eq!(run(&modern("2.1.0"), "2.0.9"), Gate::OldClient { minimum });
        for bad in [
            "",
            "2",
            "2.0",
            "2.x.0",
            "2.0.0.0",
            "2.0.0.",
            "2.0.0.invalid",
            ".2.0.0",
            "2..0",
            "2.0.+1",
            "02.0.0",
            "2.0.0-",
            "2.0.0-rc..1",
            "2.0.0-rc 1",
            "2.0.0+",
            " 2.0.0",
            "v2.0.0",
            "99999999999.0.0",
        ] {
            assert_eq!(run(&modern(bad), "2.0.0"), Gate::Unknown, "{bad:?}");
        }
    }

    #[test]
    fn a_redirect_is_not_a_server() {
        let mut server = modern("2.0.0");
        server.pages[0].1 = 301;
        assert_eq!(run(&server, "2.0.0"), Gate::Unknown);
    }

    #[test]
    fn silence_is_offline() {
        let server = Server {
            down: true,
            ..Server::default()
        };
        assert_eq!(run(&server, "2.0.0"), Gate::Offline);
    }
}
