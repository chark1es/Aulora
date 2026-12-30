//! Categories, channels, who is in them and the overrides of both.
use super::{
    Member, Permission, Permissions, Scope, WORKSPACE, audit, change, channel_changed, directs,
    everyone_changed, manage, maybe, participates, rearrange, require,
    roles::{check_added, check_below},
    seal, someone_changed,
    store::{self, bits},
    text, views,
};
use crate::{
    Answer, Ctx, Error, Handle, Result, View, bots, calls, notifications,
    seen::{changed, check_text},
};
use aulora_api::{
    Code, Id,
    access::{
        AddChannelMember, ArchiveChannel, ArrangeCategories, ArrangeChannels, BlockUsers,
        ChannelKind, ClearOverride, CreateCategory, CreateChannel, DeleteCategory, GetOverrides,
        JoinChannel, LeaveChannel, MoveChannel, Override, RemoveChannelMember, RenameCategory,
        SetOverrides, SetPrivate, Staying, Target, UpdateChannel,
    },
};
use serde_json::json;
use sqlx::PgConnection;
use std::collections::{BTreeSet, HashMap, HashSet};

const MAX_CATEGORIES: i64 = 250;
const MAX_CHANNELS: i64 = 5000;
const MAX_OVERRIDES: usize = 500;
const MAX_NAME: usize = 100;
const MAX_TOPIC: usize = 1024;
/// With more changed rows than this, everyone reads the whole list once.
const SEPARATELY: usize = 20;
const VIEW: Permissions = Permissions::of(&[Permission::ViewChannel]);

/// What the first people in a private channel are granted by name.
const PRIVATE_TEXT: Permissions = VIEW.with(Permissions::of(&[Permission::SendMessages]));
const PRIVATE_VOICE: Permissions = VIEW.with(Permissions::of(&[
    Permission::Connect,
    Permission::Speak,
    Permission::Stream,
    Permission::UseVideo,
]));

fn scope_of(category: Option<&Id>) -> Scope {
    category.map_or(Scope::Workspace, |id| Scope::Category(id.clone()))
}

/// Opens a command on a channel that isn't a conversation.
async fn manage_channel(ctx: &mut Ctx, channel: &Id) -> Result<Member> {
    let scope = Scope::Channel(channel.clone());
    let member = manage(ctx, Permission::ManageChannels, &scope).await?;
    not_direct(&member)?;
    Ok(member)
}

fn not_direct(member: &Member) -> Result<()> {
    if member.channel_kind().is_some_and(ChannelKind::is_direct) {
        return Err(Error::invalid("That doesn't work in a conversation."));
    }
    Ok(())
}

fn is_private(member: &Member) -> bool {
    member.place.as_ref().is_some_and(|place| place.private)
}

/// Refuses anyone who isn't a member of the workspace now.
async fn check_members(ctx: &mut Ctx, users: &[Id]) -> Result<Vec<String>> {
    let wanted: BTreeSet<&Id> = users.iter().collect();
    let wanted: Vec<String> = wanted.into_iter().map(|id| id.to_string()).collect();
    let here: i64 = sqlx::query_scalar("SELECT count(*) FROM members WHERE user_id = ANY($1)")
        .bind(&wanted)
        .fetch_one(ctx.db())
        .await?;
    if here == wanted.len() as i64 {
        Ok(wanted)
    } else {
        Err(Error::not_found())
    }
}

async fn join(ctx: &mut Ctx, channel: &Id, users: &[String]) -> Result<u64> {
    let now = ctx.now;
    let done = sqlx::query(
        "INSERT INTO channel_members SELECT $1, u, $3 FROM unnest($2::text[]) u
         ON CONFLICT DO NOTHING",
    )
    .bind(channel.as_str())
    .bind(users)
    .bind(now)
    .execute(ctx.db())
    .await?;
    Ok(done.rows_affected())
}

/// Joins a channel for someone who chooses to hear everything of it. Nobody hears of a channel's
/// messages without being in it, so the choice would do nothing by itself. A timeout refuses it.
pub(crate) async fn join_to_hear(ctx: &mut Ctx, user: &Id, channel: &Id) -> Result<()> {
    let (scope, now) = (Scope::Channel(channel.clone()), ctx.now);
    // Private channels and conversations are only seen by those who are in them.
    let member = store::enter(ctx.db(), user, &scope, now).await?;
    if member.place.as_ref().is_none_or(|place| place.joined) {
        return Ok(());
    }
    participates(&member, now)?;
    enters(ctx, channel, user).await
}

