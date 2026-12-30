//! What people who manage bots can do with them.
use super::{
    Actor, belongs, changed, digest, few, hint,
    holders::{self, Held},
    hosting, managing,
    reach::{Beyond, Change},
    source::{self, control},
    store,
};
use crate::{
    Answer, Ctx, Error, Handle, Result, View,
    access::{self, Permission, Permissions, visible_channels},
    identity::end_for_bot,
    people::set_bot_name,
    seen::{check_seen, check_text},
    stored_id,
};
use aulora_api::{
    Code, Id,
    bots::{
        Author, BLOCKED, Bot, BotNames, Bots, CreateBot, DeleteBot, Deploy, GetGrants, Granted,
        Language, MAX_BOTS, MAX_DESCRIPTION, MAX_NAME, RestartBot, RevokeToken, SetGrants,
        SetToken, SwitchBot, TOKEN_PREFIX, TakeOver, Template, Undeploy, UpdateBot, is_secret,
    },
};
use serde_json::json;
use sqlx::PgConnection;
use std::collections::{BTreeSet, HashSet};

/// One line of up to `max` UTF-16 units, as 1.x counted them.
pub(crate) fn line(value: &str, what: &str, max: usize) -> Result<String> {
    let value = value.trim();
    if value.encode_utf16().count() > max || value.chars().any(char::is_control) {
        return Err(Error::invalid(format!(
            "{what} is one line of up to {max} characters."
        )));
    }
    Ok(value.into())
}

pub(crate) fn name(value: &str, max: usize) -> Result<String> {
    let name = line(value, "A name", max)?;
    if name.is_empty() {
        return Err(Error::invalid("Enter a name."));
    }
    Ok(name)
}

async fn check_free(db: &mut PgConnection, name: &str, but: Option<&Id>) -> Result<()> {
    let taken: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM bots WHERE lower(name) = lower($1)
         AND deleted_at IS NULL AND id IS DISTINCT FROM $2)",
    )
    .bind(name)
    .bind(but.map(Id::as_str))
    .fetch_one(db)
    .await?;
    if taken {
        return Err(Error::conflict("A bot with that name already exists."));
    }
    Ok(())
}

pub(super) struct New {
    pub name: String,
    pub description: Option<String>,
    pub language: Language,
    pub template: Template,
}

/// Shows a new name. As in 1.x it is the nickname too, until someone gives the
/// bot another one.
async fn show(ctx: &mut Ctx, user: &Id, name: &str) -> Result<()> {
    access::name_bot(ctx, user, name).await?;
    set_bot_name(ctx, user, name).await
}

/// A bot starts switched off and without any right, whoever makes it.
pub(super) async fn create(ctx: &mut Ctx, actor: &Actor, new: New) -> Result<Id> {
    actor.changes(ctx).await?;
    let name = name(&new.name, MAX_NAME)?;
    let description = line(
        new.description.as_deref().unwrap_or(""),
        "A description",
        MAX_DESCRIPTION,
    )?;
    check_free(ctx.db(), &name, None).await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM bots WHERE deleted_at IS NULL")
        .fetch_one(ctx.db())
        .await?;
    if count >= MAX_BOTS as i64 {
        return Err(Error::conflict(format!(
            "A workspace can have at most {MAX_BOTS} bots."
        )));
    }
    let (id, now) = (ctx.new_id(), ctx.now);
    // The form of 1.x, by which clients know a bot's messages.
    let user = stored_id(format!("bot_{id}"))?;
    sqlx::query("INSERT INTO users (id, created_at, disabled_at) VALUES ($1, $2, $2)")
        .bind(user.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
    sqlx::query(
        "INSERT INTO bots (id, user_id, name, description, created_by, created_at, revision,
            status_at) VALUES ($1, $2, $3, nullif($4, ''), $5, $6, 1, $6)",
    )
    .bind(id.as_str())
    .bind(user.as_str())
    .bind(&name)
    .bind(description)
    .bind(actor.user.as_str())
    .bind(now)
    .execute(ctx.db())
    .await?;
    source::start(ctx, actor, &id, new.language, new.template).await?;
    access::save_bot(ctx, &user, Permissions::NONE, None).await?;
    show(ctx, &user, &name).await?;
    changed(ctx, &id);
    let metadata = json!({"name": name, "language": new.language});
    actor.note(ctx, "bot.create", &id, metadata).await?;
    Ok(id)
}

