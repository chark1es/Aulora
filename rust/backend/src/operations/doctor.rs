//! Checks everything that a server depends on and says in plain words what is
//! wrong and what to do.
use super::{backup, store::Store};
use crate::{Env, Outbound, Request, State, administration, mail};
use aulora_crypto::KeyState;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::hmac;
use serde::Serialize;
use std::{net::SocketAddr, time::Duration};
use tokio::net::UdpSocket;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Level {
    Ok,
    /// Works, and shouldn't stay like this.
    Warning,
    Broken,
    /// Not set up, and optional.
    Off,
}

#[derive(Debug, Serialize)]
pub(crate) struct Finding {
    pub what: &'static str,
    pub level: Level,
    pub detail: String,
}

fn finding(what: &'static str, level: Level, detail: impl Into<String>) -> Finding {
    Finding {
        what,
        level,
        detail: detail.into(),
    }
}

pub(crate) async fn examine(state: &State) -> Vec<Finding> {
    // A held server still has to find out what works, so this uses the real
    // network. It sends nothing that has an effect.
    let outbound = match state.held() {
        Some(_) => Outbound::system(),
        None => state.outbound().clone(),
    };
    let env = environment(state).await;
    let (stored, relayed, livekit, turn) = tokio::join!(
        storage(state),
        push(state, &env, &outbound),
        calls(state, &outbound),
        relay(&env),
    );
    let mut findings = vec![version(state)];
    findings.extend(database(state).await);
    findings.extend(encryption(state));
    findings.push(queue(state).await);
    findings.push(stored);
    findings.push(smtp(state).await);
    findings.extend([relayed, livekit, turn]);
    findings.push(backups(state).await);
    findings
}

/// With what owners changed. Without a database it's what the deployment set.
async fn environment(state: &State) -> Env {
    let env = async {
        let mut db = state.pool().acquire().await?;
        administration::environment(state, &mut db).await
    };
    env.await.unwrap_or_else(|_| state.env().clone())
}

fn version(state: &State) -> Finding {
    let settings = state.settings();
    let what = format!("Aulora {} at {}", settings.version, settings.origin);
    match state.held() {
        None => finding("server", Level::Ok, what),
        Some(reason) => finding(
            "server",
            Level::Warning,
            format!(
                "{what}. It sends nothing to the outside, because {reason}. Check it, then run \
                 `aulora go-live` and restart it"
            ),
        ),
    }
}

async fn database(state: &State) -> Vec<Finding> {
    let facts = sqlx::query_as::<_, (String, i64, i64)>(
        "SELECT current_setting('server_version'), (SELECT count(*) FROM _sqlx_migrations),
            (SELECT max(version) FROM _sqlx_migrations)",
    )
    .fetch_one(state.pool())
    .await;
    let mut findings = vec![match facts {
        Ok((version, count, newest)) => finding(
            "database",
            Level::Ok,
            format!("Postgres {version}, {count} migrations, the newest is {newest}"),
        ),
        Err(_) => finding(
            "database",
            Level::Broken,
            "Postgres didn't answer. Check that it runs and has free disk space",
        ),
    }];
    findings.push(match crate::roles::check(state.pool()).await {
        Ok(()) => finding(
            "database roles",
            Level::Ok,
            "the server can't change tables or the guard of second factors",
        ),
        Err(_) => finding(
            "database roles",
            Level::Broken,
            "the server owns its tables, so nothing protects second factors from it. Run the \
             setup service and give the server the address of the serving role",
        ),
    });
    findings
}

