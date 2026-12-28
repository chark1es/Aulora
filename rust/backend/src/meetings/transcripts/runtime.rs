//! The program that turns sound into text. This is the only file that knows how
//! to talk to it, so another program needs changes only here and in its own
//! container. The README lists what it has to do.
//!
//! The two sides share a secret, `TRANSCRIBER_TOKEN`. Neither ever sends it to a
//! client.
use crate::{Env, Outbound, Request};
use aulora_api::{Id, transcripts::AudioTicket};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::hmac;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::time::Duration;
use subtle::ConstantTimeEq;

const DEFAULT_URL: &str = "http://transcriber:8787";
const TICKET_SECONDS: i64 = 60;
const KEY_CONTEXT: &[u8] = b"\0aulora-audio-token-v1";

pub(super) struct Runtime<'a> {
    secret: &'a str,
    url: &'a str,
}

/// What a ticket proves: whose voice this is, and which transcript it is for. The
/// order of the fields is part of the shared test vector.
#[derive(Serialize)]
struct Claims<'a> {
    sid: &'a str,
    cid: &'a str,
    sub: &'a str,
    start: i64,
    iat: i64,
    exp: i64,
}

impl<'a> Runtime<'a> {
    /// `None` on a server without a transcriber.
    pub fn of(env: &'a Env) -> Option<Self> {
        let url = env.get("TRANSCRIBER_URL").unwrap_or(DEFAULT_URL);
        Some(Self {
            secret: env.get("TRANSCRIBER_TOKEN")?,
            url: url.trim_end_matches('/'),
        })
    }

    /// Whether a request comes from the program.
    pub fn sent(&self, authorization: &str) -> bool {
        let given = authorization.strip_prefix("Bearer ").unwrap_or_default();
        let digest = |secret: &str| Sha256::digest(secret.as_bytes());
        digest(self.secret).ct_eq(&digest(given)).into()
    }

    /// Opens the stream of one voice, for a minute. `started_at` is in
    /// milliseconds, and times in the transcript count from it.
    pub fn ticket(
        &self,
        transcript: &Id,
        call: &Id,
        speaker: &str,
        started_at: i64,
        now: i64,
    ) -> AudioTicket {
        let issued = now.div_euclid(1000);
        let claims = Claims {
            sid: transcript.as_str(),
            cid: call.as_str(),
            sub: speaker,
            start: started_at,
            iat: issued,
            exp: issued + TICKET_SECONDS,
        };
        let json = serde_json::to_vec(&claims).expect("strings and numbers are JSON");
        let payload = URL_SAFE_NO_PAD.encode(json);
        let mut key = Sha256::new();
        key.update(self.secret.as_bytes());
        key.update(KEY_CONTEXT);
        let key = hmac::Key::new(hmac::HMAC_SHA256, &key.finalize());
        let signature = URL_SAFE_NO_PAD.encode(hmac::sign(&key, payload.as_bytes()));
        AudioTicket {
            token: format!("{payload}.{signature}"),
            expires_at: claims.exp * 1000,
        }
    }

    /// Asks for a model. The program reports later how the download goes.
    pub async fn install(&self, outbound: &Outbound, model: &str) -> Result<(), String> {
        let body = json!({"modelId": model}).to_string();
        let mut request = Request::post(
            format!("{}/admin/model", self.url),
            "application/json",
            body,
        )
        .header("authorization", format!("Bearer {}", self.secret));
        request.timeout = Duration::from_secs(30);
        request.max_reply = 16 * 1024;
        match outbound.send(request).await {
            Ok(reply) if reply.ok() => Ok(()),
            Ok(reply) => Err(format!(
                "The transcriber refused the download with HTTP {}.",
                reply.status
            )),
            Err(_) => Err("The transcription service couldn't be reached.".into()),
        }
    }

    /// What it answers about itself. `None` if it doesn't. This needs no secret, so
    /// it doesn't show whether the two sides have the same one.
    pub async fn health(&self, outbound: &Outbound) -> Option<Health> {
        let mut request = Request::get(format!("{}/health", self.url));
        request.timeout = Duration::from_secs(5);
        request.max_reply = 16 * 1024;
        let reply = outbound.send(request).await.ok()?;
        match reply.ok() {
            true => serde_json::from_slice(&reply.body).ok(),
            false => None,
        }
    }
}

/// The part of the answer that counts. `status` is that of the model.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Health {
    pub status: String,
    #[serde(default)]
    pub model_id: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// The transcriber checks the same file, so that both sides stay together.
    const VECTOR: &str =
        include_str!("../../../../../infra/transcriber/test/fixtures/audio-token-vector.json");

    #[test]
    fn a_ticket_is_what_the_transcriber_expects() {
        let vector: Value = serde_json::from_str(VECTOR).unwrap();
        let claims = &vector["claims"];
        let text = |name: &str| claims[name].as_str().unwrap();
        let env = Env::new([("TRANSCRIBER_TOKEN", vector["secret"].as_str().unwrap())]);
        let ticket = Runtime::of(&env).unwrap().ticket(
            &Id::new(text("sid")).unwrap(),
            &Id::new(text("cid")).unwrap(),
            text("sub"),
            claims["start"].as_i64().unwrap(),
            claims["iat"].as_i64().unwrap() * 1000 + 999,
        );
        assert!(ticket.token == vector["token"].as_str().unwrap());
        assert_eq!(ticket.expires_at, claims["exp"].as_i64().unwrap() * 1000);
    }

    #[test]
    fn only_the_shared_secret_proves_the_transcriber() {
        let env = Env::new([("TRANSCRIBER_TOKEN", "synthetic")]);
        let runtime = Runtime::of(&env).unwrap();
        assert!(runtime.sent("Bearer synthetic"));
        for other in [
            "",
            "synthetic",
            "Bearer ",
            "Bearer synthetic2",
            "bearer synthetic",
        ] {
            assert!(!runtime.sent(other), "{other}");
        }
        assert!(Runtime::of(&Env::default()).is_none());
        assert!(Runtime::of(&Env::new([("TRANSCRIBER_TOKEN", " ")])).is_none());
    }
}
