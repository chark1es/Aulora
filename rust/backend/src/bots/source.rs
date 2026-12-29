//! A bot's code and environment. Both are kept as revisions that never change,
//! so that what a person deploys is exactly what they looked at.
use super::{Actor, changed, managing, reach::Beyond, store};
use crate::{Answer, Ctx, Error, Handle, Result, State, View, access::Member, stored_id};
use aulora_api::{
    Code, Id,
    bots::{
        Bot, File, GetSource, Language, MAX_ENV, MAX_ENV_BYTES, MAX_FILE_BYTES, MAX_FILES,
        MAX_TOTAL_BYTES, Revision, Revisions, SaveFiles, SetEnv, Setting, Source, Template,
        Variable,
    },
};
use aulora_crypto::{Context, scope};
use serde_json::json;
use sqlx::{AssertSqlSafe, PgConnection};
use std::collections::{BTreeMap, BTreeSet, HashSet};

const MAX_PATH: usize = 128;
/// Revisions that stay beside the deployed one.
const KEPT: i64 = 50;

pub(super) type Env = BTreeMap<String, String>;

/// Relative, in plain characters, and never out of the bot's own directory.
fn check_path(path: &str) -> Result<()> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"._/-".contains(&b);
    let steps = |part: &str| matches!(part, "" | "." | ".." | "node_modules");
    if path.len() > MAX_PATH
        || path.starts_with('.')
        || !path.bytes().all(plain)
        || path.split('/').any(steps)
    {
        return Err(Error::invalid(
            "A path is relative, has up to 128 letters, digits, dots, dashes and underscores, and \
             doesn't start with a dot or lead through node_modules.",
        ));
    }
    Ok(())
}

fn check_name(name: &str) -> Result<()> {
    let first = |b: u8| b.is_ascii_uppercase() || b == b'_';
    let valid = name.bytes().next().is_some_and(first)
        && name.bytes().all(|b| first(b) || b.is_ascii_digit());
    // The runner sets these itself.
    if !valid || name.starts_with("AULORA_") || name.len() > MAX_PATH {
        return Err(Error::invalid(
            "A variable's name has capital letters, digits and underscores, and doesn't start \
             with a digit or with AULORA_.",
        ));
    }
    Ok(())
}

fn seal(state: &State, scope: &'static str, bot: &Id, text: &str) -> Result<String> {
    let context = Context::new(scope).record(bot.as_str());
    let sealed = state.keys().seal_string(&context, text);
    Ok(sealed.map_err(anyhow::Error::from)?)
}

/// Fails if it can't be opened. A program with a file missing would do something
/// that nobody wrote.
fn open(state: &State, scope: &'static str, bot: &Id, sealed: &str) -> Result<String> {
    let context = Context::new(scope).record(bot.as_str());
    let text = state.keys().open_string(&context, sealed);
    Ok(text.map_err(anyhow::Error::from)?)
}

fn open_env(state: &State, bot: &Id, sealed: Option<&str>) -> Result<Env> {
    match sealed {
        Some(sealed) => Ok(serde_json::from_str(&open(
            state,
            scope::BOT_ENV,
            bot,
            sealed,
        )?)?),
        None => Ok(Env::new()),
    }
}

/// The files of one revision, by path.
pub(super) async fn files(
    state: &State,
    db: &mut PgConnection,
    bot: &Id,
    revision: i64,
) -> Result<Vec<File>> {
    sqlx::query_as::<_, (String, String)>(
        "SELECT path, content FROM bot_files WHERE bot_id = $1 AND since <= $2
         AND (until IS NULL OR until > $2) ORDER BY path COLLATE \"C\"",
    )
    .bind(bot.as_str())
    .bind(revision)
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|(path, sealed)| {
        let content = open(state, scope::BOT_FILE, bot, &sealed)?;
        Ok(File { path, content })
    })
    .collect()
}

