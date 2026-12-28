//! The media server: tokens, its room service, and the signature of its
//! webhooks. Written for LiveKit 1.14.
use crate::{Env, Error, Outbound, Request, Result, State};
use aulora_api::calls::Rights;
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD as URL},
};
use ring::hmac;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, time::Duration};
use subtle::ConstantTimeEq;

/// The plan allows ten minutes at most. LiveKit accepts a token for one more
/// minute, and remembers a revocation for 11 minutes and 10 seconds.
pub(super) const TOKEN_MS: i64 = 10 * 60 * 1000;
const LEEWAY: i64 = 60;
const TIMEOUT: Duration = Duration::from_secs(5);

/// Holds the secret, so it has no `Debug`.
pub(super) struct LiveKit {
    /// Where this server reaches it.
    api: String,
    /// Where the apps reach it.
    pub url: String,
    key: String,
    secret: String,
    outbound: Outbound,
}

/// Someone whom LiveKit has in a room.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Present {
    pub identity: String,
    state: String,
    kind: String,
    permission: Option<Allowed>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Allowed {
    can_subscribe: bool,
    can_publish: bool,
    can_publish_data: bool,
    can_publish_sources: Vec<String>,
}

impl Present {
    /// An ordinary participant that is still there. Only this server can sign a
    /// token for any other kind, such as a recorder.
    pub fn counts(&self) -> bool {
        self.state != "DISCONNECTED" && matches!(self.kind.as_str(), "" | "STANDARD")
    }

    pub fn has(&self, rights: Rights) -> bool {
        let Some(allowed) = &self.permission else {
            return false;
        };
        let wanted: BTreeSet<String> = sources(rights).map(str::to_uppercase).collect();
        let held: BTreeSet<String> = match allowed.can_publish {
            true => allowed.can_publish_sources.iter().cloned().collect(),
            false => BTreeSet::new(),
        };
        // An empty list would allow every source.
        allowed.can_subscribe
            && !allowed.can_publish_data
            && allowed.can_publish != wanted.is_empty()
            && held == wanted
    }
}

/// As tokens write them. The room service has the same names in capitals.
fn sources(rights: Rights) -> impl Iterator<Item = &'static str> {
    [
        (rights.camera, "camera"),
        (rights.speak, "microphone"),
        (rights.share, "screen_share"),
        (rights.share, "screen_share_audio"),
    ]
    .into_iter()
    .filter_map(|(allowed, name)| allowed.then_some(name))
}

fn settings(env: &Env) -> Option<(&str, &str, &str)> {
    if super::address::missing(env) {
        return None;
    }
    let api = env.get("LIVEKIT_API_URL")?;
    // The apps can't use any other address.
    let public = env.get("LIVEKIT_URL").is_none_or(|url| {
        let url = url.to_ascii_lowercase();
        url.starts_with("wss://") || url.starts_with("ws://")
    });
    let found = (
        api.trim_end_matches('/'),
        env.get("LIVEKIT_API_KEY")?,
        env.get("LIVEKIT_API_SECRET")?,
    );
    public.then_some(found)
}

/// Without a media server that apps can reach there are no calls.
pub(super) fn configured(env: &Env) -> bool {
    settings(env).is_some()
}

