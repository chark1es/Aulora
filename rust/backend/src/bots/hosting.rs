//! Running bots on this server. A supervisor in a container of its own asks for
//! work here, with the protocol of 1.x, so that the runner of 1.x can serve it.
//!
//! **One switch.** Unless `AULORA_HOSTED_BOTS` is on, every address here answers
//! that there are no bots. The token alone isn't enough, because installations
//! of 1.x all have one.
use super::{
    answer, changed, credential as header_credential, digest, managing, reach::Beyond, read,
    refusal, source, store,
};
use crate::{Answer, Ctx, Result, State, View};
use aulora_api::{
    Id,
    bots::{LogLine, Logs, MAX_LOG_LINES, Output, Runner, TOKEN_PREFIX},
};
use aulora_crypto::{Context, scope};
use axum::{
    body::Body,
    extract::{Query, State as Shared},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::collections::HashMap;
use subtle::ConstantTimeEq;

/// A runner that was heard from within this time is online. With nothing to do
/// it asks every 20 seconds.
const ONLINE_MS: i64 = 30_000;
/// It asks every three seconds. Not each of them has to be written down.
const HEARD_MS: i64 = 5_000;
const MAX_LINES: usize = 200;
const MAX_LINE_BYTES: usize = 4096;
/// Of a full batch, with every byte escaped.
const MAX_BATCH: usize = 8 * 1024 * 1024;
/// Of everything else that the runner says.
const MAX_WORDS: usize = 64 * 1024;
const MAX_MESSAGE: usize = 500;
const DEFAULT_LINES: u32 = 200;
/// Shorter values would black out ordinary words.
const SECRET_LENGTH: usize = 8;

/// The runner's token, if the operator lets this server run bots.
pub(super) fn switch(state: &State) -> Option<&str> {
    let on = state.env().get("AULORA_HOSTED_BOTS")?.to_ascii_lowercase();
    if !matches!(on.as_str(), "1" | "true" | "yes" | "on") {
        return None;
    }
    state.env().get("BOT_RUNNER_TOKEN")
}

/// Why this request gets nothing, or `None` if it comes from the runner.
fn refused(state: &State, headers: &HeaderMap) -> Option<Response> {
    let Some(token) = switch(state) else {
        return Some(refusal(StatusCode::SERVICE_UNAVAILABLE, "bots_unavailable"));
    };
    let given = header_credential(headers, "Bearer").unwrap_or("");
    if bool::from(digest(token).ct_eq(&digest(given))) {
        return None;
    }
    Some(refusal(StatusCode::UNAUTHORIZED, "unauthorized"))
}

fn malformed() -> Response {
    refusal(StatusCode::BAD_REQUEST, "invalid_body")
}
fn missing() -> Response {
    refusal(StatusCode::NOT_FOUND, "not_found")
}

/// What should run now. Asking for it is also the runner's sign of life.
pub(super) async fn desired(Shared(state): Shared<State>, headers: HeaderMap) -> Result<Response> {
    if let Some(refused) = refused(&state, &headers) {
        return Ok(refused);
    }
    let mut db = state.pool().acquire().await?;
    let now = state.now();
    sqlx::query("UPDATE bot_runner SET seen_at = $1 WHERE seen_at IS NULL OR seen_at <= $1 - $2")
        .bind(now)
        .bind(HEARD_MS)
        .execute(&mut *db)
        .await?;
    let rows: Vec<(String, String, String, String, i64, i64)> = sqlx::query_as(
        "SELECT b.id, b.user_id, b.name, v.language, b.deployed, b.restarts
         FROM bots b JOIN users u ON u.id = b.user_id AND u.disabled_at IS NULL
         JOIN bot_revisions v ON v.bot_id = b.id AND v.revision = b.deployed
         WHERE b.deleted_at IS NULL ORDER BY b.created_at, b.id",
    )
    .fetch_all(&mut *db)
    .await?;
    let bots: Vec<Value> = rows
        .into_iter()
        .map(|(id, user, name, language, revision, restarts)| {
            json!({
                "botId": id,
                "userId": user,
                "name": name,
                "entry": store::language(&language).map(|language| language.entry()),
                "language": language,
                "revision": revision,
                "restartNonce": restarts,
            })
        })
        .collect();
    Ok(answer(StatusCode::OK, json!({"bots": bots})))
}

/// The deployed code with its environment in the clear, for one start.
pub(super) async fn bundle(
    Shared(state): Shared<State>,
    headers: HeaderMap,
    Query(which): Query<HashMap<String, String>>,
) -> Result<Response> {
    if let Some(refused) = refused(&state, &headers) {
        return Ok(refused);
    }
    let Some(id) = which.get("botId").and_then(|id| Id::new(id.as_str())) else {
        return Ok(refusal(StatusCode::BAD_REQUEST, "invalid_bot"));
    };
    // One moment for everything, or files of two revisions could mix.
    let mut tx = state.pool().begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let bot = match store::find(&mut tx, &id).await {
        Ok(bot) => bot,
        Err(e) if e.code() == aulora_api::Code::NotFound => return Ok(missing()),
        Err(e) => return Err(e),
    };
    let Some(revision) = bot.deployed.filter(|_| bot.enabled) else {
        return Ok(missing());
    };
    let (shown, env) = source::load(&state, &mut tx, &id, revision).await?;
    let files = source::files(&state, &mut tx, &id, revision).await?;
    let body = json!({
        "botId": bot.id,
        "userId": bot.user,
        "name": bot.name,
        "language": shown.language,
        "entry": shown.language.entry(),
        "revision": revision,
        "files": files,
        "env": env,
    });
    Ok(answer(StatusCode::OK, body))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Named {
    bot_id: Id,
}

/// What the runner said, or nothing if it can't be read.
async fn said<T: DeserializeOwned>(state: &State, body: Body, most: usize) -> Result<Option<T>> {
    let sent = read(state, "bots.host", body, most).await?;
    Ok(sent.and_then(|sent| serde_json::from_slice(&sent.bytes).ok()))
}

/// A token for one start. The one from the last start stops working.
pub(super) async fn credential(
    Shared(state): Shared<State>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response> {
    if let Some(refused) = refused(&state, &headers) {
        return Ok(refused);
    }
    let Some(Named { bot_id }) = said(&state, body, MAX_WORDS).await? else {
        return Ok(malformed());
    };
    let token = super::secret(TOKEN_PREFIX);
    let done = sqlx::query(
        "UPDATE bots b SET hosted_hash = $2 FROM users u WHERE b.id = $1 AND u.id = b.user_id
         AND u.disabled_at IS NULL AND b.deployed IS NOT NULL AND b.deleted_at IS NULL",
    )
    .bind(bot_id.as_str())
    .bind(digest(&token))
    .execute(state.pool())
    .await?;
    if done.rows_affected() == 0 {
        return Ok(missing());
    }
    Ok(answer(StatusCode::OK, json!({"token": token})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    bot_id: Id,
    status: String,
    #[serde(default)]
    message: Option<String>,
}

pub(super) async fn report(
    Shared(state): Shared<State>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response> {
    if let Some(refused) = refused(&state, &headers) {
        return Ok(refused);
    }
    let Some(report) = said::<Report>(&state, body, MAX_WORDS).await? else {
        return Ok(malformed());
    };
    if store::status(&report.status).is_none() {
        return Ok(malformed());
    }
    let mut ctx = Ctx::begin(&state, None).await?;
    let now = ctx.now;
    let env = match running_env(&state, ctx.db(), &report.bot_id).await? {
        Some(env) => env,
        None => return Ok(missing()),
    };
    // A crash can quote what the program was started with.
    let message = redact(report.message.unwrap_or_default().trim(), &env);
    sqlx::query(
        "UPDATE bots SET status = $2, status_message = nullif($3, ''), status_at = $4
         WHERE id = $1",
    )
    .bind(report.bot_id.as_str())
    .bind(report.status)
    .bind(clip(&message, MAX_MESSAGE).replace('\0', ""))
    .bind(now)
    .execute(ctx.db())
    .await?;
    changed(&mut ctx, &report.bot_id);
    ctx.commit().await?;
    Ok(answer(StatusCode::OK, json!({"ok": true})))
}

/// The environment that the bot runs with, or `None` if there is no such bot.
/// Locks the bot, so that it isn't deleted meanwhile.
async fn running_env(
    state: &State,
    db: &mut PgConnection,
    bot: &Id,
) -> Result<Option<source::Env>> {
    let bot = match store::lock(db, bot).await {
        Ok(bot) => bot,
        Err(e) if e.code() == aulora_api::Code::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    Ok(Some(match bot.deployed {
        Some(revision) => source::load(state, db, &bot.id, revision).await?.1,
        None => source::Env::new(),
    }))
}

/// At most this many bytes, and no half character.
fn clip(text: &str, max: usize) -> &str {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Without the bot's own secrets, and without anything that looks like one of
/// ours. A program can still print them in another form, so whoever can read
/// the logs is trusted with the bot.
fn redact(text: &str, env: &source::Env) -> String {
    let mut text = text.to_owned();
    // The longest first, in case one value contains another.
    let mut values: Vec<&String> = env
        .values()
        .filter(|value| value.len() >= SECRET_LENGTH)
        .collect();
    values.sort_by_key(|value| std::cmp::Reverse(value.len()));
    for value in values {
        text = text.replace(value.as_str(), "[redacted]");
    }
    for prefix in ["abt_", "amt_", "awh_"] {
        let mut kept = String::with_capacity(text.len());
        let mut rest = text.as_str();
        while let Some(at) = rest.find(prefix) {
            let end = at + prefix.len() + 43;
            let secret = rest.get(at..end);
            if secret.is_some_and(|secret| aulora_api::bots::is_secret(secret, prefix)) {
                kept.push_str(&rest[..at]);
                kept.push_str("[redacted]");
                rest = &rest[end..];
            } else {
                kept.push_str(&rest[..at + prefix.len()]);
                rest = &rest[at + prefix.len()..];
            }
        }
        kept.push_str(rest);
        text = kept;
    }
    text
}

#[derive(Deserialize)]
struct Printed {
    stream: String,
    text: String,
    at: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Batch {
    bot_id: Id,
    lines: Vec<Printed>,
}

fn output(name: &str) -> Option<Output> {
    match name {
        "stdout" => Some(Output::Stdout),
        "stderr" => Some(Output::Stderr),
        "system" => Some(Output::System),
        _ => None,
    }
}

fn log_context(bot: &Id) -> Context {
    Context::new(scope::BOT_LOG).record(bot.as_str())
}

/// Keeps the newest lines of each bot, sealed.
pub(super) async fn logs(
    Shared(state): Shared<State>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response> {
    if let Some(refused) = refused(&state, &headers) {
        return Ok(refused);
    }
    let sent = read(&state, "bots.host", body, MAX_BATCH).await?;
    let batch = sent.as_ref().map(|sent| &sent.bytes);
    let Some(batch) = batch.and_then(|body| serde_json::from_slice::<Batch>(body).ok()) else {
        return Ok(malformed());
    };
    let known = |line: &Printed| output(&line.stream).is_some() && line.at.is_finite();
    if batch.lines.len() > MAX_LINES || !batch.lines.iter().all(known) {
        return Ok(malformed());
    }
    let mut ctx = Ctx::begin(&state, None).await?;
    let Some(env) = running_env(&state, ctx.db(), &batch.bot_id).await? else {
        return Ok(missing());
    };
    let context = log_context(&batch.bot_id);
    let (mut streams, mut lines, mut times) = (Vec::new(), Vec::new(), Vec::new());
    for line in batch.lines {
        let text = redact(&line.text, &env);
        let sealed = state
            .keys()
            .seal_string(&context, clip(&text, MAX_LINE_BYTES));
        streams.push(line.stream);
        lines.push(sealed.map_err(anyhow::Error::from)?);
        times.push(line.at as i64);
    }
    sqlx::query(
        "INSERT INTO bot_logs (bot_id, stream, line, at)
         SELECT $1, l.stream, l.line, l.at
         FROM unnest($2::text[], $3::text[], $4::bigint[]) WITH ORDINALITY
            AS l(stream, line, at, place) ORDER BY l.place",
    )
    .bind(batch.bot_id.as_str())
    .bind(streams)
    .bind(lines)
    .bind(times)
    .execute(ctx.db())
    .await?;
    sqlx::query(
        "DELETE FROM bot_logs WHERE bot_id = $1 AND n <= (
            SELECT n FROM bot_logs WHERE bot_id = $1 ORDER BY n DESC OFFSET $2 LIMIT 1)",
    )
    .bind(batch.bot_id.as_str())
    .bind(MAX_LOG_LINES as i64)
    .execute(ctx.db())
    .await?;
    ctx.commit().await?;
    Ok(answer(StatusCode::OK, json!({"ok": true})))
}

/// Deletes what the program wrote, also when it crashed, because that can quote what the bot read.
/// The bot has to be locked, so that nothing from before is added meanwhile.
pub(super) async fn forget(ctx: &mut Ctx, bot: &Id) -> Result<()> {
    for sql in [
        "DELETE FROM bot_logs WHERE bot_id = $1",
        "UPDATE bots SET status_message = NULL WHERE id = $1",
    ] {
        sqlx::query(sql)
            .bind(bot.as_str())
            .execute(ctx.db())
            .await?;
    }
    Ok(())
}

/// The newest lines, oldest first. One that can't be opened is left out.
pub(super) async fn read_logs(
    state: &State,
    db: &mut PgConnection,
    bot: &Id,
    limit: Option<u32>,
) -> Result<Vec<LogLine>> {
    let limit = i64::from(limit.unwrap_or(DEFAULT_LINES)).clamp(1, MAX_LOG_LINES as i64);
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT stream, line, at FROM bot_logs WHERE bot_id = $1 ORDER BY n DESC LIMIT $2",
    )
    .bind(bot.as_str())
    .bind(limit)
    .fetch_all(db)
    .await?;
    let context = log_context(bot);
    let mut lines: Vec<LogLine> = rows
        .into_iter()
        .filter_map(|(stream, sealed, at)| {
            Some(LogLine {
                stream: output(&stream)?,
                text: state.keys().open_string(&context, &sealed).ok()?,
                at,
            })
        })
        .collect();
    lines.reverse();
    Ok(lines)
}

pub(super) async fn runner(state: &State, db: &mut PgConnection) -> Result<Runner> {
    let seen_at: Option<i64> = sqlx::query_scalar("SELECT seen_at FROM bot_runner")
        .fetch_one(db)
        .await?;
    let hosting = switch(state).is_some();
    Ok(Runner {
        hosting,
        online: hosting && seen_at.is_some_and(|at| state.now() - at < ONLINE_MS),
        seen_at,
    })
}

impl Answer for Logs {
    async fn run(self, view: &mut View) -> Result<Vec<LogLine>> {
        managing(view).await?;
        let state = view.state.clone();
        let bot = store::find(view.db(), &self.bot).await?;
        let (user, now) = (view.caller.user.clone(), view.now);
        Beyond::of(view.db(), &bot, &user, now).await?.check_log()?;
        read_logs(&state, view.db(), &bot.id, self.limit).await
    }
}

impl Answer for aulora_api::bots::GetRunner {
    async fn run(self, view: &mut View) -> Result<Runner> {
        managing(view).await?;
        let state = view.state.clone();
        runner(&state, view.db()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_keeps_whole_characters() {
        assert_eq!(clip("aé", 2), "a");
        assert_eq!(clip("aé", 3), "aé");
        assert_eq!(clip("aé", 99), "aé");
        assert_eq!(clip("🦊", 3), "");
    }

    #[test]
    fn known_secrets_are_blacked_out() {
        let env = source::Env::from([
            ("KEY".into(), "synthetic".into()),
            ("LONG".into(), "synthetic-and-longer".into()),
            ("DEBUG".into(), "true".into()),
        ]);
        let ours = format!("abt_{}", "a".repeat(43));
        let text = format!("k=synthetic l=synthetic-and-longer true {ours}. abt_short awh_é");
        assert_eq!(
            redact(&text, &env),
            "k=[redacted] l=[redacted] true [redacted]. abt_short awh_é"
        );
    }
}
