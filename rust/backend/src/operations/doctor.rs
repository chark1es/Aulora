//! Checks everything that a server depends on and says in plain words what is
//! wrong and what to do.
use super::{
    backup,
    jobs::Queue,
    relay::{self, Address, LiveKit, Told},
    store::Store,
};
use crate::{
    Env, Outbound, Reply, Request, State, TranscriberHealth, WorkerHealth, access, administration,
    attachments::room,
    calls, connections, examine_pages, examine_workers,
    keys::{explain, may_pass},
    mail::{self, Seen},
    meetings,
};
use aulora_api::{
    access::Addon,
    connections::{Service, SetupLevel},
};
use aulora_crypto::KeyState;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::hmac;
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    net::{IpAddr, Ipv4Addr},
    time::Duration,
};

const FIRST_LOOK: Duration = Duration::from_secs(3);
const NEXT_LOOK: Duration = Duration::from_secs(10);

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

/// How hard to try.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Effort {
    /// Someone asked: it signs in to the mail relay and sends data through the
    /// call relay, for which it joins an empty LiveKit room. It asks for the codecs too.
    Full,
    /// By itself, every now and then. It joins no room, and says nothing about
    /// a call relay that could only be judged by trying it.
    Regular { sign_in: bool },
}

pub(crate) async fn examine(state: &State, effort: Effort) -> Vec<Finding> {
    // A held server still has to find out what works, so this uses the real
    // network. It sends nothing that has an effect.
    let outbound = match state.held() {
        Some(_) => Outbound::system(),
        None => state.outbound().clone(),
    };
    let env = environment(state).await;
    let full = effort == Effort::Full;
    let (stored, documents, pages, relayed, livekit, codecs, media, turn, transcripts) = tokio::join!(
        storage(state),
        documents(state),
        pages(state),
        push(state, &env, &outbound),
        media_server(state, &outbound),
        codecs(state, &outbound, full),
        media(state, full),
        relays(state, &env, full),
        transcripts(state, &outbound),
    );
    let mut findings = vec![version(state)];
    findings.extend(trial(state).await);
    findings.extend(database(state).await);
    findings.extend(encryption(state));
    findings.extend(limits());
    findings.push(queue(state).await);
    findings.push(stored);
    findings.extend(deleted_files(state).await);
    findings.push(documents);
    findings.push(pages);
    let sign_in = !matches!(effort, Effort::Regular { sign_in: false });
    findings.push(smtp(state, sign_in).await);
    findings.extend(letters(state).await);
    findings.extend([relayed, livekit]);
    findings.extend(codecs);
    findings.extend(media);
    findings.extend(turn);
    findings.push(transcripts);
    findings.extend(summaries(state).await);
    findings.extend(accounts(state).await);
    findings.extend(bots(state).await);
    findings.extend(backups(state).await);
    findings.extend(old_database(state).await);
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
        Some(reason) => {
            let next = if state.is_rehearsal() {
                "It can never become the real server"
            } else {
                "Check it, then run `aulora go-live` and restart it"
            };
            let why = format!("{what}. It sends nothing to the outside, because {reason}. {next}");
            finding("server", Level::Warning, why)
        }
    }
}

/// A version that was never accepted does no work, which is easy to miss.
async fn trial(state: &State) -> Option<Finding> {
    const WHAT: &str = "update";
    if state.env().get("AULORA_UPDATE_PROVIDER") == Some("coolify") {
        return Some(finding(
            WHAT,
            Level::Off,
            "updates through Coolify have no trial. A new version starts its work at once, and \
             nothing brings the old one back by itself",
        ));
    }
    let since = crate::installation::trial_since(state.pool()).await;
    let minutes = (state.now() - since.ok()??) / 60_000;
    Some(if minutes < 10 {
        finding(
            WHAT,
            Level::Warning,
            "this version is on trial. Until the update is accepted it answers nobody and runs \
             no jobs",
        )
    } else {
        finding(
            WHAT,
            Level::Broken,
            format!(
                "this version has been on trial for {minutes} minutes, so it answers nobody and \
                 runs no jobs. Run `auloractl resume`"
            ),
        )
    })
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

/// Reads what the server holds in memory, so it is always current. A version that
/// can't be used is broken, also while the server keeps trying: whether anything
/// still needs it is only known after reading every table and stored file.
pub(crate) fn encryption(state: &State) -> Vec<Finding> {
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
                format!(
                    "{name} can't be used: {}. What it sealed can't be read until it can{}",
                    explain(Some(key.provider), &e),
                    if may_pass(&e) {
                        ". The server keeps trying"
                    } else {
                        ""
                    }
                ),
            ),
        }
    };
    let mut findings: Vec<_> = state.keys().readiness().into_iter().map(describe).collect();
    if active.is_none() {
        findings.push(finding(
            "encryption key",
            Level::Broken,
            "none is active, because the configured one can't be used. The server's log says why",
        ));
    }
    findings
}