/// Someone goes into a public channel by themselves, which gives them no rights.
async fn enters(ctx: &mut Ctx, channel: &Id, user: &Id) -> Result<()> {
    join(ctx, channel, &[user.to_string()]).await?;
    ctx.emit(super::user_stream(user), "access", json!({}));
    Ok(())
}

async fn part(ctx: &mut Ctx, channel: &Id, users: &[String]) -> Result<u64> {
    let done =
        sqlx::query("DELETE FROM channel_members WHERE channel_id = $1 AND user_id = ANY($2)")
            .bind(channel.as_str())
            .bind(users)
            .execute(ctx.db())
            .await?;
    notifications::left(ctx, users, Some(channel)).await?;
    Ok(done.rows_affected())
}

// Overrides

/// Judges the difference between the stored overrides and the new ones. A role
/// at or above the caller's own can't be touched, and neither can a person at or
/// above them, or they themselves: otherwise a denial that names them would hold
/// only until they lift it. A permission that the caller lacks can't be allowed.
/// What stays the same isn't judged again. 1.x checked only channels this way,
/// which let a category hand out anything.
async fn check_overrides(
    db: &mut PgConnection,
    actor: &Member,
    before: &[Override],
    after: &[Override],
) -> Result<()> {
    if after.len() > MAX_OVERRIDES {
        return Err(Error::invalid("That's too many overrides."));
    }
    let old: HashMap<&Target, &Override> = before.iter().map(|o| (&o.target, o)).collect();
    let new: HashMap<&Target, &Override> = after.iter().map(|o| (&o.target, o)).collect();
    if new.len() != after.len() {
        return Err(Error::invalid("An override is listed twice."));
    }
    let mut touched: Vec<&Target> = old
        .keys()
        .filter(|target| !new.contains_key(*target))
        .copied()
        .collect();
    for next in after {
        if !next.allow.both(next.deny).is_empty() {
            return Err(Error::invalid(
                "An override can't allow and deny the same permission.",
            ));
        }
        let (allow, deny) = match old.get(&next.target) {
            Some(before) if *before == next => continue,
            Some(before) => (before.allow, before.deny),
            None => (Permissions::NONE, Permissions::NONE),
        };
        check_added(next.allow, allow)?;
        check_added(next.deny, deny)?;
        actor.may_grant(next.allow.without(allow))?;
        touched.push(&next.target);
    }
    let mut roles = Vec::new();
    let mut users = Vec::new();
    let mut people = Vec::new();
    for target in touched {
        match target {
            Target::Role(id) => roles.push(id.to_string()),
            Target::Member(id) => {
                people.push(id.clone());
                // One that is dropped may belong to an account from anywhere.
                if new.contains_key(target) {
                    users.push(id.to_string());
                }
            }
        }
    }
    let positions: Vec<i32> = sqlx::query_scalar("SELECT position FROM roles WHERE id = ANY($1)")
        .bind(&roles)
        .fetch_all(&mut *db)
        .await?;
    let accounts: i64 = sqlx::query_scalar("SELECT count(*) FROM users WHERE id = ANY($1)")
        .bind(&users)
        .fetch_one(&mut *db)
        .await?;
    if positions.len() != roles.len() || accounts != users.len() as i64 {
        return Err(Error::not_found());
    }
    for position in positions {
        check_below(actor, position)?;
    }
    check_people(db, actor, &people).await
}

/// Refuses exceptions for whoever isn't below the caller. Owners make them for everybody, also
/// for themselves.
async fn check_people(db: &mut PgConnection, actor: &Member, people: &[Id]) -> Result<()> {
    if actor.is_owner() || people.is_empty() {
        return Ok(());
    }
    if people.contains(actor.user()) {
        return Err(Error::new(
            Code::Denied,
            "Someone above you has to change what applies to you.",
        ));
    }
    if store::highest(db, people).await? < actor.person.rank() {
        return Ok(());
    }
    Err(Error::new(
        Code::Denied,
        "Their highest role isn't below yours.",
    ))
}

/// Replaces the overrides of a category or channel. Empty ones aren't kept.
async fn save_overrides(db: &mut PgConnection, scope: &Scope, list: &[Override]) -> Result<()> {
    let (category, channel) = match scope {
        Scope::Workspace => return Err(Error::invalid("The workspace has roles, not overrides.")),
        Scope::Category(id) => (Some(id.as_str()), None),
        Scope::Channel(id) => (None, Some(id.as_str())),
    };
    sqlx::query("DELETE FROM overrides WHERE category_id = $1 OR channel_id = $2")
        .bind(category)
        .bind(channel)
        .execute(&mut *db)
        .await?;
    for entry in list {
        if entry.allow.is_empty() && entry.deny.is_empty() {
            continue;
        }
        let (role, user) = match &entry.target {
            Target::Role(id) => (Some(id.as_str()), None),
            Target::Member(id) => (None, Some(id.as_str())),
        };
        sqlx::query("INSERT INTO overrides VALUES ($1, $2, $3, $4, $5, $6)")
            .bind(category)
            .bind(channel)
            .bind(role)
            .bind(user)
            .bind(bits(entry.allow))
            .bind(bits(entry.deny))
            .execute(&mut *db)
            .await?;
    }
    Ok(())
}

