//! Conversations between a few people, and how each person arranges theirs.
use super::{
    Permission, Permissions, Scope, audit, conversations_changed,
    policy::{self, Person},
    require, someone_changed,
    store::{Place, enter, kind, participates},
    user_stream, views,
};
use crate::{Answer, Ctx, Error, Handle, Result, State, View, limit, stored_id};
use aulora_api::{
    Code, Id,
    access::{
        Arrangement, Channel, HideChannel, MAX_GROUP, OpenDirect, PinDirect, Preference,
        Preferences,
    },
};
use serde_json::json;
use sqlx::PgConnection;
use std::collections::BTreeSet;

/// Conversations in a snapshot, beside the pinned ones.
const RECENT: i64 = 200;
/// Preferences in a snapshot or an answer. There can be more: one for each channel.
const PREFERENCES: usize = 2000;

/// The named conversations as one of their people sees them, in the order of
/// `wanted`.
pub(super) async fn load(
    state: &State,
    db: &mut PgConnection,
    person: &Person,
    wanted: &[String],
) -> Result<Vec<Channel>> {
    if !person.active() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query_as::<_, (String, String, bool)>(
        "SELECT c.id, c.kind, c.archived FROM unnest($2::text[]) WITH ORDINALITY AS w(id, place)
         JOIN channels c ON c.id = w.id AND c.dm_key IS NOT NULL
         JOIN channel_members m ON m.channel_id = c.id AND m.user_id = $1 ORDER BY w.place",
    )
    .bind(person.user.as_str())
    .bind(wanted)
    .fetch_all(&mut *db)
    .await?;
    let mut seen = Vec::with_capacity(rows.len());
    for (id, name, archived) in rows {
        let id = stored_id(id)?;
        // Conversations have no overrides.
        let permissions: Permissions = policy::resolve(person, &[], Some(&id));
        let place = Place {
            id,
            kind: kind(&name)?,
            category: None,
            private: false,
            archived,
            joined: true,
        };
        seen.push((place, permissions));
    }
    views::channels(state, db, seen).await
}

/// The pinned conversations and the newest others, and whether there are more.
pub(super) async fn recent(
    state: &State,
    db: &mut PgConnection,
    person: &Person,
) -> Result<(Vec<Channel>, bool)> {
    let rows = sqlx::query_as::<_, (String, bool)>(
        "SELECT channel_id, pinned FROM (
            SELECT m.channel_id, m.joined_at, p.pinned_at IS NOT NULL AS pinned,
                row_number() OVER (ORDER BY m.joined_at DESC, m.channel_id DESC) AS place
            FROM channel_members m JOIN channels c ON c.id = m.channel_id
            LEFT JOIN channel_preferences p ON p.channel_id = c.id AND p.user_id = m.user_id
            WHERE m.user_id = $1 AND c.dm_key IS NOT NULL
         ) mine WHERE pinned OR place <= $2 + 1 ORDER BY place LIMIT 2 * $2",
    )
    .bind(person.user.as_str())
    .bind(RECENT)
    .fetch_all(&mut *db)
    .await?;
    let more = rows.len() as i64 > RECENT;
    let wanted: Vec<String> = rows.into_iter().map(|(id, _)| id).collect();
    Ok((load(state, db, person, &wanted).await?, more))
}

type Row = (String, Option<i64>, bool);

fn preference((channel, pinned_at, hidden): Row) -> Result<Preference> {
    Ok(Preference {
        channel: stored_id(channel)?,
        pinned_at,
        hidden,
    })
}

/// What someone has hidden or pinned, after this channel.
pub(super) async fn preferences(
    db: &mut PgConnection,
    user: &Id,
    after: Option<&Id>,
) -> Result<Arrangement> {
    let mut rows = sqlx::query_as::<_, Row>(
        "SELECT channel_id, pinned_at, hidden FROM channel_preferences
         WHERE user_id = $1 AND ($2::text IS NULL OR channel_id > $2)
         AND (hidden OR pinned_at IS NOT NULL) ORDER BY channel_id LIMIT $3",
    )
    .bind(user.as_str())
    .bind(after.map(Id::as_str))
    .bind(PREFERENCES as i64 + 1)
    .fetch_all(db)
    .await?;
    let more = rows.len() > PREFERENCES;
    rows.truncate(PREFERENCES);
    Ok(Arrangement {
        preferences: rows.into_iter().map(preference).collect::<Result<_>>()?,
        more,
    })
}

/// The one of this channel, also when it says nothing any more.
pub(super) async fn preference_of(
    db: &mut PgConnection,
    user: &Id,
    channel: &Id,
) -> Result<Option<Preference>> {
    sqlx::query_as::<_, Row>(
        "SELECT channel_id, pinned_at, hidden FROM channel_preferences
         WHERE user_id = $1 AND channel_id = $2",
    )
    .bind(user.as_str())
    .bind(channel.as_str())
    .fetch_optional(db)
    .await?
    .map(preference)
    .transpose()
}