/// Of this container alone. `auloractl check` looks at the others from outside.
fn limits() -> Option<Finding> {
    let usage = aulora_operator::limits::Usage::here()?;
    let setting = aulora_operator::limits::setting("server")?;
    Some(match usage.problem(setting) {
        Some(why) => finding("limits", Level::Warning, format!("the server: {why}")),
        None => finding("limits", Level::Ok, usage.summary()),
    })
}

async fn queue(state: &State) -> Finding {
    let read = async {
        let mut db = state.pool().acquire().await?;
        Queue::read(state, &mut db).await
    };
    let Ok(queue) = read.await else {
        return finding("jobs", Level::Broken, "the queue can't be read");
    };
    let late = queue.about_late(state.now());
    if !late.is_empty() {
        let is_broken = late.iter().any(|(is_broken, _)| *is_broken);
        let level = if is_broken {
            Level::Broken
        } else {
            Level::Warning
        };
        let lines: Vec<String> = late.into_iter().map(|(_, text)| text).collect();
        return finding("jobs", level, lines.join(" "));
    }
    let (waiting, dead) = (queue.queued + queue.running, queue.dead);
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
    if let Some(why) = administration::proxy_refuses_parts(state.env()) {
        return finding("object storage", Level::Broken, why);
    }
    // A copy can have the real server's bucket, so it only looks.
    let (looked, what) = if state.held().is_some() {
        let looked = store.list(backup::PROBES).await.map(drop);
        (looked, "answers, and this copy only reads there")
    } else {
        let looked = store.probe(backup::PROBES).await;
        (looked, "stores, returns and deletes objects")
    };
    match looked {
        Ok(()) => finding(
            "object storage",
            Level::Ok,
            format!("{} {what}", store.host()),
        ),
        Err(e) => finding("object storage", Level::Broken, format!("{e:#}")),
    }
}

/// Only if there is something to say. Without a limit nobody else would notice.
async fn deleted_files(state: &State) -> Option<Finding> {
    let look = async {
        let mut db = state.pool().acquire().await?;
        let limits = administration::limits(state, &mut db).await?;
        let stored = room::stored(&mut db).await?;
        let stay = super::objects_stay(&mut db).await?;
        let (quota, now) = (limits.quota_bytes, state.now());
        Ok::<_, crate::Error>(room::warning(&stored, quota, now, stay))
    };
    let said = look.await.ok()??;
    Some(finding("deleted files", Level::Warning, said))
}

/// Starts the process that reads documents once, and says what it could still open.
async fn documents(state: &State) -> Finding {
    let (health, said) = examine_workers(state).await;
    finding("documents", level(health), said)
}

/// The same for the one that draws pages.
async fn pages(state: &State) -> Finding {
    let (health, said) = examine_pages(state).await;
    finding("pages", level(health), said)
}

fn level(health: WorkerHealth) -> Level {
    match health {
        WorkerHealth::Ok => Level::Ok,
        WorkerHealth::Warning => Level::Warning,
        WorkerHealth::Broken => Level::Broken,
    }
}

/// What became of real letters. The relay can take the sign-in and still refuse
/// them, and nobody misses a letter that they don't expect.
async fn letters(state: &State) -> Option<Finding> {
    // A second try has failed too, so it wasn't just a moment.
    let failing: Option<(i64, String)> = sqlx::query_as(
        "SELECT count(*), (array_agg(error ORDER BY run_at DESC))[1] FROM jobs
         WHERE kind = 'mail.send' AND state <> 'dead' AND attempts > 1 AND error IS NOT NULL
         HAVING count(*) > 0",
    )
    .fetch_optional(state.pool())
    .await
    .ok()?;
    let (count, why) = failing?;
    let level = if count < 3 {
        Level::Warning
    } else {
        Level::Broken
    };
    Some(finding(
        "letters",
        level,
        format!("{count} couldn't be sent yet and are tried again. The last reason: {why}"),
    ))
}

