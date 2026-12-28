//! A visit to a provider in the system browser. The verifier never leaves this device
//! before the exchange, so whoever catches the way back can't use it.

use aulora_api::{
    connections::{self, Access, Collect, Service, Start, StartApp},
    identity::{Connect, Return, VISIT_MS, path},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::{Url, form_urlencoded};

use crate::{Origin, Secret, request::Request};

/// The way back into a native app. See [`Return::App`].
const CALLBACK: &str = "aulora://auth/callback";

/// Android can end the app while the browser is in front, and a page is always gone by
/// then. Keep this until the browser returns, and give it to
/// [`SignIn::resume`](crate::sign_in::SignIn::resume). It is plain text with `serde`, for
/// secure storage in an app and for `sessionStorage` in a page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PendingVisit {
    pub origin: Origin,
    pub(crate) back: Return,
    pub(crate) tx: String,
    pub(crate) verifier: Secret,
    pub(crate) started_at: i64,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl PendingVisit {
    pub(crate) fn start(origin: &Origin, back: Return, now: i64, random: [u8; 64]) -> Self {
        let (tx, verifier) = random.split_at(32);
        Self {
            origin: origin.clone(),
            back,
            tx: hex(tx),
            verifier: Secret::new(hex(verifier)),
            started_at: now,
        }
    }

    /// Connects a provider to the account that is signed in. Save the visit, then
    /// open the page as for a sign-in, and give the way back to
    /// [`PendingVisit::connect`]. Keep it apart from the visit of a sign-in, because
    /// the way back looks the same. The server wants a recent confirmation for this.
    pub fn to_connect(
        origin: &Origin,
        back: Return,
        provider: &str,
        now: i64,
        random: [u8; 64],
    ) -> Option<(String, Self)> {
        let visit = Self::start(origin, back, now, random);
        Some((visit.page(provider)?, visit))
    }

    /// The request that finishes [`PendingVisit::to_connect`], or why there is none, in
    /// words for the person. `None` if the address isn't the way back from this visit.
    /// The answer to the request is `null`, and the visit works once.
    pub fn connect(self, address: &str, now: i64) -> Option<Result<Request, &'static str>> {
        let result = self.returned(address)?;
        Some(match result {
            Err(error) => Err(explain(&error)),
            Ok(_) if self.is_over(now) => Err(explain("auth_expired")),
            Ok(code) => {
                let body = Connect {
                    code: code.expose().to_owned(),
                    verifier: self.verifier.expose().to_owned(),
                };
                Ok(Request::post(path::CONNECT, &body))
            }
        })
    }

    /// Connects an account at another service, such as GitHub, to the one that is signed
    /// in. Send the request, which answers with a
    /// [`Started`](aulora_api::connections::Started). Save the visit, open that page in
    /// the system browser, and give the way back to [`PendingVisit::collect`].
    pub fn to_service(
        origin: &Origin,
        back: Return,
        (service, access): (Service, Access),
        now: i64,
        random: [u8; 64],
    ) -> (Request, Self) {
        let visit = Self::start(origin, back, now, random);
        let body = Start {
            service,
            access,
            return_to: back,
            challenge: visit.challenge(),
            tx: visit.tx.clone(),
        };
        (Request::post(connections::path::START, &body), visit)
    }

    /// The request that fetches what [`PendingVisit::to_service`] brought, or why there is
    /// none, in words for the person. `None` if the address isn't the way back from this
    /// visit. It answers with a [`Pending`](aulora_api::connections::Pending), and the
    /// visit works once.
    pub fn collect(&self, address: &str, now: i64) -> Option<Result<Request, &'static str>> {
        let result = self.result(address, "code")?;
        Some(match result {
            Err(error) => Err(explain_service(&error)),
            Ok(_) if self.is_over(now) => Err(explain_service("auth_expired")),
            Ok(code) => {
                let body = Collect {
                    code: code.expose().to_owned(),
                    verifier: self.verifier.expose().to_owned(),
                };
                Ok(Request::post(connections::path::COLLECT, &body))
            }
        })
    }

    /// Registers a GitHub App for the server, for an owner. It goes on like
    /// [`PendingVisit::to_service`], and [`PendingVisit::registered`] reads the way back.
    pub fn to_github_app(
        origin: &Origin,
        back: Return,
        organization: Option<String>,
        now: i64,
        random: [u8; 64],
    ) -> (Request, Self) {
        let visit = Self::start(origin, back, now, random);
        let body = StartApp {
            organization,
            return_to: back,
            tx: visit.tx.clone(),
        };
        let request = Request::post(connections::path::GITHUB_APP_START, &body);
        (request, visit)
    }

    /// Whether the app is there now, or why not, in words for the person. `None` if the
    /// address isn't the way back from this visit.
    pub fn registered(&self, address: &str) -> Option<Result<(), &'static str>> {
        let result = self.result(address, "done")?;
        Some(result.map(drop).map_err(|error| explain_service(&error)))
    }

    /// SHA-256 of the verifier, which is all that leaves this device at first.
    fn challenge(&self) -> String {
        hex(&Sha256::digest(self.verifier.expose().as_bytes()))
    }

    /// The page to open in the system browser, never in a view of the app.
    pub(crate) fn page(&self, provider: &str) -> Option<String> {
        let mut page = Url::parse(self.origin.as_str()).ok()?;
        page.set_path(path::START);
        let back = serde_json::to_value(self.back).ok()?;
        page.query_pairs_mut()
            .append_pair("provider", provider)
            .append_pair("return", back.as_str()?)
            .append_pair("challenge", &self.challenge())
            .append_pair("tx", &self.tx);
        Some(page.into())
    }

    /// Whether it is too late for the browser to come back. Forget the visit then.
    pub fn is_over(&self, now: i64) -> bool {
        !(self.started_at..self.started_at + VISIT_MS).contains(&now)
    }

    /// The code, or the name of what went wrong. `None` if the address isn't the way
    /// back from this visit. Any app or page can open such an address.
    pub(crate) fn returned(&self, address: &str) -> Option<Result<Secret, String>> {
        self.result(address, "code")
    }

    /// The same, with the name of what a good end brings.
    fn result(&self, address: &str, good: &str) -> Option<Result<Secret, String>> {
        let address = Url::parse(address).ok()?;
        let place = &address[..url::Position::AfterPath];
        // A fragment stays in the browser, so no server on the way can log it.
        let (expected, result) = match self.back {
            Return::App => (CALLBACK.to_owned(), address.query()?),
            Return::Link => (format!("{}/auth/return", self.origin), address.fragment()?),
            Return::Web => (format!("{}/", self.origin), address.fragment()?),
        };
        if place != expected {
            return None;
        }
        let only = |name: &str| {
            let mut values =
                form_urlencoded::parse(result.as_bytes()).filter(|(key, _)| key == name);
            let value = values.next()?.1.into_owned();
            values.next().is_none().then_some(value)
        };
        if only("tx")? != self.tx || only("server")? != self.origin.as_str() {
            return None;
        }
        match (only(good), only("error")) {
            (Some(good), None) => Some(Ok(Secret::new(good))),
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

/// The same for connecting an account at another service.
fn explain_service(error: &str) -> &'static str {
    match error {
        "auth_cancelled" => "You cancelled it, so nothing has changed.",
        "wrong_account" => {
            "That’s another account than the one you had connected. Use the same one, or \
             disconnect it first."
        }
        "scope_missing" => {
            "A permission was left out, so this wouldn’t work. Try again and allow \
             everything it asks for."
        }
        "already_registered" => "This server already has a GitHub App.",
        "auth_expired" => "That took too long. Try again.",
        "provider_unavailable" => "The service didn’t answer. Try again later.",
        "rate_limited" => "You’re doing that too often. Wait a moment and try again.",
        "invalid_provider" => "This server doesn’t offer that service any more.",
        _ => "That didn’t work. Try again.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    fn visit_by(back: Return, seed: u8) -> PendingVisit {
        let origin = Origin::parse("chat.example.org").unwrap();
        let random = std::array::from_fn(|i| seed.wrapping_add(i as u8));
        PendingVisit::start(&origin, back, NOW, random)
    }

    fn visit() -> PendingVisit {
        visit_by(Return::App, 1)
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
        assert_ne!(visit.tx, visit_by(Return::App, 2).tx);
        assert_ne!(visit.tx, visit.verifier.expose());
    }

    #[test]
    fn a_provider_is_connected_with_the_code_and_the_verifier() {
        let origin = Origin::parse("chat.example.org").unwrap();
        let random = std::array::from_fn(|i| i as u8);
        let (page, visit) =
            PendingVisit::to_connect(&origin, Return::App, "google", NOW, random).unwrap();
        assert!(page.contains(&visit.tx) && !page.contains(visit.verifier.expose()));
        let request = visit.clone().connect(&back(&visit, "code=abc"), NOW + 1);
        let request = request.unwrap().unwrap();
        assert_eq!(request.path, path::CONNECT);
        let body: serde_json::Value =
            serde_json::from_str(request.body.as_ref().unwrap().expose()).unwrap();
        assert_eq!(body["code"], "abc");
        assert_eq!(body["verifier"], visit.verifier.expose());

        let late = NOW + VISIT_MS;
        for (more, now) in [("code=abc", late), ("error=auth_cancelled", NOW)] {
            let refused = visit.clone().connect(&back(&visit, more), now);
            assert!(refused.unwrap().is_err(), "{more}");
        }
        assert!(
            visit
                .connect("aulora://auth/callback?code=abc", NOW)
                .is_none()
        );
    }

    #[test]
    fn an_account_at_a_service_is_collected_with_the_verifier() {
        let origin = Origin::parse("chat.example.org").unwrap();
        let random = std::array::from_fn(|i| i as u8);
        let wanted = (Service::GoogleCalendar, Access::Read);
        let (start, visit) = PendingVisit::to_service(&origin, Return::App, wanted, NOW, random);
        let body = start.body.as_ref().unwrap().expose();
        assert!(!body.contains(visit.verifier.expose()));
        let body: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(body["service"], "googleCalendar");
        assert_eq!(body["returnTo"], "app");
        assert_eq!(body["challenge"], visit.challenge());

        let request = visit.collect(&back(&visit, "code=abc"), NOW + 1);
        let request = request.unwrap().unwrap();
        assert_eq!(request.path, "/v2/connections/collect");
        let body: serde_json::Value =
            serde_json::from_str(request.body.as_ref().unwrap().expose()).unwrap();
        assert_eq!(body["verifier"], visit.verifier.expose());

        let other = back(&visit_by(Return::App, 9), "code=abc");
        assert!(visit.collect(&other, NOW).is_none());
        let refused = |more: &str, now| {
            let result = visit.collect(&back(&visit, more), now);
            result.unwrap().unwrap_err()
        };
        assert!(refused("code=abc", NOW + VISIT_MS).contains("too long"));
        assert!(refused("error=wrong_account", NOW).contains("another account"));
    }

    #[test]
    fn a_github_app_is_there_once_the_browser_says_so() {
        let origin = Origin::parse("chat.example.org").unwrap();
        let random = std::array::from_fn(|i| i as u8);
        let owner = Some("ridgeline".to_owned());
        let (start, visit) = PendingVisit::to_github_app(&origin, Return::App, owner, NOW, random);
        assert_eq!(start.path, "/v2/connections/github-app/start");
        let end = |more: &str| visit.registered(&back(&visit, more));
        assert_eq!(end("done=github-app"), Some(Ok(())));
        assert!(end("error=already_registered").unwrap().is_err());
        assert_eq!(end("code=abc"), None);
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
            good.replace(&visit.tx, &visit_by(Return::App, 2).tx),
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
    fn a_page_and_a_verified_link_find_the_result_in_the_fragment() {
        for (back, name, place) in [
            (Return::Web, "web", "https://chat.example.org/"),
            (Return::Link, "link", "https://chat.example.org/auth/return"),
        ] {
            let visit = visit_by(back, 1);
            assert!(
                visit
                    .page("google")
                    .unwrap()
                    .contains(&format!("return={name}&"))
            );
            let result = format!(
                "code=abc&server=https%3A%2F%2Fchat.example.org&tx={}",
                visit.tx
            );
            let address = format!("{place}#{result}");
            let code = Secret::new("abc");
            assert_eq!(visit.returned(&address), Some(Ok(code)), "{name}");
            for bad in [
                format!("{place}?{result}"),
                format!("{place}more#{result}"),
                format!("https://evil.example/#{result}"),
                format!("aulora://auth/callback?{result}"),
            ] {
                assert_eq!(visit.returned(&bad), None, "{bad}");
            }
        }
    }

    #[test]
    fn a_visit_ends_after_ten_minutes_or_when_the_clock_goes_back() {
        let visit = visit();
        assert!(!visit.is_over(NOW) && !visit.is_over(NOW + VISIT_MS - 1));
        assert!(visit.is_over(NOW + VISIT_MS) && visit.is_over(NOW - 1));
    }
}
