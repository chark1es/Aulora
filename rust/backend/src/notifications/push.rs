//! The requests that wake a device. They carry no content: a browser gets an
//! empty push, and a phone random IDs that only this server understands.
use crate::{
    Answer, Env, Reply, Request, Result, State, Undelivered, View,
    address::{is_local, is_public},
    administration::{self, PushRelay},
    outbound::public_url,
};
use aulora_api::{
    Id,
    notifications::{GetPushSettings, NoticeKind, PushSettings},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::{
    rand::SystemRandom,
    signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair},
};
use serde::Deserialize;
use serde_json::json;
use sqlx::PgConnection;
use std::{collections::HashSet, net::IpAddr, time::Duration};

const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_REPLY: usize = 64 * 1024;
const TOKEN_SECONDS: i64 = 12 * 60 * 60;
/// How long a push service keeps a wake for a device that is off, as in 1.x.
/// The server knows what the wake was about for longer than that.
pub(super) const KEEP_MS: i64 = 28 * 24 * 60 * 60 * 1000;
/// 1.x put the channel's ID here. The relay wants a value, and gets this one.
const NO_CHANNEL: &str = "-";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Web,
    Ios,
    Android,
    UnifiedPush,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Ios => "ios",
            Self::Android => "android",
            Self::UnifiedPush => "unified_push",
        }
    }
    pub fn parse(name: &str) -> Option<Self> {
        [Self::Web, Self::Ios, Self::Android, Self::UnifiedPush]
            .into_iter()
            .find(|kind| kind.name() == name)
    }
    /// The relay's word for it.
    fn platform(self) -> &'static str {
        match self {
            Self::UnifiedPush => "unifiedpush",
            other => other.name(),
        }
    }
}

struct Vapid {
    pair: EcdsaKeyPair,
    public: String,
    subject: String,
}

/// `UNIFIEDPUSH_ALLOWED_HOSTS`, with the meaning that it has for the relay: a
/// host may use HTTP and an address in a private network. Without a port, only
/// 80 and 443 count, so that listing one service doesn't open all of a machine.
#[derive(Default)]
struct Hosts(HashSet<(String, u16)>);

/// A host as both the list and an address name it.
fn plain(url: &url::Url) -> Option<String> {
    let host = url.host_str()?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    Some(host.strip_suffix('.').unwrap_or(host).to_owned())
}

impl Hosts {
    const VARIABLE: &str = "UNIFIEDPUSH_ALLOWED_HOSTS";

    /// Also returns the entries that aren't `host` or `host:port`.
    fn parse(text: &str) -> (Self, Vec<&str>) {
        let (mut hosts, mut invalid) = (HashSet::new(), Vec::new());
        for entry in text.split(|c: char| c == ',' || c.is_whitespace()) {
            if entry.is_empty() {
                continue;
            }
            match Self::entry(entry) {
                Some((host, Some(port))) => {
                    hosts.insert((host, port));
                }
                Some((host, None)) => {
                    hosts.extend([(host.clone(), 80), (host, 443)]);
                }
                None => invalid.push(entry),
            }
        }
        (Self(hosts), invalid)
    }

    fn entry(entry: &str) -> Option<(String, Option<u16>)> {
        // The colons of an IPv6 address are inside of its brackets.
        let (host, port) = match entry.rsplit_once(':') {
            Some((host, port)) if !port.ends_with(']') => (host, Some(port.parse().ok()?)),
            _ => (entry, None),
        };
        let name = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
        let bracketed = host.starts_with('[') && host.ends_with(']');
        if !bracketed && !host.chars().all(name) {
            return None;
        }
        let url = url::Url::parse(&format!("http://{host}/")).ok()?;
        Some((plain(&url)?, port))
    }

    /// Whether a wake may go to this UnifiedPush address. The relay looks the
    /// name up and checks what it finds, with the same list.
    fn allow(&self, address: &str) -> bool {
        let Ok(url) = url::Url::parse(address) else {
            return false;
        };
        let listed = matches!(url.scheme(), "http" | "https")
            && url.username().is_empty()
            && url.password().is_none()
            && plain(&url)
                .zip(url.port_or_known_default())
                .is_some_and(|place| self.0.contains(&place));
        if !listed {
            return public_url(address).is_some();
        }
        let fits = |ip: IpAddr| is_public(ip) || is_local(ip);
        match url.host() {
            Some(url::Host::Ipv4(ip)) => fits(ip.into()),
            Some(url::Host::Ipv6(ip)) => fits(ip.into()),
            _ => true,
        }
    }
}

/// The operator's push settings. Has no `Debug`, because it holds secrets.
pub(super) struct Push {
    vapid: Option<Vapid>,
    relay: Option<PushRelay>,
    hosts: Hosts,
    server: String,
}

