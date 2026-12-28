//! What someone wants to hear about. The rules themselves are in `aulora-api`,
//! because clients follow the same ones for sounds and badges.
use crate::{
    Answer, Ctx, Error, Handle, Result, View,
    access::{self, Scope},
    stored_id,
};
use aulora_api::{
    Id,
    notifications::{
        ChannelPreference, Dnd, GetPreferences, Level, Mute, Preference, Preferences,
        SetBroadcasts, SetConnections, SetDnd, SetLevel, SetMute, SetReviews,
    },
};
use serde_json::json;
use sqlx::{AssertSqlSafe, PgConnection};
use std::collections::HashMap;

const PAGE: usize = 500;
pub(super) const FOREVER: i64 = i64::MAX;

fn level_name(level: Level) -> &'static str {
    match level {
        Level::All => "all",
        Level::Mentions => "mentions",
        Level::Nothing => "nothing",
    }
}

fn dnd_name(dnd: Dnd) -> &'static str {
    match dnd {
        Dnd::Broadcasts => "broadcasts",
        Dnd::AllButCalls => "all_but_calls",
        Dnd::Everything => "everything",
    }
}

/// Level, end of the mute, and whether broadcasts are left out.
type Columns = (Option<String>, Option<i64>, Option<bool>);

fn preference((level, muted_until, no_broadcasts): Columns) -> Result<Preference> {
    let level = level
        .map(|name| {
            [Level::All, Level::Mentions, Level::Nothing]
                .into_iter()
                .find(|level| level_name(*level) == name)
                .ok_or_else(|| Error::Internal(anyhow::anyhow!("a stored level is unknown")))
        })
        .transpose()?;
    Ok(Preference {
        level,
        mute: muted_until.map(|at| match at {
            FOREVER => Mute::Forever,
            at => Mute::Until(at),
        }),
        no_broadcasts,
    })
}

fn parse_dnd(name: Option<String>) -> Result<Dnd> {
    let Some(name) = name else {
        return Ok(Dnd::default());
    };
    [Dnd::Broadcasts, Dnd::AllButCalls, Dnd::Everything]
        .into_iter()
        .find(|dnd| dnd_name(*dnd) == name)
        .ok_or_else(|| Error::Internal(anyhow::anyhow!("a stored choice for dnd is unknown")))
}

/// Everything that decides about one person's wakes, apart from access.
#[derive(Default)]
pub(super) struct Wishes {
    pub workspace: Preference,
    pub dnd: Dnd,
    pub no_reviews: bool,
    pub no_connections: bool,
    pub places: HashMap<Id, Preference>,
}

/// Person, channel, level, end of the mute, broadcasts, dnd, reviews and connections.
type Row = (
    String,
    Option<String>,
    Option<String>,
    Option<i64>,
    Option<bool>,
    Option<String>,
    bool,
    bool,
);

/// Leaves out whoever never changed anything.
pub(super) async fn wishes(
    db: &mut PgConnection,
    users: &[String],
    places: &[String],
) -> Result<HashMap<Id, Wishes>> {
    let rows = sqlx::query_as::<_, Row>(
        "SELECT user_id, channel_id, level, muted_until, no_broadcasts, dnd, no_reviews,
            no_connections
         FROM notification_preferences
         WHERE user_id = ANY($1) AND (channel_id IS NULL OR channel_id = ANY($2))",
    )
    .bind(users)
    .bind(places)
    .fetch_all(db)
    .await?;
    let mut wishes: HashMap<Id, Wishes> = HashMap::new();
    for (user, channel, level, muted_until, no_broadcasts, dnd, no_reviews, no_connections) in rows
    {
        let own = wishes.entry(stored_id(user)?).or_default();
        let preference = preference((level, muted_until, no_broadcasts))?;
        match channel {
            Some(channel) => {
                own.places.insert(stored_id(channel)?, preference);
            }
            None => {
                own.workspace = preference;
                own.dnd = parse_dnd(dnd)?;
                (own.no_reviews, own.no_connections) = (no_reviews, no_connections);
            }
        }
    }
    Ok(wishes)
}

/// Opens a command for a channel or, without one, the workspace. Someone in a
/// timeout may still choose what they hear.
async fn open(ctx: &mut Ctx, channel: Option<&Id>) -> Result<Id> {
    let (user, now) = (ctx.user()?, ctx.now);
    let scope = channel.map_or(Scope::Workspace, |id| Scope::Channel(id.clone()));
    access::enter(ctx.db(), &user, &scope, now).await?;
    Ok(user)
}

fn changed(ctx: &mut Ctx, user: &Id, channel: Option<&Id>) {
    ctx.emit(
        format!("user:{user}"),
        "notifications",
        json!({"id": channel}),
    );
}

/// These people have left this channel, or all of them without one. Whoever chose to hear
/// everything of it follows the workspace again. Quieter choices stay, so that nobody hears more
/// for having left. It takes back nothing from whoever is still in it.
pub(crate) async fn left(ctx: &mut Ctx, users: &[String], channel: Option<&Id>) -> Result<()> {
    let gone: Vec<(String, String)> = sqlx::query_as(
        "UPDATE notification_preferences p SET level = NULL
         WHERE p.user_id = ANY($1) AND p.level = 'all' AND p.channel_id IS NOT NULL
         AND ($2::text IS NULL OR p.channel_id = $2)
         AND NOT EXISTS (SELECT 1 FROM channel_members m
            WHERE m.channel_id = p.channel_id AND m.user_id = p.user_id)
         RETURNING p.user_id, p.channel_id",
    )
    .bind(users)
    .bind(channel.map(Id::as_str))
    .fetch_all(ctx.db())
    .await?;
    for (user, channel) in gone {
        changed(ctx, &stored_id(user)?, Some(&stored_id(channel)?));
    }
    Ok(())
}

