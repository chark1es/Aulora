//! The service that writes summaries: any with the chat requests of OpenAI. An
//! operator enters its address in the app, so a request goes only to a public
//! https address, also after its name has been looked up. A model in the server's
//! own network needs an entry in `SUMMARY_ALLOWED_HOSTS`, which only someone who
//! runs the server can make. Redirects are never followed.
use crate::{
    Env, Outbound, Request,
    outbound::{Hosts, public_url},
};
use aulora_api::transcripts::Provider;
use serde_json::{Value, json};
use std::{sync::Once, time::Duration};
use url::Url;

/// `host` or `host:port`, separated by commas.
pub(super) const ALLOWED: &str = "SUMMARY_ALLOWED_HOSTS";
const DEFAULT_MODEL: &str = "openai/gpt-4o-mini";
const MAX_REPLY: usize = 256 * 1024;
/// Of one answer.
const MAX_ANSWER: usize = 32_000;
const UNREACHABLE: &str =
    "The summary service couldn't be reached, or its answer was too slow or too large.";

/// The hosts that the operator allows. Entries that can't be read count as missing.
fn hosts(env: &Env) -> Hosts {
    Hosts::parse(env.get(ALLOWED).unwrap_or_default()).0
}

pub(super) fn unreadable(env: &Env) -> Vec<&str> {
    Hosts::parse(env.get(ALLOWED).unwrap_or_default()).1
}

/// Says once which entries can't be read.
pub(super) fn complain(env: &Env) {
    static SAID: Once = Once::new();
    SAID.call_once(|| {
        for entry in unreadable(env) {
            eprintln!("{ALLOWED}: ignoring {entry}, which isn't host or host:port");
        }
    });
}

/// Where requests go.
#[derive(Debug)]
pub(in crate::meetings) struct Route {
    url: Url,
    /// The operator allows this host, so it may be in the own network.
    listed: bool,
}

impl Route {
    pub fn is_listed(&self) -> bool {
        self.listed
    }
}

/// Where the requests go, or why they can't. The address behind a name is checked
/// again when it is connected.
pub(in crate::meetings) fn check(env: &Env, base: &str) -> Result<Route, String> {
    let invalid = || "That isn't a valid address.".to_owned();
    let url = Url::parse(base.trim()).map_err(|_| invalid())?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("The address can't contain a user or a password.".into());
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("Enter the address without anything after ? or #.".into());
    }
    let host = url.host_str().ok_or_else(invalid)?;
    let base = url.as_str().trim_end_matches('/');
    let full = match base.ends_with("/chat/completions") {
        true => base.to_owned(),
        false => format!("{base}/chat/completions"),
    };
    let route = |listed| -> Result<Route, String> {
        let url = Url::parse(&full).map_err(|_| invalid())?;
        Ok(Route { url, listed })
    };
    if hosts(env).list(&url) {
        return route(true);
    }
    if public_url(&full).is_some() {
        return route(false);
    }
    // The same address with https tells which of the two is missing.
    let mut secure = url.clone();
    if url.scheme() == "http"
        && secure.set_scheme("https").is_ok()
        && public_url(secure.as_str()).is_some()
    {
        return Err(format!(
            "The address has to begin with https. If it is in your own network, whoever runs the \
             server has to add it to {ALLOWED}."
        ));
    }
    Err(format!(
        "{host} isn't a public address. If it is in your own network, whoever runs the server \
         has to add it to {ALLOWED}."
    ))
}

/// The part of an address that decides who gets a request. Two that can't be read
/// are the same only if they are written the same.
pub(super) fn origin(base: &str) -> String {
    match Url::parse(base.trim()) {
        Ok(url) => url.origin().ascii_serialization(),
        Err(_) => base.to_owned(),
    }
}

pub(super) fn host(base: &str) -> Option<String> {
    Url::parse(base.trim()).ok()?.host_str().map(str::to_owned)
}

/// Holds the key, so it has no `Debug`.
pub(super) struct Writer {
    pub provider: Provider,
    pub key: String,
    pub model: String,
    pub route: Route,
}

impl Writer {
    pub fn model(&self) -> &str {
        match self.model.is_empty() {
            true => DEFAULT_MODEL,
            false => &self.model,
        }
    }

    pub async fn test(&self, outbound: &Outbound) -> Result<(), String> {
        let system = "Reply with the single word OK.";
        self.ask(
            outbound,
            system,
            "Connection test.",
            Duration::from_secs(15),
        )
        .await
        .map(drop)
    }

    pub async fn write(
        &self,
        outbound: &Outbound,
        system: &str,
        user: &str,
    ) -> Result<String, String> {
        self.ask(outbound, system, user, Duration::from_secs(60))
            .await
    }

