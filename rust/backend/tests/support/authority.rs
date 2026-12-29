//! A licensing server that signs real answers, or breaks the rules in one way
//! that a test chooses. It also takes the server's mail and answers for a push
//! relay, LiveKit and Vault, so that no test reaches the network.
use aulora_backend::{Clock, HttpClient, Reply, Request, Sending, Unreachable, token_hash};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use ring::{
    rand::SystemRandom,
    signature::{KeyPair, RSA_PKCS1_SHA256, RsaKeyPair},
};
use serde_json::{Value, json};
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicUsize, Ordering},
};
use tokio::sync::Notify;

/// The example key that `ring` publishes with its source, as
/// `src/rsa/signature_rsa_example_private_key.der`. Everybody has it, so it
/// protects nothing. `ring` can't make RSA keys itself.
const EXAMPLE: &[u8] = include_bytes!("ring_example_rsa.der");

pub const LICENSES: &str = "https://licenses.example";
pub const RELAY: &str = "https://push.example";
pub const LIVEKIT: &str = "http://livekit.example:7880";
pub const VAULT: &str = "https://vault.example";
pub const DAY: i64 = 24 * 60 * 60 * 1000;

fn pair() -> RsaKeyPair {
    RsaKeyPair::from_der(EXAMPLE).unwrap()
}

fn der(tag: u8, body: &[u8]) -> Vec<u8> {
    let length = u16::try_from(body.len()).unwrap().to_be_bytes();
    [&[tag, 0x82][..], &length, body].concat()
}

/// The public half, as a file that `AULORA_LICENSE_PUBLIC_KEY` takes.
pub fn public_pem() -> String {
    let rsa = [
        0x30, 0x0d, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01, 0x05, 0x00,
    ];
    let key = [&[0][..], pair().public_key().as_ref()].concat();
    let info = der(0x30, &[&rsa[..], &der(0x03, &key)].concat());
    let text = STANDARD.encode(info);
    format!("-----BEGIN PUBLIC KEY-----\n{text}\n-----END PUBLIC KEY-----\n")
}

pub fn sign(claims: &Value) -> String {
    let part = |value: &Value| URL_SAFE_NO_PAD.encode(value.to_string());
    let message = format!("{}.{}", part(&json!({"alg": "RS256"})), part(claims));
    let pair = pair();
    let mut signature = vec![0; pair.public().modulus_len()];
    pair.sign(
        &RSA_PKCS1_SHA256,
        &SystemRandom::new(),
        message.as_bytes(),
        &mut signature,
    )
    .unwrap();
    format!("{message}.{}", URL_SAFE_NO_PAD.encode(signature))
}

/// Replaces fields. `null` removes one.
pub fn change(target: &mut Value, changes: &Value) {
    for (name, value) in changes.as_object().into_iter().flatten() {
        if value.is_null() {
            target.as_object_mut().unwrap().remove(name);
        } else {
            target[name] = value.clone();
        }
    }
}

/// How it breaks the rules.
#[derive(Clone, Default)]
pub struct Tricks {
    /// Nobody answers.
    pub down: bool,
    /// Nor does the mail relay, which works in every other case.
    pub mail_down: bool,
    /// Every answer has this status.
    pub status: Option<u16>,
    /// Replaces claims of the signed answer. `null` removes one.
    pub claims: Value,
    /// Answers a report with something else than an acceptance.
    pub refuses_reports: bool,
    /// The push relay's own token, if it isn't `synthetic`.
    pub relay_token: Option<String>,
}

/// Lets a test do something while a request is under way.
#[derive(Default)]
pub struct Gate {
    pub arrived: Notify,
    pub open: Notify,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    pub method: String,
    pub url: String,
    pub bearer: Option<String>,
    /// Null if it isn't JSON.
    pub body: Value,
    pub raw: Vec<u8>,
}

#[derive(Default)]
pub struct Authority {
    pub clock: OnceLock<Clock>,
    pub tricks: Mutex<Tricks>,
    pub gate: Mutex<Option<Arc<Gate>>>,
    asked: Mutex<Vec<Asked>>,
    /// How many phones the push relay would have woken.
    pub woken: AtomicUsize,
}

impl Authority {
    pub fn trick(&self, change: impl FnOnce(&mut Tricks)) {
        change(&mut self.tricks.lock().unwrap());
    }