fn encryption(state: &State) -> Vec<Finding> {
    let active = state.keys().active_version();
    let describe = |key: aulora_crypto::Readiness| {
        let role = if active.as_ref() == Some(&key.version) {
            "active"
        } else {
            "older"
        };
        let name = format!(
            "{role} version {} from {}",
            key.version,
            key.provider.as_str()
        );
        match key.state {
            KeyState::Ready => finding("encryption key", Level::Ok, name),
            KeyState::Unproven => finding(
                "encryption key",
                Level::Warning,
                format!("{name} was never proven to be the right one"),
            ),
            KeyState::Blocked(e) => finding(
                "encryption key",
                Level::Broken,
                format!("{name} can't be used: {e}. What it sealed can't be read until it can"),
            ),
        }
    };
    state.keys().readiness().into_iter().map(describe).collect()
}

async fn queue(state: &State) -> Finding {
    let now = state.now();
    let counts = sqlx::query_as::<_, (i64, i64, Option<i64>)>(
        "SELECT count(*) FILTER (WHERE state <> 'dead'), count(*) FILTER (WHERE state = 'dead'),
            min(run_at) FILTER (WHERE state = 'queued') FROM jobs",
    )
    .fetch_one(state.pool())
    .await;
    let Ok((waiting, dead, oldest)) = counts else {
        return finding("jobs", Level::Broken, "the queue can't be read");
    };
    let late = oldest.map_or(0, |at| (now - at).max(0) / 60_000);
    if late >= 10 {
        return finding(
            "jobs",
            Level::Broken,
            format!("the oldest job has waited for {late} minutes. Check that the server runs"),
        );
    }
    if dead > 0 {
        return finding(
            "jobs",
            Level::Warning,
            format!("{dead} jobs gave up. See `aulora jobs dead`, then retry or discard them"),
        );
    }
    finding("jobs", Level::Ok, format!("{waiting} waiting or running"))
}

async fn storage(state: &State) -> Finding {
    let store = match Store::of_server(state.env()) {
        Ok(Some(store)) => store,
        Ok(None) => {
            return finding(
                "object storage",
                Level::Broken,
                "S3_ENDPOINT_URL isn't set, so files can't be stored",
            );
        }
        Err(e) => return finding("object storage", Level::Broken, format!("{e:#}")),
    };
    match store.probe(backup::PROBES).await {
        Ok(()) => finding(
            "object storage",
            Level::Ok,
            format!("{} stores, returns and deletes objects", store.host()),
        ),
        Err(e) => finding("object storage", Level::Broken, format!("{e:#}")),
    }
}

async fn smtp(state: &State) -> Finding {
    match mail::reach(state).await {
        Ok(()) => finding(
            "mail",
            Level::Ok,
            "the relay answers and accepts the sign-in",
        ),
        Err(why) => finding(
            "mail",
            Level::Broken,
            format!("{why} Nobody can verify an address or reset a password without mail"),
        ),
    }
}

async fn push(state: &State, env: &Env, outbound: &Outbound) -> Finding {
    let Some(relay) = administration::push_relay(env, &state.settings().origin) else {
        return finding(
            "push relay",
            Level::Off,
            "it is turned off, or PUSH_RELAY_URL and PUSH_RELAY_TOKEN aren't both set",
        );
    };
    let url = format!("{}/health", relay.url);
    match outbound.send(Request::get(url)).await {
        Ok(reply) if reply.ok() => finding("push relay", Level::Ok, "answers"),
        Ok(reply) => finding(
            "push relay",
            Level::Broken,
            format!("answered with HTTP {}", reply.status),
        ),
        Err(_) => finding(
            "push relay",
            Level::Broken,
            "can't be reached. Phones get no notifications while they sleep",
        ),
    }
}

/// A LiveKit token that may only list rooms, for a minute.
fn livekit_token(key: &str, secret: &str, now: i64) -> String {
    let part = |value: serde_json::Value| URL_SAFE_NO_PAD.encode(value.to_string());
    let head = part(serde_json::json!({"alg": "HS256", "typ": "JWT"}));
    let body = part(serde_json::json!({
        "iss": key, "nbf": now / 1000 - 5, "exp": now / 1000 + 60, "video": {"roomList": true}
    }));
    let signed = format!("{head}.{body}");
    let tag = hmac::sign(
        &hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes()),
        signed.as_bytes(),
    );
    format!("{signed}.{}", URL_SAFE_NO_PAD.encode(tag))
}