/// `Err` if the variables are there and can't be used. Push services want to know
/// whom to ask about this server, and by default that is its own address.
fn vapid(env: &Env, origin: &str) -> Result<Option<Vapid>, &'static str> {
    let (Some(public), Some(private)) = (env.get("VAPID_PUBLIC_KEY"), env.get("VAPID_PRIVATE_KEY"))
    else {
        return Ok(None);
    };
    // Some generators add padding, which the header can't have.
    let public = public.trim_end_matches('=');
    let decode = |text: &str| URL_SAFE_NO_PAD.decode(text.trim_end_matches('='));
    let (Ok(point), Ok(scalar)) = (decode(public), decode(private)) else {
        return Err("VAPID_PUBLIC_KEY and VAPID_PRIVATE_KEY must be base64url");
    };
    let pair = EcdsaKeyPair::from_private_key_and_public_key(
        &ECDSA_P256_SHA256_FIXED_SIGNING,
        &scalar,
        &point,
        &SystemRandom::new(),
    )
    .map_err(|_| "VAPID_PUBLIC_KEY and VAPID_PRIVATE_KEY aren't a P-256 key pair")?;
    Ok(Some(Vapid {
        pair,
        public: public.into(),
        subject: env.get("VAPID_SUBJECT").unwrap_or(origin).into(),
    }))
}

/// The deployment or an owner chose the relay. The deployment's may be inside of
/// the server's network.
fn relay(env: &Env, origin: &str) -> Result<Option<PushRelay>, &'static str> {
    let Some(relay) = administration::push_relay(env, origin) else {
        return Ok(None);
    };
    let valid = url::Url::parse(&relay.url).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https") && url.query().is_none() && url.has_host()
    });
    if !valid {
        return Err("PUSH_RELAY_URL must be an http or https address");
    }
    Ok(Some(relay))
}

/// Every setting of this feature is read from here, and nowhere else. An owner
/// can change the relay at any time, so don't keep what this returns.
pub(super) async fn environment(state: &State, db: &mut PgConnection) -> Result<Env> {
    administration::environment(state, db).await
}

/// What an operator should know about the settings. Said from time to time and
/// not for each message.
pub(super) fn complain(env: &Env) {
    for problem in [vapid(env, "").err(), relay(env, "").err()]
        .into_iter()
        .flatten()
    {
        eprintln!("push is off: {problem}");
    }
    let (_, invalid) = Hosts::parse(env.get(Hosts::VARIABLE).unwrap_or_default());
    for entry in invalid {
        eprintln!(
            "{}: ignoring {entry}, which isn't host or host:port",
            Hosts::VARIABLE
        );
    }
}

impl Push {
    pub async fn load(state: &State, db: &mut PgConnection) -> Result<Self> {
        let env = environment(state, db).await?;
        Ok(Self::of(&env, &state.settings().origin))
    }

    pub fn of(env: &Env, origin: &str) -> Self {
        Self {
            vapid: vapid(env, origin).unwrap_or_default(),
            relay: relay(env, origin).unwrap_or_default(),
            hosts: Hosts::parse(env.get(Hosts::VARIABLE).unwrap_or_default()).0,
            server: env.get("AULORA_SERVER_ID").unwrap_or(origin).into(),
        }
    }

    /// Whether a device may be registered with this address.
    pub fn takes(&self, kind: Kind, address: &str) -> bool {
        match kind {
            Kind::Web => public_url(address).is_some(),
            Kind::UnifiedPush => self.hosts.allow(address),
            Kind::Ios | Kind::Android => true,
        }
    }

    pub fn is_off(&self) -> bool {
        self.vapid.is_none() && self.relay.is_none()
    }

    pub fn reaches(&self, kind: Kind) -> bool {
        match kind {
            Kind::Web => self.vapid.is_some(),
            _ => self.relay.is_some(),
        }
    }

    /// `None` if this device can't be woken with these settings.
    fn request(&self, wake: &Wake, now: i64) -> Option<Request> {
        let mut request = match wake.kind {
            Kind::Web => self.vapid.as_ref()?.request(wake, now)?,
            // The operator may have changed the list since it registered.
            kind if !self.takes(kind, &wake.address) => return None,
            _ => phone(self.relay.as_ref()?, wake),
        };
        request.timeout = TIMEOUT;
        request.max_reply = MAX_REPLY;
        Some(request)
    }

    pub async fn send(&self, state: &State, wake: &Wake) -> Outcome {
        let Some(request) = self.request(wake, state.now()) else {
            return Outcome::GivenUp;
        };
        let result = state.outbound().deliver(request).await;
        match wake.kind {
            Kind::Web => web_outcome(result),
            _ => relay_outcome(result),
        }
    }
}

