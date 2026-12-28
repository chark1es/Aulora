//! What the server does before it may serve. While its key manager is away, such
//! as a Vault that is sealed after a restart, it stays up, says so, and tries
//! again. After an update it is on trial until `auloractl` accepts it: whatever
//! people wrote before that would be lost if the old version came back.
use crate::{Module, Settings, State, http, installation, jobs, keys::Away, start, stopped};
use axum::{
    Json, Router,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use serde_json::json;
use sqlx::PgPool;
use std::{net::TcpListener as Socket, time::Duration};
use tokio::{
    net::TcpListener,
    sync::{oneshot, watch},
};

/// The pause before a key manager is asked again, and [`longer`] each time.
pub(crate) const FIRST: Duration = Duration::from_secs(1);
const LONGEST: Duration = Duration::from_secs(10);
/// How often a version on trial looks whether it was accepted.
const LOOK: Duration = Duration::from_secs(1);

pub(crate) fn longer(pause: Duration) -> Duration {
    (pause * 2).min(LONGEST)
}

/// Like [`start`], and listens. While the encryption key is away it tries again
/// and again. Every other error ends it, because waiting wouldn't help. It
/// returns once people may come in, or `None` if the process was asked to stop.
pub async fn start_serving(
    pool: &PgPool,
    settings: &Settings,
    features: fn() -> Vec<Module>,
    address: &str,
) -> anyhow::Result<Option<(Router, State, TcpListener)>> {
    let stop = stopped();
    tokio::pin!(stop);
    // One socket from the first answer on, so that no visitor is refused when
    // somebody else takes over behind it.
    let mut socket: Option<Socket> = None;
    let mut waits: Option<(Away, watch::Sender<String>, Open)> = None;
    let mut delay = FIRST;
    let (router, state) = loop {
        let away = match start(pool.clone(), settings.clone(), features()).await {
            Ok(started) => break started,
            Err(e) => e.downcast::<Away>()?,
        };
        if waits.as_ref().is_none_or(|(before, ..)| *before != away) {
            eprintln!("{away}. The server waits for it");
        }
        waits = Some(match waits {
            Some((_, reason, open)) => {
                reason.send_replace(away.to_string());
                (away, reason, open)
            }
            None => {
                let (reason, shown) = watch::channel(away.to_string());
                let open = answer(listen(&mut socket, address).await?, waiting(shown))?;
                (away, reason, open)
            }
        });
        tokio::select! {
            () = tokio::time::sleep(delay) => {}
            () = &mut stop => return Ok(None),
        }
        delay = longer(delay);
    };
    if waits.take().is_some() {
        eprintln!("the encryption key is there");
    }
    if installation::trial_since(pool).await?.is_some() {
        eprintln!(
            "this version is on trial. It runs no jobs and answers nobody until it's accepted"
        );
        let _open = answer(listen(&mut socket, address).await?, on_trial(&state))?;
        loop {
            tokio::select! {
                () = tokio::time::sleep(LOOK) => {}
                () = &mut stop => return Ok(None),
            }
            // While the database is away, nobody has accepted anything.
            if matches!(installation::trial_since(pool).await, Ok(None)) {
                break;
            }
        }
        eprintln!("this version was accepted");
        // Left out by `start`, so that a trial leaves nothing behind.
        jobs::schedule(&state)
            .await
            .map_err(|e| anyhow::anyhow!("{e:?}"))?;
    }
    listen(&mut socket, address).await?;
    let socket = socket.expect("it was just opened");
    Ok(Some((router, state, TcpListener::from_std(socket)?)))
}

async fn listen<'a>(socket: &'a mut Option<Socket>, address: &str) -> std::io::Result<&'a Socket> {
    if socket.is_none() {
        *socket = Some(TcpListener::bind(address).await?.into_std()?);
    }
    Ok(socket.as_ref().expect("it was just opened"))
}

/// Whoever answers stops when this is dropped.
type Open = oneshot::Sender<()>;

fn answer(socket: &Socket, router: Router) -> std::io::Result<Open> {
    let front = TcpListener::from_std(socket.try_clone()?)?;
    let (open, closed) = oneshot::channel::<()>();
    tokio::spawn(async move {
        let _ = axum::serve(front, router)
            .with_graceful_shutdown(async move {
                let _ = closed.await;
            })
            .await;
    });
    Ok(open)
}

fn waiting(reason: watch::Receiver<String>) -> Router {
    Router::new()
        .route("/health/live", get(async || "ok"))
        .route(
            "/health/ready",
            get(move || async move { unavailable(&reason.borrow()) }),
        )
        .fallback(async || unavailable("The server is starting. Try again soon."))
}

fn on_trial(state: &State) -> Router {
    Router::new()
        .route("/health/live", get(async || "ok"))
        .route("/health/ready", get(http::ready_on_trial))
        .fallback(async || unavailable("The server is being updated. Try again soon."))
        .with_state(state.clone())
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