async fn smtp(state: &State, sign_in: bool) -> Finding {
    match mail::reach(state, sign_in).await {
        Ok(seen) => finding(
            "mail",
            Level::Ok,
            match seen {
                Seen::Answers => "the relay takes our sender, and needs no sign-in",
                Seen::Greets => "the relay answers, and it accepted the last sign-in",
                Seen::SignedIn => "the relay accepts the sign-in and our sender",
                Seen::Unasked => {
                    "Resend is set up. Only a test mail shows whether it takes the key"
                }
            },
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
        return no_relay(state, env).await;
    };
    // It has no address for such a question. It checks the token and then the
    // body, and refuses this one, so no phone can be woken by it.
    let request = Request::post(
        format!("{}/v1/wake", relay.url),
        "application/json",
        "aulora doctor: this is no wake",
    )
    .header("authorization", format!("Bearer {}", relay.token));
    let reply = outbound.send(request).await.ok();
    let (level, detail) = judge_push(reply.as_ref());
    finding("push relay", level, detail)
}

const NO_PUSH: &str = "Phones get no notifications while they sleep, unless they use UnifiedPush";

/// Nobody has to have one. But whoever comes from 1.x with phones misses it, and has no
/// other way to learn why.
async fn no_relay(state: &State, env: &Env) -> Finding {
    let why = match env.get("PUSH_RELAY_ENABLED") {
        Some("false") => "it is turned off",
        _ => "PUSH_RELAY_URL and PUSH_RELAY_TOKEN aren't both set",
    };
    let phones = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM devices WHERE kind IN ('ios', 'android')",
    )
    .fetch_one(state.pool())
    .await
    .unwrap_or(0);
    let (level, known) = match phones {
        0 => (Level::Off, String::new()),
        1 => (Level::Warning, ", and 1 phone is registered here".into()),
        _ => (
            Level::Warning,
            format!(", and {phones} phones are registered here"),
        ),
    };
    let next = "Name a relay that runs elsewhere, or run `auloractl push-relay on` with your own \
                keys of Apple and Google";
    finding(
        "push relay",
        level,
        format!("{why}{known}. {NO_PUSH}. {next}"),
    )
}

/// What the relay's answer to a wake that is none says about it.
fn judge_push(reply: Option<&Reply>) -> (Level, String) {
    let Some(reply) = reply else {
        return (Level::Broken, format!("can't be reached. {NO_PUSH}"));
    };
    let said = serde_json::from_slice::<Value>(&reply.body).unwrap_or_default();
    let why = match reply.status {
        400 if said["error"] == "bad-request" => {
            return (Level::Ok, "answers and takes the token".into());
        }
        401 => "refuses the token. PUSH_RELAY_TOKEN must be the same in both".into(),
        500..=599 => format!(
            "is broken itself, or the proxy in front of it (HTTP {})",
            reply.status
        ),
        // Also the 400 of a web server, for example to HTTP on its HTTPS port.
        status => format!("isn't at PUSH_RELAY_URL. Something else answers there (HTTP {status})"),
    };
    (Level::Broken, format!("{why}. {NO_PUSH}"))
}

/// A LiveKit token with exactly these rights, for a minute.
pub(super) fn livekit_token(key: &str, secret: &str, now: i64, who: &str, may: &Value) -> String {
    let part = |value: Value| URL_SAFE_NO_PAD.encode(value.to_string());
    let head = part(json!({"alg": "HS256", "typ": "JWT"}));
    let body = part(json!({
        "iss": key, "sub": who, "nbf": now / 1000 - 5, "exp": now / 1000 + 60, "video": may
    }));
    let signed = format!("{head}.{body}");
    let tag = hmac::sign(
        &hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes()),
        signed.as_bytes(),
    );
    format!("{signed}.{}", URL_SAFE_NO_PAD.encode(tag))
}

/// How to reach LiveKit, if it is set up and has an address for apps.
fn livekit(state: &State) -> Option<LiveKit<'_>> {
    let env = state.env();
    if calls::missing_address(env) {
        return None;
    }
    Some(LiveKit {
        url: env.get("LIVEKIT_API_URL")?,
        key: env.get("LIVEKIT_API_KEY")?,
        secret: env.get("LIVEKIT_API_SECRET")?,
    })
}

