//! The requests of the transcriber, as in 1.x, and the download of its model.
use super::{
    Runtime,
    ingest::{self, Batch},
    service_changed, settings,
    settings::STALE_MS,
};
use crate::{
    Ctx, Error, Handle, Job, Outbound, Result, Run, State, access,
    meetings::one_line,
    seats::{Broken, Who, collect},
};
use aulora_api::{
    access::Addon,
    transcripts::{InstallModel, MODELS, ModelStatus},
};
use axum::{
    Json, Router,
    body::Body,
    extract::State as Shared,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;

const MAX_BODY: usize = 256 * 1024;
/// A busy row isn't written for every sign of life.
const SEEN_MS: i64 = 30_000;
/// A download that nobody reports on any more.
const DOWNLOAD_MS: i64 = 60_000;
const MAX_MODEL: usize = 40;
const MAX_ERROR: usize = 300;

pub(super) fn routes() -> Router<State> {
    Router::new()
        .route("/transcription/hello", post(hello))
        .route("/transcription/model", post(model))
        .route("/transcription/ingest", post(ingest))
}

fn answer(status: StatusCode, body: Value) -> Response {
    let mut response = (status, Json(body)).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn refuse(status: StatusCode, error: &str) -> Response {
    answer(status, json!({"error": error}))
}

fn done(result: Result<()>) -> Response {
    match result {
        Ok(()) => answer(StatusCode::OK, json!({"ok": true})),
        Err(e) => unavailable(e),
    }
}

/// The transcriber tries again after this, and after nothing else.
fn unavailable(e: Error) -> Response {
    drop(e.into_failure());
    refuse(StatusCode::SERVICE_UNAVAILABLE, "unavailable")
}

/// The body, if the transcriber sent it.
async fn body<T: serde::de::DeserializeOwned>(
    state: &State,
    headers: &HeaderMap,
    body: Body,
) -> Result<T, StatusCode> {
    let runtime = Runtime::of(state.env()).ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let given = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if !runtime.sent(given) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let sent = collect(body, MAX_BODY, state.bodies(), Who::One("transcriber")).await;
    let sent = sent.map_err(|broken| match broken {
        Broken::Busy => StatusCode::SERVICE_UNAVAILABLE,
        Broken::TooLarge | Broken::Gone => StatusCode::BAD_REQUEST,
    })?;
    serde_json::from_slice(&sent.bytes).map_err(|_| StatusCode::BAD_REQUEST)
}

fn wrong(status: StatusCode) -> Response {
    refuse(
        status,
        match status {
            StatusCode::SERVICE_UNAVAILABLE => "transcription_unavailable",
            StatusCode::UNAUTHORIZED => "unauthorized",
            _ => "invalid_body",
        },
    )
}

async fn ingest(Shared(state): Shared<State>, headers: HeaderMap, sent: Body) -> Response {
    let batch: Batch = match body(&state, &headers, sent).await {
        Ok(batch) => batch,
        Err(status) => return wrong(status),
    };
    if !batch.is_well_formed() {
        return wrong(StatusCode::BAD_REQUEST);
    }
    match ingest::store(&state, batch).await {
        Ok(Some(accepted)) => answer(StatusCode::OK, json!({"ok": true, "accepted": accepted})),
        // It says no more, because the reason doesn't help the transcriber.
        Ok(None) => refuse(StatusCode::BAD_REQUEST, "rejected"),
        Err(e) => unavailable(e),
    }
}

/// What the transcriber says about itself every minute.
#[derive(Default)]
struct Hello {
    /// `None` if it didn't say.
    ready: Option<bool>,
    model: Option<String>,
    error: Option<String>,
    downloading: bool,
}

/// A field that can't be read counts as missing, because the transcriber is there
/// all the same.
fn read_hello(body: &Value) -> Hello {
    let text = |field: &str, max: usize| {
        let text = body[field].as_str().filter(|text| text.len() <= max);
        text.filter(|text| !text.is_empty()).map(str::to_owned)
    };
    Hello {
        ready: match body["loadedStatus"].as_str() {
            Some("ready") => Some(true),
            Some("not_installed") => Some(false),
            _ => None,
        },
        model: text("loadedModelId", MAX_MODEL).filter(|model| MODELS.contains(&model.as_str())),
        error: text("loadedError", MAX_ERROR),
        downloading: body["downloadActive"].as_bool() == Some(true),
    }
}

async fn hello(Shared(state): Shared<State>, headers: HeaderMap, sent: Body) -> Response {
    match body::<Value>(&state, &headers, sent).await {
        Ok(wire) if wire.is_object() => done(greet(&state, &read_hello(&wire)).await),
        Ok(_) => wrong(StatusCode::BAD_REQUEST),
        Err(status) => wrong(status),
    }
}

/// What to store about the speech model.
struct Speech<'a> {
    model: &'a str,
    status: ModelStatus,
    progress: Option<i32>,
    error: Option<&'a str>,
}

async fn set_speech(db: &mut PgConnection, now: i64, speech: &Speech<'_>) -> Result<()> {
    sqlx::query(
        "UPDATE transcription SET speech_model = $1, speech_status = $2, speech_progress = $3,
            speech_error = $4, speech_at = $5",
    )
    .bind(speech.model)
    .bind(match speech.status {
        ModelStatus::NotInstalled => "not_installed",
        ModelStatus::Downloading => "downloading",
        ModelStatus::Ready => "ready",
        ModelStatus::Failed => "error",
    })
    .bind(speech.progress)
    .bind(speech.error)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

async fn greet(state: &State, hello: &Hello) -> Result<()> {
    let mut ctx = Ctx::begin(state, None).await?;
    let now = ctx.now;
    let config = settings::lock(ctx.db()).await?;
    let before = config.service(state, now);
    let loaded = hello.model.as_deref().filter(|_| hello.ready == Some(true));
    let ready = hello.ready.map_or(config.loaded, |_| loaded.is_some());
    let stale = config.seen_at.is_none_or(|at| now - at >= SEEN_MS);
    if stale || ready != config.loaded {
        sqlx::query("UPDATE transcription SET seen_at = $1, loaded = $2")
            .bind(now)
            .bind(ready)
            .execute(ctx.db())
            .await?;
    }
    let chosen = config.speech_model.as_str();
    let silent = config.speech_at.is_none_or(|at| now - at >= DOWNLOAD_MS);
    let downloading = config.speech_status == ModelStatus::Downloading;
    if loaded != Some(chosen) && downloading && !hello.downloading && silent {
        let speech = Speech {
            model: chosen,
            status: ModelStatus::Failed,
            progress: None,
            error: Some("The download was interrupted."),
        };
        set_speech(ctx.db(), now, &speech).await?;
    } else if let Some(model) = loaded {
        // Never another model than the chosen one, unless there was none yet.
        let adopts = model == chosen || config.speech_status == ModelStatus::NotInstalled;
        let error = hello.error.as_deref();
        let same = model == chosen
            && config.speech_status == ModelStatus::Ready
            && config.speech_error.as_deref() == error;
        if adopts && !same {
            let speech = Speech {
                model,
                status: ModelStatus::Ready,
                progress: Some(100),
                error,
            };
            set_speech(ctx.db(), now, &speech).await?;
        }
    }
    if settings::load(ctx.db()).await?.service(state, now) != before {
        service_changed(&mut ctx);
    }
    ctx.commit().await
}

/// How a download goes.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    model_id: String,
    status: String,
    progress: Option<f64>,
    error: Option<String>,
}

async fn model(Shared(state): Shared<State>, headers: HeaderMap, sent: Body) -> Response {
    let wire: Progress = match body(&state, &headers, sent).await {
        Ok(wire) => wire,
        Err(status) => return wrong(status),
    };
    let status = match wire.status.as_str() {
        "not_installed" => ModelStatus::NotInstalled,
        "downloading" => ModelStatus::Downloading,
        "ready" => ModelStatus::Ready,
        "error" => ModelStatus::Failed,
        _ => return wrong(StatusCode::BAD_REQUEST),
    };
    let long = |text: &String| text.chars().count() > MAX_ERROR;
    if wire.model_id.len() > MAX_MODEL || wire.error.as_ref().is_some_and(long) {
        return wrong(StatusCode::BAD_REQUEST);
    }
    done(report(&state, &wire, status).await)
}

async fn report(state: &State, wire: &Progress, status: ModelStatus) -> Result<()> {
    if !MODELS.contains(&wire.model_id.as_str()) {
        return Ok(());
    }
    let mut ctx = Ctx::begin(state, None).await?;
    let now = ctx.now;
    settings::lock(ctx.db()).await?;
    let speech = Speech {
        model: &wire.model_id,
        status,
        progress: match (wire.progress, status) {
            (Some(progress), _) => Some(progress.clamp(0.0, 100.0) as i32),
            (None, ModelStatus::Ready) => Some(100),
            (None, _) => None,
        },
        error: wire.error.as_deref(),
    };
    set_speech(ctx.db(), now, &speech).await?;
    service_changed(&mut ctx);
    ctx.commit().await
}

/// Asks the transcriber to download a model.
#[derive(Serialize, Deserialize)]
pub(super) struct Install {
    model: String,
    asked_at: i64,
}

impl Handle for InstallModel {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let now = ctx.now;
        access::require_addon(ctx.db(), Addon::Transcription).await?;
        settings::manage(ctx).await?;
        if !MODELS.contains(&self.model.as_str()) {
            return Err(Error::invalid("This server doesn't know that model."));
        }
        if Runtime::of(ctx.state.env()).is_none() {
            return Err(Error::conflict("This server has no transcription service."));
        }
        settings::lock(ctx.db()).await?;
        let speech = Speech {
            model: &self.model,
            status: ModelStatus::Downloading,
            progress: None,
            error: None,
        };
        set_speech(ctx.db(), now, &speech).await?;
        service_changed(ctx);
        let job = Install {
            model: self.model.clone(),
            asked_at: now,
        };
        ctx.enqueue(&job, Some("model"), now).await?;
        let about = json!({"model": self.model});
        access::audit(ctx, "transcription.downloadModel", None, about).await
    }
}