/// Path and size of each file of the newest revision.
pub(super) async fn sizes(db: &mut PgConnection, bot: &Id) -> Result<BTreeMap<String, usize>> {
    let rows: Vec<(String, i32)> =
        sqlx::query_as("SELECT path, bytes FROM bot_files WHERE bot_id = $1 AND until IS NULL")
            .bind(bot.as_str())
            .fetch_all(db)
            .await?;
    let size = |bytes: i32| usize::try_from(bytes).unwrap_or(0);
    Ok(rows
        .into_iter()
        .map(|(path, bytes)| (path, size(bytes)))
        .collect())
}

type RevisionRow = (i64, String, Option<String>, String, bool, i64);
const REVISION: &str = "SELECT revision, language, env, author, mcp_token IS NOT NULL, created_at
    FROM bot_revisions WHERE bot_id = $1";

fn revision(row: RevisionRow) -> Result<(Revision, Option<String>)> {
    let (revision, language, env, by, mcp, at) = row;
    let language = store::language(&language)
        .ok_or_else(|| anyhow::anyhow!("a stored language is unknown"))?;
    let shown = Revision {
        revision,
        language,
        by: stored_id(by)?,
        mcp,
        at,
    };
    Ok((shown, env))
}

/// One revision and its environment.
pub(super) async fn load(
    state: &State,
    db: &mut PgConnection,
    bot: &Id,
    number: i64,
) -> Result<(Revision, Env)> {
    let sql = format!("{REVISION} AND revision = $2");
    let row: RevisionRow = sqlx::query_as(AssertSqlSafe(sql))
        .bind(bot.as_str())
        .bind(number)
        .fetch_optional(db)
        .await?
        .ok_or_else(Error::not_found)?;
    let (shown, env) = revision(row)?;
    let env = open_env(state, bot, env.as_deref())?;
    Ok((shown, env))
}

/// Changing what a bot does is acting as that bot. So nobody may do it who
/// couldn't have given it these rights. What the bot reads is another question,
/// see [`Beyond`].
pub(super) fn control(member: &Member, bot: &Bot) -> Result<()> {
    member.may_grant(bot.grants).map_err(|_| {
        Error::new(
            Code::Denied,
            "This bot has permissions that you don't have.",
        )
    })
}

/// What to change in the newest revision.
#[derive(Default)]
pub(super) struct Change {
    pub files: Vec<File>,
    pub delete: Vec<String>,
    pub language: Option<Language>,
    pub set: Vec<Setting>,
    pub remove: Vec<String>,
    /// What the files and the language were changed from, see [`SaveFiles`].
    pub base: Option<i64>,
}

impl Change {
    fn check(&self) -> Result<()> {
        let mut paths = HashSet::new();
        let written = self.files.iter().map(|file| &file.path);
        for path in written.chain(&self.delete) {
            check_path(path)?;
            if !paths.insert(path) {
                return Err(Error::invalid(format!("{path} is listed twice.")));
            }
        }
        if let Some(file) = self.files.iter().find(|f| f.content.len() > MAX_FILE_BYTES) {
            return Err(Error::invalid(format!(
                "{} is larger than {} KiB.",
                file.path,
                MAX_FILE_BYTES / 1024
            )));
        }
        let mut names = HashSet::new();
        let written = self.set.iter().map(|setting| &setting.name);
        for name in written.chain(&self.remove) {
            check_name(name)?;
            if !names.insert(name) {
                return Err(Error::invalid(format!("{name} is listed twice.")));
            }
        }
        if self.set.iter().any(|s| s.value.len() > MAX_ENV_BYTES) {
            return Err(Error::invalid(format!(
                "A variable can have at most {MAX_ENV_BYTES} bytes."
            )));
        }
        Ok(())
    }
}