pub(super) async fn update(ctx: &mut Ctx, actor: &Actor, change: UpdateBot) -> Result<()> {
    actor.changes(ctx).await?;
    let bot = store::lock(ctx.db(), &change.bot).await?;
    let mut fields = Vec::new();
    if let Some(wanted) = change.name {
        let name = name(&wanted, MAX_NAME)?;
        check_text(change.before_name.as_deref(), &bot.name, &name)?;
        if name != bot.name {
            check_free(ctx.db(), &name, Some(&bot.id)).await?;
            sqlx::query("UPDATE bots SET name = $2 WHERE id = $1")
                .bind(bot.id.as_str())
                .bind(&name)
                .execute(ctx.db())
                .await?;
            show(ctx, &bot.user, &name).await?;
            fields.push("name");
        }
    }
    if let Some(description) = change.description {
        let description = line(&description, "A description", MAX_DESCRIPTION)?;
        let old = bot.description.as_deref().unwrap_or("");
        check_text(change.before_description.as_deref(), old, &description)?;
        if description != old {
            sqlx::query("UPDATE bots SET description = nullif($2, '') WHERE id = $1")
                .bind(bot.id.as_str())
                .bind(description)
                .execute(ctx.db())
                .await?;
            fields.push("description");
        }
    }
    if fields.is_empty() {
        return Ok(());
    }
    changed(ctx, &bot.id);
    let metadata = json!({"changed": fields});
    actor.note(ctx, "bot.update", &bot.id, metadata).await
}

/// Switching off takes access away, so the caller has to wait for that to
/// settle. The runner's token goes too. The API token stays, and works again
/// once the bot is switched on.
pub(super) async fn switch(ctx: &mut Ctx, actor: &Actor, bot: &Id, enabled: bool) -> Result<()> {
    actor.changes(ctx).await?;
    let bot = store::lock(ctx.db(), bot).await?;
    if bot.enabled == enabled {
        return Ok(());
    }
    let now = ctx.now;
    sqlx::query("UPDATE users SET disabled_at = $2 WHERE id = $1")
        .bind(bot.user.as_str())
        .bind((!enabled).then_some(now))
        .execute(ctx.db())
        .await?;
    if !enabled {
        end_for_bot(ctx, &bot.user).await?;
        sqlx::query(
            "UPDATE bots SET hosted_hash = NULL, status = 'stopped', status_message = NULL,
                status_at = $2 WHERE id = $1",
        )
        .bind(bot.id.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
    }
    changed(ctx, &bot.id);
    let metadata = json!({"changed": ["enabled"], "enabled": enabled});
    actor.note(ctx, "bot.update", &bot.id, metadata).await
}

impl Handle for CreateBot {
    async fn run(self, ctx: &mut Ctx) -> Result<Id> {
        let actor = Actor::caller(ctx)?;
        let new = New {
            name: self.name,
            description: self.description,
            language: self.language,
            template: self.template,
        };
        create(ctx, &actor, new).await
    }
}

impl Handle for UpdateBot {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let actor = Actor::caller(ctx)?;
        update(ctx, &actor, self).await
    }
}

impl Handle for SwitchBot {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let actor = Actor::caller(ctx)?;
        switch(ctx, &actor, &self.bot, self.enabled).await
    }
}

impl Handle for SetGrants {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let actor = Actor::caller(ctx)?;
        let member = actor.changes(ctx).await?;
        let bot = store::lock(ctx.db(), &self.bot).await?;
        let has = store::channels(ctx.db(), &bot).await?;
        if let Some(seen) = &self.before {
            check_seen(Some(&seen.grants), &bot.grants, &self.grants)?;
            // Everywhere, or in a list whose order says nothing.
            let set = |channels: &Option<Vec<Id>>| -> Option<BTreeSet<Id>> {
                channels.as_ref().map(|all| all.iter().cloned().collect())
            };
            let (now, wanted) = (set(&has), set(&self.channels));
            check_seen(Some(&set(&seen.channels)), &now, &wanted)?;
        }
        if !self.grants.both(BLOCKED).is_empty() {
            return Err(Error::invalid("A bot can't have that permission."));
        }
        // All of them, and not only the new ones: whoever saves this answers
        // for everything that the bot may do.
        member.may_grant(self.grants)?;
        if let Some(channels) = &self.channels {
            let now = ctx.now;
            let seen = visible_channels(ctx.db(), &actor.user, now).await?;
            let mut known: HashSet<Id> = seen.into_iter().map(|(channel, _)| channel).collect();
            // One that is already there can stay, also if the caller can't see it.
            known.extend(has.iter().flatten().cloned());
            if !channels.iter().all(|channel| known.contains(channel)) {
                return Err(Error::not_found());
            }
        }
        // Somebody may have the token already. So the bot mustn't begin to open what the caller
        // can't. Taking away is always possible.
        let now = ctx.now;
        let before = Beyond::of(ctx.db(), &bot, &actor.user, now).await?;
        let others = holders::beyond(ctx.db(), &bot, &actor.user, now).await?;
        access::save_bot(ctx, &bot.user, self.grants, self.channels.as_deref()).await?;
        let after = Beyond::of(ctx.db(), &bot, &actor.user, now).await?;
        let new = after.since(&before);
        new.check()?;
        holders::check(ctx.db(), &bot, others, now).await?;
        new.leave(ctx, &bot, &actor.user, Change::Rights).await?;
        changed(ctx, &bot.id);
        let channels = self.channels.map(|channels| channels.len());
        let metadata = json!({"grants": self.grants, "channels": channels});
        actor.note(ctx, "bot.permissions", &bot.id, metadata).await
    }
}