impl Job for Install {
    const KIND: &'static str = "transcripts.install";
    const LANE: crate::Lane = crate::Lane::Models;

    async fn run(self, run: &Run) -> Result<()> {
        let state = &run.state;
        let error = match Runtime::of(state.env()) {
            Some(runtime) => runtime.install(state.outbound(), &self.model).await.err(),
            None => Some("This server has no transcription service.".into()),
        };
        let Some(error) = error else {
            return Ok(());
        };
        // Not `Run::begin`, because the command locks the settings before the job.
        let mut ctx = Ctx::begin(state, None).await?;
        let now = ctx.now;
        let config = settings::lock(ctx.db()).await?;
        // Someone may have asked again, or the transcriber has reported since.
        if config.speech_status == ModelStatus::Downloading
            && config.speech_at == Some(self.asked_at)
        {
            let speech = Speech {
                model: &self.model,
                status: ModelStatus::Failed,
                progress: None,
                error: Some(&error),
            };
            set_speech(ctx.db(), now, &speech).await?;
            service_changed(&mut ctx);
        }
        ctx.commit().await
    }
}

/// How the transcriber is, for whoever runs the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranscriberHealth {
    /// This server has no `TRANSCRIBER_TOKEN`.
    NotSetUp,
    /// Nothing answers at `TRANSCRIBER_URL`.
    Unreachable,
    /// It answers, but hasn't reported here for minutes. Usually it has another
    /// `TRANSCRIBER_TOKEN`, or doesn't know the address of this server.
    Silent,
    /// It works and has no model yet, or is downloading one.
    WithoutModel {
        downloading: bool,
    },
    /// Its model can't be used, and why, on one line.
    Failed(String),
    Ready {
        model: String,
    },
}

