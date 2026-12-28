//! How transcripts are made, kept and summarized. The key of the summary service
//! goes in here and never comes out again.
use super::{endpoint, runtime::Runtime, service_changed};
use crate::{
    Answer, Caller, Ctx, Error, Result, State, View,
    access::{self, Permission, Scope},
    http::Body,
    limit,
};
use aulora_api::{
    access::Addon,
    transcripts::{
        ChangeTranscription, GetService, GetTranscriptionSettings, MAX_RETENTION_DAYS, MODELS,
        ModelStatus, Provider, Service, TestSummaries, TranscriptionSettings, path,
    },
};
use aulora_crypto::{Context, scope};
use axum::{Json, Router, extract::State as Shared, routing::post};
use serde_json::json;
use sqlx::{PgConnection, Row as _};

/// A transcriber that hasn't reported for this long isn't there.
pub(super) const STALE_MS: i64 = 180_000;
const MAX_URL: usize = 500;
const MAX_MODEL: usize = 200;
const MAX_LANGUAGE: usize = 40;
const MAX_STYLE: usize = 200;
const MAX_KEY: usize = 1_000;

/// The one row, as it is stored.
pub(super) struct Config {
    id: String,
    pub provider: Provider,
    pub base_url: String,
    /// Sealed.
    key: Option<String>,
    pub model: String,
    pub language: Option<String>,
    pub style: Option<String>,
    pub retention_days: i64,
    pub speech_model: String,
    pub speech_status: ModelStatus,
    speech_progress: Option<i32>,
    pub speech_error: Option<String>,
    pub speech_at: Option<i64>,
    pub seen_at: Option<i64>,
    pub loaded: bool,
}

async fn read(db: &mut PgConnection, lock: bool) -> Result<Config> {
    let raw = sqlx::query(match lock {
        true => "SELECT * FROM transcription FOR UPDATE",
        false => "SELECT * FROM transcription",
    })
    .fetch_one(db)
    .await?;
    let mut config = Config {
        id: raw.try_get("id")?,
        provider: match raw.try_get::<&str, _>("provider")? {
            "openai_compatible" => Provider::OpenaiCompatible,
            _ => Provider::Openrouter,
        },
        base_url: raw.try_get("base_url")?,
        key: raw.try_get("api_key")?,
        model: raw.try_get("model")?,
        language: raw.try_get("language")?,
        style: raw.try_get("style")?,
        retention_days: raw.try_get("retention_days")?,
        speech_model: raw.try_get("speech_model")?,
        speech_status: match raw.try_get::<&str, _>("speech_status")? {
            "downloading" => ModelStatus::Downloading,
            "ready" => ModelStatus::Ready,
            "error" => ModelStatus::Failed,
            _ => ModelStatus::NotInstalled,
        },
        speech_progress: raw.try_get("speech_progress")?,
        speech_error: raw.try_get("speech_error")?,
        speech_at: raw.try_get("speech_at")?,
        seen_at: raw.try_get("seen_at")?,
        loaded: raw.try_get("loaded")?,
    };
    if !MODELS.contains(&config.speech_model.as_str()) {
        // One of an older release. It is of no use any more.
        config.speech_model = MODELS[0].into();
        config.speech_status = ModelStatus::NotInstalled;
        config.speech_progress = None;
        config.speech_error = None;
    }
    Ok(config)
}

pub(super) async fn load(db: &mut PgConnection) -> Result<Config> {
    read(db, false).await
}

pub(super) async fn lock(db: &mut PgConnection) -> Result<Config> {
    read(db, true).await
}

pub(super) async fn is_on(db: &mut PgConnection) -> Result<bool> {
    let settings = access::settings(db).await?;
    Ok(settings.addons.contains(&Addon::Transcription))
}

fn context(id: &str) -> Context {
    Context::new(scope::TRANSCRIPT_CONFIG).record(id)
}

impl Config {
    pub fn has_key(&self) -> bool {
        self.key.is_some()
    }

    fn open_key(&self, state: &State) -> Result<Option<String>> {
        let key = self.key.as_deref();
        key.map(|sealed| state.keys().open_string(&context(&self.id), sealed))
            .transpose()
            .map_err(|e| anyhow::Error::from(e).into())
    }

