//! Who can act as a bot, and until when.
//!
//! Whoever made its token knows it, and whoever deployed its code decides what it does. Both
//! read with it, wherever they are. So what they hold stops in the transaction in which they
//! stop being a member, or lose a channel or a right that the bot has.
//!
//! What somebody else gave to the bot later stops nothing, such as a private channel that they
//! let it into: they decided that. It is noted, so that only a loss counts.
use super::{changed, reach::Beyond};
use crate::{
    Ctx, Error, Result,
    access::{Permission, Permissions, Surplus, audit, surplus},
    identity::end_for_bot,
    mail::{self, About, Letter},
    stored_id,
};
use aulora_api::{Code, Id, access::EVERYONE, bots::Bot};
use serde_json::json;
use sqlx::PgConnection;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Whoever hears that a bot needs somebody. The owners come first.
const TOLD: i64 = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Held {
    Token,
    Code,
}

impl Held {
    fn name(self) -> &'static str {
        match self {
            Self::Token => "token",
            Self::Code => "code",
        }
    }
}

/// This person holds it from now on. The caller has checked that they may do all that the bot
/// does.
pub(super) async fn hold(ctx: &mut Ctx, bot: &Id, held: Held, by: &Id) -> Result<()> {
    sqlx::query(
        "INSERT INTO bot_holders (bot_id, held, user_id, beyond, above)
         VALUES ($1, $2, $3, '{}', 0) ON CONFLICT (bot_id, held) DO UPDATE
         SET user_id = $3, beyond = '{}', above = 0, lost_at = NULL",
    )
    .bind(bot.as_str())
    .bind(held.name())
    .bind(by.as_str())
    .execute(ctx.db())
    .await?;
    Ok(())
}

/// Nobody holds it any more, and nobody has to do anything about that. Returns whether there
/// was something to forget.
pub(super) async fn let_go(ctx: &mut Ctx, bot: &Id, held: Held) -> Result<bool> {
    let gone = sqlx::query("DELETE FROM bot_holders WHERE bot_id = $1 AND held = $2")
        .bind(bot.as_str())
        .bind(held.name())
        .execute(ctx.db())
        .await?;
    Ok(gone.rows_affected() > 0)
}

/// Whether this person holds it already.
pub(super) async fn is_held_by(
    db: &mut PgConnection,
    bot: &Id,
    held: Held,
    user: &Id,
) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM bot_holders
            WHERE bot_id = $1 AND held = $2 AND user_id = $3 AND lost_at IS NULL)",
    )
    .bind(bot.as_str())
    .bind(held.name())
    .bind(user.as_str())
    .fetch_one(db)
    .await?)
}

/// Where the bot reads and somebody who holds it doesn't, without `but`, who answers for
/// themselves.
pub(super) async fn beyond(
    db: &mut PgConnection,
    bot: &Bot,
    but: &Id,
    now: i64,
) -> Result<Vec<(Id, Beyond)>> {
    let users: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT user_id FROM bot_holders
         WHERE bot_id = $1 AND user_id <> $2 AND lost_at IS NULL ORDER BY user_id",
    )
    .bind(bot.id.as_str())
    .bind(but.as_str())
    .fetch_all(&mut *db)
    .await?;
    let mut all = Vec::with_capacity(users.len());
    for user in users {
        let user = stored_id(user)?;
        let beyond = Beyond::of(&mut *db, bot, &user, now).await?;
        all.push((user, beyond));
    }
    Ok(all)
}

/// Refuses if somebody who holds the bot would read with it where they couldn't before.
/// `before` is what [`beyond`] said then.
pub(super) async fn check(
    db: &mut PgConnection,
    bot: &Bot,
    before: Vec<(Id, Beyond)>,
    now: i64,
) -> Result<()> {
    for (user, before) in before {
        let after = Beyond::of(&mut *db, bot, &user, now).await?;
        if after.since(&before).check().is_err() {
            return Err(Error::new(
                Code::Denied,
                "Whoever made this bot's token or deployed its code can't read a channel that it \
                 would read then. Make a new token or deploy it yourself first.",
            ));
        }
    }
    Ok(())
}