    /// The errors go to people. They never repeat what the service said, which can
    /// hold the key or the transcript.
    async fn ask(
        &self,
        outbound: &Outbound,
        system: &str,
        user: &str,
        timeout: Duration,
    ) -> Result<String, String> {
        let body = json!({
            "model": self.model(),
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user},
            ],
            "temperature": 0.2,
            "max_tokens": 2048,
        });
        let mut request = Request::post(
            self.route.url.as_str(),
            "application/json",
            body.to_string(),
        )
        .header("authorization", format!("Bearer {}", self.key));
        if self.provider == Provider::Openrouter {
            request = request
                .header("http-referer", "https://aulora.invalid")
                .header("x-title", "Aulora transcription summary");
        }
        request.timeout = timeout;
        request.max_reply = MAX_REPLY;
        let listed = self.route.listed;
        let request = match listed {
            true => request.listed(),
            false => request.public(),
        };
        let reply = outbound.send(request).await.map_err(|_| match listed {
            true => UNREACHABLE.to_owned(),
            // A public name can still lead there, and nobody else would say so.
            false => format!(
                "{UNREACHABLE} If its name leads into your own network, whoever runs the server \
                 has to add it to {ALLOWED}."
            ),
        })?;
        if (300..400).contains(&reply.status) {
            return Err("The summary service has moved to another address.".into());
        }
        if !reply.ok() {
            return Err(format!(
                "The summary service answered with HTTP {}.",
                reply.status
            ));
        }
        let answer: Option<Value> = serde_json::from_slice(&reply.body).ok();
        let text = answer
            .as_ref()
            .and_then(|answer| answer["choices"][0]["message"]["content"].as_str())
            .ok_or("The summary service sent an answer that can't be read.")?;
        Ok(text.chars().take(MAX_ANSWER).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(allowed: &str, base: &str) -> Result<(String, bool), String> {
        let route = check(&Env::new([(ALLOWED, allowed)]), base)?;
        Ok((route.url.to_string(), route.listed))
    }

    #[test]
    fn requests_go_to_the_chat_path_of_a_public_https_address() {
        let full = "https://llm.example/api/v1/chat/completions";
        for base in [
            "https://llm.example/api/v1",
            " https://llm.example/api/v1// ",
            full,
        ] {
            assert_eq!(route("", base), Ok((full.to_owned(), false)), "{base}");
        }
        assert!(route("", "https://9.9.9.9").is_ok());
        for bad in [
            "ftp://llm.example",
            "https://user@llm.example",
            "https://:word@llm.example",
            "https://llm.example/?a=b",
            "https://llm.example/#a",
            "llm.example",
            "",
        ] {
            assert!(route("llm.example", bad).is_err(), "{bad}");
        }
        let plain = route("", "http://llm.example").unwrap_err();
        assert!(plain.contains("https"), "{plain}");
    }

    #[test]
    fn only_the_operator_can_allow_an_address_at_home() {
        for (entry, base) in [
            ("10.1.2.3", "http://10.1.2.3/v1"),
            ("ollama:11434", "http://ollama:11434/v1"),
            ("[fd00::1]:80", "http://[fd00::1]/v1"),
            (
                "host.docker.internal:1234",
                "http://host.docker.internal:1234/v1",
            ),
            ("localhost:11434", "http://localhost:11434/v1"),
        ] {
            let refused = route("other.home", base).unwrap_err();
            assert!(refused.contains(ALLOWED), "{refused}");
            assert!(route(entry, base).is_ok_and(|route| route.1), "{base}");
        }
        // From the outside, this one looks like any other name.
        assert!(route("", "https://LLM.home:8443/v1").is_ok_and(|route| !route.1));
        assert!(route("llm.home:8443", "https://LLM.home:8443/v1").is_ok_and(|route| route.1));
        // Exactly this host and this port.
        for base in [
            "http://ollama/v1",
            "http://ollama:80/v1",
            "http://a.ollama:11434/v1",
        ] {
            assert!(route("ollama:11434", base).is_err(), "{base}");
        }
    }

    #[test]
    fn nobody_can_allow_the_keys_of_a_cloud() {
        for host in [
            "169.254.169.254",
            "[fe80::1]",
            "[fd00:ec2::254]",
            "[::ffff:169.254.169.254]",
            "100.100.100.200",
            "168.63.129.16",
            "0.0.0.0",
        ] {
            for base in [format!("http://{host}/v1"), format!("https://{host}/v1")] {
                assert!(route("", &base).is_err(), "{base}");
                assert!(route(host, &base).is_err(), "{base}");
            }
        }
    }

    #[test]
    fn a_key_belongs_to_a_scheme_a_host_and_a_port() {
        let base = "https://llm.example/v1";
        assert_eq!(origin(base), origin("https://LLM.example:443/v2"));
        for other in [
            "http://llm.example/v1",
            "https://llm.example:8443/v1",
            "https://llm.example.evil.example/v1",
        ] {
            assert_ne!(origin(base), origin(other));
        }
        assert_eq!(host(base).as_deref(), Some("llm.example"));
    }
}