/// The names that the audit log has for a scope: `channel` and `category`.
fn subject(scope: &Scope) -> Result<(&'static str, &Id)> {
    match scope {
        Scope::Workspace => Err(Error::invalid("The workspace has roles, not overrides.")),
        Scope::Category(id) => Ok(("category", id)),
        Scope::Channel(id) => Ok(("channel", id)),
    }
}

async fn replace_overrides(
    ctx: &mut Ctx,
    scope: &Scope,
    edit: impl FnOnce(&[Override]) -> Result<Vec<Override>> + Send,
) -> Result<()> {
    let (kind, id) = subject(scope)?;
    let actor = manage(ctx, Permission::ManageChannels, scope).await?;
    not_direct(&actor)?;
    let before = store::overrides(ctx.db(), scope).await?;
    let after = edit(&before)?;
    check_overrides(ctx.db(), &actor, &before, &after).await?;
    if before == after {
        return Ok(());
    }
    save_overrides(ctx.db(), scope, &after).await?;
    everyone_changed(ctx);
    let action = format!("{kind}.setOverrides");
    audit(ctx, &action, Some(id), json!({"from": before, "to": after})).await
}

impl Handle for SetOverrides {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let Self {
            scope,
            overrides,
            before,
        } = self;
        replace_overrides(ctx, &scope, |now| {
            let differs = |list: &[Override]| {
                list.len() != now.len() || list.iter().any(|one| !now.contains(one))
            };
            if before.as_deref().is_some_and(differs) && differs(&overrides) {
                return Err(changed());
            }
            Ok(overrides)
        })
        .await
    }
}

impl Handle for ClearOverride {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let Self { scope, target } = self;
        replace_overrides(ctx, &scope, |before| {
            let mut left = before.to_vec();
            left.retain(|entry| entry.target != target);
            Ok(left)
        })
        .await
    }
}

impl Answer for GetOverrides {
    async fn run(self, view: &mut View) -> Result<Vec<Override>> {
        let (user, now) = (view.caller.user.clone(), view.now);
        subject(&self.scope)?;
        store::allowed(
            view.db(),
            &user,
            Permission::ManageChannels,
            &self.scope,
            now,
        )
        .await?;
        store::overrides(view.db(), &self.scope).await
    }
}

// Categories

fn categories_changed(ctx: &mut Ctx) {
    ctx.emit(WORKSPACE, "categories", json!({}));
}

impl Handle for CreateCategory {
    async fn run(self, ctx: &mut Ctx) -> Result<Id> {
        manage(ctx, Permission::ManageChannels, &Scope::Workspace).await?;
        let name = text(&self.name, "The name", MAX_NAME, false)?;
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM categories")
            .fetch_one(ctx.db())
            .await?;
        if count >= MAX_CATEGORIES {
            return Err(Error::conflict("The workspace has too many categories."));
        }
        let id = ctx.new_id();
        sqlx::query(
            "INSERT INTO categories SELECT $1, $2, coalesce(max(position), -1) + 1 FROM categories",
        )
        .bind(id.as_str())
        .bind(&name)
        .execute(ctx.db())
        .await?;
        bots::category_made(ctx, &id).await?;
        categories_changed(ctx);
        audit(ctx, "category.create", Some(&id), json!({"name": name})).await?;
        Ok(id)
    }
}

impl Handle for RenameCategory {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let scope = Scope::Category(self.category.clone());
        manage(ctx, Permission::ManageChannels, &scope).await?;
        let name = text(&self.name, "The name", MAX_NAME, false)?;
        let now: Option<String> = sqlx::query_scalar("SELECT name FROM categories WHERE id = $1")
            .bind(self.category.as_str())
            .fetch_optional(ctx.db())
            .await?;
        check_text(self.before.as_deref(), &now.unwrap_or_default(), &name)?;
        sqlx::query("UPDATE categories SET name = $2 WHERE id = $1")
            .bind(self.category.as_str())
            .bind(&name)
            .execute(ctx.db())
            .await?;
        categories_changed(ctx);
        audit(
            ctx,
            "category.update",
            Some(&self.category),
            json!({"name": name}),
        )
        .await
    }
}