/// Lets this revision run, and the caller answers for it. `expected` refuses, under the lock of the
/// bot, if it isn't as the caller saw it.
async fn deploy(
    ctx: &mut Ctx,
    bot: &Id,
    revision: i64,
    expected: impl FnOnce(&Bot, &Id) -> Result<()> + Send,
) -> Result<()> {
    let actor = Actor::caller(ctx)?;
    let member = actor.changes(ctx).await?;
    let bot = store::lock(ctx.db(), bot).await?;
    control(&member, &bot)?;
    let now = ctx.now;
    let beyond = Beyond::of(ctx.db(), &bot, &actor.user, now).await?;
    beyond.check()?;
    if hosting::switch(&ctx.state).is_none() {
        return Err(Error::conflict(
            "This server doesn't run bots. Run it elsewhere with its API token.",
        ));
    }
    expected(&bot, &actor.user)?;
    let state = ctx.state.clone();
    source::load(&state, ctx.db(), &bot.id, revision).await?;
    // Somebody else can take over what already runs, and then it doesn't stop when the one
    // who deployed it leaves.
    if bot.deployed == Some(revision)
        && holders::is_held_by(ctx.db(), &bot.id, Held::Code, &actor.user).await?
    {
        return Ok(());
    }
    sqlx::query("UPDATE bots SET deployed = $2, stands_still = false WHERE id = $1")
        .bind(bot.id.as_str())
        .bind(revision)
        .execute(ctx.db())
        .await?;
    holders::hold(ctx, &bot.id, Held::Code, &actor.user).await?;
    beyond.leave(ctx, &bot, &actor.user, Change::Code).await?;
    // It goes on with its session, also in a call. A moderator can have put this person out.
    ctx.access_changed(Some(&bot.user));
    changed(ctx, &bot.id);
    let metadata = json!({"revision": revision});
    actor.note(ctx, "bot.deploy", &bot.id, metadata).await
}

impl Handle for Deploy {
    // The bot leaves conversations, boards and files.
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        deploy(ctx, &self.bot, self.revision, |_, _| Ok(())).await
    }
}

impl Handle for TakeOver {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (revision, holder) = (self.revision, self.holder);
        deploy(ctx, &self.bot, revision, move |bot, user| {
            let runs = bot.deployed == Some(revision);
            // Whoever has it already gets it once more.
            if runs && (bot.deployed_by == holder || bot.deployed_by.as_ref() == Some(user)) {
                return Ok(());
            }
            Err(Error::conflict(
                "Somebody else has stopped this bot, deployed something else or taken it over \
                 meanwhile. Look at it again.",
            ))
        })
        .await
    }
}

impl Handle for Undeploy {
    // The hosted program loses its token.
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let actor = Actor::caller(ctx)?;
        actor.manages(ctx).await?;
        let bot = store::lock(ctx.db(), &self.bot).await?;
        let had = holders::let_go(ctx, &bot.id, Held::Code).await?;
        if bot.deployed.is_none() {
            if had {
                // It stopped before, and somebody says that it needn't run here.
                changed(ctx, &bot.id);
            }
            return Ok(());
        }
        sqlx::query("UPDATE bots SET deployed = NULL, hosted_hash = NULL WHERE id = $1")
            .bind(bot.id.as_str())
            .execute(ctx.db())
            .await?;
        // A program elsewhere gets a new session with its own token.
        end_for_bot(ctx, &bot.user).await?;
        changed(ctx, &bot.id);
        actor.note(ctx, "bot.undeploy", &bot.id, json!({})).await
    }
}

impl Handle for RestartBot {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let actor = Actor::caller(ctx)?;
        actor.manages(ctx).await?;
        let bot = store::lock(ctx.db(), &self.bot).await?;
        if bot.deployed.is_none() {
            return Err(Error::conflict("This server doesn't run that bot."));
        }
        sqlx::query("UPDATE bots SET restarts = restarts + 1 WHERE id = $1")
            .bind(bot.id.as_str())
            .execute(ctx.db())
            .await?;
        actor.note(ctx, "bot.restart", &bot.id, json!({})).await
    }
}