    /// Where to have summaries written. `None` without a key, and an error that
    /// people can read if the address can't be used.
    pub fn writer(&self, state: &State) -> Result<Option<Result<endpoint::Writer, String>>> {
        let writer = |key| -> Result<endpoint::Writer, String> {
            Ok(endpoint::Writer {
                provider: self.provider,
                route: endpoint::check(state.env(), &self.base_url)?,
                key,
                model: self.model.clone(),
            })
        };
        Ok(self.open_key(state)?.map(writer))
    }

    pub fn service(&self, state: &State, now: i64) -> Service {
        let seen = self.seen_at.is_some_and(|at| now - at <= STALE_MS);
        let installed = seen && Runtime::of(state.env()).is_some();
        Service {
            installed,
            ready: installed && self.loaded,
            model: self.speech_model.clone(),
            model_status: self.speech_status,
            progress: self.speech_progress,
            error: self.speech_error.clone(),
        }
    }
}

/// Why no summary will be written, for whoever runs the server. It asks nobody, and
/// an addon that is off or has no key is no problem.
pub(crate) async fn summary_problem(state: &State) -> Result<Option<String>> {
    let config = {
        let mut db = state.pool().acquire().await?;
        if !is_on(&mut db).await? {
            return Ok(None);
        }
        load(&mut db).await?
    };
    let unreadable = endpoint::unreadable(state.env());
    if !unreadable.is_empty() {
        return Ok(Some(format!(
            "{} has entries that aren't host or host:port: {}",
            endpoint::ALLOWED,
            unreadable.join(", ")
        )));
    }
    let address = endpoint::check(state.env(), &config.base_url);
    Ok(address.err().filter(|_| config.has_key()))
}

pub(super) fn routes() -> Router<State> {
    Router::new()
        .route(path::SETTINGS, post(change))
        .route(path::TEST, post(test))
}

impl Answer for GetTranscriptionSettings {
    async fn run(self, view: &mut View) -> Result<TranscriptionSettings> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let (manage, workspace) = (Permission::ManageTranscription, Scope::Workspace);
        access::allowed(view.db(), &user, manage, &workspace, now).await?;
        let config = load(view.db()).await?;
        Ok(TranscriptionSettings {
            service: config.service(&state, now),
            has_key: config.has_key(),
            address_problem: endpoint::check(state.env(), &config.base_url).err(),
            provider: config.provider,
            base_url: config.base_url,
            model: config.model,
            language: config.language,
            style: config.style,
            retention_days: config.retention_days,
        })
    }
}

impl Answer for GetService {
    async fn run(self, view: &mut View) -> Result<Service> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let db = view.db();
        access::require_addon(db, Addon::Transcription).await?;
        let rights = access::effective(db, &user, &Scope::Workspace, now).await?;
        let any = [
            Permission::StartTranscription,
            Permission::ViewTranscripts,
            Permission::ManageTranscription,
        ];
        if !any.into_iter().any(|one| rights.permissions.has(one)) {
            return Err(Error::denied());
        }
        Ok(load(db).await?.service(&state, now))
    }
}

/// A trimmed choice. An empty one means that nothing was chosen.
fn choice(value: &str, what: &str, max: usize) -> Result<Option<String>> {
    let value = value.trim();
    if value.chars().count() > max || value.chars().any(char::is_control) {
        return Err(Error::invalid(format!(
            "{what} can have at most {max} characters, on one line."
        )));
    }
    Ok((!value.is_empty()).then(|| value.to_owned()))
}

/// A saved key goes only to the service that it was entered for, so whoever may
/// change the address can't send it to themselves.
fn check_key(before: &Config, base_url: &str, new_key: Option<&str>) -> Result<()> {
    let entered = new_key.is_some_and(|key| !key.trim().is_empty());
    let same = endpoint::origin(&before.base_url) == endpoint::origin(base_url);
    if !before.has_key() || entered || same {
        return Ok(());
    }
    Err(Error::invalid(
        "Enter the key again to use it with another address.",
    ))
}

async fn change(
    Shared(state): Shared<State>,
    caller: Caller,
    Body(wire): Body<ChangeTranscription>,
) -> Result<Json<()>> {
    let mut ctx = Ctx::begin(&state, Some(caller.clone())).await?;
    let now = ctx.now;
    caller.again(ctx.db(), now, true).await?;
    manage(&mut ctx).await?;
    save(&mut ctx, wire).await?;
    ctx.commit().await?;
    Ok(Json(()))
}