async fn media_server(state: &State, outbound: &Outbound) -> Finding {
    let Some(LiveKit { url, key, secret }) = livekit(state) else {
        let why = calls::why_none(state);
        let why = why.unwrap_or_else(|| "LiveKit isn't set up, so calls are turned off".into());
        return finding("calls", Level::Off, why);
    };
    let url = format!(
        "{}/twirp/livekit.RoomService/ListRooms",
        url.trim_end_matches('/')
    );
    let token = livekit_token(
        key,
        secret,
        state.now(),
        "doctor",
        &json!({"roomList": true}),
    );
    let request = Request::post(url, "application/json", "{}")
        .header("authorization", format!("Bearer {token}"));
    match outbound.send(request).await {
        // LiveKit answers with a JSON object. A web page is an answer too.
        Ok(reply)
            if reply.ok()
                && serde_json::from_slice::<Value>(&reply.body).is_ok_and(|it| it.is_object()) =>
        {
            // The server itself asked, and then refuses every call.
            match calls::why_none(state) {
                Some(why) => finding("calls", Level::Broken, format!("calls are off. {why}")),
                None => finding("calls", Level::Ok, "LiveKit answers and knows the key"),
            }
        }
        Ok(reply) if reply.ok() || matches!(reply.status, 404 | 405) => finding(
            "calls",
            Level::Broken,
            format!(
                "LiveKit isn't at LIVEKIT_API_URL. Something else answers there (HTTP {})",
                reply.status
            ),
        ),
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

/// What LiveKit lets people send. It says so only of a room, so this makes an empty
/// one for a moment. `None` if it says nothing, and then `calls` knows why.
async fn codecs(state: &State, outbound: &Outbound, try_it: bool) -> Option<Finding> {
    let LiveKit { url, key, secret } = livekit(state).filter(|_| try_it)?;
    let room = format!("aulora-doctor-{}", relay::letters(12));
    let ask = async |method: &str, body: Value| {
        let url = url.trim_end_matches('/');
        let url = format!("{url}/twirp/livekit.RoomService/{method}");
        let may = json!({"roomCreate": true});
        let token = livekit_token(key, secret, state.now(), "doctor", &may);
        let request = Request::post(url, "application/json", body.to_string())
            .header("authorization", format!("Bearer {token}"));
        outbound.send(request).await.ok().filter(|reply| reply.ok())
    };
    let made = ask("CreateRoom", json!({"name": room, "empty_timeout": 10})).await?;
    // It would go by itself too.
    ask("DeleteRoom", json!({"room": room})).await;
    let made: Value = serde_json::from_slice(&made.body).ok()?;
    let (level, detail) = judge_codecs(&made)?;
    Some(finding("call codecs", level, detail))
}

/// Where LiveKit tells apps to send media, and whom to ask for their own address. It
/// joins an empty room for that. `None` if it couldn't.
async fn media(state: &State, try_it: bool) -> Option<Finding> {
    let livekit = livekit(state).filter(|it| try_it && it.url.starts_with("http://"))?;
    let told = relay::what_apps_hear(&livekit, state.now()).await?;
    let container = containers(livekit.url).await;
    let node = state.env().get("NODE_IP");
    let chosen = state.env().get("LIVEKIT_STUN_SERVERS").unwrap_or_default();
    let (level, detail) = match unreachable(&told, &container, node) {
        Some(why) => (Level::Broken, why),
        None => judge_stun(&told, chosen),
    };
    Some(finding("call address", level, detail))
}

/// Where a name of one word leads. In a deployment that is a container.
async fn containers(url: &str) -> Vec<IpAddr> {
    let place = url.trim_start_matches("http://");
    let place = place.split('/').next().unwrap_or_default();
    let (host, port) = place.split_once(':').unwrap_or((place, "80"));
    let port = port.parse().unwrap_or(80);
    if host.contains('.') || host == "localhost" {
        return Vec::new();
    }
    let found = tokio::net::lookup_host((host, port)).await;
    found.map_or_else(|_| Vec::new(), |all| all.map(|one| one.ip()).collect())
}

/// Why no app can send media there. Only what is certain counts, and never an address
/// that the operator set: a computer in an office can have a name of one word too.
fn unreachable(told: &Told, container: &[IpAddr], node: Option<&str>) -> Option<String> {
    let media = *told.media.ip();
    let set = node.and_then(|node| node.trim().parse::<Ipv4Addr>().ok());
    if set == Some(media) || !container.contains(&media.into()) {
        return None;
    }
    Some(format!(
        "LiveKit doesn't know the address of this machine. It tells apps {media}, which only \
         containers reach, so calls would connect and stay silent. Set NODE_IP to the address that \
         apps reach, which is the public one behind a router, and start LiveKit and the server \
         again. A LiveKit of your own needs the same address as its rtc.node_ip"
    ))
}

/// Asks LiveKit where it sends apps, and turns calls off as long as nobody can reach
/// that. Returns whether there is nothing more to ask.
async fn look_at_calls(state: &State) -> bool {
    let livekit = livekit(state).filter(|it| it.url.starts_with("http://"));
    // A restored copy has the settings of the real server, and leaves its LiveKit alone.
    let (Some(livekit), None) = (livekit, state.held()) else {
        return true;
    };
    let Some(told) = relay::what_apps_hear(&livekit, state.now()).await else {
        return false;
    };
    let container = containers(livekit.url).await;
    let wrong = unreachable(&told, &container, state.env().get("NODE_IP"));
    let right = wrong.is_none();
    match calls::judge_address(state, wrong).await {
        Ok(()) => right,
        Err(e) => {
            drop(e.into_failure());
            false
        }
    }
}

/// Before anyone can start a call. LiveKit answers at once or isn't there yet, and then
/// this goes on asking without holding up the server.
pub async fn watch_calls(state: &State) {
    let first = tokio::time::timeout(FIRST_LOOK, look_at_calls(state)).await;
    if first == Ok(true) {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(NEXT_LOOK).await;
            if state.pool().is_closed() || look_at_calls(&state).await {
                return;
            }
        }
    });
}