struct Holding {
    bot: Id,
    /// The bot's account.
    account: Id,
    name: String,
    held: Held,
    user: Id,
    beyond: Option<HashSet<Id>>,
    above: Permissions,
}

type Row = (
    String,
    String,
    String,
    bool,
    String,
    Option<Vec<String>>,
    Option<i64>,
);

/// What this person holds and who holds this bot, or everything. Locked, so that nobody notes
/// something else meanwhile.
async fn holdings(db: &mut PgConnection, user: Option<&Id>, unseen: bool) -> Result<Vec<Holding>> {
    sqlx::query_as::<_, Row>(
        "SELECT h.bot_id, b.user_id, b.name, h.held = 'token', h.user_id, h.beyond, h.above
         FROM bot_holders h JOIN bots b ON b.id = h.bot_id
         WHERE h.lost_at IS NULL AND b.deleted_at IS NULL
            AND ($1::text IS NULL OR h.user_id = $1 OR b.user_id = $1)
            AND (NOT $2 OR h.beyond IS NULL)
         ORDER BY h.bot_id, h.held FOR UPDATE OF h",
    )
    .bind(user.map(Id::as_str))
    .bind(unseen)
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|(bot, account, name, is_token, user, beyond, above)| {
        let ids = |ids: Vec<String>| {
            ids.into_iter()
                .map(stored_id)
                .collect::<Result<HashSet<Id>>>()
        };
        Ok(Holding {
            bot: stored_id(bot)?,
            account: stored_id(account)?,
            name,
            held: if is_token { Held::Token } else { Held::Code },
            user: stored_id(user)?,
            beyond: beyond.map(ids).transpose()?,
            above: Permissions::from_bits(above.unwrap_or(0) as u64),
        })
    })
    .collect()
}

/// Private channels that this transaction has made. Whoever made one chose who is in it.
async fn made_now(db: &mut PgConnection, ids: &HashSet<Id>, now: i64) -> Result<HashSet<Id>> {
    let ids: Vec<&str> = ids.iter().map(Id::as_str).collect();
    sqlx::query_scalar::<_, String>(
        "SELECT id FROM channels WHERE id = ANY($1) AND private AND created_at = $2",
    )
    .bind(ids)
    .bind(now)
    .fetch_all(db)
    .await?
    .into_iter()
    .map(stored_id)
    .collect()
}

/// This person isn't a member any more. Everything that they hold stops.
pub(super) async fn left(ctx: &mut Ctx, user: &Id) -> Result<()> {
    let mut held = holdings(ctx.db(), Some(user), false).await?;
    held.retain(|one| one.user == *user);
    stop(ctx, held).await
}

/// Rights have changed: those of one account, or with `None` maybe everybody's. What a person
/// holds stops if they have lost something that the bot still has. With `unseen` it only looks
/// at what nobody has looked at yet, such as after an update.
pub(super) async fn look_again(ctx: &mut Ctx, user: Option<&Id>, unseen: bool) -> Result<()> {
    let now = ctx.now;
    let mut known: HashMap<(Id, Id), Option<Surplus>> = HashMap::new();
    let mut over = Vec::new();
    for one in holdings(ctx.db(), user, unseen).await? {
        let key = (one.account.clone(), one.user.clone());
        let found = match known.get(&key) {
            Some(found) => found.clone(),
            None => {
                let found = surplus(ctx.db(), &one.account, &one.user, now).await?;
                known.insert(key, found.clone());
                found
            }
        };
        let Some(found) = found else {
            over.push(one);
            continue;
        };
        // Somebody gave the bot more, or took something from it, and nobody lost anything.
        let is_own = user == Some(&one.account);
        if let Some(before) = one.beyond.as_ref().filter(|_| !is_own) {
            let new: HashSet<Id> = found.channels.difference(before).cloned().collect();
            let lost = if new.is_empty() {
                false
            } else {
                let made = made_now(ctx.db(), &new, now).await?;
                new.iter().any(|channel| !made.contains(channel))
            };
            if lost || !found.rights.without(one.above).is_empty() {
                over.push(one);
                continue;
            }
        }
        if one.beyond.as_ref() != Some(&found.channels) || one.above != found.rights {
            note(ctx.db(), &one, &found).await?;
        }
    }
    stop(ctx, over).await
}