impl Handle for SetLevel {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let channel = self.channel.as_ref();
        let user = open(ctx, channel).await?;
        if let Some(channel) = channel.filter(|_| self.level == Some(Level::All)) {
            access::join_to_hear(ctx, &user, channel).await?;
        }
        let id = ctx.new_id();
        sqlx::query(
            "INSERT INTO notification_preferences (id, user_id, channel_id, level)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (user_id, channel_id) DO UPDATE SET level = $4",
        )
        .bind(id.as_str())
        .bind(user.as_str())
        .bind(channel.map(Id::as_str))
        .bind(self.level.map(level_name))
        .execute(ctx.db())
        .await?;
        changed(ctx, &user, channel);
        Ok(())
    }
}

impl Handle for SetMute {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let until = match self.mute {
            None => None,
            Some(Mute::Forever) => Some(FOREVER),
            Some(Mute::Until(at)) if at > ctx.now => Some(at),
            Some(Mute::Until(_)) => {
                return Err(Error::invalid("Choose a time that is still to come."));
            }
        };
        let channel = self.channel.as_ref();
        let user = open(ctx, channel).await?;
        let id = ctx.new_id();
        sqlx::query(
            "INSERT INTO notification_preferences (id, user_id, channel_id, muted_until)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (user_id, channel_id) DO UPDATE SET muted_until = $4",
        )
        .bind(id.as_str())
        .bind(user.as_str())
        .bind(channel.map(Id::as_str))
        .bind(until)
        .execute(ctx.db())
        .await?;
        changed(ctx, &user, channel);
        Ok(())
    }
}

impl Handle for SetBroadcasts {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let channel = self.channel.as_ref();
        let user = open(ctx, channel).await?;
        let id = ctx.new_id();
        sqlx::query(
            "INSERT INTO notification_preferences (id, user_id, channel_id, no_broadcasts)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (user_id, channel_id) DO UPDATE SET no_broadcasts = $4",
        )
        .bind(id.as_str())
        .bind(user.as_str())
        .bind(channel.map(Id::as_str))
        .bind(self.no_broadcasts)
        .execute(ctx.db())
        .await?;
        changed(ctx, &user, channel);
        Ok(())
    }
}

impl Handle for SetDnd {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let user = open(ctx, None).await?;
        let id = ctx.new_id();
        sqlx::query(
            "INSERT INTO notification_preferences (id, user_id, dnd) VALUES ($1, $2, $3)
             ON CONFLICT (user_id, channel_id) DO UPDATE SET dnd = $3",
        )
        .bind(id.as_str())
        .bind(user.as_str())
        .bind(dnd_name(self.silences))
        .execute(ctx.db())
        .await?;
        changed(ctx, &user, None);
        Ok(())
    }
}

/// One of the switches for the whole workspace. Its name is a column.
async fn switch(ctx: &mut Ctx, column: &'static str, on: bool) -> Result<()> {
    let user = open(ctx, None).await?;
    let id = ctx.new_id();
    sqlx::query(AssertSqlSafe(format!(
        "INSERT INTO notification_preferences (id, user_id, {column}) VALUES ($1, $2, $3)
         ON CONFLICT (user_id, channel_id) DO UPDATE SET {column} = $3"
    )))
    .bind(id.as_str())
    .bind(user.as_str())
    .bind(on)
    .execute(ctx.db())
    .await?;
    changed(ctx, &user, None);
    Ok(())
}

impl Handle for SetReviews {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        switch(ctx, "no_reviews", self.no_reviews).await
    }
}

impl Handle for SetConnections {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        switch(ctx, "no_connections", self.no_connections).await
    }
}

impl Answer for GetPreferences {
    async fn run(self, view: &mut View) -> Result<Preferences> {
        let user = view.caller.user.clone();
        let own = wishes(view.db(), &[user.to_string()], &[])
            .await?
            .remove(&user)
            .unwrap_or_default();
        let rows = sqlx::query_as::<_, (String, Option<String>, Option<i64>, Option<bool>)>(
            "SELECT channel_id, level, muted_until, no_broadcasts FROM notification_preferences
             WHERE user_id = $1 AND channel_id IS NOT NULL
             AND num_nonnulls(level, muted_until, no_broadcasts) > 0
             AND ($2::text IS NULL OR channel_id > $2) ORDER BY channel_id LIMIT $3",
        )
        .bind(user.as_str())
        .bind(self.after.as_ref().map(Id::as_str))
        .bind(PAGE as i64 + 1)
        .fetch_all(view.db())
        .await?;
        let more = rows.len() > PAGE;
        let channels = rows
            .into_iter()
            .take(PAGE)
            .map(|(channel, level, muted_until, no_broadcasts)| {
                Ok(ChannelPreference {
                    channel: stored_id(channel)?,
                    preference: preference((level, muted_until, no_broadcasts))?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Preferences {
            workspace: own.workspace,
            dnd: own.dnd,
            no_reviews: own.no_reviews,
            no_connections: own.no_connections,
            next: channels
                .last()
                .filter(|_| more)
                .map(|last| last.channel.clone()),
            channels,
        })
    }
}