fn judge_stun(told: &Told, chosen: &str) -> (Level, String) {
    let media = told.media;
    let chosen: Vec<&str> = chosen.split(',').map(str::trim).collect();
    let mut others: Vec<&str> = told.stun.iter().map(String::as_str).collect();
    // An app that asks its own machine asks nobody.
    others.retain(|server| !server.starts_with("127."));
    others.sort_unstable();
    others.dedup();
    let named = others.join(", ");
    if others.iter().any(|server| !chosen.contains(server)) {
        let why = format!(
            "LiveKit tells every app to ask {named}, and whoever runs that learns the addresses of \
             your people. Name a server that you trust in its rtc.stun_servers, or 127.0.0.1:9 for \
             none"
        );
        return (Level::Warning, why);
    }
    let mut detail = format!("apps send sound and pictures to {media}");
    if !others.is_empty() {
        detail = format!("{detail}, and ask {named} for their own address, as you chose");
    }
    (Level::Ok, detail)
}

fn judge_codecs(room: &Value) -> Option<(Level, String)> {
    let list = room.get("enabled_codecs").or(room.get("enabledCodecs"))?;
    let named: Vec<String> = list
        .as_array()?
        .iter()
        .filter_map(|codec| Some(codec["mime"].as_str()?.to_ascii_lowercase()))
        .collect();
    let video = |name: &str| named.iter().any(|mime| mime == &format!("video/{name}"));
    let shown = ["vp8", "vp9", "av1"].into_iter().filter(|name| video(name));
    let shown: Vec<_> = shown.map(str::to_uppercase).collect();
    Some(if !video("vp8") {
        (
            Level::Broken,
            "LiveKit doesn't allow VP8, which every camera uses. Add video/vp8 to its \
             enabled_codecs"
                .into(),
        )
    } else if video("h264") || video("h265") {
        (
            Level::Warning,
            "LiveKit lets people send H.264 or H.265, and not every app can show that. Leave it out \
             of LIVEKIT_VIDEO_CODECS, or of enabled_codecs in a LiveKit of your own"
                .into(),
        )
    } else if !video("rtx") {
        (
            Level::Warning,
            "LiveKit doesn't repair lost video. Add video/rtx to its enabled_codecs".into(),
        )
    } else {
        let shown = shown.join(", ");
        (Level::Ok, format!("cameras and shares may use {shown}"))
    })
}

/// The addresses of `TURN_URLS` that can be tried: over UDP, and over TLS,
/// which gets through where nothing else does.
fn relay_address(url: &str) -> Option<Address> {
    let url = url.trim();
    let (rest, tls, port) = match url.strip_prefix("turns:") {
        Some(rest) => (rest, true, 5349),
        None => (url.strip_prefix("turn:")?, false, 3478),
    };
    let (target, query) = rest.split_once('?').unwrap_or((rest, ""));
    let other = if tls {
        "transport=udp"
    } else {
        "transport=tcp"
    };
    if query.contains(other) {
        return None;
    }
    let (host, port) = match target.rsplit_once(':') {
        Some((host, port)) => (host, port.parse().ok()?),
        None => (target, port),
    };
    let host = host.to_owned();
    Some(Address { host, port, tls })
}

async fn relays(state: &State, env: &Env, try_them: bool) -> Vec<Finding> {
    const WHAT: &str = "call relay";
    let Some(list) = env.get("TURN_URLS") else {
        return vec![finding(
            WHAT,
            Level::Off,
            "TURN_URLS isn't set, so calls fail on networks that block UDP or direct connections",
        )];
    };
    let addresses: Vec<Address> = list.split(',').filter_map(relay_address).collect();
    if addresses.is_empty() {
        return vec![finding(
            WHAT,
            Level::Warning,
            "TURN_URLS has no turn: address over UDP and no turns: address, so nothing can be \
             checked from here",
        )];
    }
    let Some(secret) = state.env().get("TURN_SECRET") else {
        let why = "TURN_SECRET isn't set, so nobody gets in";
        return vec![finding(WHAT, Level::Broken, why)];
    };
    let Some(livekit) = livekit(state) else {
        let why = "it has nothing to do, because LiveKit isn't set up";
        return vec![finding(WHAT, Level::Warning, why)];
    };
    if !livekit.url.starts_with("http://") {
        return vec![finding(
            WHAT,
            Level::Warning,
            "it wasn't tried, because that needs a LiveKit that LIVEKIT_API_URL reaches over \
             plain http, such as the bundled one",
        )];
    }
    if !try_them {
        return Vec::new();
    }
    let mut findings = Vec::new();
    for address in &addresses {
        let way = if address.tls { "TLS" } else { "UDP" };
        let name = format!("{}:{} over {way}", address.host, address.port);
        let tried = relay::try_out(address, secret, &livekit, state.now()).await;
        findings.push(match tried {
            Ok(peer) => finding(
                WHAT,
                Level::Ok,
                format!("{name} carries data to LiveKit at {peer} and back"),
            ),
            Err(why) => finding(WHAT, Level::Broken, format!("{name}: {why}")),
        });
    }
    findings
}