/// Refuses to write over what somebody has changed after the revision `base`. The bot is locked,
/// so nobody does it in between either.
async fn still_as_in(
    db: &mut PgConnection,
    bot: &Bot,
    base: i64,
    paths: &[String],
    new_language: bool,
) -> Result<()> {
    let changed = |what: &str| {
        Error::conflict(format!(
            "{what} changed after you began. Look at what is there now, and then save again."
        ))
    };
    let language: Option<String> = sqlx::query_scalar(
        "SELECT language FROM bot_revisions WHERE bot_id = $1 AND revision = $2",
    )
    .bind(bot.id.as_str())
    .bind(base)
    .fetch_optional(&mut *db)
    .await?;
    // So old that nobody can tell any more what was in it.
    let language = language.ok_or_else(|| changed("This code was"))?;
    if new_language && store::language(&language) != Some(bot.language) {
        return Err(changed("The language was"));
    }
    let other: Option<String> = sqlx::query_scalar(
        "SELECT path FROM bot_files WHERE bot_id = $1 AND path = ANY($2)
         AND (since > $3 OR until > $3) ORDER BY path LIMIT 1",
    )
    .bind(bot.id.as_str())
    .bind(paths)
    .bind(base)
    .fetch_optional(db)
    .await?;
    match other {
        Some(path) => Err(changed(&format!("{path} was"))),
        None => Ok(()),
    }
}

/// Makes the next revision, or returns the newest one if it already is like
/// that. Nothing runs before someone deploys it.
pub(super) async fn save(ctx: &mut Ctx, actor: &Actor, bot: &Id, change: Change) -> Result<i64> {
    change.check()?;
    let state = ctx.state.clone();
    let member = actor.manages(ctx).await?;
    let bot = store::lock(ctx.db(), bot).await?;
    control(&member, &bot)?;
    let now = ctx.now;
    Beyond::of(ctx.db(), &bot, &actor.user, now)
        .await?
        .check()?;
    let (_, mut env) = load(&state, ctx.db(), &bot.id, bot.revision).await?;
    let before = env.clone();
    env.retain(|name, _| !change.remove.contains(name));
    for Setting { name, value } in change.set {
        env.insert(name, value);
    }
    if env.len() > MAX_ENV {
        return Err(Error::invalid(format!(
            "A bot can have at most {MAX_ENV} variables."
        )));
    }

    let mut sizes = sizes(ctx.db(), &bot.id).await?;
    let mut written = Vec::new();
    if !change.files.is_empty() {
        let now = files(&state, ctx.db(), &bot.id, bot.revision).await?;
        let now: BTreeMap<String, String> = now.into_iter().map(|f| (f.path, f.content)).collect();
        for file in change.files {
            if now.get(&file.path) != Some(&file.content) {
                sizes.insert(file.path.clone(), file.content.len());
                written.push(file);
            }
        }
    }
    let mut deleted = change.delete;
    deleted.retain(|path| sizes.remove(path).is_some());
    if sizes.len() > MAX_FILES || sizes.values().sum::<usize>() > MAX_TOTAL_BYTES {
        return Err(Error::invalid(format!(
            "A bot can have at most {MAX_FILES} files, and {} KiB in all.",
            MAX_TOTAL_BYTES / 1024
        )));
    }
    let language = change.language.unwrap_or(bot.language);
    let code = !written.is_empty() || !deleted.is_empty() || language != bot.language;
    if !code && env == before {
        return Ok(bot.revision);
    }

    let next = bot.revision + 1;
    let mut paths: Vec<String> = written.iter().map(|file| file.path.clone()).collect();
    paths.extend(deleted.iter().cloned());
    if let Some(base) = change.base {
        still_as_in(ctx.db(), &bot, base, &paths, language != bot.language).await?;
    }
    sqlx::query(
        "UPDATE bot_files SET until = $2 WHERE bot_id = $1 AND until IS NULL AND path = ANY($3)",
    )
    .bind(bot.id.as_str())
    .bind(next)
    .bind(paths)
    .execute(ctx.db())
    .await?;
    let saved: Vec<String> = written.iter().map(|file| file.path.clone()).collect();
    insert(ctx, actor, &bot.id, next, language, &env, written).await?;
    sqlx::query("UPDATE bots SET revision = $2 WHERE id = $1")
        .bind(bot.id.as_str())
        .bind(next)
        .execute(ctx.db())
        .await?;
    forget(ctx.db(), &bot.id).await?;
    changed(ctx, &bot.id);
    if code {
        let metadata = json!({"revision": next, "saved": saved, "deleted": deleted});
        actor.note(ctx, "bot.files", &bot.id, metadata).await?;
    }
    if env != before {
        // Names only. The values are nobody's business, not even here.
        let names: BTreeSet<&String> = env.keys().chain(before.keys()).collect();
        let changed: Vec<&String> = names
            .into_iter()
            .filter(|name| env.get(*name) != before.get(*name))
            .collect();
        let metadata = json!({"revision": next, "changed": changed});
        actor.note(ctx, "bot.env", &bot.id, metadata).await?;
    }
    Ok(next)
}

