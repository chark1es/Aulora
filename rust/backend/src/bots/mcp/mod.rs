//! The MCP server at `/api/mcp`, through which an AI client works on bots with a
//! token of someone who manages them. Stateless JSON over HTTP, as in 1.x.
//!
//! The token never holds more than its creator does at that moment. It writes
//! drafts: a person looks at a revision and deploys it. Nothing here switches a
//! bot on, starts it, gives it a right or shows a value or token.
mod tokens;
mod tools;

use super::{answer, credential, digest, read};
use crate::{Error, Result, State, limit, stored_id};
use aulora_api::{
    Code, Id,
    access::{Permission, Scope},
    bots::{MCP_PREFIX, McpScope, is_secret},
};
use axum::{
    body::Body,
    extract::State as Shared,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use sqlx::PgConnection;

const MAX_BODY: usize = 2 * 1024 * 1024;
/// `last_used_at` is written at most this often.
const TOUCH_MS: i64 = 60_000;
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const FALLBACK: &str = "2025-06-18";

const PARSE: i32 = -32700;
const INVALID_REQUEST: i32 = -32600;
const METHOD_NOT_FOUND: i32 = -32601;
const INVALID_PARAMS: i32 = -32602;
const UNAUTHORIZED: i32 = -32001;

const INSTRUCTIONS: &str = "Aulora bots are small programs in TypeScript or Python that act like \
workspace members. The entry file is main.ts (SDK @aulora/bot) or main.py (SDK aulora_bot).

Both SDKs have one shape: create a Bot, register handlers with bot.on(\"ready\" | \"message\" | \
\"messageUpdate\" | \"messageDelete\" | \"reactionAdd\" | \"reactionRemove\" | \"error\"), start it, \
and use bot.messages.send/list/edit/delete, bot.reactions.add/remove, bot.channels.list and \
bot.members.list. bot.call reaches nothing else. The bot's own environment variables, AULORA_TOKEN \
and AULORA_SITE_URL are set when it starts.

What you write is a draft. Each change makes a new revision, and nothing of it runs until a person \
has looked at that revision in Aulora and deployed it. You can't switch a bot on, restart it, or \
give it permissions. Tell the person which revision to deploy.

Typical flow: list_bots, create_bot or get_bot, write_files to edit the code, set_env for secrets \
(values can't be read back), then ask a person to deploy the revision, and read_logs to see it run.";

/// A token that works at this moment, and whose creator still manages bots.
struct Session {
    token: Id,
    user: Id,
    scope: McpScope,
    /// `None` is every bot.
    bots: Option<Vec<Id>>,
}

type TokenRow = (String, String, String, Option<Vec<String>>);

fn session((token, user, scope, bots): TokenRow) -> Result<Session> {
    let bots = bots.map(|bots| bots.into_iter().map(stored_id).collect::<Result<_>>());
    Ok(Session {
        token: stored_id(token)?,
        user: stored_id(user)?,
        scope: if scope == "write" {
            McpScope::Write
        } else {
            McpScope::Read
        },
        bots: bots.transpose()?,
    })
}

/// An unknown token and one that has ended are the same.
async fn find(db: &mut PgConnection, hash: &[u8], now: i64, lock: bool) -> Result<Option<Session>> {
    const FIND: &str = "SELECT id, created_by, scope, bots FROM mcp_tokens
        WHERE token_hash = $1 AND expires_at > $2";
    const LOCK: &str = "SELECT id, created_by, scope, bots FROM mcp_tokens
        WHERE token_hash = $1 AND expires_at > $2 FOR SHARE";
    let row: Option<TokenRow> = sqlx::query_as(if lock { LOCK } else { FIND })
        .bind(hash)
        .bind(now)
        .fetch_optional(db)
        .await?;
    row.map(session).transpose()
}

/// Whether the creator still manages bots. A timeout counts too.
async fn check(db: &mut PgConnection, user: &Id, now: i64) -> Result<()> {
    let scope = Scope::Workspace;
    crate::access::allowed(db, user, Permission::ManageBots, &scope, now).await?;
    Ok(())
}

fn error(status: StatusCode, id: &Value, code: i32, message: &str) -> Response {
    let error = json!({"code": code, "message": message});
    answer(status, json!({"jsonrpc": "2.0", "id": id, "error": error}))
}

fn failed(status: StatusCode, message: &str) -> Response {
    error(status, &Value::Null, INVALID_REQUEST, message)
}

fn result(id: &Value, result: Value) -> Response {
    let body = json!({"jsonrpc": "2.0", "id": id, "result": result});
    answer(StatusCode::OK, body)
}

/// Accepted, with nothing to say.
fn accepted() -> Response {
    (StatusCode::ACCEPTED, [(header::CACHE_CONTROL, "no-store")]).into_response()
}

fn with(mut response: Response, name: header::HeaderName, value: &'static str) -> Response {
    let value = header::HeaderValue::from_static(value);
    response.headers_mut().insert(name, value);
    response
}

/// `GET` and `DELETE`: there are no sessions and no stream.
pub(super) async fn refuse() -> Response {
    let response = failed(StatusCode::METHOD_NOT_ALLOWED, "Use POST");
    with(response, header::ALLOW, "POST")
}

fn unauthorized() -> Response {
    let response = error(
        StatusCode::UNAUTHORIZED,
        &Value::Null,
        UNAUTHORIZED,
        "Unauthorized",
    );
    with(
        response,
        header::WWW_AUTHENTICATE,
        "Bearer realm=\"aulora-mcp\"",
    )
}

/// A page of another site can't use the token of someone's local client.
fn foreign(state: &State, headers: &HeaderMap) -> bool {
    headers
        .get(header::ORIGIN)
        .is_some_and(|origin| origin.as_bytes() != state.settings().origin.as_bytes())
}

fn is_json(headers: &HeaderMap) -> bool {
    let kind = headers.get(header::CONTENT_TYPE);
    let kind = kind.and_then(|kind| kind.to_str().ok()).unwrap_or("");
    let kind = kind.split(';').next().unwrap_or("").trim();
    kind.eq_ignore_ascii_case("application/json")
}

pub(super) async fn call(
    Shared(state): Shared<State>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response> {
    if foreign(&state, &headers) {
        return Ok(failed(StatusCode::FORBIDDEN, "Origin not allowed"));
    }
    if !is_json(&headers) {
        return Ok(failed(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Content-Type must be application/json",
        ));
    }
    let token = credential(&headers, "Bearer").filter(|token| is_secret(token, MCP_PREFIX));
    let Some(token) = token else {
        return Ok(unauthorized());
    };
    let hash = digest(token);
    let session = {
        let mut db = state.pool().acquire().await?;
        let now = state.now();
        let Some(session) = find(&mut db, &hash, now, false).await? else {
            return Ok(unauthorized());
        };
        let key = format!("bots.mcp:{}", session.token);
        match limit::take(&mut db, now, &key, 120, 120).await {
            Err(e) if e.code() == Code::RateLimited => {
                let response = failed(StatusCode::TOO_MANY_REQUESTS, "Rate limit exceeded");
                return Ok(with(response, header::RETRY_AFTER, "60"));
            }
            other => other?,
        }
        match check(&mut db, &session.user, now).await {
            Err(e) if matches!(e.code(), Code::Denied | Code::NotFound) => {
                return Ok(failed(
                    StatusCode::FORBIDDEN,
                    "The token's creator can no longer manage bots",
                ));
            }
            other => other?,
        }
        sqlx::query(
            "UPDATE mcp_tokens SET last_used_at = $2 WHERE id = $1
             AND (last_used_at IS NULL OR last_used_at <= $2 - $3)",
        )
        .bind(session.token.as_str())
        .bind(now)
        .bind(TOUCH_MS)
        .execute(&mut *db)
        .await?;
        session
    };
    let who = format!("user:{}", session.user);
    let Some(sent) = read(&state, &who, body, MAX_BODY).await? else {
        return Ok(failed(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Request body too large",
        ));
    };
    let Ok(message) = serde_json::from_slice::<Value>(&sent.bytes) else {
        return Ok(error(
            StatusCode::BAD_REQUEST,
            &Value::Null,
            PARSE,
            "Parse error",
        ));
    };
    Ok(dispatch(&state, &session, &hash, &message).await)
}

/// One JSON-RPC message, and never a batch.
async fn dispatch(state: &State, session: &Session, hash: &[u8], message: &Value) -> Response {
    if message.is_array() {
        return failed(StatusCode::BAD_REQUEST, "Batch requests are not supported");
    }
    if message["jsonrpc"] != "2.0" {
        return failed(StatusCode::BAD_REQUEST, "Expected a JSON-RPC 2.0 message");
    }
    let Some(method) = message["method"].as_str() else {
        // An answer to a question that this server never asks.
        if message.get("result").is_some() || message.get("error").is_some() {
            return accepted();
        }
        return failed(StatusCode::BAD_REQUEST, "Missing method");
    };
    // Without an ID it is a notification.
    let Some(id) = message.get("id") else {
        return accepted();
    };
    if !(id.is_string() || id.is_number()) {
        return failed(
            StatusCode::BAD_REQUEST,
            "Request ids must be strings or numbers",
        );
    }
    let params = &message["params"];
    let wrong = |message: &str| error(StatusCode::OK, id, INVALID_PARAMS, message);
    match method {
        "initialize" => {
            let Some(wanted) = params["protocolVersion"].as_str() else {
                return wrong("initialize requires a protocolVersion");
            };
            let version = VERSIONS.into_iter().find(|version| *version == wanted);
            result(
                id,
                json!({
                    "protocolVersion": version.unwrap_or(FALLBACK),
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": "aulora-bots", "version": state.settings().version},
                    "instructions": INSTRUCTIONS,
                }),
            )
        }
        "ping" => result(id, json!({})),
        "tools/list" => result(id, json!({"tools": tools::list(session.scope)})),
        "tools/call" => {
            let Some(name) = params["name"].as_str() else {
                return wrong("tools/call requires a tool name");
            };
            let args = match params.get("arguments") {
                None | Some(Value::Null) => json!({}),
                Some(args) if args.is_object() => args.clone(),
                Some(_) => return wrong("Tool arguments must be an object"),
            };
            // One above the token's scope looks like one that doesn't exist.
            if !tools::has(session.scope, name) {
                return wrong(&format!("Unknown tool: {name}"));
            }
            let content = |text: String| json!([{"type": "text", "text": text}]);
            match tools::run(state, hash, name, args).await {
                Ok(output) => result(
                    id,
                    json!({"content": content(output.to_string()), "structuredContent": output}),
                ),
                Err(e) => {
                    // Logs what is internal, and keeps it from the client.
                    let message = e.into_failure().message;
                    result(id, json!({"content": content(message), "isError": true}))
                }
            }
        }
        _ => error(StatusCode::OK, id, METHOD_NOT_FOUND, "Method not found"),
    }
}

fn no_bot() -> Error {
    Error::new(Code::NotFound, "Bot not found")
}