/// Off until an owner switches the addon on, and until then nobody is asked.
async fn transcripts(state: &State, outbound: &Outbound) -> Finding {
    const WHAT: &str = "transcripts";
    let unknown = || finding(WHAT, Level::Broken, "their settings can't be read");
    let on = async {
        // Given back before the request, which can take five seconds.
        let mut db = state.pool().acquire().await?;
        let settings = access::settings(&mut db).await?;
        Ok::<_, crate::Error>(settings.addons.contains(&Addon::Transcription))
    };
    match on.await {
        Ok(true) => {}
        Ok(false) => {
            return finding(
                WHAT,
                Level::Off,
                "an owner can switch the addon on in the app",
            );
        }
        Err(_) => return unknown(),
    }
    match meetings::ask_transcriber(state, outbound).await {
        Ok(health) => {
            let (level, detail) = transcriber(health);
            finding(WHAT, level, detail)
        }
        Err(_) => unknown(),
    }
}

fn transcriber(health: TranscriberHealth) -> (Level, String) {
    use TranscriberHealth as Health;
    match health {
        Health::Ready { model } => (Level::Ok, format!("the transcriber is ready, with {model}")),
        Health::WithoutModel { downloading: true } => {
            (Level::Ok, "the transcriber is downloading its model".into())
        }
        Health::WithoutModel { downloading: false } => (
            Level::Warning,
            "the transcriber has no model yet. An owner can download it in the app".into(),
        ),
        // What was written before can still be read.
        Health::NotSetUp => (
            Level::Warning,
            "the addon is on, and this server has no transcriber. Run `auloractl transcriber on`"
                .into(),
        ),
        Health::Unreachable => (
            Level::Broken,
            "nothing answers at TRANSCRIBER_URL. See `docker compose logs transcriber`".into(),
        ),
        Health::Silent => (
            Level::Broken,
            "the transcriber answers, and its reports don't arrive here. It has another \
             TRANSCRIBER_TOKEN, or doesn't find this server. Run `auloractl transcriber on`"
                .into(),
        ),
        Health::Failed(why) => (
            Level::Broken,
            format!("the transcriber can't use its model: {why}"),
        ),
    }
}

/// Only if something is wrong. Trying the service would cost a request each time,
/// and the form in the app does that.
async fn summaries(state: &State) -> Option<Finding> {
    let why = meetings::summary_problem(state).await.ok()??;
    Some(finding("summaries", Level::Warning, why))
}

/// It is easy to forget, and keeps what people have deleted.
async fn old_database(state: &State) -> Option<Finding> {
    let mut db = state.pool().acquire().await.ok()?;
    let since = super::replaced::replaced_since(&mut db).await.ok()??;
    let detail = super::replaced::why_it_matters(since, state.now());
    Some(finding("old database", Level::Warning, detail))
}

/// What people can connect. It asks none of these services.
async fn accounts(state: &State) -> Vec<Finding> {
    let list = async {
        let mut db = state.pool().acquire().await?;
        connections::setup(state, &mut db).await
    };
    let Ok(list) = list.await else {
        return vec![finding(
            "connected accounts",
            Level::Broken,
            "what is set up can't be read. See the database and the encryption keys above",
        )];
    };
    let described = list.into_iter().map(|setup| {
        let what = match setup.service {
            Service::Github => "GitHub",
            Service::GoogleCalendar => "Google Calendar",
            Service::GoogleDrive => "Google Drive",
        };
        let level = match setup.level {
            SetupLevel::Ready => Level::Ok,
            SetupLevel::Incomplete => Level::Broken,
            SetupLevel::Off => Level::Off,
        };
        finding(what, level, setup.detail)
    });
    described.collect()
}

/// Programs that the old server ran. Nothing is broken here, and the people who miss
/// their bot don't know why.
async fn bots(state: &State) -> Option<Finding> {
    let mut db = state.pool().acquire().await.ok()?;
    let count = crate::bots::standing_still(&mut db).await.ok()?;
    let (bots, stand) = match count {
        0 => return None,
        1 => ("1 bot".to_owned(), "stands"),
        _ => (format!("{count} bots"), "stand"),
    };
    let next = if crate::bots::hosts(state) {
        "Each goes on once a person deploys it in the app"
    } else {
        "This server runs no bots. Run their programs elsewhere with the bots' tokens, or switch \
         the bots off"
    };
    Some(finding(
        "bots",
        Level::Warning,
        format!(
            "{bots} ran on the old server and {stand} still since the move. {next}. The page for \
             bots in the app says which"
        ),
    ))
}