impl Handle for ArrangeCategories {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        change(ctx.db()).await?;
        if self.categories.len() > MAX_CATEGORIES as usize {
            return Err(Error::invalid("That's too many categories."));
        }
        for id in &self.categories {
            let scope = Scope::Category(id.clone());
            store::allowed(ctx.db(), &user, Permission::ManageChannels, &scope, now).await?;
        }
        let rows: Vec<String> =
            sqlx::query_scalar("SELECT id FROM categories ORDER BY position, id")
                .fetch_all(ctx.db())
                .await?;
        let order = rearrange(&rows, &self.categories)
            .ok_or_else(|| Error::invalid("A category is named twice."))?;
        sqlx::query(
            "UPDATE categories c SET position = o.place - 1
             FROM unnest($1::text[]) WITH ORDINALITY AS o(id, place) WHERE c.id = o.id",
        )
        .bind(order)
        .execute(ctx.db())
        .await?;
        categories_changed(ctx);
        let metadata = json!({"count": self.categories.len()});
        audit(ctx, "category.reorder", None, metadata).await
    }
}

impl Handle for DeleteCategory {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let scope = Scope::Category(self.category.clone());
        let actor = manage(ctx, Permission::ManageChannels, &scope).await?;
        let holds_channels: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM channels WHERE category_id = $1)")
                .bind(self.category.as_str())
                .fetch_one(ctx.db())
                .await?;
        if holds_channels {
            // They leave it, and lose what it denied. So this asks what moving them asks.
            let (user, now) = (actor.user().clone(), ctx.now);
            let everywhere = Scope::Workspace;
            store::allowed(
                ctx.db(),
                &user,
                Permission::ManageChannels,
                &everywhere,
                now,
            )
            .await?;
        }
        // The channels follow the others without a category, in their order.
        sqlx::query(
            "UPDATE channels c SET category_id = NULL, position = o.place FROM (
                SELECT id, (SELECT coalesce(max(position), -1) FROM channels
                        WHERE category_id IS NULL AND dm_key IS NULL)
                    + row_number() OVER (ORDER BY position, created_at, id) AS place
                FROM channels WHERE category_id = $1
             ) o WHERE c.id = o.id",
        )
        .bind(self.category.as_str())
        .execute(ctx.db())
        .await?;
        let name: String =
            sqlx::query_scalar("DELETE FROM categories WHERE id = $1 RETURNING name")
                .bind(self.category.as_str())
                .fetch_one(ctx.db())
                .await?;
        categories_changed(ctx);
        everyone_changed(ctx);
        audit(
            ctx,
            "category.delete",
            Some(&self.category),
            json!({"name": name}),
        )
        .await
    }
}

// Channels

/// Adds `grant` to what an override allows, or starts one.
fn grant(list: &mut Vec<Override>, target: Target, grant: Permissions) {
    match list.iter_mut().find(|entry| entry.target == target) {
        Some(entry) => {
            entry.allow = entry.allow.with(grant);
            entry.deny = entry.deny.without(grant);
        }
        None => list.push(Override {
            target,
            allow: grant,
            deny: Permissions::NONE,
        }),
    }
}