async fn calls(state: &State, outbound: &Outbound) -> Finding {
    let env = state.env();
    let set = |name: &str| env.get(name);
    let (Some(url), Some(key), Some(secret)) = (
        set("LIVEKIT_API_URL"),
        set("LIVEKIT_API_KEY"),
        set("LIVEKIT_API_SECRET"),
    ) else {
        return finding(
            "calls",
            Level::Off,
            "LiveKit isn't set up, so calls are turned off",
        );
    };
    let url = format!(
        "{}/twirp/livekit.RoomService/ListRooms",
        url.trim_end_matches('/')
    );
    let request = Request::post(url, "application/json", "{}").header(
        "authorization",
        format!("Bearer {}", livekit_token(key, secret, state.now())),
    );
    match outbound.send(request).await {
        Ok(reply) if reply.ok() => finding("calls", Level::Ok, "LiveKit answers and knows the key"),
        Ok(reply) if reply.status == 401 => finding(
            "calls",
            Level::Broken,
            "LiveKit refuses the key. LIVEKIT_API_KEY and LIVEKIT_API_SECRET must be the same in \
             both services, and their clocks must agree",
        ),
        Ok(reply) => finding(
            "calls",
            Level::Broken,
            format!("LiveKit answered with HTTP {}", reply.status),
        ),
        Err(_) => finding(
            "calls",
            Level::Broken,
            "LiveKit can't be reached. Start it with the calls profile",
        ),
    }
}

/// The host and port of a `turn:` address.
fn turn_target(address: &str) -> Option<(String, u16)> {
    let rest = address.trim().strip_prefix("turn:")?;
    let (target, query) = rest.split_once('?').unwrap_or((rest, ""));
    // This speaks UDP only.
    if query.contains("transport=tcp") {
        return None;
    }
    match target.rsplit_once(':') {
        Some((host, port)) => Some((host.to_owned(), port.parse().ok()?)),
        None => Some((target.to_owned(), 3478)),
    }
}

/// Asks a relay for our address, the smallest question that it answers.
async fn stun(target: (String, u16)) -> std::io::Result<bool> {
    let mut request = vec![0, 1, 0, 0, 0x21, 0x12, 0xa4, 0x42];
    request.extend(rand::random::<[u8; 12]>());
    let server = tokio::net::lookup_host(target).await?.next();
    let server: SocketAddr = server.ok_or(std::io::ErrorKind::NotFound)?;
    let any = if server.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let socket = UdpSocket::bind(any).await?;
    socket.connect(server).await?;
    let mut answer = [0; 512];
    // UDP loses packets, so one unanswered question says nothing.
    for _ in 0..3 {
        socket.send(&request).await?;
        let wait = tokio::time::timeout(Duration::from_secs(1), socket.recv(&mut answer));
        if let Ok(length) = wait.await {
            let length = length?;
            return Ok(length >= 20 && answer[..2] == [1, 1] && answer[4..20] == request[4..20]);
        }
    }
    Ok(false)
}

async fn relay(env: &Env) -> Finding {
    let Some(list) = env.get("TURN_URLS") else {
        return finding(
            "call relay",
            Level::Off,
            "TURN_URLS isn't set, so calls fail on networks that block UDP or direct connections",
        );
    };
    let Some(target) = list.split(',').find_map(turn_target) else {
        return finding(
            "call relay",
            Level::Warning,
            "TURN_URLS has no turn: address over UDP, so it can't be checked from here",
        );
    };
    let name = format!("{}:{}", target.0, target.1);
    match stun(target).await {
        Ok(true) => finding("call relay", Level::Ok, format!("{name} answers")),
        _ => finding(
            "call relay",
            Level::Broken,
            format!("{name} doesn't answer. Open its port for UDP and check TURN_EXTERNAL_IP"),
        ),
    }
}