impl Answer for Preferences {
    async fn run(self, view: &mut View) -> Result<Arrangement> {
        views::browse(view).await?;
        let user = view.caller.user.clone();
        preferences(view.db(), &user, self.after.as_ref()).await
    }
}

impl Handle for OpenDirect {
    async fn run(self, ctx: &mut Ctx) -> Result<Id> {
        let (user, now) = (ctx.user()?, ctx.now);
        // Shared is enough: this gives nobody rights in a place that existed.
        let member = enter(ctx.db(), &user, &Scope::Workspace, now).await?;
        participates(&member, now)?;
        if member.is_bot() {
            return Err(Error::new(
                Code::Denied,
                "A bot can't start a conversation.",
            ));
        }
        limit::take(ctx.db(), now, &format!("access.direct:{user}"), 30, 30).await?;
        let mut people: BTreeSet<Id> = self.users.into_iter().collect();
        people.insert(user.clone());
        if people.len() < 2 {
            return Err(Error::invalid("Choose someone to talk to."));
        }
        if people.len() > MAX_GROUP {
            return Err(Error::invalid(format!(
                "A conversation can have at most {MAX_GROUP} people."
            )));
        }
        if !self.group && people.len() > 2 {
            return Err(Error::invalid("More than two people make a group."));
        }
        let people: Vec<String> = people.into_iter().map(String::from).collect();
        let here: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM members m JOIN users u ON u.id = m.user_id
             WHERE m.user_id = ANY($1) AND u.disabled_at IS NULL
             AND NOT EXISTS (SELECT 1 FROM bans b WHERE b.user_id = m.user_id
                AND (b.expires_at IS NULL OR b.expires_at > $2))",
        )
        .bind(&people)
        .bind(now)
        .fetch_one(ctx.db())
        .await?;
        if here != people.len() as i64 {
            return Err(Error::not_found());
        }
        let kind = if self.group { "group_dm" } else { "dm" };
        let key = format!("{kind}:{}", people.join(":"));
        let id = ctx.new_id();
        // A second copy waits here for the first, and then finds it below.
        let created = sqlx::query(
            "INSERT INTO channels (id, kind, dm_key, created_at) VALUES ($1, $2, $3, $4)
             ON CONFLICT (dm_key) DO NOTHING",
        )
        .bind(id.as_str())
        .bind(kind)
        .bind(&key)
        .bind(now)
        .execute(ctx.db())
        .await?
        .rows_affected()
            == 1;
        let channel = if created {
            id
        } else {
            let found = sqlx::query_scalar("SELECT id FROM channels WHERE dm_key = $1")
                .bind(&key)
                .fetch_one(ctx.db())
                .await?;
            stored_id(found)?
        };
        // Also brings back someone who left the group.
        let added: Vec<String> = sqlx::query_scalar(
            "INSERT INTO channel_members SELECT $1, person, $3 FROM unnest($2::text[]) person
             ORDER BY person ON CONFLICT DO NOTHING RETURNING user_id",
        )
        .bind(channel.as_str())
        .bind(&people)
        .bind(now)
        .fetch_all(ctx.db())
        .await?;
        if !added.is_empty() {
            announce(ctx, &channel, &people);
        }
        Ok(channel)
    }
}

/// Tells each of the people that the conversation is new or has changed.
fn announce(ctx: &mut Ctx, channel: &Id, people: &[String]) {
    for person in people {
        ctx.emit(format!("user:{person}"), "direct", json!({"id": channel}));
    }
}

/// Someone leaves a group. The others keep it.
pub(super) async fn leave(ctx: &mut Ctx, channel: &Id, user: &Id) -> Result<()> {
    let others: Vec<String> = sqlx::query_scalar(
        "SELECT user_id FROM channel_members WHERE channel_id = $1 AND user_id <> $2",
    )
    .bind(channel.as_str())
    .bind(user.as_str())
    .fetch_all(ctx.db())
    .await?;
    announce(ctx, channel, &others);
    // Their rights say nothing of conversations, so without this it would stay in their list.
    conversations_changed(ctx, user);
    audit(
        ctx,
        "channel.member.remove",
        Some(channel),
        json!({"user": user}),
    )
    .await
}