/// The same judgement as in the administration, so that nobody hears two answers.
async fn backups(state: &State) -> Vec<Finding> {
    let looked = async {
        let mut db = state.pool().acquire().await?;
        administration::backup_checks(state.env(), &mut db, state.now()).await
    };
    match looked.await {
        Ok(checks) => {
            let checks = checks.into_iter();
            checks
                .map(|check| finding("backups", check.level.into(), check.detail))
                .collect()
        }
        Err(_) => vec![finding(
            "backups",
            Level::Broken,
            "their history can't be read",
        )],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{modules, support::server_with};

    #[tokio::test(flavor = "multi_thread")]
    async fn transcripts_count_only_once_the_addon_is_on() {
        let started = server_with(modules(), |settings| {
            settings.env = settings
                .env
                .with("SUMMARY_ALLOWED_HOSTS", "http://llm.home");
        });
        let Some(server) = started.await else {
            return;
        };
        let look = async || {
            let found = examine(&server.state, Effort::Regular { sign_in: false }).await;
            let of = |what: &str| {
                let found = found.iter().find(|finding| finding.what == what);
                found.map(|finding| (finding.level, finding.detail.clone()))
            };
            (of("transcripts").unwrap(), of("summaries"))
        };
        let (speech, summaries) = look().await;
        assert_eq!((speech.0, summaries), (Level::Off, None));
        sqlx::query(
            "UPDATE workspace SET settings = settings || '{\"addons\": [\"transcription\"]}'",
        )
        .execute(server.state.pool())
        .await
        .unwrap();
        let (speech, summaries) = look().await;
        assert_eq!(speech.0, Level::Warning);
        assert!(speech.1.contains("transcriber on"), "{}", speech.1);
        let (level, why) = summaries.unwrap();
        assert_eq!(level, Level::Warning);
        assert!(why.contains("http://llm.home"), "{why}");
        server.close().await;
    }

    /// Whoever only uses the command line would go on without a backup of everything.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_incomplete_backup_is_no_good_news_after_a_good_one() {
        let Some(server) = server_with(modules(), |_| {}).await else {
            return;
        };
        let look = async || {
            let found = examine(&server.state, Effort::Regular { sign_in: false }).await;
            let own = found.into_iter().filter(|found| found.what == "backups");
            own.map(|found| (found.level, found.detail))
                .collect::<Vec<_>>()
        };
        let now = server.now();
        let run = async |id: &str, more: &str| {
            let sql = format!(
                "INSERT INTO backup_runs (id, trigger, state, requested_at, finished_at)
                    VALUES ('{id}', 'scheduled', 'succeeded', {now}, {now});
                 UPDATE backup_runs SET finished_at = finished_at - 1 WHERE id <> '{id}';
                 UPDATE backup_runs SET {more} WHERE id = '{id}'"
            );
            sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
                .execute(server.state.pool())
                .await
                .unwrap();
        };
        run("tried", &format!("check_passed = true, checked_at = {now}")).await;
        let found = look().await;
        // Here everything is on one disk, and that alone is a warning.
        assert_eq!((found.len(), found[0].0), (1, Level::Warning), "{found:?}");
        assert!(found[0].1.contains("on the disk"), "{found:?}");
        for (id, lacks, words) in [
            ("vault", "without_vault = true", "Vault's storage"),
            ("files", "state = 'incomplete', lost_files = 2", "lost 2"),
        ] {
            run(id, lacks).await;
            let found = look().await;
            assert_eq!(found.len(), 1, "{found:?}");
            assert_eq!(found[0].0, Level::Broken, "{found:?}");
            assert!(found[0].1.contains(words), "{found:?}");
        }
        server.close().await;
    }

    #[test]
    fn apps_hear_a_real_address_and_of_nobody_else() {
        let told = |stun: &[&str]| Told {
            media: "192.168.1.20:7882".parse().unwrap(),
            stun: stun.iter().map(|server| (*server).to_owned()).collect(),
        };
        let judge = |stun: &[&str], chosen: &str| judge_stun(&told(stun), chosen);
        let ours = "apps send sound and pictures to 192.168.1.20:7882";
        assert_eq!(judge(&["127.0.0.1:9"], ""), (Level::Ok, ours.into()));
        let google = ["stun.l.google.com:19302"];
        let (level, why) = judge(&google, "");
        assert!(level == Level::Warning && why.contains(google[0]), "{why}");
        // Whoever chose it knows it, and still sees it.
        let (level, why) = judge(&google, "a.example:1, stun.l.google.com:19302");
        assert!(level == Level::Ok && why.contains(google[0]), "{why}");
        assert_eq!(judge(&google, "a.example:1").0, Level::Warning);

        let reach = |container: &str, node: Option<&str>| {
            unreachable(&told(&[]), &[container.parse().unwrap()], node)
        };
        assert_eq!(reach("172.31.238.9", None), None);
        for node in [None, Some("203.0.113.7"), Some("")] {
            let why = reach("192.168.1.20", node).unwrap();
            assert!(
                why.contains("192.168.1.20") && why.contains("NODE_IP"),
                "{why}"
            );
        }
        // A LiveKit on another computer of an office, which the operator names.
        assert_eq!(reach("192.168.1.20", Some("192.168.1.20")), None);
    }

    #[tokio::test]
    async fn only_names_of_one_word_lead_to_containers() {
        for url in [
            "http://127.0.0.1:7880",
            "http://a.example",
            "http://localhost:7880/",
        ] {
            assert!(containers(url).await.is_empty(), "{url}");
        }
    }

    #[test]
    fn every_app_has_to_see_what_livekit_allows() {
        let judge = |mimes: &[&str]| {
            let list: Vec<_> = mimes.iter().map(|mime| json!({"mime": mime})).collect();
            judge_codecs(&json!({"enabled_codecs": list})).unwrap()
        };
        let ours = ["audio/opus", "video/VP8", "video/vp9", "video/rtx"];
        assert_eq!(
            judge(&ours),
            (Level::Ok, "cameras and shares may use VP8, VP9".into())
        );
        for (mimes, level, word) in [
            (&["video/h264", "video/rtx"][..], Level::Broken, "VP8"),
            (
                &["video/vp8", "video/H264", "video/rtx"],
                Level::Warning,
                "H.264",
            ),
            (&["video/vp8"], Level::Warning, "video/rtx"),
        ] {
            let (found, why) = judge(mimes);
            assert!(found == level && why.contains(word), "{mimes:?}: {why}");
        }
        assert_eq!(judge_codecs(&json!({"name": "a page"})), None);
    }

    #[test]
    fn a_silent_transcriber_is_worse_than_one_without_a_model() {
        use TranscriberHealth as Health;
        for (health, level) in [
            (Health::Ready { model: "m".into() }, Level::Ok),
            (Health::WithoutModel { downloading: true }, Level::Ok),
            (Health::WithoutModel { downloading: false }, Level::Warning),
            (Health::NotSetUp, Level::Warning),
            (Health::Unreachable, Level::Broken),
            (Health::Silent, Level::Broken),
            (Health::Failed("why".into()), Level::Broken),
        ] {
            assert_eq!(transcriber(health.clone()).0, level, "{health:?}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn half_of_a_connected_service_is_broken_and_none_is_off() {
        let started = server_with(modules(), |settings| {
            settings.env = settings
                .env
                .with("GOOGLE_CALENDAR_CLIENT_ID", "calendar-id")
                .with("GOOGLE_DRIVE_CLIENT_ID", "drive-id")
                .with("GOOGLE_DRIVE_CLIENT_SECRET", "synthetic-drive");
        });
        let Some(server) = started.await else {
            return;
        };
        let found = examine(&server.state, Effort::Regular { sign_in: false }).await;
        let about = |what: &str| found.iter().find(|finding| finding.what == what).unwrap();
        let calendar = about("Google Calendar");
        assert_eq!(calendar.level, Level::Broken);
        assert!(calendar.detail.contains("GOOGLE_CALENDAR_CLIENT_SECRET"));
        assert_eq!(about("Google Drive").level, Level::Ok);
        assert_eq!(about("GitHub").level, Level::Off);
        for finding in &found {
            assert!(!finding.detail.contains("synthetic"), "{finding:?}");
        }
        server.close().await;
    }

    #[test]
    fn relay_addresses() {
        let address = |host: &str, port, tls| {
            let host = host.to_owned();
            Some(Address { host, port, tls })
        };
        for (url, expected) in [
            ("turn:a.example", address("a.example", 3478, false)),
            (
                " turn:a.example:5000?transport=udp",
                address("a.example", 5000, false),
            ),
            ("turns:a.example", address("a.example", 5349, true)),
            (
                "turns:a.example:443?transport=tcp",
                address("a.example", 443, true),
            ),
            ("turn:a.example?transport=tcp", None),
            ("turns:a.example?transport=udp", None),
            ("stun:a.example", None),
        ] {
            assert_eq!(relay_address(url), expected, "{url}");
        }
    }

    #[test]
    fn the_livekit_token_is_short_lived_and_can_only_list() {
        let token = livekit_token(
            "key",
            "secret",
            1_800_000_000_000,
            "doctor",
            &json!({"roomList": true}),
        );
        let parts: Vec<&str> = token.split('.').collect();
        let body = URL_SAFE_NO_PAD.decode(parts[1]).unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["iss"], "key");
        assert_eq!(body["exp"], 1_800_000_060);
        assert_eq!(body["video"], json!({"roomList": true}));
        let key = hmac::Key::new(hmac::HMAC_SHA256, b"secret");
        let signed = format!("{}.{}", parts[0], parts[1]);
        let tag = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
        assert!(hmac::verify(&key, signed.as_bytes(), &tag).is_ok());
    }
}
