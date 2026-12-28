//! The service that writes summaries: any with the chat requests of OpenAI. An
//! operator enters its address, so it is checked before anything is sent there.
//!
//! A public name that points to an address inside the server's own network isn't
//! noticed, as in 1.x. Redirects are never followed.
use crate::{Outbound, Request};
use aulora_api::transcripts::Provider;
use serde_json::{Value, json};
use std::{
    net::{Ipv4Addr, Ipv6Addr},
    time::Duration,
};
use url::{Host, Url};

const DEFAULT_MODEL: &str = "openai/gpt-4o-mini";
const MAX_REPLY: usize = 256 * 1024;
/// Of one answer.
const MAX_ANSWER: usize = 32_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Public,
    /// A network that an operator can allow.
    Private,
    /// The server itself, the keys of a cloud, and what isn't one machine.
    Never,
}

fn v4(ip: Ipv4Addr) -> Place {
    let [a, b, c, _] = ip.octets();
    if ip.is_private() {
        return Place::Private;
    }
    let never = a == 0
        || a >= 224
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_documentation()
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (b == 18 || b == 19));
    match never {
        true => Place::Never,
        false => Place::Public,
    }
}

fn v6(ip: Ipv6Addr) -> Place {
    let parts = ip.segments();
    // Addresses that stand for one of IPv4: mapped, compatible and translated.
    let old = match parts {
        [0, 0, 0, 0, 0, 0 | 0xffff, high, low] | [0x64, 0xff9b, 0, 0, 0, 0, high, low] => {
            Some((u32::from(high) << 16) | u32::from(low))
        }
        _ => None,
    };
    if let Some(old) = old {
        // Includes `::` and `::1`, which come out as 0.0.0.0 and 0.0.0.1.
        return v4(Ipv4Addr::from(old));
    }
    match parts[0] {
        first if first & 0xfe00 == 0xfc00 => Place::Private,
        first if first & 0xffc0 == 0xfe80 || first & 0xff00 == 0xff00 => Place::Never,
        _ => Place::Public,
    }
}

fn name(host: &str) -> Place {
    // `localhost.` is the same name as `localhost`.
    let host = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
    let never = [
        "localhost",
        "metadata",
        "metadata.google.internal",
        "instance-data",
    ];
    if never.contains(&host.as_str()) || host.ends_with(".localhost") {
        return Place::Never;
    }
    let internal = [".local", ".internal", ".home.arpa"];
    match !host.contains('.') || internal.iter().any(|end| host.ends_with(end)) {
        true => Place::Private,
        false => Place::Public,
    }
}

/// Where the requests go, or why they may not.
pub(super) fn check(base: &str, allow_private: bool) -> Result<Url, &'static str> {
    let url = Url::parse(base.trim()).map_err(|_| "That isn't a valid address.")?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("The address can't contain a user or a password.");
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("Enter the address without anything after ? or #.");
    }
    let place = match url.host() {
        Some(Host::Domain(host)) => name(host),
        Some(Host::Ipv4(ip)) => v4(ip),
        Some(Host::Ipv6(ip)) => v6(ip),
        None => return Err("That isn't a valid address."),
    };
    match (place, allow_private) {
        (Place::Never, _) => return Err("Summaries can't go to that address."),
        (Place::Private, false) => {
            return Err("That address is in the server's own network. Allow that first.");
        }
        _ => {}
    }
    // The transcript and the key would be readable on the way.
    if url.scheme() != "https" && !(url.scheme() == "http" && place == Place::Private) {
        return Err("The address has to begin with https.");
    }
    let base = url.as_str().trim_end_matches('/');
    let full = match base.ends_with("/chat/completions") {
        true => base.to_owned(),
        false => format!("{base}/chat/completions"),
    };
    Url::parse(&full).map_err(|_| "That isn't a valid address.")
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
    pub base_url: String,
    pub key: String,
    pub model: String,
    pub allow_private: bool,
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
        let url = check(&self.base_url, self.allow_private)?;
        let body = json!({
            "model": self.model(),
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user},
            ],
            "temperature": 0.2,
            "max_tokens": 2048,
        });
        let mut request = Request::post(url.as_str(), "application/json", body.to_string())
            .header("authorization", format!("Bearer {}", self.key));
        if self.provider == Provider::Openrouter {
            request = request
                .header("http-referer", "https://aulora.invalid")
                .header("x-title", "Aulora transcription summary");
        }
        request.timeout = timeout;
        request.max_reply = MAX_REPLY;
        let reply = outbound.send(request).await.map_err(
            |_| "The summary service couldn't be reached, or its answer was too slow or too large.",
        )?;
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

    fn allowed(base: &str) -> (bool, bool) {
        (check(base, false).is_ok(), check(base, true).is_ok())
    }

    #[test]
    fn requests_go_to_the_chat_path_of_a_public_https_address() {
        let url = |base: &str| check(base, false).unwrap().to_string();
        let full = "https://llm.example/api/v1/chat/completions";
        assert_eq!(url("https://llm.example/api/v1"), full);
        assert_eq!(url(" https://llm.example/api/v1// "), full);
        assert_eq!(url(full), full);
        assert_eq!(allowed("https://8.8.8.8"), (true, true));
        assert_eq!(allowed("https://[2606:4700::1111]"), (true, true));
        for bad in [
            "http://llm.example",
            "ftp://llm.example",
            "https://user@llm.example",
            "https://:word@llm.example",
            "https://llm.example/?a=b",
            "https://llm.example/#a",
            "llm.example",
            "",
        ] {
            assert_eq!(allowed(bad), (false, false), "{bad}");
        }
    }

    #[test]
    fn an_operator_can_allow_a_private_network() {
        for host in [
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.1",
            "192.168.1.1",
            "[fd00::1]",
            "[::ffff:10.0.0.1]",
            "[64:ff9b::a00:1]",
            "ollama",
            "host.docker.internal",
            "llm.local",
            "llm.home.arpa",
        ] {
            assert_eq!(allowed(&format!("https://{host}")), (false, true), "{host}");
            assert_eq!(
                allowed(&format!("http://{host}:1234")),
                (false, true),
                "{host}"
            );
        }
    }

    #[test]
    fn nobody_can_allow_the_server_itself_or_the_keys_of_a_cloud() {
        for host in [
            "localhost",
            "localhost.",
            "LOCALHOST",
            "a.localhost",
            "127.0.0.1",
            "127.1",
            "2130706433",
            "0x7f.0.0.1",
            "0.0.0.0",
            "169.254.169.254",
            "100.64.0.1",
            "192.0.0.1",
            "192.0.2.1",
            "198.18.0.1",
            "198.51.100.1",
            "203.0.113.1",
            "224.0.0.1",
            "255.255.255.255",
            "[::]",
            "[::1]",
            "[::ffff:127.0.0.1]",
            "[::7f00:1]",
            "[64:ff9b::7f00:1]",
            "[fe80::1]",
            "[ff02::1]",
            "metadata",
            "metadata.google.internal",
            "metadata.google.internal.",
            "instance-data",
        ] {
            assert_eq!(
                allowed(&format!("https://{host}")),
                (false, false),
                "{host}"
            );
            assert_eq!(allowed(&format!("http://{host}")), (false, false), "{host}");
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
