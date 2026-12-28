//! The two secrets that a client gets: a token for its LiveKit room, and a
//! sign-in for the relay. Both are answers of queries, because the server keeps
//! the answers of commands.
use super::{
    livekit::{LiveKit, TOKEN_MS},
    store::{self, Seat, Who},
};
use crate::{Answer, Env, Result, State, View, access, administration};
use aulora_api::calls::{GetGrant, GetRelay, Grant, Granted, Relay};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::hmac;
use sqlx::PgConnection;

impl Answer for GetGrant {
    async fn run(self, view: &mut View) -> Result<Granted> {
        let (state, caller, now) = (view.state.clone(), view.caller.clone(), view.now);
        let db = view.db();
        // The seat first. Whoever has none learns nothing about the call.
        let seat = store::seat_of(db, &caller.user).await?;
        let Some(seat) = seat.filter(|seat| seat.call == self.call) else {
            return Ok(Granted::Gone);
        };
        if seat.generation != self.generation
            || seat.session.as_deref() != Some(caller.session.as_str())
        {
            return Ok(Granted::Taken);
        }
        grant(&state, db, &seat, now).await
    }
}

/// The way in for a seat, after checking whose it is. `now` has to be read before
/// the snapshot of `db`. A change that isn't in it comes later, and its eviction
/// then refuses this token too.
pub(super) async fn grant(
    state: &State,
    db: &mut PgConnection,
    seat: &Seat,
    now: i64,
) -> Result<Granted> {
    let call = store::find(db, &seat.call).await?;
    let Some(call) = call.filter(|call| !call.over()) else {
        return Ok(Granted::Gone);
    };
    let settings = access::settings(db).await?;
    let Some(livekit) = LiveKit::of(state) else {
        return Ok(Granted::Off);
    };
    if !store::available(state, &settings, call.kind) {
        return Ok(Granted::Off);
    }
    let rights = store::rights(state, db, &call, Who::of(seat), now).await?;
    let token = livekit.token(&call.room, &seat.identity(), rights, now);
    Ok(Granted::Grant {
        grant: Grant {
            url: livekit.url,
            token,
            generation: seat.generation,
            room: call.room_generation,
            expires_at: now + TOKEN_MS,
            server_now: now,
            rights,
        },
    })
}

/// A sign-in for the relay under this name. `None` without a relay.
pub(super) async fn relay_for(
    state: &State,
    db: &mut PgConnection,
    name: &str,
    now: i64,
) -> Result<Option<Relay>> {
    let env = administration::environment(state, db).await?;
    let Some((urls, secret, ttl_seconds)) = relay(&env) else {
        return Ok(None);
    };
    let expires_at = now / 1000 + ttl_seconds;
    let (username, credential) = sign_in(secret, name, expires_at);
    Ok(Some(Relay {
        urls,
        username,
        credential,
        ttl_seconds,
        expires_at,
    }))
}

/// The relay's settings, as in 1.x: addresses, the shared secret and how long a
/// sign-in works. `None` unless all of them can be used.
fn relay(env: &Env) -> Option<(Vec<String>, &str, i64)> {
    let secret = env.get("TURN_SECRET").filter(|secret| secret.len() >= 16)?;
    let urls: Vec<String> = env
        .get("TURN_URLS")?
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|url| !url.is_empty())
        .map(str::to_owned)
        .collect();
    let valid = |url: &String| {
        let url = url.to_ascii_lowercase();
        let rest = url.strip_prefix("turn:").or(url.strip_prefix("turns:"));
        rest.is_some_and(|rest| !rest.is_empty())
    };
    if urls.is_empty() || !urls.iter().all(valid) {
        return None;
    }
    let ttl = env
        .get("TURN_TTL_SECONDS")
        .and_then(|ttl| ttl.parse().ok())
        .filter(|ttl| (60..=86_400).contains(ttl))
        .unwrap_or(3_600);
    Some((urls, secret, ttl))
}

/// What coturn expects with `use-auth-secret`: the end of the sign-in and the
/// user as the name, and its HMAC-SHA1 as the password.
fn sign_in(secret: &str, user: &str, expires_at: i64) -> (String, String) {
    let username = format!("{expires_at}:{user}");
    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, secret.as_bytes());
    let credential = STANDARD.encode(hmac::sign(&key, username.as_bytes()));
    (username, credential)
}

impl Answer for GetRelay {
    async fn run(self, view: &mut View) -> Result<Option<Relay>> {
        access::browse(view).await?;
        let (state, now) = (view.state.clone(), view.now);
        let name = view.caller.user.to_string();
        relay_for(&state, view.db(), &name, now).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "fixture-not-secret";

    fn env(pairs: &[(&str, &str)]) -> Env {
        Env::new(pairs.iter().map(|(k, v)| (*k, *v)))
    }

    #[test]
    fn a_relay_needs_addresses_and_a_long_secret() {
        assert!(relay(&env(&[("TURN_URLS", "turn:a")])).is_none());
        assert!(relay(&env(&[("TURN_SECRET", SECRET)])).is_none());
        assert!(relay(&env(&[("TURN_URLS", "turn:a"), ("TURN_SECRET", "short")])).is_none());
        for bad in ["stun:a", "https://a", "turn:", "turn:a, http://b"] {
            let env = env(&[("TURN_URLS", bad), ("TURN_SECRET", SECRET)]);
            assert!(relay(&env).is_none(), "{bad}");
        }
        let good = env(&[
            ("TURN_URLS", "turn:a:3478, TURNS:b\n turn:c?transport=tcp"),
            ("TURN_SECRET", SECRET),
        ]);
        let (urls, _, ttl) = relay(&good).unwrap();
        assert_eq!(urls, ["turn:a:3478", "TURNS:b", "turn:c?transport=tcp"]);
        assert_eq!(ttl, 3600);
        for (text, seconds) in [("600", 600), ("59", 3600), ("86401", 3600), ("x", 3600)] {
            let (_, _, ttl) = relay(&good.with("TURN_TTL_SECONDS", text)).unwrap();
            assert_eq!(ttl, seconds, "{text}");
        }
    }

    #[test]
    fn the_password_is_the_one_that_coturn_computes() {
        let (username, credential) = sign_in(SECRET, "mira", 1_800_003_600);
        assert_eq!(username, "1800003600:mira");
        // From Python's hmac module.
        let password = STANDARD.decode(credential).unwrap();
        assert_eq!(password.len(), 20);
        assert_eq!(password[..8], [170, 231, 81, 128, 146, 219, 114, 120]);
    }
}
