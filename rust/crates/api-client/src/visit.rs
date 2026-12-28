//! A visit to a provider in the system browser. The verifier never leaves this device
//! before the exchange, so whoever catches the way back can't use it.

use aulora_api::identity::{Return, VISIT_MS, path};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

use crate::{Origin, Secret};

/// The way back into a native app. See [`Return::App`].
const CALLBACK: (&str, &str, &str) = ("aulora", "auth", "/callback");

/// Android can end the app while the browser is in front. Keep this in secure storage
/// until the browser returns, and give it to [`SignIn::resume`](crate::SignIn::resume).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PendingVisit {
    pub origin: Origin,
    pub(crate) tx: String,
    pub(crate) verifier: Secret,
    pub(crate) started_at: i64,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn random() -> Option<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).ok()?;
    Some(hex(&bytes))
}

impl PendingVisit {
    /// `None` if the system has no randomness to give.
    pub(crate) fn start(origin: &Origin, now: i64) -> Option<Self> {
        Some(Self {
            origin: origin.clone(),
            tx: random()?,
            verifier: Secret::new(random()?),
            started_at: now,
        })
    }

    /// The page to open in the system browser, never in a view of the app.
    pub(crate) fn page(&self, provider: &str) -> Option<String> {
        let mut page = Url::parse(self.origin.as_str()).ok()?;
        page.set_path(path::START);
        let back = serde_json::to_value(Return::App).ok()?;
        page.query_pairs_mut()
            .append_pair("provider", provider)
            .append_pair("return", back.as_str()?)
            .append_pair(
                "challenge",
                &hex(&Sha256::digest(self.verifier.expose().as_bytes())),
            )
            .append_pair("tx", &self.tx);
        Some(page.into())
    }

    pub(crate) fn is_over(&self, now: i64) -> bool {
        !(self.started_at..self.started_at + VISIT_MS).contains(&now)
    }

    /// The code, or the name of what went wrong. `None` if the address isn't the way
    /// back from this visit. Any app or page can open such an address.
    pub(crate) fn returned(&self, address: &str) -> Option<Result<Secret, String>> {
        let address = Url::parse(address).ok()?;
        let (scheme, host, path) = CALLBACK;
        if address.scheme() != scheme || address.host_str() != Some(host) || address.path() != path
        {
            return None;
        }
        let only = |name: &str| {
            let mut values = address.query_pairs().filter(|(key, _)| key == name);
            let value = values.next()?.1.into_owned();
            values.next().is_none().then_some(value)
        };
        if only("tx")? != self.tx || only("server")? != self.origin.as_str() {
            return None;
        }
        match (only("code"), only("error")) {
            (Some(code), None) => Some(Ok(Secret::new(code))),
            (None, Some(error)) => Some(Err(error)),
            _ => None,
        }
    }
}

/// The server's fixed list of what can go wrong on a visit.
pub(crate) fn explain(error: &str) -> &'static str {
    match error {
        "auth_cancelled" => "You cancelled the sign-in.",
        "auth_expired" => "That took too long. Try again.",
        "provider_unavailable" => "The provider didn’t answer. Try again later.",
        "rate_limited" => "You’re doing that too often. Wait a moment and try again.",
        "invalid_provider" => "This server no longer offers that way to sign in.",
        _ => "The sign-in didn’t work. Try again.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    fn visit() -> PendingVisit {
        let origin = Origin::parse("chat.example.org").unwrap();
        PendingVisit::start(&origin, NOW).unwrap()
    }

    fn back(visit: &PendingVisit, more: &str) -> String {
        format!(
            "aulora://auth/callback?{more}&server=https%3A%2F%2Fchat.example.org&tx={}",
            visit.tx
        )
    }

    #[test]
    fn the_page_carries_the_digest_and_never_the_verifier() {
        let visit = visit();
        let page = Url::parse(&visit.page("google").unwrap()).unwrap();
        assert_eq!(page.origin().ascii_serialization(), visit.origin.as_str());
        assert_eq!(page.path(), "/v2/auth/start");
        let query: Vec<_> = page.query_pairs().into_owned().collect();
        let digest = hex(&Sha256::digest(visit.verifier.expose()));
        let expected = [
            ("provider", "google"),
            ("return", "app"),
            ("challenge", digest.as_str()),
            ("tx", visit.tx.as_str()),
        ];
        let expected = expected.map(|(name, value)| (name.to_owned(), value.to_owned()));
        assert_eq!(query, expected);
        assert!(!page.as_str().contains(visit.verifier.expose()));
        assert!((22..=64).contains(&visit.tx.len()));
        assert_ne!(visit.tx, self::visit().tx);
    }

    #[test]
    fn only_the_way_back_from_this_visit_counts() {
        let visit = visit();
        let code = Secret::new("abc");
        assert_eq!(visit.returned(&back(&visit, "code=abc")), Some(Ok(code)));
        assert_eq!(
            visit.returned(&back(&visit, "error=auth_cancelled")),
            Some(Err("auth_cancelled".into()))
        );
        let good = back(&visit, "code=abc");
        for bad in [
            good.replace("aulora://", "https://"),
            good.replace("auth/callback", "auth/other"),
            good.replace("chat.example.org", "evil.example"),
            good.replace(&visit.tx, &self::visit().tx),
            // A second value could win in another reader.
            format!("{good}&tx=other"),
            format!("{good}&code=other"),
            format!("{good}&error=auth_failed"),
            back(&visit, "nothing=here"),
            "not an address".into(),
        ] {
            assert_eq!(visit.returned(&bad), None, "{bad}");
        }
    }

    #[test]
    fn a_visit_ends_after_ten_minutes_or_when_the_clock_goes_back() {
        let visit = visit();
        assert!(!visit.is_over(NOW) && !visit.is_over(NOW + VISIT_MS - 1));
        assert!(visit.is_over(NOW + VISIT_MS) && visit.is_over(NOW - 1));
    }
}