impl Handle for SetToken {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let actor = Actor::caller(ctx)?;
        let member = actor.changes(ctx).await?;
        let bot = store::lock(ctx.db(), &self.bot).await?;
        control(&member, &bot)?;
        let now = ctx.now;
        let beyond = Beyond::of(ctx.db(), &bot, &actor.user, now).await?;
        beyond.check()?;
        if !is_secret(&self.token, TOKEN_PREFIX) {
            return Err(Error::invalid("That isn't a new API token."));
        }
        let hash = digest(&self.token);
        let used: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM bots WHERE token_hash = $1 OR hosted_hash = $1)",
        )
        .bind(&hash)
        .fetch_one(ctx.db())
        .await?;
        if used {
            return Err(Error::conflict("Make another token. This one is in use."));
        }
        sqlx::query("UPDATE bots SET token_hash = $2, token_hint = $3 WHERE id = $1")
            .bind(bot.id.as_str())
            .bind(hash)
            .bind(hint(&self.token))
            .execute(ctx.db())
            .await?;
        holders::hold(ctx, &bot.id, Held::Token, &actor.user).await?;
        beyond.leave(ctx, &bot, &actor.user, Change::Token).await?;
        end_for_bot(ctx, &bot.user).await?;
        changed(ctx, &bot.id);
        actor
            .note(ctx, "bot.token.rotate", &bot.id, json!({}))
            .await
    }
}

impl Handle for RevokeToken {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let actor = Actor::caller(ctx)?;
        actor.manages(ctx).await?;
        let bot = store::lock(ctx.db(), &self.bot).await?;
        let had = holders::let_go(ctx, &bot.id, Held::Token).await?;
        if bot.token_hint.is_none() {
            if had {
                // It stopped before, and somebody says that the bot needs none.
                changed(ctx, &bot.id);
            }
            return Ok(());
        }
        sqlx::query("UPDATE bots SET token_hash = NULL, token_hint = NULL WHERE id = $1")
            .bind(bot.id.as_str())
            .execute(ctx.db())
            .await?;
        end_for_bot(ctx, &bot.user).await?;
        changed(ctx, &bot.id);
        actor
            .note(ctx, "bot.token.revoke", &bot.id, json!({}))
            .await
    }
}

impl Handle for DeleteBot {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let actor = Actor::caller(ctx)?;
        actor.changes(ctx).await?;
        let bot = store::lock(ctx.db(), &self.bot).await?;
        let now = ctx.now;
        access::remove_bot(ctx, &bot.user).await?;
        sqlx::query("UPDATE users SET disabled_at = coalesce(disabled_at, $2) WHERE id = $1")
            .bind(bot.user.as_str())
            .bind(now)
            .execute(ctx.db())
            .await?;
        end_for_bot(ctx, &bot.user).await?;
        sqlx::query(
            "UPDATE bots SET deleted_at = $2, description = NULL, token_hash = NULL,
                token_hint = NULL, hosted_hash = NULL, deployed = NULL, status = 'stopped',
                status_message = NULL, status_at = $2 WHERE id = $1",
        )
        .bind(bot.id.as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
        // At most 500 lines and 51 revisions.
        for sql in [
            "DELETE FROM bot_files WHERE bot_id = $1",
            "DELETE FROM bot_logs WHERE bot_id = $1",
            "DELETE FROM bot_holders WHERE bot_id = $1",
            "DELETE FROM bot_revisions WHERE bot_id = $1",
        ] {
            sqlx::query(sql)
                .bind(bot.id.as_str())
                .execute(ctx.db())
                .await?;
        }
        changed(ctx, &bot.id);
        let metadata = json!({"name": bot.name});
        actor.note(ctx, "bot.delete", &bot.id, metadata).await
    }
}

impl Answer for Bots {
    async fn run(self, view: &mut View) -> Result<Vec<Bot>> {
        managing(view).await?;
        let (user, now) = (view.caller.user.clone(), view.now);
        store::list(view.db(), &user, now).await
    }
}

impl Answer for GetGrants {
    async fn run(self, view: &mut View) -> Result<Granted> {
        managing(view).await?;
        let bot = store::find(view.db(), &self.bot).await?;
        Ok(Granted {
            grants: bot.grants,
            channels: store::channels(view.db(), &bot).await?,
        })
    }
}

impl Answer for BotNames {
    async fn run(self, view: &mut View) -> Result<Vec<Author>> {
        let (user, now) = (view.caller.user.clone(), view.now);
        belongs(view.db(), &user, now).await?;
        few(&self.users)?;
        store::names(view.db(), &self.users).await
    }
}

/// The names of the rights in a set, as a person reads them.
pub(super) fn rights(permissions: Permissions) -> Vec<String> {
    Permission::ALL
        .iter()
        .filter(|permission| permissions.contains(**permission))
        .map(|permission| format!("{permission:?}"))
        .collect()
}

/// For an error that says more than `denied`.
pub(super) fn denied(message: &str) -> Error {
    Error::new(Code::Denied, message)
}