/// One request to one device.
pub(super) struct Wake {
    pub notice: Id,
    pub about: NoticeKind,
    pub kind: Kind,
    pub address: String,
    pub expires_at: i64,
}

impl Vapid {
    fn request(&self, wake: &Wake, now: i64) -> Option<Request> {
        let url = public_url(&wake.address)?;
        let encode = |value: serde_json::Value| URL_SAFE_NO_PAD.encode(value.to_string());
        let input = format!(
            "{}.{}",
            encode(json!({"typ": "JWT", "alg": "ES256"})),
            encode(json!({
                "aud": url.origin().ascii_serialization(),
                "exp": now / 1000 + TOKEN_SECONDS,
                "sub": self.subject,
            })),
        );
        let signature = self
            .pair
            .sign(&SystemRandom::new(), input.as_bytes())
            .ok()?;
        let token = format!("{input}.{}", URL_SAFE_NO_PAD.encode(signature.as_ref()));
        // A ring is worth nothing once the call has stopped ringing.
        let keep = match wake.about {
            NoticeKind::Ring => ((wake.expires_at - now) / 1000).max(0),
            _ => KEEP_MS / 1000,
        };
        Some(
            Request::new(axum::http::Method::POST, wake.address.clone())
                .public()
                .header("ttl", keep.to_string())
                .header(
                    "authorization",
                    format!("vapid t={token}, k={}", self.public),
                )
                // Some services refuse a POST that doesn't say that it is empty.
                .header("content-length", "0"),
        )
    }
}

/// Asks the relay to wake a phone.
fn phone(relay: &PushRelay, wake: &Wake) -> Request {
    let kind = match wake.about {
        NoticeKind::Ring => "call",
        _ => "message",
    };
    let body = json!({
        "v": 1,
        "kind": kind,
        "serverId": relay.server,
        "channelId": NO_CHANNEL,
        "messageId": wake.notice,
        "platform": wake.kind.platform(),
        "token": wake.address,
    });
    Request::post(
        format!("{}/v1/wake", relay.url),
        "application/json",
        body.to_string(),
    )
    .header("authorization", format!("Bearer {}", relay.token))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    /// It arrived, or it may have. Either way it isn't sent again.
    Done,
    /// It certainly didn't arrive.
    Later,
    /// The address doesn't exist any more.
    Gone,
    GivenUp,
}

/// What the status of a push service means, asked directly or by the relay.
fn service(status: u16) -> Outcome {
    match status {
        200..=299 => Outcome::Done,
        404 | 410 => Outcome::Gone,
        429 | 500 | 502 | 503 => Outcome::Later,
        // A gateway that waited in vain doesn't know what happened behind it.
        504 => Outcome::Done,
        _ => Outcome::GivenUp,
    }
}

fn missing(error: Undelivered) -> Outcome {
    match error {
        Undelivered::NotSent => Outcome::Later,
        Undelivered::Unknown => Outcome::Done,
    }
}

fn web_outcome(result: Result<Reply, Undelivered>) -> Outcome {
    result.map_or_else(missing, |reply| service(reply.status))
}

#[derive(Deserialize)]
struct Refusal {
    error: String,
    #[serde(default)]
    status: u16,
}

fn relay_outcome(result: Result<Reply, Undelivered>) -> Outcome {
    let reply = match result {
        Ok(reply) => reply,
        Err(e) => return missing(e),
    };
    match reply.status {
        200..=299 => Outcome::Done,
        429 | 503 => Outcome::Later,
        // The relay asked the push service and tells its answer.
        502 => match serde_json::from_slice::<Refusal>(&reply.body) {
            Ok(refusal) if refusal.error == "delivery-failed" => service(refusal.status),
            _ => Outcome::Done,
        },
        500 | 504 => Outcome::Done,
        // Also 410 for an address that the relay's own list refuses. The device
        // is fine, and works once the operator has listed its host there.
        _ => Outcome::GivenUp,
    }
}

