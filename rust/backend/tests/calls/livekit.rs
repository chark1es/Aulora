//! LiveKit 1.14 as the server and the apps see it, without media. It checks each
//! token the way `pkg/service/auth.go` does, and keeps revocations as
//! `pkg/service/roomservice.go` does.
use aulora_backend::{HttpClient, Reply, Request, Sending, Unreachable};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD as URL},
};
use ring::hmac;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicI64, Ordering},
    },
};

pub const API: &str = "http://livekit.example:7880";
pub const KEY: &str = "fixture";
/// Public test material.
pub const SECRET: &str = "fixture-for-tests-only-0123456789";
const LEEWAY: i64 = 60;

pub fn sign(secret: &str, claims: &Value) -> String {
    let head = URL.encode(r#"{"alg":"HS256","typ":"JWT"}"#);
    let signed = format!("{head}.{}", URL.encode(claims.to_string()));
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let tag = hmac::sign(&key, signed.as_bytes());
    format!("{signed}.{}", URL.encode(tag))
}

/// The claims, without any check.
pub fn claims(token: &str) -> Value {
    let part = token.split('.').nth(1).unwrap();
    serde_json::from_slice(&URL.decode(part).unwrap()).unwrap()
}

/// What LiveKit sends with a webhook.
pub fn signature(secret: &str, body: &str, now: i64) -> String {
    let digest = STANDARD.encode(Sha256::digest(body.as_bytes()));
    let claims = json!({
        "iss": KEY, "nbf": now / 1000, "exp": now / 1000 + 300, "sha256": digest,
    });
    sign(secret, &claims)
}

#[derive(Default)]
struct State {
    /// The permission of everyone in each room.
    rooms: BTreeMap<String, BTreeMap<String, Value>>,
    revoked: BTreeMap<(String, String), i64>,
    /// Method and body of every request that it took.
    requests: Vec<(String, Value)>,
    down: bool,
    /// Methods that fail while everything else works.
    broken: Vec<String>,
    /// Has `token_revocation` off, as LiveKit has by default.
    forgetful: bool,
    /// What tests call an identity, such as `mira#1`.
    names: BTreeMap<String, String>,
}

impl State {
    fn name(&self, identity: &str) -> String {
        let name = self.names.get(identity).cloned();
        name.unwrap_or_else(|| identity.into())
    }
}

#[derive(Default)]
pub struct LiveKit {
    state: Mutex<State>,
    clock: Mutex<Arc<AtomicI64>>,
}

impl LiveKit {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
    pub fn follow(&self, clock: Arc<AtomicI64>) {
        *self.clock.lock().unwrap() = clock;
    }
    fn now(&self) -> i64 {
        self.clock.lock().unwrap().load(Ordering::SeqCst) / 1000
    }

    fn verify(&self, state: &State, token: &str) -> Option<Value> {
        let claims = claims(token);
        let now = self.now();
        let valid = sign(SECRET, &claims) == token
            && claims["iss"] == KEY
            && claims["exp"].as_i64()? + LEEWAY > now
            && claims["nbf"].as_i64()? - LEEWAY <= now;
        let seat = (
            claims["video"]["room"].as_str().unwrap_or("").to_owned(),
            claims["sub"].as_str().unwrap_or("").to_owned(),
        );
        // Only participants have an identity, and only they can be revoked.
        let revoked = !seat.1.is_empty()
            && state
                .revoked
                .get(&seat)
                .is_some_and(|before| *before > claims["nbf"].as_i64().unwrap_or(0));
        (valid && !revoked).then_some(claims)
    }

    /// An app connects. Returns whether it got in.
    pub fn connect(&self, token: &str) -> bool {
        let mut state = self.state();
        let Some(claims) = self.verify(&state, token) else {
            return false;
        };
        let video = &claims["video"];
        assert_eq!(video["roomJoin"], true);
        let sources: Vec<String> = video["canPublishSources"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|source| source.as_str().unwrap().to_uppercase())
            .collect();
        let permission = json!({
            "can_subscribe": video["canSubscribe"], "can_publish": video["canPublish"],
            "can_publish_data": video["canPublishData"], "can_publish_sources": sources,
        });
        let room = video["room"].as_str().unwrap().to_owned();
        let identity = claims["sub"].as_str().unwrap().to_owned();
        let people = state.rooms.entry(room).or_default();
        people.insert(identity, permission);
        true
    }

    /// Real identities say nothing about the person, so tests name them.
    pub fn name(&self, token: &str, name: String) {
        let identity = claims(token)["sub"].as_str().unwrap().to_owned();
        self.state().names.insert(identity, name);
    }

    /// Someone's app crashed, or their network is gone.
    pub fn lose(&self, name: &str) {
        let mut state = self.state();
        let State { rooms, names, .. } = &mut *state;
        for people in rooms.values_mut() {
            people.retain(|identity, _| names.get(identity).is_none_or(|known| known != name));
        }
    }

    /// Everything that it knew was in memory.
    pub fn restart(&self) {
        let mut state = self.state();
        state.rooms.clear();
        state.revoked.clear();
    }

    pub fn open(&self, room: &str) {
        self.state().rooms.entry(room.into()).or_default();
    }
    pub fn set_down(&self, down: bool) {
        self.state().down = down;
    }
    /// These methods fail from now on, and all others work.
    pub fn set_broken(&self, methods: &[&str]) {
        self.state().broken = methods.iter().map(ToString::to_string).collect();
    }
    pub fn set_forgetful(&self, forgetful: bool) {
        self.state().forgetful = forgetful;
    }

    pub fn rooms(&self) -> Vec<String> {
        self.state().rooms.keys().cloned().collect()
    }
    /// Everyone in any room.
    pub fn people(&self) -> Vec<String> {
        let state = self.state();
        let identities = state.rooms.values().flat_map(BTreeMap::keys);
        let mut names: Vec<String> = identities.map(|identity| state.name(identity)).collect();
        names.sort();
        names
    }
    /// What someone may publish, if they are connected.
    pub fn sources(&self, name: &str) -> Option<Value> {
        let state = self.state();
        let mut found = state.rooms.values().flatten();
        found
            .find(|(identity, _)| state.name(identity) == name)
            .map(|(_, permission)| permission["can_publish_sources"].clone())
    }
    pub fn count(&self, method: &str) -> usize {
        let state = self.state();
        state.requests.iter().filter(|r| r.0 == method).count()
    }

    fn answer(&self, request: &Request) -> Result<(u16, Value), Unreachable> {
        let mut state = self.state();
        if state.down {
            return Err(Unreachable);
        }
        let start = format!("{API}/twirp/livekit.RoomService/");
        let method = request.url.strip_prefix(&start).ok_or(Unreachable)?;
        let (_, token) = request
            .headers
            .iter()
            .find(|(name, _)| *name == "authorization")
            .unwrap();
        let token = token.strip_prefix("Bearer ").unwrap();
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let claims = self.verify(&state, token);
        let video = claims.map_or(Value::Null, |claims| claims["video"].clone());
        let allowed = match method {
            "ListRooms" => video["roomList"] == true,
            "DeleteRoom" => video["roomCreate"] == true,
            _ => video["roomAdmin"] == true && video["room"] == body["room"],
        };
        if !allowed {
            return Ok((401, json!({"code": "unauthenticated"})));
        }
        state.requests.push((method.into(), body.clone()));
        if state.broken.iter().any(|broken| broken == method) {
            return Ok((500, json!({"code": "internal"})));
        }
        let missing = (404, json!({"code": "not_found"}));
        let room = body["room"].as_str().unwrap_or("").to_owned();
        let identity = body["identity"].as_str().unwrap_or("").to_owned();
        Ok(match method {
            "ListRooms" => {
                let rooms: Vec<Value> = state
                    .rooms
                    .keys()
                    .map(|name| json!({"name": name, "num_participants": 0}))
                    .collect();
                (200, json!({"rooms": rooms}))
            }
            "DeleteRoom" => match state.rooms.remove(&room) {
                Some(_) => (200, json!({})),
                None => missing,
            },
            "ListParticipants" => {
                let people: Vec<Value> = state
                    .rooms
                    .get(&room)
                    .into_iter()
                    .flatten()
                    .map(|(identity, permission)| {
                        json!({
                            "identity": identity, "state": "ACTIVE", "kind": "STANDARD",
                            "permission": permission, "joined_at": "1",
                        })
                    })
                    .collect();
                (200, json!({"participants": people}))
            }
            "RemoveParticipant" => {
                let before = body["revoke_token_ts"].as_i64().unwrap();
                assert!((before - self.now()).abs() <= 60);
                let there = state
                    .rooms
                    .get_mut(&room)
                    .and_then(|people| people.remove(&identity));
                if state.forgetful {
                    if there.is_none() {
                        return Ok(missing);
                    }
                } else {
                    state.revoked.insert((room, identity), before);
                }
                (200, json!({}))
            }
            "UpdateParticipant" => {
                let found = state
                    .rooms
                    .get_mut(&room)
                    .and_then(|people| people.get_mut(&identity));
                let Some(permission) = found else {
                    return Ok(missing);
                };
                *permission = body["permission"].clone();
                if !state.forgetful {
                    // Tokens from the last minute stay good.
                    let before = self.now() - LEEWAY;
                    let revoked = state.revoked.entry((room, identity)).or_insert(before);
                    *revoked = before.max(*revoked);
                }
                (200, json!({}))
            }
            _ => (404, json!({"code": "bad_route"})),
        })
    }
}

/// The HTTP client of the server under test.
pub struct Net(pub Arc<LiveKit>);

impl HttpClient for Net {
    fn send(&self, request: Request) -> Sending<'_> {
        let answer = self.0.answer(&request);
        Box::pin(async move {
            let (status, body) = answer?;
            Ok(Reply {
                status,
                location: None,
                body: body.to_string().into_bytes(),
            })
        })
    }
}
