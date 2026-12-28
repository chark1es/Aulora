//! Whether apps can reach the address that LiveKit gives them. If they can't, a call
//! connects and stays silent, so there are none at all until it is right.
use crate::{Ctx, Env, Result, State};
use serde_json::json;
use std::sync::{PoisonError, RwLock};

/// What an operator reads where nobody has said the address. The container of LiveKit
/// says the same, in both Compose files.
const MISSING: &str = "calls are off, because this server doesn't know the address at which apps \
    reach it. To turn them on, add NODE_IP=<public IPv4 address> to .env, or to the variables in \
    Coolify, and deploy again. 7881/tcp and 7882/udp have to lead to this machine";

/// The bundled LiveKit doesn't start without an address. One that runs elsewhere has
/// settings of its own, and is asked.
pub(crate) fn missing(env: &Env) -> bool {
    let api = env.get("LIVEKIT_API_URL").unwrap_or_default();
    let host = api.split_once("://").map_or(api, |(_, rest)| rest);
    let bundled = host.split([':', '/']).next() == Some("livekit");
    let known = |name: &str| env.get(name).is_some_and(|value| !value.trim().is_empty());
    bundled && !known("NODE_IP") && !known("LIVEKIT_STUN_SERVERS")
}

/// What LiveKit said when this process asked it.
#[derive(Default)]
pub(crate) struct Address(RwLock<Option<String>>);

impl Address {
    fn wrong(&self) -> Option<String> {
        let known = self.0.read().unwrap_or_else(PoisonError::into_inner);
        known.clone()
    }

    pub(crate) fn is_right(&self) -> bool {
        self.wrong().is_none()
    }
}

/// Why there are no calls although LiveKit is set up, for operators and owners.
pub(crate) fn why_none(state: &State) -> Option<String> {
    if missing(state.env()) {
        return Some(MISSING.into());
    }
    state.call_address().wrong()
}

/// Turns calls off for a reason, or on again. Every app hears of it, and running calls
/// end as they do when an owner turns calls off.
pub(crate) async fn judge(state: &State, wrong: Option<String>) -> Result<()> {
    let known = &state.call_address().0;
    let old = {
        let mut known = known.write().unwrap_or_else(PoisonError::into_inner);
        std::mem::replace(&mut *known, wrong.clone())
    };
    if old == wrong {
        return Ok(());
    }
    match wrong {
        Some(why) => eprintln!("warning: calls are off: {why}"),
        None => println!("LiveKit names a right address now, so calls are on"),
    }
    let mut ctx = Ctx::begin(state, None).await?;
    ctx.emit(super::CALLS, "calls", json!({}));
    ctx.commit().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{modules, support::server_with};

    #[test]
    fn only_the_bundled_livekit_needs_an_address_here() {
        let env = |api: &str| Env::new([("LIVEKIT_API_URL", api)]);
        for api in [
            "http://livekit:7880",
            "http://livekit",
            "http://livekit:7880/",
        ] {
            assert!(missing(&env(api)), "{api}");
            for (name, value) in [
                ("NODE_IP", "203.0.113.7"),
                ("LIVEKIT_STUN_SERVERS", "stun.example.com:3478"),
            ] {
                assert!(!missing(&env(api).with(name, value)), "{name}");
                assert!(missing(&env(api).with(name, " ")), "{name}");
            }
        }
        for api in ["https://livekit.example.com", "http://media:7880", ""] {
            assert!(!missing(&env(api)), "{api}");
        }
    }

    #[test]
    fn the_container_says_the_same() {
        for file in [
            include_str!("../../../deploy/compose.yaml"),
            include_str!("../../../deploy/compose.coolify.yaml"),
        ] {
            assert!(file.contains("NODE_IP=<public IPv4 address>"));
        }
        assert!(MISSING.contains("NODE_IP=<public IPv4 address>"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn calls_are_offered_only_with_a_right_address() {
        let started = server_with(modules(), |settings| {
            for (name, value) in [
                ("LIVEKIT_API_URL", "http://media:7880"),
                ("LIVEKIT_API_KEY", "synthetic"),
                ("LIVEKIT_API_SECRET", "synthetic"),
            ] {
                settings.env = settings.env.with(name, value);
            }
        });
        let Some(server) = started.await else {
            return;
        };
        let offered = async || {
            let url = format!("http://{}/v2/config", server.address);
            let config = reqwest::get(url).await.unwrap().text().await.unwrap();
            config.contains(r#""calls""#)
        };
        let told = async || {
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM stream_events WHERE stream = 'calls' AND kind = 'calls'",
            )
            .fetch_one(server.state.pool())
            .await
            .unwrap()
        };
        assert!(offered().await);
        let before = told().await;
        for _ in 0..2 {
            judge(&server.state, Some("why".into())).await.unwrap();
            assert!(!offered().await);
            assert_eq!(why_none(&server.state).as_deref(), Some("why"));
        }
        // Only a change is news.
        assert_eq!(told().await, before + 1);
        judge(&server.state, None).await.unwrap();
        assert!(offered().await && why_none(&server.state).is_none());
        assert_eq!(told().await, before + 2);
        server.close().await;
    }
}