async fn backups(state: &State) -> Finding {
    let last = sqlx::query_as::<_, (i64, bool, Option<i64>, Option<bool>)>(
        "SELECT finished_at, one_disk, checked_at, check_passed FROM backup_runs
         WHERE state IN ('succeeded', 'incomplete') ORDER BY finished_at DESC LIMIT 1",
    )
    .fetch_optional(state.pool())
    .await;
    let checked = sqlx::query_scalar::<_, Option<i64>>(
        "SELECT max(checked_at) FROM backup_runs WHERE check_passed",
    )
    .fetch_one(state.pool())
    .await;
    let Ok(last) = last else {
        return finding("backups", Level::Broken, "their history can't be read");
    };
    let Some((at, one_disk, _, passed)) = last else {
        return finding(
            "backups",
            Level::Warning,
            "there is none yet. Start the backup service, or run `aulora backup run`",
        );
    };
    let days = (state.now() - at).max(0) / DAY_MS;
    if days >= 2 {
        return finding(
            "backups",
            Level::Broken,
            format!("the last good one is {days} days old. See the log of the backup service"),
        );
    }
    if passed == Some(false) {
        return finding(
            "backups",
            Level::Broken,
            "the last one failed its trial restore. Run it again to see what is wrong",
        );
    }
    if one_disk {
        return finding(
            "backups",
            Level::Warning,
            "every copy is on the disk that also holds the data. Set BACKUP_S3_ENDPOINT_URL to \
             keep one somewhere else",
        );
    }
    match checked.ok().flatten() {
        None => finding(
            "backups",
            Level::Warning,
            "recent, but none was ever tried. Run a trial restore",
        ),
        Some(at) => {
            let days = (state.now() - at).max(0) / DAY_MS;
            finding(
                "backups",
                Level::Ok,
                format!("recent, and the last good trial restore was {days} days ago"),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_addresses() {
        assert_eq!(
            turn_target("turn:a.example"),
            Some(("a.example".into(), 3478))
        );
        assert_eq!(
            turn_target(" turn:a.example:5000?transport=udp"),
            Some(("a.example".into(), 5000))
        );
        assert_eq!(turn_target("turn:a.example?transport=tcp"), None);
        assert_eq!(turn_target("turns:a.example:5349"), None);
        assert_eq!(turn_target("stun:a.example"), None);
    }

    #[tokio::test]
    async fn a_relay_must_answer_the_question() {
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = server.local_addr().unwrap().port();
        tokio::spawn(async move {
            let mut buffer = [0; 64];
            let (_, from) = server.recv_from(&mut buffer).await.unwrap();
            buffer[..2].copy_from_slice(&[1, 1]);
            server.send_to(&buffer[..20], from).await.unwrap();
            // The next client gets somebody else's answer.
            let (_, from) = server.recv_from(&mut buffer).await.unwrap();
            server.send_to(&[1; 20], from).await.unwrap();
        });
        assert!(stun(("127.0.0.1".into(), port)).await.unwrap());
        assert!(!stun(("127.0.0.1".into(), port)).await.unwrap());
    }

    #[test]
    fn the_livekit_token_is_short_lived_and_can_only_list() {
        let token = livekit_token("key", "secret", 1_800_000_000_000);
        let parts: Vec<&str> = token.split('.').collect();
        let body = URL_SAFE_NO_PAD.decode(parts[1]).unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["iss"], "key");
        assert_eq!(body["exp"], 1_800_000_060);
        assert_eq!(body["video"], serde_json::json!({"roomList": true}));
        let key = hmac::Key::new(hmac::HMAC_SHA256, b"secret");
        let signed = format!("{}.{}", parts[0], parts[1]);
        let tag = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
        assert!(hmac::verify(&key, signed.as_bytes(), &tag).is_ok());
    }
}