/// Asks the transcriber how it is. This makes a request, so don't hold a
/// transaction meanwhile. It works with the addon switched off too.
pub async fn transcriber_health(state: &State) -> Result<TranscriberHealth> {
    ask_transcriber(state, state.outbound()).await
}

/// The same over another network, because a held copy's own reaches nobody.
pub(crate) async fn ask_transcriber(
    state: &State,
    outbound: &Outbound,
) -> Result<TranscriberHealth> {
    let Some(runtime) = Runtime::of(state.env()) else {
        return Ok(TranscriberHealth::NotSetUp);
    };
    let Some(health) = runtime.health(outbound).await else {
        return Ok(TranscriberHealth::Unreachable);
    };
    let seen_at = {
        let mut db = state.pool().acquire().await?;
        settings::load(&mut db).await?.seen_at
    };
    if seen_at.is_none_or(|at| state.now() - at > STALE_MS) {
        return Ok(TranscriberHealth::Silent);
    }
    Ok(match (health.status.as_str(), health.model_id) {
        ("ready", Some(model)) => TranscriberHealth::Ready { model },
        ("error", _) => {
            let error = one_line(&health.error.unwrap_or_default());
            TranscriberHealth::Failed(error.chars().take(MAX_ERROR).collect())
        }
        (status, _) => TranscriberHealth::WithoutModel {
            downloading: status == "downloading",
        },
    })
}

/// Tells everyone when the transcriber has fallen silent. It can't say so itself.
pub(super) async fn sweep(state: &State) -> Result<()> {
    let mut ctx = Ctx::begin(state, None).await?;
    let silence = settings::load(ctx.db())
        .await?
        .seen_at
        .map(|at| ctx.now - at);
    // Once or twice, because this runs every minute.
    if silence.is_some_and(|ms| (STALE_MS..STALE_MS + 120_000).contains(&ms)) {
        service_changed(&mut ctx);
    }
    ctx.commit().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hello_counts_whatever_it_says() {
        let vector =
            include_str!("../../../../../infra/transcriber/test/fixtures/hello-cold-start.json");
        let cold = read_hello(&serde_json::from_str(vector).unwrap());
        assert_eq!((cold.ready, cold.model), (Some(false), None));
        let hello = read_hello(&json!({"loadedStatus": "ready", "loadedModelId": MODELS[0]}));
        assert_eq!(
            (hello.ready, hello.model.as_deref()),
            (Some(true), Some(MODELS[0]))
        );
        let odd = read_hello(&json!({
            "loadedStatus": 1, "loadedModelId": null, "loadedError": ["a"], "downloadActive": "yes",
        }));
        assert_eq!(
            (odd.ready, odd.model, odd.error, odd.downloading),
            (None, None, None, false)
        );
        let old = read_hello(&json!({"loadedStatus": "ready", "loadedModelId": "whisper"}));
        assert_eq!((old.ready, old.model), (Some(true), None));
    }
}
