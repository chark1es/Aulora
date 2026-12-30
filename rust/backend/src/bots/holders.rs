//! Who can act as a bot, and until when.
//!
//! Whoever made its token knows it, and whoever deployed its code decides what it does. Both
//! get with it wherever it gets. So what they hold stops in the transaction in which they stop
//! being a member, or lose a channel, a board, a file or a right that the bot has, also a right
//! in one channel only.
//!
//! What somebody else gave to the bot later stops nothing, such as a private channel that they
//! let it into: they decided that. It is noted, so that only a loss counts. So whatever names a
//! bot has to say so with [`let_in`] or [`shared`].
use super::{changed, hosting, reach::Beyond};
use crate::{
    Ctx, Error, Result, State,
    access::{ENTERS, Permission, Permissions, audit},
    identity::end_for_bot,
    mail::{self, About, Letter},
    meetings, stored_id,
};
use aulora_api::{Code, Id, access::EVERYONE, bots::Bot};
use serde_json::json;
use sqlx::PgConnection;
use std::collections::{BTreeMap, HashMap};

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
/// does, and has locked the bot. If they held nothing of it until now, they don't get what it
/// wrote for others.
pub(super) async fn hold(ctx: &mut Ctx, bot: &Id, held: Held, by: &Id) -> Result<()> {
    let known: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM bot_holders
            WHERE bot_id = $1 AND user_id = $2 AND lost_at IS NULL)",
    )
    .bind(bot.as_str())
    .bind(by.as_str())
    .fetch_one(ctx.db())
    .await?;
    if !known {
        hosting::forget(ctx, bot).await?;
    }
    sqlx::query(
        "INSERT INTO bot_holders (bot_id, held, user_id, beyond, above)
         VALUES ($1, $2, $3, '{}', 0) ON CONFLICT (bot_id, held) DO UPDATE
         SET user_id = $3, beyond = '{}', above = 0, looked = true, lost_at = NULL",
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

/// What the bot opens and somebody who holds it doesn't, without `but`, who answers for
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

/// Refuses if somebody who holds the bot would get further with it than before.
/// `before` is what [`beyond`] said then.
pub(super) async fn check(
    db: &mut PgConnection,
    bot: &Bot,
    before: Vec<(Id, Beyond)>,
    now: i64,
) -> Result<()> {
    for (user, before) in before {
        let after = Beyond::of(&mut *db, bot, &user, now).await?;
        if after.since(&before).is_more() {
            return Err(Error::new(
                Code::Denied,
                "Whoever made this bot's token or deployed its code can't do as much in every \
                 channel as it could then. Make a new token or deploy it yourself first.",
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
    /// What was there when somebody last looked, or nothing if nobody has.
    beyond: Option<Beyond>,
    above: Permissions,
    /// `false` if things were compared then that the server doesn't leave out any more.
    looked: bool,
}

type Row = (
    String,
    String,
    String,
    bool,
    String,
    Option<Vec<String>>,
    Option<i64>,
    bool,
);

/// What this person holds and who holds this bot, or everything. Locked, so that nobody notes
/// something else meanwhile.
async fn holdings(db: &mut PgConnection, user: Option<&Id>, unseen: bool) -> Result<Vec<Holding>> {
    sqlx::query_as::<_, Row>(
        "SELECT h.bot_id, b.user_id, b.name, h.held = 'token', h.user_id, h.beyond, h.above,
            h.looked
         FROM bot_holders h JOIN bots b ON b.id = h.bot_id
         WHERE h.lost_at IS NULL AND b.deleted_at IS NULL
            AND ($1::text IS NULL OR h.user_id = $1 OR b.user_id = $1)
            AND (NOT $2 OR h.beyond IS NULL OR NOT h.looked)
         ORDER BY h.bot_id, h.held FOR UPDATE OF h",
    )
    .bind(user.map(Id::as_str))
    .bind(unseen)
    .fetch_all(db)
    .await?
    .into_iter()
    .map(
        |(bot, account, name, is_token, user, beyond, above, looked)| {
            Ok(Holding {
                bot: stored_id(bot)?,
                account: stored_id(account)?,
                name,
                held: if is_token { Held::Token } else { Held::Code },
                user: stored_id(user)?,
                beyond: beyond.map(Beyond::from_stored).transpose()?,
                above: Permissions::from_bits(above.unwrap_or(0) as u64),
                looked,
            })
        },
    )
    .collect()
}

/// Takes out what nobody can have lost, because this transaction has made the channel or the
/// category. Whoever made a private channel chose who is in it. Everywhere else the rights that
/// somebody has `given` to the bot over its holder's head count from the start.
async fn without_new_places(
    db: &mut PgConnection,
    new: &mut Beyond,
    given: Permissions,
    category: Option<&Id>,
    now: i64,
) -> Result<()> {
    if let Some(category) = category
        && given.contains(Permission::ManageChannels)
    {
        new.categories.remove(category);
    }
    if new.channels.is_empty() {
        return Ok(());
    }
    let ids: Vec<&str> = new.channels.keys().map(Id::as_str).collect();
    let made: Vec<(String, bool)> =
        sqlx::query_as("SELECT id, private FROM channels WHERE id = ANY($1) AND created_at = $2")
            .bind(ids)
            .bind(now)
            .fetch_all(db)
            .await?;
    for (channel, private) in made {
        let channel = stored_id(channel)?;
        if private {
            new.channels.remove(&channel);
        } else {
            new.except_in(&channel, given);
        }
    }
    Ok(())
}

/// Why the server compares again.
#[derive(Clone, Copy)]
pub(super) enum Why<'a> {
    /// Rights have changed: those of one account, or with `None` maybe everybody's.
    Changed(Option<&'a Id>),
    /// There is a new channel, or this new category.
    Made(Option<&'a Id>),
    /// An update or a move from 1.x. It is only about what nobody has looked at yet.
    Unseen,
}

/// This person isn't a member any more. Everything that they hold stops.
pub(super) async fn left(ctx: &mut Ctx, user: &Id) -> Result<()> {
    let mut held = holdings(ctx.db(), Some(user), false).await?;
    held.retain(|one| one.user == *user);
    stop(ctx, held).await
}

/// What a person holds stops if they have lost something that the bot still has.
pub(super) async fn look_again(ctx: &mut Ctx, why: Why<'_>) -> Result<()> {
    let now = ctx.now;
    let (user, category) = match why {
        Why::Changed(user) => (user, None),
        Why::Made(category) => (None, category),
        Why::Unseen => (None, None),
    };
    let unseen = matches!(why, Why::Unseen);
    let mut known: HashMap<(Id, Id), Beyond> = HashMap::new();
    let mut over = Vec::new();
    for one in holdings(ctx.db(), user, unseen).await? {
        let key = (one.account.clone(), one.user.clone());
        let found = match known.get(&key) {
            Some(found) => found.clone(),
            None => {
                let found = Beyond::of_account(ctx.db(), &one.account, &one.user, now).await?;
                known.insert(key, found.clone());
                found
            }
        };
        if !found.is_member {
            over.push(one);
            continue;
        }
        // Somebody gave the bot more, or took something from it, and nobody lost anything.
        // After an update everything is compared once, whoever caused it.
        let is_own = user == Some(&one.account) && one.looked;
        if let Some(before) = one.beyond.as_ref().filter(|_| !is_own) {
            let mut new = found.clone().since(before);
            // Somebody gave the bot these rights although its holder doesn't have them in the
            // workspace. They can still have one in a channel, and lose it there. So this counts
            // only where they can't have had it, and it lets nobody into a channel.
            let given = one.above.without(ENTERS);
            if !one.looked {
                // What was noted before an update doesn't say where they had it.
                new.except(given);
            }
            without_new_places(ctx.db(), &mut new, given, category, now).await?;
            if new.is_more() || !found.rights.without(one.above).is_empty() {
                over.push(one);
                continue;
            }
        }
        note(ctx.db(), &one, &found).await?;
    }
    stop(ctx, over).await
}

/// From here on only what isn't among this is a loss.
async fn note(db: &mut PgConnection, one: &Holding, found: &Beyond) -> Result<()> {
    let beyond = found.stored();
    let known = one.beyond.as_ref().map(Beyond::stored);
    if one.looked && known.as_ref() == Some(&beyond) && one.above == found.rights {
        return Ok(());
    }
    sqlx::query(
        "UPDATE bot_holders SET beyond = $3, above = $4, looked = true
         WHERE bot_id = $1 AND held = $2",
    )
    .bind(one.bot.as_str())
    .bind(one.held.name())
    .bind(beyond)
    .bind(found.rights.bits() as i64)
    .execute(db)
    .await?;
    Ok(())
}

/// Somebody has just named these accounts in something that opens for whoever is named, such as a
/// private board or a file. If there is a bot among them, they let in those who hold it.
pub(crate) async fn let_in(db: &mut PgConnection, accounts: &[Id], now: i64) -> Result<()> {
    if accounts.is_empty() {
        return Ok(());
    }
    let accounts: Vec<&str> = accounts.iter().map(Id::as_str).collect();
    let held: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT b.user_id FROM bots b JOIN bot_holders h ON h.bot_id = b.id
         WHERE b.user_id = ANY($1) AND h.lost_at IS NULL ORDER BY b.user_id",
    )
    .bind(accounts)
    .fetch_all(&mut *db)
    .await?;
    for account in held {
        let account = stored_id(account)?;
        let mut all = holdings(&mut *db, Some(&account), false).await?;
        // Of the others nobody knows yet what they had before this.
        all.retain(|one| one.looked);
        for one in all {
            let found = Beyond::of_account(&mut *db, &account, &one.user, now).await?;
            note(&mut *db, &one, &found).await?;
        }
    }
    Ok(())
}

/// The same for something that was there already. A bot that stays named there, while somebody
/// who holds it has lost it, stops serving them.
pub(crate) async fn shared(ctx: &mut Ctx, before: &[Id], after: &[Id]) -> Result<()> {
    let now = ctx.now;
    let (stay, new): (Vec<Id>, Vec<Id>) = after
        .iter()
        .cloned()
        .partition(|account| before.contains(account));
    let_in(ctx.db(), &new, now).await?;
    if stay.is_empty() {
        return Ok(());
    }
    let stay: Vec<&str> = stay.iter().map(Id::as_str).collect();
    let holders: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT h.user_id FROM bot_holders h JOIN bots b ON b.id = h.bot_id
         WHERE b.user_id = ANY($1) AND h.lost_at IS NULL ORDER BY h.user_id",
    )
    .bind(stay)
    .fetch_all(ctx.db())
    .await?;
    for holder in holders {
        look_again(ctx, Why::Changed(Some(&stored_id(holder)?))).await?;
    }
    Ok(())
}

/// The bots that somebody holds, by their accounts.
pub(crate) async fn held_by(db: &mut PgConnection, user: &Id) -> Result<Vec<Id>> {
    sqlx::query_scalar::<_, String>(
        "SELECT DISTINCT b.user_id FROM bot_holders h JOIN bots b ON b.id = h.bot_id
         WHERE h.user_id = $1 AND h.lost_at IS NULL AND b.deleted_at IS NULL ORDER BY b.user_id",
    )
    .bind(user.as_str())
    .fetch_all(db)
    .await?
    .into_iter()
    .map(stored_id)
    .collect()
}

/// Whoever holds the bot with this account. Nobody, if it is a person's.
pub(crate) async fn holders_of(db: &mut PgConnection, account: &Id) -> Result<Vec<Id>> {
    sqlx::query_scalar::<_, String>(
        "SELECT DISTINCT h.user_id FROM bot_holders h JOIN bots b ON b.id = h.bot_id
         WHERE b.user_id = $1 AND h.lost_at IS NULL ORDER BY h.user_id",
    )
    .bind(account.as_str())
    .fetch_all(db)
    .await?
    .into_iter()
    .map(stored_id)
    .collect()
}

/// The token stops, or the server stops running the code, and every session of the bot ends. So do
/// its links for guests, and the guests whom it let in go: one of them can be this person. No bot
/// gets either any more, but one can have brought them from 1.x.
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
        meetings::end_guests_of(ctx, &one.account).await?;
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
    let text = letter(&ctx.state, &names);
    for email in emails {
        let letter = Letter::new(&email, "Bots of your workspace need you", &text);
        mail::notify(ctx, &letter.about(About::Bots(ids.clone()))).await?;
    }
    Ok(())
}

fn letter(state: &State, names: &[String]) -> String {
    format!(
        "These bots stopped working:\n\n{}\n\nWhoever made their token or deployed their code has \
         left the workspace, or can't do or open everything any more that the bot does. Make a \
         new token, or look at the code and deploy it again:\n\n{}/admin/bots",
        names.join("\n"),
        state.settings().origin
    )
}

/// What a letter about these bots has to say now: which of them still wait for somebody. Nothing if
/// none does.
pub(crate) async fn waiting(
    state: &State,
    db: &mut PgConnection,
    bots: &[Id],
) -> Result<Option<String>> {
    let bots: Vec<&str> = bots.iter().map(Id::as_str).collect();
    let names: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM bots b WHERE id = ANY($1) AND deleted_at IS NULL
            AND EXISTS (SELECT 1 FROM bot_holders h WHERE h.bot_id = b.id AND h.lost_at IS NOT NULL)
         ORDER BY id",
    )
    .bind(bots)
    .fetch_all(db)
    .await?;
    Ok((!names.is_empty()).then(|| letter(state, &names)))
}