/// Stores a revision and the files that are new in it.
async fn insert(
    ctx: &mut Ctx,
    actor: &Actor,
    bot: &Id,
    revision: i64,
    language: Language,
    env: &Env,
    files: Vec<File>,
) -> Result<()> {
    let (state, now) = (ctx.state.clone(), ctx.now);
    let env = if env.is_empty() {
        None
    } else {
        let text = serde_json::to_string(env)?;
        Some(seal(&state, scope::BOT_ENV, bot, &text)?)
    };
    sqlx::query(
        "INSERT INTO bot_revisions (bot_id, revision, language, env, author, mcp_token, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(bot.as_str())
    .bind(revision)
    .bind(store::language_name(language))
    .bind(env)
    .bind(actor.user.as_str())
    .bind(actor.mcp.as_ref().map(Id::as_str))
    .bind(now)
    .execute(ctx.db())
    .await?;
    for File { path, content } in files {
        let id = ctx.new_id();
        sqlx::query(
            "INSERT INTO bot_files (id, bot_id, path, content, bytes, since)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id.as_str())
        .bind(bot.as_str())
        .bind(path)
        .bind(seal(&state, scope::BOT_FILE, bot, &content)?)
        .bind(i32::try_from(content.len()).unwrap_or(i32::MAX))
        .bind(revision)
        .execute(ctx.db())
        .await?;
    }
    Ok(())
}

/// Lets go of old revisions, and of files that only they had.
async fn forget(db: &mut PgConnection, bot: &Id) -> Result<()> {
    sqlx::query(
        "DELETE FROM bot_revisions r USING bots b WHERE b.id = $1 AND r.bot_id = b.id
         AND r.revision <= b.revision - $2 AND r.revision IS DISTINCT FROM b.deployed",
    )
    .bind(bot.as_str())
    .bind(KEPT)
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "DELETE FROM bot_files f WHERE f.bot_id = $1 AND f.until IS NOT NULL AND NOT EXISTS (
            SELECT 1 FROM bot_revisions r WHERE r.bot_id = f.bot_id
            AND r.revision >= f.since AND r.revision < f.until)",
    )
    .bind(bot.as_str())
    .execute(db)
    .await?;
    Ok(())
}

/// The first revision of a new bot.
pub(super) async fn start(
    ctx: &mut Ctx,
    actor: &Actor,
    bot: &Id,
    language: Language,
    template: Template,
) -> Result<()> {
    let file = File {
        path: language.entry().into(),
        content: starter(language, template).into(),
    };
    insert(ctx, actor, bot, 1, language, &Env::new(), vec![file]).await
}

impl Handle for SaveFiles {
    async fn run(self, ctx: &mut Ctx) -> Result<i64> {
        let actor = Actor::caller(ctx)?;
        let change = Change {
            files: self.files,
            delete: self.delete,
            language: self.language,
            base: self.base,
            ..Change::default()
        };
        save(ctx, &actor, &self.bot, change).await
    }
}