    /// The requests to addresses that end like this, which are then forgotten.
    pub fn take(&self, end: &str) -> Vec<Asked> {
        let mut asked = self.asked.lock().unwrap();
        let (taken, rest) = asked.drain(..).partition(|one| one.url.ends_with(end));
        *asked = rest;
        taken
    }

    fn answer(&self, asked: &Asked) -> Result<Reply, Unreachable> {
        let tricks = self.tricks.lock().unwrap().clone();
        let reply = |status, body: Value| {
            Ok(Reply {
                status,
                location: None,
                body: body.to_string().into_bytes(),
            })
        };
        if asked.url == "https://api.resend.com/emails" {
            if tricks.mail_down {
                return Err(Unreachable);
            }
            return reply(200, json!({"id": "1"}));
        }
        if tricks.down {
            return Err(Unreachable);
        }
        if let Some(status) = tricks.status {
            return reply(status, Value::Null);
        }
        if let Some(path) = asked.url.strip_prefix(RELAY) {
            let (status, body) = self.relay(asked, path, tricks.relay_token.as_deref());
            return reply(status, body);
        }
        if asked.url == format!("{LIVEKIT}/twirp/livekit.RoomService/ListRooms") {
            return reply(200, json!({"rooms": []}));
        }
        if asked.url.starts_with(VAULT) {
            return reply(200, json!({"data": {"plaintext": super::KEY}}));
        }
        match asked.url.strip_prefix(LICENSES) {
            Some("/api/v1/licenses/validate") => {
                let token = sign(&self.claims(asked, &tricks.claims));
                reply(200, json!({ "token": token }))
            }
            Some("/api/v1/licenses/usage") => {
                reply(200, json!({"accepted": !tricks.refuses_reports}))
            }
            _ => reply(404, Value::Null),
        }
    }

    /// Answers as `infra/push-relay/src/server.mjs` does, in the same order.
    fn relay(&self, asked: &Asked, path: &str, token: Option<&str>) -> (u16, Value) {
        if path.split('?').next() != Some("/v1/wake") {
            return (404, json!({"error": "not-found"}));
        }
        if asked.method != "POST" {
            return (405, json!({"error": "method-not-allowed"}));
        }
        if asked.bearer.as_deref() != Some(token.unwrap_or("synthetic")) {
            return (401, json!({"error": "unauthorized"}));
        }
        if serde_json::from_slice::<Value>(&asked.raw).is_err() {
            return (
                400,
                json!({"error": "bad-request", "message": "body is not JSON"}),
            );
        }
        // From here on it would look for a phone.
        self.woken.fetch_add(1, Ordering::SeqCst);
        (202, json!({"accepted": true, "provider": "fake"}))
    }

    fn claims(&self, asked: &Asked, changes: &Value) -> Value {
        let now = self.clock.get().unwrap().now();
        let key = token_hash(asked.bearer.as_deref().unwrap());
        let subject: String = key.iter().map(|byte| format!("{byte:02x}")).collect();
        let mut claims = json!({
            "iss": LICENSES, "sub": subject, "aud": "aulora-license-validation",
            "iat": now / 1000, "exp": now / 1000 + 3600,
            "instanceId": asked.body["instanceId"], "nonce": asked.body["nonce"],
            "valid": true, "reason": "active", "tier": "commercial", "licensee": "Acme",
            "billingModel": "monthly-active-users", "licenseId": "license-1",
            "issuedAt": now - DAY, "expiresAt": now + 90 * DAY, "tags": [], "seats": 0,
        });
        change(&mut claims, changes);
        claims
    }
}

impl HttpClient for Authority {
    fn send(&self, request: Request) -> Sending<'_> {
        let bearer = request.headers.iter().find_map(|(name, value)| {
            let value = value.strip_prefix("Bearer ")?;
            (*name == "authorization").then(|| value.to_owned())
        });
        let asked = Asked {
            method: request.method.to_string(),
            url: request.url,
            bearer,
            body: serde_json::from_slice(&request.body).unwrap_or(Value::Null),
            raw: request.body,
        };
        self.asked.lock().unwrap().push(asked.clone());
        let gate = self.gate.lock().unwrap().take();
        Box::pin(async move {
            if let Some(gate) = gate {
                gate.arrived.notify_one();
                gate.open.notified().await;
            }
            self.answer(&asked)
        })
    }
}
