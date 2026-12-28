//! Mounts the adapter that tells 1.x clients to update. It gets a copy of what
//! signed-out visitors may see, and this keeps the copy current. The adapter
//! itself can't reach the database: see its README.
use crate::{
    Address, Result, State, access,
    hub::Wake,
    identity,
    seats::{Seat, Seats},
};
use anyhow::Context;
use aulora_legacy::{Door, Encryption, Limits, MIN_CLIENT_VERSION, PublicConfig, Settings};
use axum::{Router, extract::FromRequestParts as _, http::request::Parts};
use std::{sync::Arc, time::Duration};
use tokio::sync::{broadcast, watch};

/// Not every setting announces its change.
const EVERY: Duration = Duration::from_secs(30);

/// Old apps that are connected at once. Each stays for five minutes and then connects again, so
/// that whoever waits gets a place. An open socket costs some kilobytes, and at most 64 more for
/// a message.
const SOCKETS: usize = 1_024;
/// How many of them one address has. A whole office can be behind it, whose apps all come back at
/// once, and for a minute their sockets from before can still count.
const SOCKETS_EACH: usize = 512;

/// The places for old apps. Nobody knows who they are, so only their networks count.
#[derive(Clone)]
struct Places {
    state: State,
    seats: Arc<Seats>,
}

impl Door for Places {
    type Place = Seat;

    async fn enter(&self, mut request: Parts) -> Option<Seat> {
        let Ok(address) = Address::from_request_parts(&mut request, &self.state).await;
        self.seats.take_from(&address).await.ok()
    }
}

/// `None` for a server without the features whose settings it shows, as in
/// some tests.
pub(crate) async fn router(state: &State) -> anyhow::Result<Option<Router>> {
    let known: bool = sqlx::query_scalar(
        "SELECT to_regclass('workspace') IS NOT NULL
            AND to_regclass('setting_overrides') IS NOT NULL",
    )
    .fetch_one(state.pool())
    .await?;
    if !known {
        return Ok(None);
    }
    // First of all, so that no change slips in between.
    let wakes = state.hub().subscribe();
    let settings = read(state)
        .await
        .map_err(|e| anyhow::anyhow!(e.into_failure().message))?;
    let public = PublicConfig::new(settings.clone())
        .context("AULORA_LEGACY_ORIGIN must be the old Convex address, without a path")?;
    let (sender, config) = watch::channel(Arc::new(public));
    tokio::spawn(follow(state.clone(), wakes, settings, sender));
    let places = Places {
        state: state.clone(),
        seats: Arc::new(Seats::new(SOCKETS, SOCKETS_EACH)),
    };
    Ok(Some(aulora_legacy::router(
        &config,
        places,
        Limits::default(),
    )))
}

/// 1.9.2 leads people to the new app only if the server says that it is a 2.x. Of an
/// older one it says that it is still moving, and a build without a version would
/// say that forever.
fn reported(version: &str) -> &str {
    let major = version.split('.').next().map(str::parse::<u64>);
    match major {
        Some(Ok(2..)) => version,
        _ => MIN_CLIENT_VERSION,
    }
}

async fn read(state: &State) -> Result<Settings> {
    let mut db = state.pool().acquire().await?;
    let front = access::for_legacy(&mut db).await?;
    let (methods, providers) = identity::for_legacy(state, &mut db).await?;
    let active = state.keys().active_version();
    let encryption = state
        .keys()
        .readiness()
        .into_iter()
        .find(|key| Some(&key.version) == active.as_ref())
        .map(|key| Encryption {
            algorithm: "AES-256-GCM".into(),
            key_version: key.version,
            provider: key.provider.as_str().into(),
        });
    Ok(Settings {
        version: reported(&state.settings().version).into(),
        name: front.name,
        icon_seed: front.icon_seed,
        description: front.description,
        // 1.x clients load no file from here any more.
        logo_url: None,
        site_url: state.settings().origin.clone(),
        legacy_origin: state.env().get("AULORA_LEGACY_ORIGIN").map(str::to_owned),
        invite_only: front.invite_only,
        signup: front.signup && methods.register,
        local_auth: methods.local,
        min_password_length: methods.min_password_length.try_into().unwrap_or(u8::MAX),
        providers,
        encryption,
    })
}

