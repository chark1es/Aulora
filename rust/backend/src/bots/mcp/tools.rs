//! What an AI client can do with a token.
use super::{Session, check, find, no_bot};
use crate::{
    Ctx, Error, Result, SETTLE, State,
    access::change,
    bots::{
        Actor, hosting,
        manage::{self, New, denied, rights},
        reach::{Beyond, discreet},
        source::{self, Change},
        store,
    },
};
use aulora_api::{
    Code, Id,
    bots::{
        Bot, File, Language, MAX_DESCRIPTION, MAX_ENV, MAX_ENV_BYTES, MAX_FILE_BYTES, MAX_FILES,
        MAX_LOG_LINES, MAX_NAME, MAX_TOTAL_BYTES, McpScope, Setting, Template, UpdateBot,
    },
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::time::Duration;

const TRIES: u32 = 4;

fn schema(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

struct Tool {
    name: &'static str,
    description: String,
    input: Value,
    /// Read only, destructive, idempotent.
    hints: (bool, bool, bool),
}

const READ: (bool, bool, bool) = (true, false, true);

fn tools(scope: McpScope) -> Vec<Tool> {
    let bot = json!({"type": "string", "description": "The bot's id, as returned by list_bots."});
    let text = json!({"type": "string"});
    let language = json!({"type": "string", "enum": ["typescript", "python"]});
    let tool = |name, description: &str, input, hints| Tool {
        name,
        description: description.into(),
        input,
        hints,
    };
    let mut all = vec![
        tool(
            "list_bots",
            "List the bots this token can see: id, name, description, language, whether it is \
             switched on, runtime status, newest and deployed revision, file count and granted \
             permission names.",
            schema(json!({}), &[]),
            READ,
        ),
        tool(
            "get_bot",
            "Show one bot: its summary, the files of the newest revision (path and byte size), \
             the names of its environment variables (values are never returned) and its channels.",
            schema(json!({"botId": bot}), &["botId"]),
            READ,
        ),
        tool(
            "read_file",
            "Read the full text of one source file of a bot's newest revision.",
            schema(json!({"botId": bot, "path": text}), &["botId", "path"]),
            READ,
        ),
        tool(
            "read_logs",
            "Read the newest stdout, stderr and system lines of a hosted bot, oldest first. They \
             can quote everything that the bot reads, also from conversations, private boards and \
             files that the person you work for isn't in.",
            schema(
                json!({
                    "botId": bot,
                    "limit": {"type": "integer", "minimum": 1, "maximum": MAX_LOG_LINES,
                        "description": "How many lines to return (default 100)."},
                }),
                &["botId"],
            ),
            READ,
        ),
        tool(
            "get_runner_status",
            "Report whether this server runs bots, and whether its runner is online.",
            schema(json!({}), &[]),
            READ,
        ),
    ];
    if scope == McpScope::Read {
        return all;
    }
    all.push(tool(
        "create_bot",
        "Create a bot with starter code. It starts switched off and without permissions. Only a \
         person can change that. Not available to tokens for specific bots.",
        schema(
            json!({
                "name": {"type": "string", "minLength": 1, "maxLength": MAX_NAME},
                "language": language,
                "description": {"type": "string", "maxLength": MAX_DESCRIPTION},
                "template": {"type": "string", "enum": ["hello", "blank"],
                    "description": "Starter code (default hello)."},
            }),
            &["name", "language"],
        ),
        (false, false, false),
    ));
    all.push(tool(
        "update_bot",
        "Change a bot's name, description or language, or switch it off. An empty description \
         clears it. Another language makes a new draft revision. Only a person can switch a bot on.",
        schema(
            json!({
                "botId": bot,
                "name": {"type": "string", "minLength": 1, "maxLength": MAX_NAME},
                "description": {"type": "string", "maxLength": MAX_DESCRIPTION},
                "language": language,
                "enabled": {"type": "boolean", "enum": [false]},
            }),
            &["botId"],
        ),
        (false, false, true),
    ));
    let files = json!({
        "type": "array",
        "maxItems": MAX_FILES,
        "items": schema(json!({"path": text, "content": text}), &["path", "content"]),
    });
    all.push(tool(
        "write_files",
        &format!(
            "Create, overwrite and delete files in one step, as a new draft revision. A person \
             has to deploy it before it runs. Limits: {MAX_FILES} files, {MAX_FILE_BYTES} bytes \
             per file, {MAX_TOTAL_BYTES} bytes in total. Paths are relative and use only letters, \
             digits, . _ - /. With baseRevision, the revision that you read, nothing is written \
             if somebody has changed one of these files since."
        ),
        schema(
            json!({
                "botId": bot,
                "files": files,
                "deletePaths": {"type": "array", "maxItems": MAX_FILES, "items": text},
                "baseRevision": {"type": "integer", "minimum": 1},
            }),
            &["botId"],
        ),
        (false, true, true),
    ));
    let settings = json!({
        "type": "array",
        "maxItems": MAX_ENV,
        "items": schema(json!({"name": text, "value": text}), &["name", "value"]),
    });
    all.push(tool(
        "set_env",
        &format!(
            "Set and remove environment variables, as a new draft revision. Values are sealed and \
             never returned. Names have capital letters, digits and underscores and don't start \
             with AULORA_. At most {MAX_ENV} variables of {MAX_ENV_BYTES} bytes."
        ),
        schema(
            json!({
                "botId": bot,
                "set": settings,
                "remove": {"type": "array", "maxItems": MAX_ENV, "items": text},
            }),
            &["botId"],
        ),
        (false, true, true),
    ));
    all
}

pub(super) fn list(scope: McpScope) -> Vec<Value> {
    tools(scope)
        .into_iter()
        .map(|tool| {
            let (read, destructive, idempotent) = tool.hints;
            json!({
                "name": tool.name,
                "description": tool.description,
                "inputSchema": tool.input,
                "annotations": {
                    "readOnlyHint": read,
                    "destructiveHint": destructive,
                    "idempotentHint": idempotent,
                    "openWorldHint": false,
                },
            })
        })
        .collect()
}

pub(super) fn has(scope: McpScope, name: &str) -> bool {
    tools(scope).iter().any(|tool| tool.name == name)
}

fn args<T: DeserializeOwned>(args: Value) -> Result<T> {
    serde_json::from_value(args).map_err(|_| {
        Error::invalid("Invalid arguments. They have to fit the tool's input schema exactly.")
    })
}

fn gone() -> Error {
    denied("This token no longer has access")
}

/// Runs a tool in one transaction, which proves the token and its creator's
/// rights again. So a right that is lost halfway stops it before any write.
pub(super) async fn run(state: &State, hash: &[u8], name: &str, args: Value) -> Result<Value> {
    if tools(McpScope::Read).iter().any(|tool| tool.name == name) {
        let mut db = state.pool().acquire().await?;
        let now = state.now();
        let session = find(&mut db, hash, now, false).await?.ok_or_else(gone)?;
        check(&mut db, &session.user, now).await?;
        return look(state, &mut db, &session, name, args).await;
    }
    let mut tries = 1;
    loop {
        match write(state, hash, name, args.clone()).await {
            Err(e) if e.lost_race() && tries < TRIES => {
                let pause = rand::random_range(5..40) * u64::from(tries);
                tokio::time::sleep(Duration::from_millis(pause)).await;
                tries += 1;
            }
            result => return result,
        }
    }
}

/// A bot that the token isn't for doesn't exist for it.
fn sees(session: &Session, bot: &Id) -> bool {
    session.bots.as_ref().is_none_or(|bots| bots.contains(bot))
}

async fn visible(db: &mut PgConnection, session: &Session, bot: &str, now: i64) -> Result<Bot> {
    let id = Id::new(bot).filter(|id| sees(session, id));
    let mut bot = match store::find(db, &id.ok_or_else(no_bot)?).await {
        Err(e) if e.code() == Code::NotFound => return Err(no_bot()),
        other => other?,
    };
    discreet(db, &session.user, std::slice::from_mut(&mut bot), now).await?;
    Ok(bot)
}

fn summary(bot: &Bot, files: usize) -> Value {
    json!({
        "id": bot.id,
        "name": bot.name,
        "description": bot.description,
        "language": bot.language,
        "enabled": bot.enabled,
        "status": bot.status,
        "statusMessage": bot.status_message,
        "revision": bot.revision,
        "deployedRevision": bot.deployed,
        "fileCount": files,
        "grants": rights(bot.grants),
    })
}

async fn summarize(db: &mut PgConnection, bot: &Bot) -> Result<Value> {
    let files = source::sizes(db, &bot.id).await?.len();
    Ok(summary(bot, files))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct One {
    bot_id: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReadFile {
    bot_id: String,
    path: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReadLogs {
    bot_id: String,
    #[serde(default)]
    limit: Option<u32>,
}

async fn look(
    state: &State,
    db: &mut PgConnection,
    session: &Session,
    name: &str,
    given: Value,
) -> Result<Value> {
    let now = state.now();
    match name {
        "list_bots" => {
            let Nothing {} = args(given)?;
            let mut bots = Vec::new();
            for bot in store::list(db, &session.user, now).await? {
                if sees(session, &bot.id) {
                    bots.push(summarize(db, &bot).await?);
                }
            }
            Ok(json!({"bots": bots}))
        }
        "get_bot" => {
            let One { bot_id } = args(given)?;
            let bot = visible(db, session, &bot_id, now).await?;
            let sizes = source::sizes(db, &bot.id).await?;
            let (_, env) = source::load(state, db, &bot.id, bot.revision).await?;
            let mut shown = summary(&bot, sizes.len());
            shown["files"] = sizes
                .iter()
                .map(|(path, bytes)| json!({"path": path, "bytes": bytes}))
                .collect();
            shown["envNames"] = json!(env.keys().collect::<Vec<_>>());
            shown["allowedChannelIds"] = json!(store::channels(db, &bot).await?);
            Ok(shown)
        }
        "read_file" => {
            let ReadFile { bot_id, path } = args(given)?;
            let bot = visible(db, session, &bot_id, now).await?;
            let files = source::files(state, db, &bot.id, bot.revision).await?;
            let file = files.into_iter().find(|file| file.path == path);
            let file = file.ok_or_else(|| Error::new(Code::NotFound, "File not found"))?;
            Ok(json!({
                "path": file.path,
                "revision": bot.revision,
                "bytes": file.content.len(),
                "content": file.content,
            }))
        }
        "read_logs" => {
            let ReadLogs { bot_id, limit } = args(given)?;
            let bot = visible(db, session, &bot_id, now).await?;
            Beyond::of(db, &bot, &session.user, now)
                .await?
                .check_log()?;
            let limit = Some(limit.unwrap_or(100));
            let lines = hosting::read_logs(state, db, &bot.id, limit).await?;
            Ok(json!({"lines": lines}))
        }
        _ => {
            let Nothing {} = args(given)?;
            Ok(serde_json::to_value(hosting::runner(state, db).await?)?)
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CreateArgs {
    name: String,
    language: Language,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    template: Template,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpdateArgs {
    bot_id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    language: Option<Language>,
    #[serde(default)]
    enabled: Option<bool>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WriteArgs {
    bot_id: String,
    #[serde(default)]
    files: Vec<File>,
    #[serde(default)]
    delete_paths: Vec<String>,
    #[serde(default)]
    base_revision: Option<i64>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EnvArgs {
    bot_id: String,
    #[serde(default)]
    set: Vec<Setting>,
    #[serde(default)]
    remove: Vec<String>,
}

async fn write(state: &State, hash: &[u8], name: &str, given: Value) -> Result<Value> {
    let mut ctx = Ctx::begin(state, None).await?;
    let now = ctx.now;
    // Policy before the token's row, in the order in which it is revoked.
    // Otherwise the two could wait for each other.
    let session = find(ctx.db(), hash, now, false).await?.ok_or_else(gone)?;
    let actor = Actor {
        user: session.user,
        mcp: Some(session.token),
    };
    if matches!(name, "create_bot" | "update_bot") {
        change(ctx.db()).await?;
    }
    actor.manages(&mut ctx).await?;
    let session = find(ctx.db(), hash, now, true).await?.ok_or_else(gone)?;
    if session.scope != McpScope::Write {
        return Err(gone());
    }
    let mut revoked = false;
    let output = match name {
        "create_bot" => {
            let wanted: CreateArgs = args(given)?;
            if session.bots.is_some() {
                return Err(denied(
                    "This token is for specific bots and can't create new ones",
                ));
            }
            let new = New {
                name: wanted.name,
                description: wanted.description,
                language: wanted.language,
                template: wanted.template,
            };
            let id = manage::create(&mut ctx, &actor, new).await?;
            let bot = store::find(ctx.db(), &id).await?;
            summarize(ctx.db(), &bot).await?
        }
        "update_bot" => {
            let wanted: UpdateArgs = args(given)?;
            let bot = controlled(&mut ctx, &actor, &session, &wanted.bot_id).await?;
            if wanted.enabled == Some(true) {
                return Err(denied(
                    "Only a person can switch a bot on, in Aulora's settings",
                ));
            }
            if let Some(language) = wanted.language {
                let change = Change {
                    language: Some(language),
                    ..Change::default()
                };
                source::save(&mut ctx, &actor, &bot.id, change).await?;
            }
            let change = UpdateBot {
                bot: bot.id.clone(),
                name: wanted.name,
                before_name: None,
                description: wanted.description,
                before_description: None,
            };
            manage::update(&mut ctx, &actor, change).await?;
            if wanted.enabled == Some(false) {
                manage::switch(&mut ctx, &actor, &bot.id, false).await?;
                revoked = true;
            }
            let bot = visible(ctx.db(), &session, &wanted.bot_id, now).await?;
            summarize(ctx.db(), &bot).await?
        }
        "write_files" => {
            let wanted: WriteArgs = args(given)?;
            let bot = controlled(&mut ctx, &actor, &session, &wanted.bot_id).await?;
            if wanted.files.is_empty() && wanted.delete_paths.is_empty() {
                return Err(Error::invalid("Provide files, deletePaths or both."));
            }
            let saved: Vec<String> = wanted.files.iter().map(|f| f.path.clone()).collect();
            let deleted = wanted.delete_paths.clone();
            let change = Change {
                files: wanted.files,
                delete: wanted.delete_paths,
                base: wanted.base_revision,
                ..Change::default()
            };
            let revision = source::save(&mut ctx, &actor, &bot.id, change).await?;
            json!({
                "revision": revision,
                "deployedRevision": bot.deployed,
                "saved": saved,
                "deleted": deleted,
            })
        }
        _ => {
            let wanted: EnvArgs = args(given)?;
            let bot = controlled(&mut ctx, &actor, &session, &wanted.bot_id).await?;
            if wanted.set.is_empty() && wanted.remove.is_empty() {
                return Err(Error::invalid("Provide set, remove or both."));
            }
            let change = Change {
                set: wanted.set,
                remove: wanted.remove,
                ..Change::default()
            };
            let revision = source::save(&mut ctx, &actor, &bot.id, change).await?;
            let (_, env) = source::load(state, ctx.db(), &bot.id, revision).await?;
            json!({
                "revision": revision,
                "deployedRevision": bot.deployed,
                "envNames": env.keys().collect::<Vec<_>>(),
            })
        }
    };
    ctx.commit().await?;
    if revoked {
        tokio::time::sleep(SETTLE).await;
    }
    Ok(output)
}

/// A bot that the token is for, and whose rights its creator could give out.
async fn controlled(ctx: &mut Ctx, actor: &Actor, session: &Session, bot: &str) -> Result<Bot> {
    let now = ctx.now;
    let bot = visible(ctx.db(), session, bot, now).await?;
    let member = actor.manages(ctx).await?;
    source::control(&member, &bot)?;
    Ok(bot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reader_finds_no_tool_that_writes_and_nobody_one_that_deploys() {
        let names = |scope| -> Vec<&str> { tools(scope).iter().map(|tool| tool.name).collect() };
        let read = names(McpScope::Read);
        assert_eq!(read.len(), 5);
        let write = names(McpScope::Write);
        assert_eq!(write.len(), 9);
        assert!(write.starts_with(&read));
        for never in ["restart_bot", "deploy", "delete_bot", "set_permissions"] {
            assert!(!has(McpScope::Write, never));
        }
        assert!(!has(McpScope::Read, "write_files"));
    }

    #[test]
    fn every_schema_is_closed() {
        for tool in list(McpScope::Write) {
            assert_eq!(tool["inputSchema"]["additionalProperties"], false);
            let known = tool["inputSchema"]["properties"].as_object().unwrap();
            for name in tool["inputSchema"]["required"].as_array().unwrap() {
                assert!(known.contains_key(name.as_str().unwrap()));
            }
        }
    }
}