impl Answer for GetPushSettings {
    async fn run(self, view: &mut View) -> Result<PushSettings> {
        let state = view.state.clone();
        let push = Push::load(&state, view.db()).await?;
        Ok(PushSettings {
            web_key: push.vapid.map(|vapid| vapid.public),
            relay: push.relay.is_some(),
            server: push.server,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(status: u16, body: &str) -> Result<Reply, Undelivered> {
        Ok(Reply {
            status,
            location: None,
            body: body.into(),
        })
    }

    #[test]
    fn only_what_surely_failed_is_sent_again() {
        for (status, outcome) in [
            (201, Outcome::Done),
            (404, Outcome::Gone),
            (410, Outcome::Gone),
            (429, Outcome::Later),
            (503, Outcome::Later),
            (504, Outcome::Done),
            (400, Outcome::GivenUp),
            (403, Outcome::GivenUp),
            (302, Outcome::GivenUp),
        ] {
            assert_eq!(web_outcome(reply(status, "")), outcome, "{status}");
        }
        assert_eq!(web_outcome(Err(Undelivered::NotSent)), Outcome::Later);
        assert_eq!(web_outcome(Err(Undelivered::Unknown)), Outcome::Done);
        assert_eq!(relay_outcome(Err(Undelivered::Unknown)), Outcome::Done);
    }

    #[test]
    fn the_relay_passes_on_what_the_service_said() {
        let failed = |status: u16| {
            let body = json!({"error": "delivery-failed", "status": status});
            relay_outcome(reply(502, &body.to_string()))
        };
        assert_eq!(failed(410), Outcome::Gone);
        assert_eq!(failed(404), Outcome::Gone);
        assert_eq!(failed(429), Outcome::Later);
        assert_eq!(failed(400), Outcome::GivenUp);
        // A proxy in front of the relay. The relay may have done its work.
        assert_eq!(relay_outcome(reply(502, "<html>")), Outcome::Done);
        // The relay itself is missing at that address. The device is fine.
        assert_eq!(relay_outcome(reply(404, "")), Outcome::GivenUp);
        assert_eq!(relay_outcome(reply(401, "")), Outcome::GivenUp);
        let refused = reply(410, r#"{"error":"endpoint-refused"}"#);
        assert_eq!(relay_outcome(refused), Outcome::GivenUp);
        assert_eq!(relay_outcome(reply(503, "")), Outcome::Later);
        assert_eq!(relay_outcome(reply(202, "")), Outcome::Done);
    }

    #[test]
    fn settings_that_cannot_work_count_as_missing() {
        let env = Env::new([("VAPID_PUBLIC_KEY", "a"), ("VAPID_PRIVATE_KEY", "b")]);
        const ORIGIN: &str = "https://team.example";
        assert!(vapid(&env, ORIGIN).is_err());
        assert!(matches!(vapid(&Env::default(), ORIGIN), Ok(None)));
        let env = Env::new([("PUSH_RELAY_URL", "ftp://a"), ("PUSH_RELAY_TOKEN", "b")]);
        let relay = |env: &Env| super::relay(env, ORIGIN);
        assert!(relay(&env).is_err());
        let env = Env::new([
            ("PUSH_RELAY_URL", "http://push-relay:8790/"),
            ("PUSH_RELAY_TOKEN", "b"),
        ]);
        let Ok(Some(relay)) = relay(&env) else {
            panic!("the bundled relay works");
        };
        assert_eq!(relay.url, "http://push-relay:8790");
    }

    /// The cases of `infra/push-relay/test/endpoint.test.mjs`, as far as they can
    /// be decided without looking a name up.
    #[test]
    fn a_listed_host_may_be_at_home() {
        let (hosts, invalid) = Hosts::parse(
            "ntfy.home:8080, 192.168.1.20 Push.Home.\n[fd00::1]:9000,169.254.169.254,ntfy_1",
        );
        assert!(invalid.is_empty(), "{invalid:?}");
        for good in [
            "http://ntfy.home:8080/up",
            "https://NTFY.home:8080/up",
            "http://ntfy.home.:8080/up",
            "http://192.168.1.20/up",
            "https://192.168.1.20/up",
            "http://push.home/up",
            "http://[fd00::1]:9000/up",
            "http://ntfy_1/up",
            // Whatever is public needs no entry.
            "https://push.example.com:8443/up",
        ] {
            assert!(hosts.allow(good), "{good}");
        }
        for bad in [
            "http://ntfy.home/up",
            "http://ntfy.home:8081/up",
            "http://192.168.1.20:8080/up",
            "http://192.168.1.21/up",
            "http://user@ntfy.home:8080/up",
            "ftp://ntfy.home:8080/up",
            // Link-local stays refused, also if someone lists it.
            "http://169.254.169.254/up",
            "http://push.example.com/up",
            "",
        ] {
            assert!(!hosts.allow(bad), "{bad}");
        }
        let (hosts, invalid) = Hosts::parse("ntfy.home:8080, http://wrong.home/, a:b,x:99999, ");
        assert_eq!(invalid, ["http://wrong.home/", "a:b", "x:99999"]);
        assert_eq!(hosts.0.len(), 1);
        assert!(!Hosts::default().allow("http://ntfy.home:8080/up"));
    }
}