async fn save(ctx: &mut Ctx, wire: ChangeTranscription) -> Result<()> {
    let state = ctx.state.clone();
    let before = lock(ctx.db()).await?;
    let provider = wire.provider.unwrap_or(before.provider);
    let base_url = match &wire.base_url {
        Some(url) => choice(url, "The address", MAX_URL)?
            .ok_or_else(|| Error::invalid("Enter the address of the summary service."))?,
        None => before.base_url.clone(),
    };
    if base_url != before.base_url {
        endpoint::check(state.env(), &base_url).map_err(Error::invalid)?;
        // Removing the key together with the address is fine.
        if wire.key.as_deref() != Some("") {
            check_key(&before, &base_url, wire.key.as_deref())?;
        }
    }
    let model = match &wire.model {
        Some(model) => choice(model, "The model", MAX_MODEL)?.unwrap_or_default(),
        None => before.model.clone(),
    };
    let language = match &wire.language {
        Some(language) => choice(language, "The language", MAX_LANGUAGE)?,
        None => before.language.clone(),
    };
    let style = match &wire.style {
        Some(style) => choice(style, "The style", MAX_STYLE)?,
        None => before.style.clone(),
    };
    let key = match &wire.key {
        Some(key) => choice(key, "The key", MAX_KEY)?
            .map(|key| state.keys().seal_string(&context(&before.id), &key))
            .transpose()
            .map_err(anyhow::Error::from)?,
        None => before.key.clone(),
    };
    let days = wire.retention_days.unwrap_or(before.retention_days);
    let retention_days = days.clamp(0, MAX_RETENTION_DAYS);
    sqlx::query(
        "UPDATE transcription SET provider = $1, base_url = $2, api_key = $3, model = $4,
            language = $5, style = $6, retention_days = $7",
    )
    .bind(match provider {
        Provider::Openrouter => "openrouter",
        Provider::OpenaiCompatible => "openai_compatible",
    })
    .bind(&base_url)
    .bind(key)
    .bind(model)
    .bind(language)
    .bind(style)
    .bind(retention_days)
    .execute(ctx.db())
    .await?;
    service_changed(ctx);
    let about = json!({"provider": provider, "retentionDays": retention_days});
    access::audit(ctx, "transcription.updateConfig", None, about).await
}

/// Asks the summary service for one word, so that whoever fills in the form sees
/// at once whether it works.
async fn test(
    Shared(state): Shared<State>,
    caller: Caller,
    Body(wire): Body<TestSummaries>,
) -> Result<Json<()>> {
    let now = state.now();
    let writer = {
        let mut db = state.pool().acquire().await?;
        let (manage, workspace) = (Permission::ManageTranscription, Scope::Workspace);
        access::require_addon(&mut db, Addon::Transcription).await?;
        access::allowed(&mut db, &caller.user, manage, &workspace, now).await?;
        let key = format!("transcripts.test:{}", caller.user);
        limit::take(&mut db, now, &key, 5, 5).await?;
        let saved = load(&mut db).await?;
        let given = |value: Option<String>| {
            let value = value.map(|value| value.trim().to_owned());
            value.filter(|value| !value.is_empty())
        };
        let base_url = given(wire.base_url).unwrap_or_else(|| saved.base_url.clone());
        let entered = given(wire.key);
        check_key(&saved, &base_url, entered.as_deref())?;
        let key = match entered {
            Some(key) => Some(key),
            None => saved.open_key(&state)?,
        };
        endpoint::Writer {
            provider: wire.provider.unwrap_or(saved.provider),
            route: endpoint::check(state.env(), &base_url).map_err(Error::invalid)?,
            key: key.ok_or_else(|| Error::conflict("Add a key first."))?,
            model: given(wire.model).unwrap_or(saved.model),
        }
    };
    writer
        .test(state.outbound())
        .await
        .map_err(Error::conflict)?;
    Ok(Json(()))
}

/// For a command of whoever may manage transcription.
pub(super) async fn manage(ctx: &mut Ctx) -> Result<()> {
    let (user, now) = (ctx.user()?, ctx.now);
    let (manage, workspace) = (Permission::ManageTranscription, Scope::Workspace);
    access::require(ctx.db(), &user, manage, &workspace, now).await?;
    Ok(())
}