impl Handle for CreateChannel {
    async fn run(self, ctx: &mut Ctx) -> Result<Id> {
        let scope = scope_of(self.category.as_ref());
        let actor = manage(ctx, Permission::ManageChannels, &scope).await?;
        if self.kind.is_direct() {
            return Err(Error::invalid("Start a conversation instead."));
        }
        if !self.private && !(self.members.is_empty() && self.roles.is_empty()) {
            return Err(Error::invalid("Only a private channel has a member list."));
        }
        let name = text(&self.name, "The name", MAX_NAME, false)?;
        let topic = maybe(self.topic.as_deref(), "The topic", MAX_TOPIC, true)?;
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM channels WHERE dm_key IS NULL")
            .fetch_one(ctx.db())
            .await?;
        if count >= MAX_CHANNELS {
            return Err(Error::conflict("The workspace has too many channels."));
        }
        check_overrides(ctx.db(), &actor, &[], &self.overrides).await?;
        let mut members = check_members(ctx, &self.members).await?;
        let roles = views::ids(&self.roles);
        let known: i64 = sqlx::query_scalar("SELECT count(*) FROM roles WHERE id = ANY($1)")
            .bind(&roles)
            .fetch_one(ctx.db())
            .await?;
        if known != self.roles.iter().collect::<HashSet<_>>().len() as i64 {
            return Err(Error::not_found());
        }
        let mut overrides = self.overrides;
        let first = if self.kind == ChannelKind::Voice {
            PRIVATE_VOICE
        } else {
            PRIVATE_TEXT
        };
        for id in self.roles {
            grant(&mut overrides, Target::Role(id), first);
        }
        for id in self.members {
            grant(&mut overrides, Target::Member(id), first);
        }
        let kind = match self.kind {
            ChannelKind::Announcement => "announcement",
            ChannelKind::Voice => "voice",
            _ => "text",
        };
        let state = ctx.state.clone();
        let (id, now) = (ctx.new_id(), ctx.now);
        sqlx::query(
            "INSERT INTO channels (id, kind, category_id, name, topic, private, created_at, position)
             SELECT $1, $2, $3, $4, $5, $6, $7, coalesce(max(position), -1) + 1 FROM channels
             WHERE category_id IS NOT DISTINCT FROM $3 AND dm_key IS NULL",
        )
        .bind(id.as_str())
        .bind(kind)
        .bind(self.category.as_ref().map(Id::as_str))
        .bind(seal::seal(&state, seal::NAME, &name)?)
        .bind(topic.map(|topic| seal::seal(&state, seal::TOPIC, &topic)).transpose()?)
        .bind(self.private)
        .bind(now)
        .execute(ctx.db())
        .await?;
        save_overrides(ctx.db(), &Scope::Channel(id.clone()), &overrides).await?;
        if self.private {
            let holders: Vec<String> = sqlx::query_scalar(
                "SELECT m.user_id FROM members m
                 WHERE ('everyone' = ANY($1) AND m.bot_grants IS NULL)
                 OR EXISTS (SELECT 1 FROM member_roles r
                    WHERE r.user_id = m.user_id AND r.role_id = ANY($1))",
            )
            .bind(&roles)
            .fetch_all(ctx.db())
            .await?;
            members.extend(holders);
        }
        // Otherwise whoever makes a public channel would hear nothing of it.
        members.push(actor.user().to_string());
        join(ctx, &id, &members).await?;
        // A bot can read it at once, and with it whoever holds the bot.
        bots::channel_made(ctx).await?;
        channel_changed(ctx, id.as_str());
        let metadata = json!({"kind": kind, "private": self.private});
        audit(ctx, "channel.create", Some(&id), metadata).await?;
        Ok(id)
    }
}

impl Handle for UpdateChannel {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        manage_channel(ctx, &self.channel).await?;
        let state = ctx.state.clone();
        let (old, old_topic): (Option<String>, Option<String>) =
            sqlx::query_as("SELECT name, topic FROM channels WHERE id = $1")
                .bind(self.channel.as_str())
                .fetch_one(ctx.db())
                .await?;
        let opened = |scope, sealed: Option<String>| {
            let text = sealed.and_then(|sealed| seal::open(&state, scope, &sealed));
            text.unwrap_or_default()
        };
        if let Some(name) = &self.name {
            let name = text(name, "The name", MAX_NAME, false)?;
            check_text(self.before_name.as_deref(), &opened(seal::NAME, old), &name)?;
            sqlx::query("UPDATE channels SET name = $2 WHERE id = $1")
                .bind(self.channel.as_str())
                .bind(seal::seal(&state, seal::NAME, &name)?)
                .execute(ctx.db())
                .await?;
            audit(ctx, "channel.rename", Some(&self.channel), json!({})).await?;
        }
        if let Some(topic) = &self.topic {
            let topic = maybe(Some(topic), "The topic", MAX_TOPIC, true)?;
            let wanted = topic.as_deref().unwrap_or_default();
            let now = opened(seal::TOPIC, old_topic);
            check_text(self.before_topic.as_deref(), &now, wanted)?;
            sqlx::query("UPDATE channels SET topic = $2 WHERE id = $1")
                .bind(self.channel.as_str())
                .bind(
                    topic
                        .map(|topic| seal::seal(&state, seal::TOPIC, &topic))
                        .transpose()?,
                )
                .execute(ctx.db())
                .await?;
            audit(ctx, "channel.setTopic", Some(&self.channel), json!({})).await?;
        }
        channel_changed(ctx, self.channel.as_str());
        Ok(())
    }
}

