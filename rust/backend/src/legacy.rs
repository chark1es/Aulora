//! Mounts the adapter that tells 1.x clients to update. It gets a copy of what
//! signed-out visitors may see, and this keeps the copy current. The adapter
//! itself can't reach the database: see its README.
use crate::{Result, State, access, hub::Wake, identity};
use anyhow::Context;
use aulora_legacy::{Encryption, Limits, MIN_CLIENT_VERSION, PublicConfig, Settings};
use axum::Router;
use std::{sync::Arc, time::Duration};
use tokio::sync::{broadcast, watch};

/// Not every setting announces its change.
const EVERY: Duration = Duration::from_secs(30);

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
    Ok(Some(aulora_legacy::router(&config, Limits::default())))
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
        name: front.shown.name,
        icon_seed: front.shown.icon_seed,
        description: front.shown.description,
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
    use crate::{Ctx, modules, support::server_with};
    use serde_json::{Value, json};
    use std::time::Duration;

    #[test]
    fn a_build_without_a_version_is_no_server_that_still_moves() {
        for own in ["0.1.0", "0.0.0-dev", "development", ""] {
            assert_eq!(super::reported(own), "2.0.0", "{own}");
        }
        for released in ["2.0.0-rc.1", "2.0.0", "2.10.3", "10.0.0"] {
            assert_eq!(super::reported(released), released);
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
