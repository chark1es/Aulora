//! What the server does while its key manager is away, such as a Vault that is
//! sealed after a restart: it stays up, says so, and serves once the key is there.
use crate::{Module, Settings, State, keys::Away, start, stopped};
use axum::{
    Json, Router,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use serde_json::json;
use sqlx::PgPool;
use std::time::Duration;
use tokio::{
    net::TcpListener,
    sync::{oneshot, watch},
};

/// The pause before a key manager is asked again, and [`longer`] each time.
pub(crate) const FIRST: Duration = Duration::from_secs(1);
const LONGEST: Duration = Duration::from_secs(10);

pub(crate) fn longer(pause: Duration) -> Duration {
    (pause * 2).min(LONGEST)
}

/// Like [`start`], and listens. While the encryption key is away it tries again
/// and again. Every other error ends it, because waiting wouldn't help. `None`
/// if the process was asked to stop meanwhile.
pub async fn start_serving(
    pool: &PgPool,
    settings: &Settings,
    features: fn() -> Vec<Module>,
    address: &str,
) -> anyhow::Result<Option<(Router, State, TcpListener)>> {
    let mut away = match start(pool.clone(), settings.clone(), features()).await {
        Ok((router, state)) => {
            let listener = TcpListener::bind(address).await?;
            return Ok(Some((router, state, listener)));
        }
        Err(e) => e.downcast::<Away>()?,
    };
    // Two handles of one socket, so that no visitor is refused in between.
    let listener = TcpListener::bind(address).await?.into_std()?;
    let front = TcpListener::from_std(listener.try_clone()?)?;
    let (reason, shown) = watch::channel(away.to_string());
    // However this function ends, the front ends with it.
    let (_open, closed) = oneshot::channel::<()>();
    tokio::spawn(async move {
        let _ = axum::serve(front, router(shown))
            .with_graceful_shutdown(async move {
                let _ = closed.await;
            })
            .await;
    });
    eprintln!("{away}. The server waits for it");
    let stop = stopped();
    tokio::pin!(stop);
    let mut delay = FIRST;
    loop {
        tokio::select! {
            () = tokio::time::sleep(delay) => {}
            () = &mut stop => return Ok(None),
        }
        delay = longer(delay);
        match start(pool.clone(), settings.clone(), features()).await {
            Ok((router, state)) => {
                eprintln!("the encryption key is there");
                let listener = TcpListener::from_std(listener)?;
                return Ok(Some((router, state, listener)));
            }
            Err(e) => {
                let now = e.downcast::<Away>()?;
                if now != away {
                    eprintln!("{now}. The server waits for it");
                    reason.send_replace(now.to_string());
                    away = now;
                }
            }
        }
    }
}

fn router(reason: watch::Receiver<String>) -> Router {
    Router::new()
        .route("/health/live", get(async || "ok"))
        .route(
            "/health/ready",
            get(move || async move { unavailable(&reason.borrow()) }),
        )
        .fallback(async || unavailable("The server is starting. Try again soon."))
}

fn unavailable(message: &str) -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [
            (header::RETRY_AFTER, "15"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        Json(json!({"code": "unavailable", "message": message})),
    )
        .into_response()
}