impl Handle for ArchiveChannel {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let member = manage_channel(ctx, &self.channel).await?;
        if member.is_archived() == self.archived {
            return Ok(());
        }
        sqlx::query("UPDATE channels SET archived = $2 WHERE id = $1")
            .bind(self.channel.as_str())
            .bind(self.archived)
            .execute(ctx.db())
            .await?;
        channel_changed(ctx, self.channel.as_str());
        // Nobody may talk in an archived channel, so its call ends.
        ctx.access_changed(None);
        let action = if self.archived {
            "channel.archive"
        } else {
            "channel.unarchive"
        };
        audit(ctx, action, Some(&self.channel), json!({})).await
    }
}

/// The channels beside each other in one category, in their order.
async fn siblings(db: &mut PgConnection, category: Option<&Id>) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT id FROM channels WHERE category_id IS NOT DISTINCT FROM $1 AND dm_key IS NULL
         ORDER BY position, created_at, id",
    )
    .bind(category.map(Id::as_str))
    .fetch_all(db)
    .await?)
}

/// Numbers these channels from 0 and puts them in the category. Returns those
/// that changed.
async fn place_all(
    db: &mut PgConnection,
    category: Option<&Id>,
    order: Vec<String>,
) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "UPDATE channels c SET position = o.place - 1, category_id = $2
         FROM unnest($1::text[]) WITH ORDINALITY AS o(id, place) WHERE c.id = o.id
         AND (c.position <> o.place - 1 OR c.category_id IS DISTINCT FROM $2) RETURNING c.id",
    )
    .bind(order)
    .bind(category.map(Id::as_str))
    .fetch_all(db)
    .await?)
}

impl Handle for ArrangeChannels {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        change(ctx.db()).await?;
        let person = store::person(ctx.db(), &user, now).await?;
        // All at once, because one query for each channel would add up.
        let seen: HashMap<Id, _> = store::seen(ctx.db(), &person)
            .await?
            .into_iter()
            .map(|(place, permissions)| (place.id.clone(), (place, permissions)))
            .collect();
        let mut category = None;
        for (i, id) in self.channels.iter().enumerate() {
            let (place, permissions) = seen.get(id).ok_or_else(Error::not_found)?;
            if place.kind.is_direct() {
                return Err(Error::invalid("That doesn't work in a conversation."));
            }
            if !permissions.has(Permission::ManageChannels) {
                return Err(Error::denied());
            }
            if i > 0 && category != place.category {
                return Err(Error::invalid("These channels aren't in one category."));
            }
            category.clone_from(&place.category);
        }
        if person.timed_out(now) {
            return Err(Error::denied());
        }
        if self.channels.is_empty() {
            return Err(Error::invalid("Name the channels to arrange."));
        }
        let rows = siblings(ctx.db(), category.as_ref()).await?;
        let order = rearrange(&rows, &self.channels)
            .ok_or_else(|| Error::invalid("A channel is named twice."))?;
        let moved = place_all(ctx.db(), category.as_ref(), order).await?;
        if moved.len() > SEPARATELY {
            ctx.emit(WORKSPACE, "access", json!({}));
        } else {
            for id in &moved {
                channel_changed(ctx, id);
            }
        }
        let metadata = json!({"count": self.channels.len()});
        audit(ctx, "channel.reorder", None, metadata).await
    }
}

impl Handle for MoveChannel {
    // The other category may deny what this one allowed.
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let member = manage_channel(ctx, &self.channel).await?;
        let (user, now) = (ctx.user()?, ctx.now);
        let to = self.category.as_ref();
        store::allowed(
            ctx.db(),
            &user,
            Permission::ManageChannels,
            &scope_of(to),
            now,
        )
        .await?;
        let mut order = siblings(ctx.db(), to).await?;
        order.retain(|id| id != self.channel.as_str());
        let at = match &self.before {
            Some(before) => {
                // Also refuses a channel that the caller can't see.
                store::look(ctx.db(), &user, &Scope::Channel(before.clone()), now).await?;
                order
                    .iter()
                    .position(|id| id == before.as_str())
                    .ok_or_else(|| {
                        Error::conflict("That channel isn't in the category any more.")
                    })?
            }
            None => order.len(),
        };
        order.insert(at, self.channel.to_string());
        place_all(ctx.db(), to, order).await?;
        everyone_changed(ctx);
        let from = member.place.and_then(|place| place.category);
        let metadata = json!({"from": from, "to": self.category});
        audit(ctx, "channel.move", Some(&self.channel), metadata).await
    }
}

// Who is in a channel