impl Handle for SetEnv {
    async fn run(self, ctx: &mut Ctx) -> Result<i64> {
        let actor = Actor::caller(ctx)?;
        let change = Change {
            set: self.set,
            remove: self.remove,
            ..Change::default()
        };
        save(ctx, &actor, &self.bot, change).await
    }
}

impl Answer for Revisions {
    async fn run(self, view: &mut View) -> Result<Vec<Revision>> {
        managing(view).await?;
        let bot = store::find(view.db(), &self.bot).await?;
        let sql = format!("{REVISION} ORDER BY revision DESC");
        let rows: Vec<RevisionRow> = sqlx::query_as(AssertSqlSafe(sql))
            .bind(bot.id.as_str())
            .fetch_all(view.db())
            .await?;
        rows.into_iter().map(|row| Ok(revision(row)?.0)).collect()
    }
}

impl Answer for GetSource {
    async fn run(self, view: &mut View) -> Result<Source> {
        managing(view).await?;
        let state = view.state.clone();
        let bot = store::find(view.db(), &self.bot).await?;
        let number = self.revision.unwrap_or(bot.revision);
        let (revision, env) = load(&state, view.db(), &bot.id, number).await?;
        let live = match bot.deployed {
            Some(live) => load(&state, view.db(), &bot.id, live).await?.1,
            None => Env::new(),
        };
        let env = env
            .into_iter()
            .map(|(name, value)| Variable {
                changed: live.get(&name) != Some(&value),
                name,
            })
            .collect();
        Ok(Source {
            revision,
            files: files(&state, view.db(), &bot.id, number).await?,
            env,
        })
    }
}

/// The starter code of 1.x. It uses the published SDKs.
fn starter(language: Language, template: Template) -> &'static str {
    match (language, template) {
        (Language::Typescript, Template::Hello) => {
            r#"import { Bot } from "@aulora/bot";

const bot = new Bot();

bot.on("message", async (message) => {
  if (message.mentionsMe) {
    await message.react("👋");
  }
  if (message.body.trim() === "!ping") {
    await message.reply("pong");
  }
});

bot.start();
"#
        }
        (Language::Typescript, Template::Blank) => {
            r#"import { Bot } from "@aulora/bot";

const bot = new Bot();

bot.on("ready", () => {
  // Connected. Add handlers here, for example bot.on("message", ...).
});

bot.start();
"#
        }
        (Language::Python, Template::Hello) => {
            r#"from aulora_bot import Bot

bot = Bot()


async def on_message(message):
    if message.mentions_me:
        await message.react("👋")
    if message.body.strip() == "!ping":
        await message.reply("pong")


bot.on("message", on_message)
bot.run()
"#
        }
        (Language::Python, Template::Blank) => {
            r#"from aulora_bot import Bot

bot = Bot()


async def on_ready():
    # Connected. Add handlers here, for example bot.on("message", ...).
    pass


bot.on("ready", on_ready)
bot.run()
"#
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_stays_inside_the_bots_directory() {
        for good in ["main.ts", "lib/a-b_c.1.py", "requirements.txt", "a..b"] {
            assert!(check_path(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "/etc/passwd",
            "../up",
            "a/../b",
            "a/./b",
            "a//b",
            "a/",
            ".env",
            "a\\b",
            "a b",
            "ä",
            "node_modules/x",
            "a/node_modules/x",
            &"x".repeat(129),
        ] {
            assert!(check_path(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_variable_cant_replace_what_the_runner_sets() {
        for good in ["A", "_A", "API_KEY_2"] {
            assert!(check_name(good).is_ok(), "{good}");
        }
        for bad in ["", "2A", "a", "A-B", "A B", "AULORA_TOKEN", "AULORA_", "Ä"] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_python_bot_starts_with_the_call_that_blocks() {
        for template in [Template::Hello, Template::Blank] {
            assert!(starter(Language::Python, template).ends_with("bot.run()\n"));
            assert!(starter(Language::Typescript, template).ends_with("bot.start();\n"));
        }
    }
}
