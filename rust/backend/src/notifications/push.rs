//! The requests that wake a device. They carry no content: a browser gets an
//! empty push, and a phone random IDs that only this server understands.
use crate::{
    Answer, Env, Reply, Request, Result, State, Undelivered, View,
    administration::{self, PushRelay},
    new_id,
    outbound::{Hosts, public_url},
};
use aulora_api::{
    Id,
    notifications::{GetPushSettings, NoticeKind, PushKind, PushSettings},
};
use aulora_web_push::Recipient;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::{
    rand::SystemRandom,
    signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair},
};
use serde::Deserialize;
use serde_json::json;
use sqlx::PgConnection;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(10);
/// Push services answer in a fraction of a second. An address that takes longer has got the wake,
/// and counts as one that didn't answer.
const SLOW: Duration = Duration::from_secs(3);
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
    /// Whether the person names the server that the wake goes to. The phones of Apple and
    /// Google always have the same one.
    fn is_their_own(self) -> bool {
        matches!(self, Self::Web | Self::UnifiedPush)
    }
}

struct Vapid {
    pair: EcdsaKeyPair,
    public: String,
    subject: String,
}

/// The hosts that the operator trusts for UnifiedPush.
const HOSTS: &str = "UNIFIEDPUSH_ALLOWED_HOSTS";
const UNIFIED: &str = "UNIFIEDPUSH_ENABLED";

/// 1.x had it only with `1`. Here it needs no relay and no key, so it is on unless the operator
/// says something else.
fn has_unified(env: &Env) -> bool {
    matches!(env.get(UNIFIED), None | Some("1" | "true"))
}

/// Whether a wake may go to this UnifiedPush address. What its name leads to is checked when it
/// is connected.
fn allows(hosts: &Hosts, address: &str) -> bool {
    public_url(address).is_some() || url::Url::parse(address).is_ok_and(|url| hosts.list(&url))
}

/// An address as it is stored: what seals a push for it stands in a second line. No address has a
/// line break, and both are sealed together.
pub(super) fn stored(address: String, keys: Option<&Recipient>) -> String {
    match keys {
        Some(keys) => format!("{address}\n{} {}", keys.p256dh(), keys.auth()),
        None => address,
    }
}

/// The address alone, and the line with its keys.
fn apart(stored: &str) -> (&str, Option<&str>) {
    match stored.split_once('\n') {
        Some((address, keys)) => (address, Some(keys)),
        None => (stored, None),
    }
}