/// Who stays in a channel that `actor` makes private. In a private channel it is enough to be
/// in it, so nobody stays who can't see it now, such as somebody who was blocked after joining.
/// A call goes on with everybody in it, and in a public channel they needn't have joined that.
async fn staying(db: &mut PgConnection, channel: &Id, actor: &Id, now: i64) -> Result<Vec<Id>> {
    let joined: Vec<String> =
        sqlx::query_scalar("SELECT user_id FROM channel_members WHERE channel_id = $1")
            .bind(channel.as_str())
            .fetch_all(&mut *db)
            .await?;
    let mut inside: HashSet<String> = joined.into_iter().collect();
    inside.extend(calls::seated_in(db, channel).await?);
    inside.insert(actor.to_string());
    let mut viewers = store::viewers_of(db, channel, now).await?;
    viewers.retain(|one| inside.contains(one.as_str()));
    Ok(viewers)
}

impl Answer for Staying {
    async fn run(self, view: &mut View) -> Result<Vec<Id>> {
        let (user, now) = (view.caller.user.clone(), view.now);
        let scope = Scope::Channel(self.channel.clone());
        let member =
            store::allowed(view.db(), &user, Permission::ManageChannels, &scope, now).await?;
        not_direct(&member)?;
        staying(view.db(), &self.channel, &user, now).await
    }
}

impl Handle for SetPrivate {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let actor = manage_channel(ctx, &self.channel).await?;
        if !self.private && !self.members.is_empty() {
            return Err(Error::invalid("Only a private channel has a member list."));
        }
        let mut members = check_members(ctx, &self.members).await?;
        if self.private {
            let now = ctx.now;
            let staying = staying(ctx.db(), &self.channel, actor.user(), now).await?;
            members.extend(staying.into_iter().map(String::from));
            // Whoever has joined it and was kept out since would come back in otherwise.
            let gone: Vec<String> = sqlx::query_scalar(
                "DELETE FROM channel_members WHERE channel_id = $1 AND NOT user_id = ANY($2)
                 RETURNING user_id",
            )
            .bind(self.channel.as_str())
            .bind(&members)
            .fetch_all(ctx.db())
            .await?;
            join(ctx, &self.channel, &members).await?;
            notifications::left(ctx, &gone, Some(&self.channel)).await?;
        }
        sqlx::query("UPDATE channels SET private = $2 WHERE id = $1")
            .bind(self.channel.as_str())
            .bind(self.private)
            .execute(ctx.db())
            .await?;
        everyone_changed(ctx);
        let metadata = json!({"private": self.private});
        audit(ctx, "channel.setPrivate", Some(&self.channel), metadata).await
    }
}

fn only_private(member: &Member) -> Result<()> {
    if is_private(member) {
        return Ok(());
    }
    Err(Error::invalid(
        "Only a private channel has a member list that others manage.",
    ))
}

impl Handle for AddChannelMember {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let actor = manage_channel(ctx, &self.channel).await?;
        only_private(&actor)?;
        let users = check_members(ctx, std::slice::from_ref(&self.user)).await?;
        if join(ctx, &self.channel, &users).await? == 0 {
            return Ok(());
        }
        someone_changed(ctx, &self.user);
        let metadata = json!({"user": self.user});
        audit(ctx, "channel.member.add", Some(&self.channel), metadata).await
    }
}

impl Handle for RemoveChannelMember {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let actor = manage_channel(ctx, &self.channel).await?;
        only_private(&actor)?;
        if part(ctx, &self.channel, &[self.user.to_string()]).await? == 0 {
            return Ok(());
        }
        someone_changed(ctx, &self.user);
        let metadata = json!({"user": self.user});
        audit(ctx, "channel.member.remove", Some(&self.channel), metadata).await
    }
}

impl Handle for JoinChannel {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        let scope = Scope::Channel(self.channel.clone());
        // Shared is enough: joining a public channel gives no rights.
        let member = require(ctx.db(), &user, Permission::ViewChannel, &scope, now).await?;
        participates(&member, now)?;
        not_direct(&member)?;
        enters(ctx, &self.channel, &user).await
    }
}

impl Handle for LeaveChannel {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        change(ctx.db()).await?;
        let scope = Scope::Channel(self.channel.clone());
        let member = store::look(ctx.db(), &user, &scope, now).await?;
        if member.channel_kind() == Some(ChannelKind::Dm) {
            return Err(Error::invalid("Hide this conversation instead."));
        }
        if part(ctx, &self.channel, &[user.to_string()]).await? == 0 {
            return Ok(());
        }
        someone_changed(ctx, &user);
        if member.channel_kind() == Some(ChannelKind::GroupDm) {
            return directs::leave(ctx, &self.channel, &user).await;
        }
        Ok(())
    }
}