/// Returns when the workspace's settings may have changed.
async fn changed(wakes: &mut broadcast::Receiver<Arc<Wake>>) {
    loop {
        match wakes.recv().await {
            Ok(wake) => match &*wake {
                Wake::Stream(name) if name == "workspace" => return,
                Wake::Resync => return,
                _ => {}
            },
            Err(broadcast::error::RecvError::Lagged(_)) => return,
            // The clock still ticks.
            Err(broadcast::error::RecvError::Closed) => std::future::pending().await,
        }
    }
}

/// Sends every change on until the server stops.
async fn follow(
    state: State,
    mut wakes: broadcast::Receiver<Arc<Wake>>,
    mut last: Settings,
    sender: watch::Sender<Arc<PublicConfig>>,
) {
    loop {
        let _ = tokio::time::timeout(EVERY, changed(&mut wakes)).await;
        if state.pool().is_closed() {
            return;
        }
        // While the database is away, old clients see the last settings.
        let settings = match read(&state).await {
            Ok(settings) => settings,
            Err(e) => {
                drop(e.into_failure());
                continue;
            }
        };
        if settings == last {
            continue;
        }
        if let Ok(public) = PublicConfig::new(settings.clone()) {
            sender.send_replace(Arc::new(public));
            last = settings;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Ctx, Proxies, modules, support::server_with};
    use futures_util::{SinkExt as _, StreamExt as _, future::join_all};
    use serde_json::{Value, json};
    use std::net::SocketAddr;
    use tokio::{
        net::{TcpListener, TcpStream},
        time::timeout,
    };
    use tokio_tungstenite::{
        MaybeTlsStream, WebSocketStream, connect_async,
        tungstenite::{Message, client::IntoClientRequest as _},
    };

    type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

    /// An old app at this address, once it is let in.
    async fn opens(server: &str, from: &str) -> Socket {
        let url = format!("ws://{server}/api/1.48.0/sync");
        let mut request = url.into_client_request().unwrap();
        let from = from.parse().unwrap();
        request.headers_mut().insert("x-forwarded-for", from);
        connect_async(request).await.unwrap().0
    }

    /// Asks for the public configuration, as each old app does first.
    async fn is_told_to_update(mut socket: Socket) -> Socket {
        let query = json!({"type": "Add", "queryId": 0, "udfPath": "server:publicConfig",
            "args": [{}]});
        for message in [
            json!({"type": "Connect", "sessionId": "synthetic"}),
            json!({"type": "ModifyQuerySet", "baseVersion": 0, "newVersion": 1,
                "modifications": [query]}),
        ] {
            let message = Message::text(message.to_string());
            socket.send(message).await.unwrap();
        }
        loop {
            let text = match socket.next().await.unwrap().unwrap() {
                Message::Text(text) => text,
                _ => continue,
            };
            if text.contains(r#""minClientVersion":"2.0.0""#) {
                return socket;
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn one_stranger_leaves_places_for_everybody_else() {
        let started = server_with(modules(), |settings| {
            settings.proxies = Proxies::parse("127.0.0.1").unwrap();
        });
        let Some(server) = started.await else {
            return;
        };
        let settings = read(&server.state).await.ok().unwrap();
        let (_sender, config) = watch::channel(Arc::new(PublicConfig::new(settings).unwrap()));
        let places = Places {
            state: server.state.clone(),
            seats: Arc::new(Seats::new(8, 2)),
        };
        let router = aulora_legacy::router(&config, places, Limits::default());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let service = router.into_make_service_with_connect_info::<SocketAddr>();
        tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });

        // Each time from another /56 of the /48 that somebody can have.
        let soon = Duration::from_millis(300);
        let mut held = Vec::new();
        for n in 0..8 {
            let from = format!("2001:db8:1:{n:x}00::1");
            held.extend(timeout(soon, opens(&address, &from)).await.ok());
        }
        assert_eq!(held.len(), 6, "three quarters");
        let mira = opens(&address, "9.9.9.9");
        let mira = timeout(soon, mira).await.expect("nobody is in the way");
        is_told_to_update(mira).await;
        // Whoever has to wait isn't refused, and gets the place of the next one that goes.
        let mut waits = Box::pin(opens(&address, "2001:db8:1:900::1"));
        assert!(timeout(soon, &mut waits).await.is_err());
        held.pop();
        let next = timeout(Duration::from_secs(10), waits).await.unwrap();
        is_told_to_update(next).await;
        server.close().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_office_behind_one_address_is_told_within_seconds() {
        let started = server_with(modules(), |settings| {
            settings.proxies = Proxies::parse("127.0.0.1").unwrap();
        });
        let Some(server) = started.await else {
            return;
        };
        let apps = (0..200).map(|_| async {
            let socket = opens(&server.address, "9.9.9.9").await;
            is_told_to_update(socket).await
        });
        // They all stay connected.
        let all = timeout(Duration::from_secs(20), join_all(apps)).await;
        assert_eq!(all.expect("some still wait").len(), 200);
        server.close().await;
    }

    #[test]
    fn a_build_without_a_version_is_no_server_that_still_moves() {
        for own in ["0.1.0", "0.0.0-dev", "development", ""] {
            assert_eq!(reported(own), "2.0.0", "{own}");
        }
        for released in ["2.0.0-rc.1", "2.0.0", "2.10.3", "10.0.0"] {
            assert_eq!(reported(released), released);
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn old_clients_learn_what_visitors_may_see_and_nothing_else() {
        let started = server_with(modules(), |settings| {
            for (name, value) in [
                ("AULORA_LEGACY_ORIGIN", "https://convex.example"),
                ("GITHUB_CLIENT_ID", "github-id"),
                ("GITHUB_CLIENT_SECRET", "synthetic-github"),
                ("OIDC_ISSUER", "https://id.example"),
                (
                    "OIDC_DISCOVERY_URL",
                    "https://id.example/.well-known/openid-configuration",
                ),
                ("OIDC_CLIENT_ID", "oidc-id"),
                ("OIDC_CLIENT_SECRET", "synthetic-oidc"),
                ("AUTH_LOCAL_SIGNUP", "false"),
            ] {
                settings.env = settings.env.with(name, value);
            }
        });
        let Some(server) = started.await else {
            return;
        };
        // A sign-in that comes back sends the browser elsewhere.
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let at = |path: &str| format!("http://{}{path}", server.address);
        let read = async |path: &str| {
            let reply = http.get(at(path)).send().await.unwrap();
            serde_json::from_str::<Value>(&reply.text().await.unwrap()).unwrap()
        };
        let call = async |path: &str, function: &str| {
            let body = json!({"path": function, "format": "json", "args": [{}]});
            let request = http
                .post(at(path))
                .header("content-type", "application/json");
            let reply = request.body(body.to_string()).send().await.unwrap();
            (reply.status().as_u16(), reply.text().await.unwrap())
        };

        let discovery = read("/.well-known/aulora.json").await;
        assert_eq!(discovery["apiVersion"], 1);
        assert_eq!(discovery["convexUrl"], "https://convex.example");
        assert_eq!(discovery["siteUrl"], "https://team.example");
        assert_eq!(
            discovery["auth"]["local"],
            json!({"enabled": true, "signup": false})
        );
        assert_eq!(discovery["auth"]["providers"][0]["id"], "github");
        assert_eq!(discovery["auth"]["providers"][1]["clientId"], "oidc-id");
        assert_eq!(discovery["encryption"]["provider"], "local");

        let (status, config) = call("/api/query", "server:publicConfig").await;
        assert_eq!(status, 200);
        assert!(config.contains(r#""minClientVersion":"2.0.0""#));
        for text in [discovery.to_string(), config] {
            assert!(!text.contains("synthetic-"), "a secret got out: {text}");
        }
        for (path, function) in [
            ("/api/query", "messages:list"),
            ("/api/mutation", "messages:send"),
            ("/api/action", "files:download"),
        ] {
            assert_eq!(call(path, function).await.0, 560, "{path}");
        }

        // The new server keeps its own routes next to these.
        let status = async |path: &str| {
            let reply = http.get(at(path)).send().await.unwrap();
            reply.status().as_u16()
        };
        assert_eq!(status("/api/auth/get-session").await, 401);
        assert_ne!(status("/api/auth/callback/github").await, 404);
        assert_eq!(status("/.well-known/aulora-v2.json").await, 200);

        let mut ctx = Ctx::begin(&server.state, None).await.unwrap();
        sqlx::query("UPDATE workspace SET name = 'Renamed'")
            .execute(ctx.db())
            .await
            .unwrap();
        ctx.emit("workspace", "workspace", json!({}));
        ctx.commit().await.unwrap();
        for _ in 0..50 {
            if read("/.well-known/aulora.json").await["name"] == "Renamed" {
                return server.close().await;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the change never arrived");
    }
}