fn sign(secret: &str, claims: &Value) -> String {
    let head = URL.encode(r#"{"alg":"HS256","typ":"JWT"}"#);
    let signed = format!("{head}.{}", URL.encode(claims.to_string()));
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let tag = hmac::sign(&key, signed.as_bytes());
    format!("{signed}.{}", URL.encode(tag))
}

/// The claims of a token that this key signed and that is valid now.
fn verify(key: &str, secret: &str, token: &str, now: i64) -> Option<Value> {
    let (signed, tag) = token.rsplit_once('.')?;
    let (head, claims) = signed.split_once('.')?;
    let checker = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    hmac::verify(&checker, signed.as_bytes(), &URL.decode(tag).ok()?).ok()?;
    let head: Value = serde_json::from_slice(&URL.decode(head).ok()?).ok()?;
    let claims: Value = serde_json::from_slice(&URL.decode(claims).ok()?).ok()?;
    let valid = head["alg"] == "HS256"
        && claims["iss"] == key
        && claims["exp"].as_i64()? + LEEWAY > now / 1000
        && claims["nbf"].as_i64().unwrap_or(0) - LEEWAY <= now / 1000;
    valid.then_some(claims)
}

impl LiveKit {
    pub fn of(state: &State) -> Option<Self> {
        let (api, key, secret) = settings(state.env())?;
        let origin = &state.settings().origin;
        let url = match state.env().get("LIVEKIT_URL") {
            Some(url) => url.trim_end_matches('/').to_owned(),
            // `https` becomes `wss`, and on localhost `http` becomes `ws`.
            None => format!("{}/livekit", origin.replacen("http", "ws", 1)),
        };
        Some(Self {
            api: api.into(),
            url,
            key: key.into(),
            secret: secret.into(),
            outbound: state.outbound().clone(),
        })
    }

    /// The way into one room for one seat. `now` has to be read before the
    /// access check: a later revocation then always counts for this token.
    pub fn token(&self, room: &str, identity: &str, rights: Rights, now: i64) -> String {
        let sources: Vec<&str> = sources(rights).collect();
        let mut video = json!({
            "room": room,
            "roomJoin": true,
            "canSubscribe": true,
            "canPublish": !sources.is_empty(),
            "canPublishData": false,
            "canUpdateOwnMetadata": false,
        });
        if !sources.is_empty() {
            video["canPublishSources"] = json!(sources);
        }
        let claims = json!({
            "iss": self.key,
            "sub": identity,
            "nbf": now / 1000,
            "exp": (now + TOKEN_MS) / 1000,
            "video": video,
        });
        sign(&self.secret, &claims)
    }

    /// Whether LiveKit signed this webhook with our key, for exactly this body.
    pub fn signed(&self, authorization: &str, body: &[u8], now: i64) -> bool {
        let token = authorization
            .strip_prefix("Bearer ")
            .unwrap_or(authorization);
        let Some(claims) = verify(&self.key, &self.secret, token, now) else {
            return false;
        };
        let digest = STANDARD.encode(Sha256::digest(body));
        claims["sha256"]
            .as_str()
            .is_some_and(|sha| sha.as_bytes().ct_eq(digest.as_bytes()).into())
    }

    /// `None` if the room or the participant isn't there. The token is good for
    /// this one kind of request, for a minute.
    async fn ask(
        &self,
        method: &str,
        grant: Value,
        body: Value,
        now: i64,
    ) -> Result<Option<Value>> {
        let token = sign(
            &self.secret,
            &json!({
                "iss": self.key, "nbf": now / 1000, "exp": now / 1000 + 60, "video": grant,
            }),
        );
        let url = format!("{}/twirp/livekit.RoomService/{method}", self.api);
        let mut request = Request::post(url, "application/json", body.to_string())
            .header("authorization", format!("Bearer {token}"));
        request.timeout = TIMEOUT;
        let failed = |what: String| Error::Internal(anyhow::anyhow!("LiveKit {method}: {what}"));
        let reply = self
            .outbound
            .send(request)
            .await
            .map_err(|_| failed("no answer".into()))?;
        let answer = serde_json::from_slice::<Value>(&reply.body).ok();
        if reply.ok() {
            return Ok(Some(answer.unwrap_or_default()));
        }
        // A wrong address is a 404 too, and must not look like an empty room.
        if reply.status == 404 && answer.is_some_and(|answer| answer["code"] == "not_found") {
            return Ok(None);
        }
        Err(failed(format!("HTTP {}", reply.status)))
    }

    fn admin(room: &str) -> Value {
        json!({"room": room, "roomAdmin": true})
    }

    pub async fn rooms(&self, now: i64) -> Result<Vec<String>> {
        let answer = self.ask("ListRooms", json!({"roomList": true}), json!({}), now);
        let answer = answer.await?.unwrap_or_default();
        let rooms = answer["rooms"].as_array().into_iter().flatten();
        Ok(rooms
            .filter_map(|room| room["name"].as_str().map(str::to_owned))
            .collect())
    }

    /// An empty list for a room that isn't there.
    pub async fn present(&self, room: &str, now: i64) -> Result<Vec<Present>> {
        let body = json!({"room": room});
        let answer = self.ask("ListParticipants", Self::admin(room), body, now);
        let mut answer = answer.await?.unwrap_or_default();
        match answer.get_mut("participants").map(Value::take) {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(list) => Ok(serde_json::from_value(list)?),
        }
    }

    /// Puts someone out and refuses every token that they have, also if they
    /// aren't connected now.
    pub async fn remove(&self, room: &str, identity: &str, now: i64) -> Result<()> {
        // LiveKit refuses tokens whose start lies before this. Without the extra
        // second, one from this same second would still work.
        let body = json!({
            "room": room, "identity": identity, "revoke_token_ts": now / 1000 + 1,
        });
        let first = self.ask("RemoveParticipant", Self::admin(room), body.clone(), now);
        if first.await?.is_none() {
            // The room closed in between, and then LiveKit noted no revocation.
            // It also says this each time if it has them turned off.
            self.ask("RemoveParticipant", Self::admin(room), body, now)
                .await?;
        }
        Ok(())
    }

    /// Changes what a connected participant may send. LiveKit ends the tracks
    /// that are no longer allowed.
    pub async fn permit(&self, room: &str, identity: &str, rights: Rights, now: i64) -> Result<()> {
        let sources: Vec<String> = sources(rights).map(str::to_uppercase).collect();
        let body = json!({
            "room": room,
            "identity": identity,
            "permission": {
                "can_subscribe": true,
                "can_publish": !sources.is_empty(),
                "can_publish_data": false,
                "can_publish_sources": sources,
                "can_update_metadata": false,
            },
        });
        // Whoever left in between gets the new rights with their next token.
        self.ask("UpdateParticipant", Self::admin(room), body, now)
            .await?;
        Ok(())
    }

    pub async fn close(&self, room: &str, now: i64) -> Result<()> {
        let grant = json!({"roomCreate": true});
        self.ask("DeleteRoom", grant, json!({"room": room}), now)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    fn livekit() -> LiveKit {
        LiveKit {
            api: "http://livekit.example".into(),
            url: "wss://calls.example".into(),
            key: "key".into(),
            secret: "fixture".into(),
            outbound: Outbound::system(),
        }
    }

    fn rights(speak: bool, camera: bool, share: bool) -> Rights {
        Rights {
            speak,
            camera,
            share,
        }
    }

    #[test]
    fn a_token_names_one_seat_and_room_and_only_what_it_may_send() {
        let read = |rights| {
            let token = livekit().token("room", "mira#1", rights, NOW);
            verify("key", "fixture", &token, NOW).unwrap()
        };
        let claims = read(rights(true, false, true));
        assert_eq!(
            claims,
            json!({
                "iss": "key", "sub": "mira#1", "nbf": NOW / 1000, "exp": NOW / 1000 + 600,
                "video": {
                    "room": "room", "roomJoin": true, "canSubscribe": true, "canPublish": true,
                    "canPublishData": false, "canUpdateOwnMetadata": false,
                    "canPublishSources": ["microphone", "screen_share", "screen_share_audio"],
                },
            })
        );
        // LiveKit reads an empty list as everything.
        let silent = read(Rights::default());
        assert_eq!(silent["video"]["canPublish"], false);
        assert_eq!(silent["video"].get("canPublishSources"), None);
    }

    #[test]
    fn a_webhook_needs_our_key_this_body_and_a_fresh_signature() {
        let livekit = livekit();
        let body = br#"{"event":"room_started"}"#;
        let claims = json!({
            "iss": "key", "nbf": NOW / 1000, "exp": NOW / 1000 + 300,
            "sha256": STANDARD.encode(Sha256::digest(body)),
        });
        let with = |name: &str, value: Value| {
            let mut claims = claims.clone();
            claims[name] = value;
            sign("fixture", &claims)
        };
        let good = sign("fixture", &claims);
        assert!(livekit.signed(&good, body, NOW));
        assert!(livekit.signed(&format!("Bearer {good}"), body, NOW));
        assert!(!livekit.signed(&good, b"{}", NOW));
        assert!(!livekit.signed(&good, body, NOW + 360_000));
        assert!(!livekit.signed(&good, body, NOW - 61_000));
        assert!(!livekit.signed(&sign("other", &claims), body, NOW));
        assert!(!livekit.signed(&with("iss", json!("other")), body, NOW));
        assert!(!livekit.signed(&with("sha256", Value::Null), body, NOW));
        assert!(!livekit.signed(&with("exp", Value::Null), body, NOW));
        for junk in ["", ".", "..", "a.b.c", "Bearer "] {
            assert!(!livekit.signed(junk, body, NOW), "{junk}");
        }
        // The header says that nothing was signed.
        let head = URL.encode(r#"{"alg":"none"}"#);
        let unsigned = format!("{head}.{}.", URL.encode(claims.to_string()));
        assert!(!livekit.signed(&unsigned, body, NOW));
    }

    #[test]
    fn differences_from_the_wanted_rights_are_seen() {
        let present = |permission: Value| -> Present {
            serde_json::from_value(json!({"identity": "mira#1", "permission": permission})).unwrap()
        };
        let both = json!({
            "can_subscribe": true, "can_publish": true,
            "can_publish_sources": ["MICROPHONE", "CAMERA"],
        });
        assert!(present(both.clone()).has(rights(true, true, false)));
        assert!(!present(both.clone()).has(rights(true, false, false)));
        assert!(!present(both).has(rights(true, true, true)));
        let none = json!({"can_subscribe": true, "can_publish": false});
        assert!(present(none).has(Rights::default()));
        let all = json!({"can_subscribe": true, "can_publish": true});
        assert!(!present(all.clone()).has(rights(true, true, true)));
        assert!(!present(all).has(Rights::default()));
        assert!(!present(Value::Null).has(Rights::default()));
    }

    #[test]
    fn calls_need_every_setting_and_a_socket_address() {
        let env = Env::new([
            ("LIVEKIT_API_URL", "http://livekit:7880"),
            ("LIVEKIT_API_KEY", "key"),
            ("LIVEKIT_API_SECRET", "fixture"),
            ("NODE_IP", "203.0.113.7"),
        ]);
        assert!(configured(&env));
        assert!(configured(&env.with("LIVEKIT_URL", "wss://calls.example")));
        assert!(!configured(
            &env.with("LIVEKIT_URL", "https://calls.example")
        ));
        for name in [
            "LIVEKIT_API_URL",
            "LIVEKIT_API_KEY",
            "LIVEKIT_API_SECRET",
            "NODE_IP",
        ] {
            assert!(!configured(&env.with(name, "")), "{name}");
        }
    }
}