async fn note(db: &mut PgConnection, one: &Holding, found: &Surplus) -> Result<()> {
    let beyond: Vec<&str> = found.channels.iter().map(Id::as_str).collect();
    sqlx::query("UPDATE bot_holders SET beyond = $3, above = $4 WHERE bot_id = $1 AND held = $2")
        .bind(one.bot.as_str())
        .bind(one.held.name())
        .bind(beyond)
        .bind(found.rights.bits() as i64)
        .execute(db)
        .await?;
    Ok(())
}

/// The token stops, or the server stops running the code, and every session of the bot ends.
async fn stop(ctx: &mut Ctx, over: Vec<Holding>) -> Result<()> {
    if over.is_empty() {
        return Ok(());
    }
    let now = ctx.now;
    let mut bots = BTreeMap::new();
    for one in over {
        let (sql, action) = match one.held {
            Held::Token => (
                "UPDATE bots SET token_hash = NULL, token_hint = NULL WHERE id = $1",
                "bot.token.revoke",
            ),
            Held::Code => (
                "UPDATE bots SET deployed = NULL, hosted_hash = NULL WHERE id = $1",
                "bot.undeploy",
            ),
        };
        sqlx::query(sql)
            .bind(one.bot.as_str())
            .execute(ctx.db())
            .await?;
        sqlx::query("UPDATE bot_holders SET lost_at = $3 WHERE bot_id = $1 AND held = $2")
            .bind(one.bot.as_str())
            .bind(one.held.name())
            .bind(now)
            .execute(ctx.db())
            .await?;
        end_for_bot(ctx, &one.account).await?;
        changed(ctx, &one.bot);
        audit(ctx, action, Some(&one.bot), json!({"user": one.user})).await?;
        bots.insert(one.bot, one.name);
    }
    tell(ctx, bots).await
}

/// Writes to those who manage bots, because a program that stopped tells nobody.
async fn tell(ctx: &mut Ctx, bots: BTreeMap<Id, String>) -> Result<()> {
    let manages = Permissions::of(&[Permission::ManageBots, Permission::Administrator]);
    let emails: Vec<String> = sqlx::query_scalar(
        "SELECT a.email FROM members m JOIN accounts a ON a.user_id = m.user_id
         JOIN users u ON u.id = m.user_id
         WHERE u.disabled_at IS NULL AND (m.owner OR EXISTS (SELECT 1 FROM roles r
            WHERE r.permissions & $1 <> 0 AND (r.id = $2 OR r.id IN (
                SELECT role_id FROM member_roles WHERE user_id = m.user_id))))
         ORDER BY m.owner DESC, m.joined_at, m.user_id LIMIT $3",
    )
    .bind(manages.bits() as i64)
    .bind(EVERYONE)
    .bind(TOLD)
    .fetch_all(ctx.db())
    .await?;
    let (ids, names): (Vec<Id>, Vec<String>) = bots.into_iter().unzip();
    let text = format!(
        "These bots stopped working:\n\n{}\n\nWhoever made their token or deployed their code has \
         left the workspace, or can't do or read everything any more that the bot does. Make a \
         new token, or look at the code and deploy it again:\n\n{}/admin/bots",
        names.join("\n"),
        ctx.state.settings().origin
    );
    for email in emails {
        let letter = Letter::new(&email, "Bots of your workspace need you", &text);
        mail::notify(ctx, &letter.about(About::Bots(ids.clone()))).await?;
    }
    Ok(())
}

/// Whether one of these still waits for somebody.
pub(crate) async fn wait(db: &mut PgConnection, bots: &[Id]) -> Result<bool> {
    let bots: Vec<&str> = bots.iter().map(Id::as_str).collect();
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM bot_holders WHERE bot_id = ANY($1) AND lost_at IS NOT NULL)",
    )
    .bind(bots)
    .fetch_one(db)
    .await?)
}