/// The operator's push settings. Has no `Debug`, because it holds secrets.
pub(super) struct Push {
    vapid: Option<Vapid>,
    /// For the phones of Apple and Google, which take a push only with a key of the app's.
    relay: Option<PushRelay>,
    /// Whether this server wakes phones through UnifiedPush.
    unified: bool,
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
    let (_, invalid) = Hosts::parse(env.get(HOSTS).unwrap_or_default());
    for entry in invalid {
        eprintln!("{}: ignoring {entry}, which isn't host or host:port", HOSTS);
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
            unified: has_unified(env),
            hosts: Hosts::parse(env.get(HOSTS).unwrap_or_default()).0,
            server: env.get("AULORA_SERVER_ID").unwrap_or(origin).into(),
        }
    }

    /// Whether a device may be registered with this address.
    pub fn takes(&self, kind: Kind, address: &str) -> bool {
        match kind {
            Kind::Web => public_url(address).is_some(),
            Kind::UnifiedPush => self.unified && allows(&self.hosts, apart(address).0),
            Kind::Ios | Kind::Android => true,
        }
    }

    pub fn is_off(&self) -> bool {
        self.vapid.is_none() && self.relay.is_none() && !self.unified
    }

    pub fn reaches(&self, kind: Kind) -> bool {
        match kind {
            Kind::Web => self.vapid.is_some(),
            Kind::UnifiedPush => self.unified,
            Kind::Ios | Kind::Android => self.relay.is_some(),
        }
    }

    /// `None` if this device can't be woken with these settings.
    fn request(&self, wake: &Wake, now: i64) -> Option<Request> {
        let mut request = match wake.kind {
            Kind::Web => self.vapid.as_ref()?.request(wake, now)?,
            // The operator may have changed the list since it registered.
            kind if !self.takes(kind, &wake.address) => return None,
            kind => {
                let about = match wake.about {
                    NoticeKind::Ring => PushKind::Call,
                    _ => PushKind::Message,
                };
                match kind {
                    Kind::UnifiedPush => {
                        self.unified(about, &wake.notice, &wake.address, (keep(wake, now), now))?
                    }
                    _ => {
                        let relay = self.relay.as_ref()?;
                        phone(relay, about, &wake.notice, kind, &wake.address)
                    }
                }
            }
        };
        request.timeout = TIMEOUT;
        request.max_reply = MAX_REPLY;
        Some(request)
    }

    /// Asks the server that the phone named to wake it. That one takes a push from everybody, so
    /// there is nothing that a relay would have to keep secret. A phone that brought keys gets it
    /// sealed, with a proof of who sends it, because some of these servers want both.
    fn unified(
        &self,
        about: PushKind,
        id: &Id,
        stored: &str,
        (keep, now): (i64, i64),
    ) -> Option<Request> {
        let (address, keys) = apart(stored);
        let url = url::Url::parse(address).ok()?;
        let body = json!({
            "serverId": self.server,
            "channelId": NO_CHANNEL,
            "messageId": id,
            "kind": about.name(),
        });
        let body = body.to_string();
        let request = match keys {
            None => Request::post(address, "application/json", body),
            Some(keys) => {
                let (p256dh, auth) = keys.split_once(' ')?;
                let sealed = Recipient::parse(p256dh, auth)?.seal(body.as_bytes())?;
                let request = Request::post(address, "application/octet-stream", sealed)
                    .header("content-encoding", "aes128gcm");
                match &self.vapid {
                    Some(vapid) => request.header("authorization", vapid.proof(&url, now)?),
                    None => request,
                }
            }
        };
        let request = request.header("ttl", keep.to_string());
        // A listed name can look public and lead to an address at home.
        Some(if self.hosts.list(&url) {
            request.listed()
        } else {
            request.public()
        })
    }

    pub async fn send(&self, state: &State, wake: &Wake) -> Sent {
        let Some(request) = self.request(wake, state.now()) else {
            return Sent {
                outcome: Outcome::GivenUp,
                is_late: false,
            };
        };
        let started = Instant::now();
        let result = state.outbound().deliver(request).await;
        let outcome = if wake.kind.is_their_own() {
            direct_outcome(result)
        } else {
            relay_outcome(result)
        };
        let is_slow = wake.kind.is_their_own() && started.elapsed() > SLOW;
        Sent {
            outcome,
            is_late: is_slow || outcome == Outcome::Unsure,
        }
    }

    /// Tells a phone that some of its notices are over, without saying which. `ended` is for a
    /// call that stopped ringing, which can't wait until the phone is awake. Returns whether
    /// the relay understood it. What became of it otherwise doesn't matter.
    pub async fn hush(&self, state: &State, kind: Kind, address: &str, ended: bool) -> bool {
        if !self.takes(kind, address) {
            return true;
        }
        let about = if ended {
            PushKind::Ended
        } else {
            PushKind::Seen
        };
        let now = state.now();
        let id = new_id(now);
        let request = match kind {
            Kind::UnifiedPush => self.unified(about, &id, address, (KEEP_MS / 1000, now)),
            _ => {
                let relay = self.relay.as_ref();
                relay.map(|relay| phone(relay, about, &id, kind, address))
            }
        };
        let Some(mut request) = request else {
            return true;
        };
        request.timeout = TIMEOUT;
        request.max_reply = MAX_REPLY;
        let reply = state.outbound().deliver(request).await;
        // What the push service refuses arrives as 502. Without a relay nobody can be too old.
        let is_refused = matches!(reply, Ok(reply) if reply.status == 400);
        kind.is_their_own() || !is_refused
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

/// For how many seconds a push service keeps this wake. A ring is worth nothing once the call
/// has stopped ringing.
fn keep(wake: &Wake, now: i64) -> i64 {
    match wake.about {
        NoticeKind::Ring => ((wake.expires_at - now) / 1000).max(0),
        _ => KEEP_MS / 1000,
    }
}

impl Vapid {
    /// Tells the push service at this address who sends something.
    fn proof(&self, url: &url::Url, now: i64) -> Option<String> {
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
        Some(format!("vapid t={token}, k={}", self.public))
    }

    fn request(&self, wake: &Wake, now: i64) -> Option<Request> {
        let url = public_url(&wake.address)?;
        Some(
            Request::new(axum::http::Method::POST, wake.address.clone())
                .public()
                .header("ttl", keep(wake, now).to_string())
                .header("authorization", self.proof(&url, now)?)
                // Some services refuse a POST that doesn't say that it is empty.
                .header("content-length", "0"),
        )
    }
}

/// Asks the relay to wake a phone.
fn phone(relay: &PushRelay, about: PushKind, id: &Id, kind: Kind, address: &str) -> Request {
    let body = json!({
        // The app says what it is about. An older relay reads this as 1.
        "v": 2,
        "kind": about.name(),
        "serverId": relay.server,
        "channelId": NO_CHANNEL,
        "messageId": id,
        "platform": kind.name(),
        "token": address,
    });
    Request::post(
        format!("{}/v1/wake", relay.url),
        "application/json",
        body.to_string(),
    )
    .header("authorization", format!("Bearer {}", relay.token))
}

pub(super) struct Sent {
    pub outcome: Outcome,
    /// The address gave no answer, or took too long for it.
    pub is_late: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    /// It arrived, or it may have. Either way it isn't sent again.
    Done,
    /// The same, but the address didn't answer in time.
    Unsure,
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
        // ntfy says 507 for a phone that it hasn't seen for a while, and keeps nothing for it.
        429 | 500 | 502 | 503 | 507 => Outcome::Later,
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

/// The address is one that the browser or the phone named, so its silence says something about it.
fn direct_outcome(result: Result<Reply, Undelivered>) -> Outcome {
    match result {
        Ok(reply) => service(reply.status),
        Err(Undelivered::Unknown) => Outcome::Unsure,
        Err(e) => missing(e),
    }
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
            unified_push: push.unified,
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
            (507, Outcome::Later),
            (504, Outcome::Done),
            (400, Outcome::GivenUp),
            (403, Outcome::GivenUp),
            (302, Outcome::GivenUp),
        ] {
            assert_eq!(direct_outcome(reply(status, "")), outcome, "{status}");
        }
        assert_eq!(direct_outcome(Err(Undelivered::NotSent)), Outcome::Later);
        assert_eq!(direct_outcome(Err(Undelivered::Unknown)), Outcome::Unsure);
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

    #[test]
    fn a_phone_without_a_relay_is_asked_at_its_own_server() {
        let wake = |address: &str, about| Wake {
            notice: Id::new("w1").unwrap(),
            about,
            kind: Kind::UnifiedPush,
            address: address.into(),
            expires_at: 60_000,
        };
        let env = Env::new([(HOSTS, "ntfy.home:8080,ntfy.example.com")]);
        let push = Push::of(&env, "https://team.example");
        let asked = |address: &str| push.request(&wake(address, NoticeKind::Ring), 15_000);
        // Whatever isn't on the list has to be public, also behind its name.
        let far = asked("https://push.example.com/up?a=b").unwrap();
        assert!(far.public && !far.listed);
        for listed in ["http://ntfy.home:8080/up", "https://ntfy.example.com/up"] {
            let near = asked(listed).unwrap();
            assert!(near.listed && !near.public, "{listed}");
        }
        assert!(asked("http://postgres:5432/").is_none());
        assert_eq!(far.url, "https://push.example.com/up?a=b");
        assert!(far.headers.contains(&("ttl", "45".into())));
        assert!(far.headers.iter().all(|(name, _)| *name != "authorization"));
        let body: serde_json::Value = serde_json::from_slice(&far.body).unwrap();
        let expected = json!({"serverId": "https://team.example", "channelId": "-",
            "messageId": "w1", "kind": "call"});
        assert_eq!(body, expected);
        for (value, is_on) in [("1", true), ("true", true), ("0", false), ("false", false)] {
            let push = Push::of(&Env::new([(UNIFIED, value)]), "https://team.example");
            let request = push.request(&wake("https://a.example/up", NoticeKind::Message), 0);
            assert_eq!(request.is_some(), is_on, "{value}");
            assert_eq!(push.reaches(Kind::UnifiedPush), is_on);
            assert_eq!(push.is_off(), !is_on);
        }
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
            assert!(allows(&hosts, good), "{good}");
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
            assert!(!allows(&hosts, bad), "{bad}");
        }
        let (hosts, invalid) = Hosts::parse("ntfy.home:8080, http://wrong.home/, a:b,x:99999, ");
        assert_eq!(invalid, ["http://wrong.home/", "a:b", "x:99999"]);
        assert!(allows(&hosts, "http://ntfy.home:8080/up"));
        assert!(!allows(&Hosts::default(), "http://ntfy.home:8080/up"));
    }
}