/// Whoever is blocked now.
fn kept_out(overrides: &[Override]) -> BTreeSet<Id> {
    let denied = overrides
        .iter()
        .filter(|entry| !entry.deny.both(VIEW).is_empty());
    let people = denied.filter_map(|entry| match &entry.target {
        Target::Member(id) => Some(id.clone()),
        Target::Role(_) => None,
    });
    people.collect()
}

/// Blocks exactly these people: each gets a denial of `ViewChannel`, and
/// everyone else loses it. Other bits stay as they are. Returns the new
/// overrides and who was blocked before.
fn block(before: &[Override], blocked: &BTreeSet<Id>) -> (Vec<Override>, BTreeSet<Id>) {
    let mut after = before.to_vec();
    let mut already = BTreeSet::new();
    for entry in &mut after {
        let Target::Member(id) = &entry.target else {
            continue;
        };
        if !entry.deny.both(VIEW).is_empty() {
            already.insert(id.clone());
            entry.deny = entry.deny.without(VIEW);
        }
        if blocked.contains(id) {
            entry.allow = entry.allow.without(VIEW);
            entry.deny = entry.deny.with(VIEW);
        }
    }
    for id in blocked {
        let target = Target::Member(id.clone());
        if !after.iter().any(|entry| entry.target == target) {
            after.push(Override {
                target,
                allow: Permissions::NONE,
                deny: VIEW,
            });
        }
    }
    after.retain(|entry| !(entry.allow.is_empty() && entry.deny.is_empty()));
    (after, already)
}

impl Handle for BlockUsers {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let actor = manage_channel(ctx, &self.channel).await?;
        let scope = Scope::Channel(self.channel.clone());
        if self.block.iter().any(|user| self.unblock.contains(user)) {
            return Err(Error::invalid(
                "Nobody can be kept out and let in at the same time.",
            ));
        }
        // Nobody else changes them until this commits, so everybody who isn't named stays as they
        // are.
        let before = store::overrides(ctx.db(), &scope).await?;
        let mut blocked = kept_out(&before);
        blocked.retain(|user| !self.unblock.contains(user));
        blocked.extend(self.block);
        let (after, already) = block(&before, &blocked);
        check_overrides(ctx.db(), &actor, &before, &after).await?;
        save_overrides(ctx.db(), &scope, &after).await?;
        if is_private(&actor) {
            // Someone unblocked comes back, if they are still here.
            let gone: Vec<Id> = blocked.difference(&already).cloned().collect();
            let back: Vec<Id> = already.difference(&blocked).cloned().collect();
            part(ctx, &self.channel, &views::ids(&gone)).await?;
            let back: Vec<String> =
                sqlx::query_scalar("SELECT user_id FROM members WHERE user_id = ANY($1)")
                    .bind(views::ids(&back))
                    .fetch_all(ctx.db())
                    .await?;
            join(ctx, &self.channel, &back).await?;
        }
        everyone_changed(ctx);
        let metadata = json!({"count": blocked.len()});
        audit(ctx, "channel.setBlocked", Some(&self.channel), metadata).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(name: &str) -> Id {
        Id::new(name).unwrap()
    }

    #[test]
    fn blocking_changes_one_bit_and_nothing_else() {
        let send = Permissions::of(&[Permission::SendMessages]);
        let entry = |name: &str, allow, deny| Override {
            target: Target::Member(id(name)),
            allow,
            deny,
        };
        let role = Override {
            target: Target::Role(id("r")),
            allow: Permissions::NONE,
            deny: VIEW,
        };
        let before = [
            role.clone(),
            entry("a", VIEW.with(send), Permissions::NONE),
            entry("b", Permissions::NONE, VIEW),
            entry("c", send, VIEW),
        ];
        let (after, already) = block(&before, &BTreeSet::from([id("a"), id("d")]));
        assert_eq!(already, BTreeSet::from([id("b"), id("c")]));
        assert_eq!(
            after,
            [
                role,
                entry("a", send, VIEW),
                entry("c", send, Permissions::NONE),
                entry("d", Permissions::NONE, VIEW),
            ]
        );
    }

    #[test]
    fn arranging_moves_only_what_is_named() {
        let rows = ["a", "hidden", "b", "c"].map(String::from);
        let ids = |names: &[&str]| names.iter().map(|name| id(name)).collect::<Vec<_>>();
        let order = rearrange(&rows, &ids(&["c", "a"])).unwrap();
        assert_eq!(order, ["c", "hidden", "b", "a"]);
        assert_eq!(rearrange(&rows, &ids(&["a", "a"])), None);
        assert_eq!(rearrange(&rows, &ids(&["a", "x"])), None);
    }
}