/// A bot leaves these conversations. The people there keep what was written, and whoever
/// writes to the bot again gets a new conversation. [`bot_left`] tells them later, because
/// there can be many.
pub(crate) async fn bot_leaves(
    ctx: &mut Ctx,
    bot: &Id,
    channels: &[Id],
    by: &Id,
    change: &str,
) -> Result<()> {
    if channels.is_empty() {
        return Ok(());
    }
    let channels = views::ids(channels);
    // So that the same people don't find it again.
    sqlx::query("UPDATE channels SET dm_key = dm_key || ':left:' || id WHERE id = ANY($1)")
        .bind(&channels)
        .execute(ctx.db())
        .await?;
    sqlx::query(
        "INSERT INTO bot_farewells (channel_id, bot_id, changed_by, change)
         SELECT c, $2, $3, $4 FROM unnest($1::text[]) c",
    )
    .bind(&channels)
    .bind(bot.as_str())
    .bind(by.as_str())
    .bind(change)
    .execute(ctx.db())
    .await?;
    sqlx::query("DELETE FROM channel_members WHERE user_id = $2 AND channel_id = ANY($1)")
        .bind(&channels)
        .bind(bot.as_str())
        .execute(ctx.db())
        .await?;
    someone_changed(ctx, bot);
    conversations_changed(ctx, bot);
    Ok(())
}

/// A bot that has left a conversation, which doesn't say so yet.
pub(crate) struct Farewell {
    pub channel: Id,
    pub bot: Id,
    pub by: Id,
    pub change: String,
}

/// The next one, if there is any. Call it until there is none, once in each transaction.
/// Call `change` first, write the line in between, and then [`Farewell::told`].
pub(crate) async fn bot_left(ctx: &mut Ctx) -> Result<Option<Farewell>> {
    let row: Option<(String, String, String, String)> = sqlx::query_as(
        "SELECT channel_id, bot_id, changed_by, change FROM bot_farewells WHERE NOT told
         ORDER BY channel_id, bot_id LIMIT 1 FOR UPDATE",
    )
    .fetch_optional(ctx.db())
    .await?;
    row.map(|(channel, bot, by, change)| {
        Ok(Farewell {
            channel: stored_id(channel)?,
            bot: stored_id(bot)?,
            by: stored_id(by)?,
            change,
        })
    })
    .transpose()
}

impl Farewell {
    /// Where nobody else is left to talk to, nobody can write any more.
    pub(crate) async fn told(self, ctx: &mut Ctx) -> Result<()> {
        sqlx::query("UPDATE bot_farewells SET told = true WHERE channel_id = $1 AND bot_id = $2")
            .bind(self.channel.as_str())
            .bind(self.bot.as_str())
            .execute(ctx.db())
            .await?;
        let closed =
            sqlx::query("UPDATE channels SET archived = true WHERE id = $1 AND kind = 'dm'")
                .bind(self.channel.as_str())
                .execute(ctx.db())
                .await?;
        let people: Vec<String> =
            sqlx::query_scalar("SELECT user_id FROM channel_members WHERE channel_id = $1")
                .bind(self.channel.as_str())
                .fetch_all(ctx.db())
                .await?;
        announce(ctx, &self.channel, &people);
        if closed.rows_affected() == 0 {
            // A group goes on, and nobody in it may do more or less than before.
            return Ok(());
        }
        // Nobody may talk in there now, so its call ends. Only they have to check that: a
        // bot can leave many conversations, and everybody would check everything for each.
        for person in people {
            let person = stored_id(person)?;
            ctx.access_changed(Some(&person));
        }
        Ok(())
    }
}

impl Handle for PinDirect {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        let scope = Scope::Channel(self.channel.clone());
        let member = enter(ctx.db(), &user, &scope, now).await?;
        if !member.channel_kind().is_some_and(|kind| kind.is_direct()) {
            return Err(Error::invalid("Only conversations can be pinned."));
        }
        // Pinning again keeps the first place in the order.
        sqlx::query(
            "INSERT INTO channel_preferences AS p (user_id, channel_id, pinned_at)
             VALUES ($1, $2, $3) ON CONFLICT (user_id, channel_id) DO UPDATE SET
             pinned_at = CASE WHEN $3::bigint IS NULL THEN NULL ELSE coalesce(p.pinned_at, $3) END",
        )
        .bind(user.as_str())
        .bind(self.channel.as_str())
        .bind(self.pinned.then_some(now))
        .execute(ctx.db())
        .await?;
        ctx.emit(
            user_stream(&user),
            "preference",
            json!({"id": self.channel}),
        );
        Ok(())
    }
}

impl Handle for HideChannel {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        let scope = Scope::Channel(self.channel.clone());
        require(ctx.db(), &user, Permission::ViewChannel, &scope, now).await?;
        sqlx::query(
            "INSERT INTO channel_preferences (user_id, channel_id, hidden) VALUES ($1, $2, $3)
             ON CONFLICT (user_id, channel_id) DO UPDATE SET hidden = $3",
        )
        .bind(user.as_str())
        .bind(self.channel.as_str())
        .bind(self.hidden)
        .execute(ctx.db())
        .await?;
        ctx.emit(
            user_stream(&user),
            "preference",
            json!({"id": self.channel}),
        );
        Ok(())
    }
}
