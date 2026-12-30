//! The workspace, members, roles, channels, invitations and the audit log.
use super::{
    Mask, Ms, Whole,
    decisions::Decisions,
    from_hex,
    identity::oldest,
    target::{Import, Old, Reference, Target, USER},
};
use crate::{Module, Result, access::CodeKey};
use aulora_api::{
    Id,
    access::{Addon, EVERYONE, Settings},
    bots::AT_THE_DOOR,
};
use aulora_crypto::{Context, scope};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub(super) const FEATURE: &str = "access";
/// What 1.x called the role that everyone holds.
const OLD_EVERYONE: &str = "@everyone";
const RETENTION: &str = "AUDIT_LOG_RETENTION_DAYS";
type After = &'static [(&'static str, &'static str)];

pub(super) fn importers(module: Module) -> Module {
    module
        .import::<Roles>()
        .import::<Members>()
        .import::<Workspace>()
        .import::<Categories>()
        .import::<Channels>()
        .import::<ChannelMembers>()
        .import::<BotGrants>()
        .import::<Preferences>()
        .import::<Bans>()
        .import::<Invites>()
        .import::<Redemptions>()
        .import::<Allowlist>()
        .import::<AuditLog>()
        .import_check::<Decisions>()
}

/// The 2.0 name of a role that 1.x refers to by its key or else its ID.
pub(super) fn role(name: &str) -> &str {
    if name == OLD_EVERYONE { EVERYONE } else { name }
}

/// Which of these roles exist. They must already have their 2.0 names.
async fn roles(to: &mut Target, names: &[&str]) -> Result<HashSet<String>> {
    let found: Vec<String> = sqlx::query_scalar("SELECT id FROM roles WHERE id = ANY($1)")
        .bind(names)
        .fetch_all(to.db())
        .await?;
    Ok(found.into_iter().collect())
}

/// Whether 2.0 can name this person or bot. Everything else, such as
/// `setup:anonymous`, was the old server itself.
fn is_id(id: &str) -> bool {
    Id::new(id).is_some()
}

struct Roles;

#[derive(Deserialize)]
pub(super) struct RoleRow {
    pub key: Option<String>,
    name: String,
    color: Option<String>,
    position: Whole,
    pub permissions: Mask,
    hoisted: bool,
    mentionable: bool,
}

impl RoleRow {
    /// How members and overrides name this role.
    pub fn name<'a>(&'a self, id: &'a str) -> &'a str {
        role(self.key.as_deref().unwrap_or(id))
    }
}

impl Import for Roles {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "roles";
    type Row = RoleRow;

    async fn store(to: &mut Target, rows: Vec<Old<RoleRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let name = row.name(&id);
            if !is_id(name) {
                to.reject(&id, "its key has characters that no ID has");
                continue;
            }
            sqlx::query(
                "INSERT INTO roles (id, name, color, position, permissions, hoisted, mentionable)
                 VALUES ($1, $2, $3, $4, $5, $6, $7)",
            )
            .bind(name)
            .bind(&row.name)
            .bind(&row.color)
            .bind(row.position.0)
            .bind(row.permissions.0)
            .bind(row.hoisted)
            .bind(row.mentionable)
            .execute(to.db())
            .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<RoleRow>>) -> Result<()> {
        type Stored = (String, Option<String>, i32, i64, bool, bool);
        for Old { id, row, .. } in rows {
            let stored: Option<Stored> = sqlx::query_as(
                "SELECT name, color, position, permissions, hoisted, mentionable FROM roles
                 WHERE id = $1",
            )
            .bind(row.name(&id))
            .fetch_optional(to.db())
            .await?;
            let expected = (
                row.name,
                row.color,
                row.position.0,
                row.permissions.0,
                row.hoisted,
                row.mentionable,
            );
            if stored != Some(expected) {
                to.differs(&id, "the role isn't the same");
            }
        }
        Ok(())
    }
}

struct Members;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MemberRow {
    pub user_id: String,
    nickname: Option<String>,
    pub role_ids: Vec<String>,
    joined_at: Ms,
    pub timeout_until: Option<Ms>,
}

impl MemberRow {
    pub fn is_bot(&self) -> bool {
        self.user_id.starts_with("bot_")
    }
    /// The roles beside everyone's. A bot's own roles never counted.
    fn roles(&self) -> BTreeSet<&str> {
        let roles = self.role_ids.iter().map(|name| role(name));
        roles
            .filter(|name| *name != EVERYONE && !self.is_bot())
            .collect()
    }
}

impl Import for Members {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "members";
    const AFTER: After = &[(FEATURE, "roles")];
    const REFERENCES: &'static [Reference] = &[Reference::needs_person("userId")];
    type Row = MemberRow;

    async fn store(to: &mut Target, rows: Vec<Old<MemberRow>>) -> Result<()> {
        let named: Vec<&str> = rows.iter().flat_map(|row| row.row.roles()).collect();
        let known = roles(to, &named).await?;
        for Old { id, row, .. } in &rows {
            let done = sqlx::query(
                "INSERT INTO members (user_id, nickname, joined_at, timeout_until, bot_grants,
                    bot_scoped) VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT DO NOTHING",
            )
            .bind(&row.user_id)
            .bind(&row.nickname)
            .bind(row.joined_at.0)
            .bind(row.timeout_until.map(|at| at.0))
            // Nothing at all, until its own row says what it may do.
            .bind(row.is_bot().then_some(0_i64))
            .bind(row.is_bot())
            .execute(to.db())
            .await?;
            if done.rows_affected() == 0 {
                to.reject(id, format!("{} is a member twice", row.user_id));
                continue;
            }
            let (held, gone): (Vec<&str>, Vec<&str>) = row
                .roles()
                .into_iter()
                .partition(|name| known.contains(*name));
            if !gone.is_empty() {
                to.unresolved(id, format!("the role {} is gone", gone.join(", ")));
            }
            sqlx::query("INSERT INTO member_roles SELECT $1, * FROM unnest($2::text[])")
                .bind(&row.user_id)
                .bind(held)
                .execute(to.db())
                .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<MemberRow>>) -> Result<()> {
        type Stored = (Option<String>, i64, Option<i64>, bool, Vec<String>);
        let named: Vec<&str> = rows.iter().flat_map(|row| row.row.roles()).collect();
        let known = roles(to, &named).await?;
        for Old { id, row, .. } in &rows {
            let stored: Option<Stored> = sqlx::query_as(
                "SELECT nickname, joined_at, timeout_until, bot_grants IS NOT NULL,
                    ARRAY(SELECT role_id FROM member_roles r WHERE r.user_id = m.user_id)
                 FROM members m WHERE user_id = $1",
            )
            .bind(&row.user_id)
            .fetch_optional(to.db())
            .await?;
            let Some((nickname, joined, timeout, bot, held)) = stored else {
                to.differs(id, "the member is missing");
                continue;
            };
            let expected: BTreeSet<&str> = row
                .roles()
                .into_iter()
                .filter(|name| known.contains(*name))
                .collect();
            let same = nickname == row.nickname
                && joined == row.joined_at.0
                && timeout == row.timeout_until.map(|at| at.0)
                && bot == row.is_bot()
                && held.iter().map(String::as_str).collect::<BTreeSet<_>>() == expected;
            if !same {
                to.differs(id, "the member isn't the same");
            }
        }
        Ok(())
    }
}

/// The workspace's name and settings, and its owners.
struct Workspace;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ServerRow {
    name: String,
    icon_seed: String,
    owner_id: String,
    owner_ids: Option<Vec<String>>,
    settings: OldSettings,
    description: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OldSettings {
    signup_enabled: bool,
    invite_only: bool,
    allowed_email_domains: Vec<String>,
    voice_enabled: Option<bool>,
    video_enabled: Option<bool>,
    screen_share_enabled: Option<bool>,
    disable_pip_video: Option<bool>,
    disable_auto_degrade: Option<bool>,
    max_call_participants: Option<Whole>,
    kanban_enabled: Option<bool>,
    notes_enabled: Option<bool>,
    transcription_enabled: Option<bool>,
    scheduled_calls_enabled: Option<bool>,
    guest_calls_enabled: Option<bool>,
}

impl ServerRow {
    /// `lib/owners.ts`: the older single field always counts too.
    pub fn owners(&self) -> BTreeSet<&str> {
        let list = self.owner_ids.iter().flatten();
        list.chain([&self.owner_id])
            .map(String::as_str)
            .filter(|id| !id.is_empty())
            .collect()
    }

    fn settings(&self, audit_days: Option<u32>) -> Settings {
        let old = &self.settings;
        let mut domains: Vec<String> = old
            .allowed_email_domains
            .iter()
            .map(|domain| domain.trim().trim_start_matches('@').to_lowercase())
            .filter(|domain| !domain.is_empty())
            .collect();
        domains.sort();
        domains.dedup();
        let addons = [
            (Addon::Kanban, old.kanban_enabled),
            // It was a part of the board, without a switch of its own.
            (Addon::Github, old.kanban_enabled),
            (Addon::Notes, old.notes_enabled),
            (Addon::Transcription, old.transcription_enabled),
            (Addon::ScheduledCalls, old.scheduled_calls_enabled),
            (Addon::GuestCalls, old.guest_calls_enabled),
        ];
        Settings {
            signup_enabled: old.signup_enabled,
            invite_only: old.invite_only,
            allowed_email_domains: domains,
            voice_enabled: old.voice_enabled.unwrap_or(true),
            video_enabled: old.video_enabled.unwrap_or(true),
            screen_share_enabled: old.screen_share_enabled.unwrap_or(true),
            pip_video_enabled: !old.disable_pip_video.unwrap_or(false),
            video_reduction_enabled: !old.disable_auto_degrade.unwrap_or(false),
            max_call_participants: old
                .max_call_participants
                .map_or(10, |count| count.0.clamp(2, 50).unsigned_abs()),
            audit_days,
            addons: addons
                .into_iter()
                .filter(|(_, enabled)| *enabled == Some(true))
                .map(|(addon, _)| addon)
                .collect(),
        }
    }
}

/// How long 1.x kept the log, from its environment. `auditLog.ts` kept it
/// forever for anything that isn't a positive number. `None` if the variable
/// isn't here, and then nothing is deleted until an owner decides.
fn retention(value: Option<&str>) -> Option<u32> {
    let days: f64 = value?.parse().unwrap_or(0.0);
    let forever = !days.is_finite() || days <= 0.0;
    // Rounded up, so that nothing goes earlier than before.
    Some(if forever { 0 } else { days.ceil() as u32 })
}

impl Import for Workspace {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "server";
    const AFTER: After = &[(FEATURE, "members")];
    type Row = ServerRow;

    async fn store(to: &mut Target, rows: Vec<Old<ServerRow>>) -> Result<()> {
        let Some(Old {
            id,
            created_at,
            row,
        }) = oldest(to, rows)
        else {
            return Ok(());
        };
        let audit_days = retention(to.env().get(RETENTION));
        if audit_days.is_none() {
            to.noted(
                &id,
                format!(
                    "{RETENTION} isn't set, so the audit log is kept until an owner chooses how \
                     long. 1.x kept it for 180 days by default"
                ),
            );
        }
        sqlx::query(
            "UPDATE workspace SET id = $1, claimed_at = $2, name = $3, description = $4,
                icon_seed = $5, settings = $6",
        )
        .bind(&id)
        .bind(created_at)
        .bind(&row.name)
        .bind(row.description.as_deref().unwrap_or_default())
        .bind(&row.icon_seed)
        .bind(serde_json::to_value(row.settings(audit_days))?)
        .execute(to.db())
        .await?;
        let owners: Vec<&str> = row.owners().into_iter().collect();
        let known = to.stored("identity", USER, &owners).await?;
        for owner in owners {
            if !known.contains(owner) {
                to.unresolved(&id, format!("the owner {owner} has no account"));
                continue;
            }
            // 1.x treated an owner as a member, with or without a row.
            sqlx::query(
                "INSERT INTO members (user_id, owner, joined_at) VALUES ($1, true, $2)
                 ON CONFLICT (user_id) DO UPDATE SET owner = true",
            )
            .bind(owner)
            .bind(created_at)
            .execute(to.db())
            .await?;
        }
        if known.is_empty() {
            to.reject(&id, "none of its owners has an account");
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<ServerRow>>) -> Result<()> {
        type Stored = (Option<String>, Option<i64>, String, String, String, Value);
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let (stored_id, claimed, name, description, icon, settings): Stored = sqlx::query_as(
                "SELECT id, claimed_at, name, description, icon_seed, settings FROM workspace",
            )
            .fetch_one(to.db())
            .await?;
            let settings: Settings = serde_json::from_value(settings)?;
            // The variable may have been taken out of the environment since.
            let expected = row.settings(settings.audit_days);
            let same = stored_id.as_ref() == Some(&id)
                && claimed == Some(created_at)
                && name == row.name
                && description == row.description.unwrap_or_default()
                && icon == row.icon_seed
                && settings == expected;
            if !same {
                to.differs(&id, "the workspace isn't the same");
            }
        }
        Ok(())
    }
}

/// One entry of a category's or channel's list.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Overwrite {
    pub target_id: String,
    pub target_type: TargetType,
    pub allow: Mask,
    pub deny: Mask,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum TargetType {
    Role,
    Member,
}

type Merged = BTreeMap<(TargetType, String), (i64, i64)>;

/// One entry for each target, without a bit that is both denied and allowed.
/// 1.x applied every denial before every grant, so a grant always won, and
/// several entries for one target worked like one.
fn merged(overrides: &[Overwrite]) -> Merged {
    let mut merged = Merged::new();
    for entry in overrides {
        let target = match entry.target_type {
            TargetType::Role => role(&entry.target_id),
            TargetType::Member => &entry.target_id,
        };
        let (allow, deny) = merged
            .entry((entry.target_type, target.to_owned()))
            .or_default();
        *allow |= entry.allow.0;
        *deny |= entry.deny.0;
    }
    for (allow, deny) in merged.values_mut() {
        *deny &= !*allow;
    }
    merged
}

/// Takes out the entries for roles and people who are gone. They had no effect.
async fn living(to: &mut Target, all: Merged) -> Result<(Merged, Vec<String>)> {
    let of = |wanted: TargetType| -> Vec<&str> {
        let keys = all.keys().filter(|(kind, _)| *kind == wanted);
        keys.map(|(_, id)| id.as_str()).collect()
    };
    let known_roles = roles(to, &of(TargetType::Role)).await?;
    let known_people = to.people(&of(TargetType::Member)).await?;
    let (living, gone): (Merged, Merged) =
        all.into_iter().partition(|((kind, id), _)| match kind {
            TargetType::Role => known_roles.contains(id),
            TargetType::Member => known_people.contains(id),
        });
    Ok((living, gone.into_keys().map(|(_, id)| id).collect()))
}

#[derive(Clone, Copy)]
enum Place<'a> {
    Category(&'a str),
    Channel(&'a str),
}

impl<'a> Place<'a> {
    /// The two columns, of which one is null.
    fn columns(self) -> (Option<&'a str>, Option<&'a str>) {
        match self {
            Self::Category(id) => (Some(id), None),
            Self::Channel(id) => (None, Some(id)),
        }
    }
}

async fn store_overrides(
    to: &mut Target,
    place: Place<'_>,
    overrides: &[Overwrite],
) -> Result<Vec<String>> {
    let (living, gone) = living(to, merged(overrides)).await?;
    let (category, channel) = place.columns();
    for ((kind, target), (allow, deny)) in living {
        let (role, user) = match kind {
            TargetType::Role => (Some(target), None),
            TargetType::Member => (None, Some(target)),
        };
        sqlx::query("INSERT INTO overrides VALUES ($1, $2, $3, $4, $5, $6)")
            .bind(category)
            .bind(channel)
            .bind(role)
            .bind(user)
            .bind(allow)
            .bind(deny)
            .execute(to.db())
            .await?;
    }
    Ok(gone)
}

async fn same_overrides(
    to: &mut Target,
    place: Place<'_>,
    overrides: &[Overwrite],
) -> Result<bool> {
    type Stored = (Option<String>, Option<String>, i64, i64);
    let (expected, _) = living(to, merged(overrides)).await?;
    let (category, channel) = place.columns();
    let stored: Vec<Stored> = sqlx::query_as(
        "SELECT role_id, user_id, allow, deny FROM overrides
         WHERE category_id = $1 OR channel_id = $2",
    )
    .bind(category)
    .bind(channel)
    .fetch_all(to.db())
    .await?;
    let stored: Merged = stored
        .into_iter()
        .map(|(role, user, allow, deny)| {
            let target = match role {
                Some(role) => (TargetType::Role, role),
                None => (TargetType::Member, user.unwrap_or_default()),
            };
            (target, (allow, deny))
        })
        .collect();
    Ok(stored == expected)
}

fn gone_note(gone: &[String]) -> String {
    format!(
        "an override names {}, which is gone and had no effect",
        gone.join(", ")
    )
}

struct Categories;

#[derive(Deserialize)]
pub(super) struct CategoryRow {
    name: String,
    position: Whole,
    pub overrides: Vec<Overwrite>,
}

impl Import for Categories {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "categories";
    const AFTER: After = &[(FEATURE, "roles"), ("identity", USER), ("identity", "bots")];
    type Row = CategoryRow;

    async fn store(to: &mut Target, rows: Vec<Old<CategoryRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            sqlx::query("INSERT INTO categories VALUES ($1, $2, $3)")
                .bind(&id)
                .bind(&row.name)
                .bind(row.position.0)
                .execute(to.db())
                .await?;
            let gone = store_overrides(to, Place::Category(&id), &row.overrides).await?;
            if !gone.is_empty() {
                to.unresolved(&id, gone_note(&gone));
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<CategoryRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let stored: Option<(String, i32)> =
                sqlx::query_as("SELECT name, position FROM categories WHERE id = $1")
                    .bind(&id)
                    .fetch_optional(to.db())
                    .await?;
            let same = stored == Some((row.name, row.position.0))
                && same_overrides(to, Place::Category(&id), &row.overrides).await?;
            if !same {
                to.differs(&id, "the category isn't the same");
            }
        }
        Ok(())
    }
}

struct Channels;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ChannelRow {
    pub category_id: Option<String>,
    kind: String,
    position: Option<Whole>,
    pub private: Option<bool>,
    name_ciphertext: Option<String>,
    topic_ciphertext: Option<String>,
    pub overrides: Vec<Overwrite>,
    archived: bool,
    dm_key: Option<String>,
}

impl ChannelRow {
    pub fn is_direct(&self) -> bool {
        matches!(self.kind.as_str(), "dm" | "group_dm")
    }
    /// A conversation is closed to outsiders by its kind, so it needs no flag.
    fn stored_private(&self) -> bool {
        self.private == Some(true) && !self.is_direct()
    }
    fn stored_category(&self) -> Option<&str> {
        self.category_id.as_deref().filter(|_| !self.is_direct())
    }
}

fn name_context() -> Context {
    Context::new(scope::CHANNEL_NAME)
}
fn topic_context() -> Context {
    Context::new(scope::CHANNEL_TOPIC)
}

impl Import for Channels {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "channels";
    const AFTER: After = &[(FEATURE, "roles"), ("identity", USER), ("identity", "bots")];
    const REFERENCES: &'static [Reference] = &[Reference::may("categoryId", FEATURE, "categories")];
    type Row = ChannelRow;

    async fn store(to: &mut Target, rows: Vec<Old<ChannelRow>>) -> Result<()> {
        for Old {
            id,
            created_at,
            mut row,
        } in rows
        {
            let mut seal = |what, context, value: Option<String>| {
                value
                    .map(|value| to.sealed(&id, what, &context, value))
                    .transpose()
            };
            let name = seal("the name", name_context(), row.name_ciphertext.take())?;
            let topic = seal("the topic", topic_context(), row.topic_ciphertext.take())?;
            sqlx::query(
                "INSERT INTO channels (id, kind, category_id, name, topic, position, private,
                    archived, dm_key, created_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
            )
            .bind(&id)
            .bind(&row.kind)
            .bind(row.stored_category())
            .bind(name)
            .bind(topic)
            .bind(row.position.map_or(0, |position| position.0))
            .bind(row.stored_private())
            .bind(row.archived)
            .bind(&row.dm_key)
            .bind(created_at)
            .execute(to.db())
            .await?;
            let gone = store_overrides(to, Place::Channel(&id), &row.overrides).await?;
            if !gone.is_empty() {
                to.unresolved(&id, gone_note(&gone));
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<ChannelRow>>) -> Result<()> {
        type Shape = (String, Option<String>, i32, bool, bool, Option<String>, i64);
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let shape: Option<Shape> = sqlx::query_as(
                "SELECT kind, category_id, position, private, archived, dm_key, created_at
                 FROM channels WHERE id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            let texts: Option<(Option<String>, Option<String>)> =
                sqlx::query_as("SELECT name, topic FROM channels WHERE id = $1")
                    .bind(&id)
                    .fetch_optional(to.db())
                    .await?;
            let (name, topic) = texts.unwrap_or_default();
            let expected = (
                row.kind.clone(),
                row.stored_category().map(str::to_owned),
                row.position.map_or(0, |position| position.0),
                row.stored_private(),
                row.archived,
                row.dm_key.clone(),
                created_at,
            );
            let old_name = row.name_ciphertext.as_deref();
            let old_topic = row.topic_ciphertext.as_deref();
            let same = shape == Some(expected)
                && to.same_sealed(&name_context(), old_name, name.as_deref())
                && to.same_sealed(&topic_context(), old_topic, topic.as_deref())
                && same_overrides(to, Place::Channel(&id), &row.overrides).await?;
            if !same {
                to.differs(&id, "the channel isn't the same");
            }
        }
        Ok(())
    }
}

struct ChannelMembers;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ChannelMemberRow {
    pub channel_id: String,
    pub user_id: String,
    joined_at: Ms,
}

impl Import for ChannelMembers {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "channelMembers";
    const REFERENCES: &'static [Reference] = &[
        Reference::needs("channelId", FEATURE, "channels"),
        Reference::needs_person("userId"),
    ];
    type Row = ChannelMemberRow;

    async fn store(to: &mut Target, rows: Vec<Old<ChannelMemberRow>>) -> Result<()> {
        let channels: Vec<&str> = rows.iter().map(|r| r.row.channel_id.as_str()).collect();
        let users: Vec<&str> = rows.iter().map(|r| r.row.user_id.as_str()).collect();
        let times: Vec<i64> = rows.iter().map(|r| r.row.joined_at.0).collect();
        let added: Vec<(String, String)> = sqlx::query_as(
            "INSERT INTO channel_members
             SELECT * FROM unnest($1::text[], $2::text[], $3::bigint[])
             ON CONFLICT DO NOTHING RETURNING channel_id, user_id",
        )
        .bind(channels)
        .bind(users)
        .bind(times)
        .fetch_all(to.db())
        .await?;
        let mut added: HashSet<(String, String)> = added.into_iter().collect();
        for Old { id, row, .. } in rows {
            if !added.remove(&(row.channel_id, row.user_id)) {
                to.leave(&id, "the same person is in the channel already");
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<ChannelMemberRow>>) -> Result<()> {
        let channels: Vec<&str> = rows.iter().map(|r| r.row.channel_id.as_str()).collect();
        let users: Vec<&str> = rows.iter().map(|r| r.row.user_id.as_str()).collect();
        let stored: Vec<(String, String, i64)> = sqlx::query_as(
            "SELECT m.channel_id, m.user_id, m.joined_at
             FROM unnest($1::text[], $2::text[]) AS w(channel_id, user_id)
             JOIN channel_members m ON m.channel_id = w.channel_id AND m.user_id = w.user_id",
        )
        .bind(channels)
        .bind(users)
        .fetch_all(to.db())
        .await?;
        let stored: HashSet<(String, String, i64)> = stored.into_iter().collect();
        for Old { id, row, .. } in rows {
            if !stored.contains(&(row.channel_id, row.user_id, row.joined_at.0)) {
                to.differs(&id, "the person isn't in the channel");
            }
        }
        Ok(())
    }
}

/// What a bot may do, and where. It holds exactly that and no role.
struct BotGrants;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GrantRow {
    pub user_id: String,
    pub enabled: bool,
    pub grants: Mask,
    pub allowed_channel_ids: Option<Vec<String>>,
}

impl GrantRow {
    /// No bot lets guests into calls any more.
    pub fn grants(&self) -> i64 {
        self.grants.0 & !(AT_THE_DOOR.bits() as i64)
    }
}

impl Import for BotGrants {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "bots";
    const AFTER: After = &[(FEATURE, "members")];
    const REFERENCES: &'static [Reference] =
        &[Reference::may("allowedChannelIds", FEATURE, "channels")];
    type Row = GrantRow;

    async fn store(to: &mut Target, rows: Vec<Old<GrantRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let done = sqlx::query(
                "UPDATE members SET bot_grants = $2, bot_scoped = $3
                 WHERE user_id = $1 AND bot_grants IS NOT NULL",
            )
            .bind(&row.user_id)
            .bind(row.grants())
            .bind(row.allowed_channel_ids.is_some())
            .execute(to.db())
            .await?;
            if done.rows_affected() == 0 {
                to.leave(&id, "the bot isn't a member, so it may do nothing");
                continue;
            }
            sqlx::query(
                "INSERT INTO bot_channels SELECT $1, * FROM unnest($2::text[])
                 ON CONFLICT DO NOTHING",
            )
            .bind(&row.user_id)
            .bind(row.allowed_channel_ids.unwrap_or_default())
            .execute(to.db())
            .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<GrantRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let stored: Option<(Option<i64>, bool, Vec<String>)> = sqlx::query_as(
                "SELECT bot_grants, bot_scoped,
                    ARRAY(SELECT channel_id FROM bot_channels c WHERE c.user_id = m.user_id)
                 FROM members m WHERE user_id = $1",
            )
            .bind(&row.user_id)
            .fetch_optional(to.db())
            .await?;
            let same = stored.is_some_and(|(grants, scoped, channels)| {
                let expected: BTreeSet<&String> =
                    row.allowed_channel_ids.iter().flatten().collect();
                let channels: BTreeSet<&String> = channels.iter().collect();
                grants == Some(row.grants())
                    && scoped == row.allowed_channel_ids.is_some()
                    && channels == expected
            });
            if !same {
                to.differs(&id, "the bot's permissions aren't the same");
            }
        }
        Ok(())
    }
}

/// Hidden channels and pinned conversations. `people` takes the rest of the
/// table, which is about notifications.
struct Preferences;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PreferenceRow {
    user_id: String,
    channel_id: Option<String>,
    hidden: Option<bool>,
    pinned: Option<bool>,
    pinned_at: Option<Ms>,
}

impl Old<PreferenceRow> {
    fn pinned_at(&self) -> Option<i64> {
        let at = self.row.pinned_at.map_or(self.created_at, |at| at.0);
        (self.row.pinned == Some(true)).then_some(at)
    }
    fn hidden(&self) -> bool {
        self.row.hidden == Some(true)
    }
}

impl Import for Preferences {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "notificationPrefs";
    const REFERENCES: &'static [Reference] = &[
        Reference::needs_person("userId"),
        Reference::may("channelId", FEATURE, "channels"),
    ];
    type Row = PreferenceRow;

    async fn store(to: &mut Target, rows: Vec<Old<PreferenceRow>>) -> Result<()> {
        for old in rows {
            let Some(channel) = &old.row.channel_id else {
                to.pass(&old.id);
                continue;
            };
            if old.pinned_at().is_none() && !old.hidden() {
                to.pass(&old.id);
                continue;
            }
            let done = sqlx::query(
                "INSERT INTO channel_preferences VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
            )
            .bind(&old.row.user_id)
            .bind(channel)
            .bind(old.pinned_at())
            .bind(old.hidden())
            .execute(to.db())
            .await?;
            if done.rows_affected() == 0 {
                to.leave(
                    &old.id,
                    "the same person has settings for this channel already",
                );
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<PreferenceRow>>) -> Result<()> {
        for old in rows {
            let stored: Option<(Option<i64>, bool)> = sqlx::query_as(
                "SELECT pinned_at, hidden FROM channel_preferences
                 WHERE user_id = $1 AND channel_id = $2",
            )
            .bind(&old.row.user_id)
            .bind(&old.row.channel_id)
            .fetch_optional(to.db())
            .await?;
            if stored != Some((old.pinned_at(), old.hidden())) {
                to.differs(&old.id, "the channel isn't pinned or hidden the same way");
            }
        }
        Ok(())
    }
}

/// 1.x could hold several bans of one person, and any of them counted. 2.0
/// keeps the one that lasts longest.
struct Bans;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct BanRow {
    pub user_id: String,
    actor_id: String,
    reason: Option<String>,
    at: Ms,
    pub expires_at: Option<Ms>,
}

type StoredBan = (Option<String>, Option<String>, i64, Option<i64>);

impl BanRow {
    fn stored(&self) -> StoredBan {
        (
            Some(self.actor_id.clone()).filter(|id| is_id(id)),
            self.reason.clone(),
            self.at.0,
            self.expires_at.map(|at| at.0),
        )
    }
}

/// When a ban ends. A permanent one never does.
fn end(expires_at: Option<i64>) -> i64 {
    expires_at.unwrap_or(i64::MAX)
}

async fn ban_of(to: &mut Target, user: &str) -> Result<Option<StoredBan>> {
    Ok(
        sqlx::query_as("SELECT actor, reason, at, expires_at FROM bans WHERE user_id = $1")
            .bind(user)
            .fetch_optional(to.db())
            .await?,
    )
}

impl Import for Bans {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "bans";
    const REFERENCES: &'static [Reference] = &[Reference::person("userId")];
    type Row = BanRow;

    async fn store(to: &mut Target, rows: Vec<Old<BanRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let ban = row.stored();
            if let Some(held) = ban_of(to, &row.user_id).await? {
                to.noted(&id, "several bans of one person became the longest of them");
                if end(held.3) >= end(ban.3) {
                    continue;
                }
            }
            let (actor, reason, at, expires_at) = ban;
            sqlx::query(
                "INSERT INTO bans (user_id, actor, reason, at, expires_at)
                 VALUES ($1, $2, $3, $4, $5)
                 ON CONFLICT (user_id) DO UPDATE SET actor = excluded.actor,
                    reason = excluded.reason, at = excluded.at, expires_at = excluded.expires_at",
            )
            .bind(&row.user_id)
            .bind(actor)
            .bind(reason)
            .bind(at)
            .bind(expires_at)
            .execute(to.db())
            .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<BanRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let ban = row.stored();
            let same = match ban_of(to, &row.user_id).await? {
                // One that ends at the same time may be another row's.
                Some(held) if held.3 == ban.3 => held == ban || held.2 != ban.2,
                Some(held) => end(held.3) > end(ban.3),
                None => false,
            };
            if !same {
                to.differs(&id, "the ban isn't the same");
            }
        }
        Ok(())
    }
}

struct Invites;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InviteRow {
    /// SHA-256 of the normalized code. 2.0 stores an HMAC of this.
    code: String,
    created_by: String,
    max_uses: Whole,
    uses: Whole,
    expires_at: Option<Ms>,
    revoked_at: Option<Ms>,
    kind: Option<String>,
    restricted_email: Option<String>,
    note: Option<String>,
    code_hint: Option<String>,
    email_status: Option<String>,
}

type StoredInvite = (
    String,
    Vec<u8>,
    String,
    String,
    i32,
    i32,
    Option<i64>,
    Option<i64>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

/// How 1.x left the mail with an invite, and why it is over.
fn mail(status: Option<&str>) -> (Option<String>, Option<String>) {
    let failed = |reason: &str| (Some("failed".to_owned()), Some(reason.to_owned()));
    match status {
        Some("sent") => (Some("sent".to_owned()), None),
        Some("failed") => failed("Aulora 1 couldn't send the mail."),
        // Nobody sends it any more, and its code can't be read back.
        Some("queued") => failed("The server moved to Aulora 2 before the mail was sent."),
        _ => (None, None),
    }
}

impl InviteRow {
    fn stored(&self) -> Option<StoredInvite> {
        let max_uses = self.max_uses.0.max(0);
        let uses = self.uses.0.max(0);
        let kind = self.kind.as_deref().unwrap_or("link");
        // One for an address works once. Any other keeps its limit to the
        // address, which is what decides, and is shown as a link.
        let mailed = kind == "email" && self.restricted_email.is_some() && max_uses == 1;
        let (mail_state, mail_error) = mail(self.email_status.as_deref().filter(|_| mailed));
        let kind = if kind == "email" && !mailed {
            "link"
        } else {
            kind
        };
        Some((
            kind.to_owned(),
            from_hex(&self.code)?,
            self.code_hint.clone().unwrap_or_default(),
            self.created_by.clone(),
            max_uses,
            // Used up is used up, by however much.
            if max_uses > 0 {
                uses.min(max_uses)
            } else {
                uses
            },
            self.expires_at.map(|at| at.0),
            self.revoked_at.map(|at| at.0),
            self.restricted_email
                .as_ref()
                .map(|email| email.trim().to_lowercase()),
            self.note.clone(),
            mail_state,
            mail_error,
        ))
    }
}

impl Import for Invites {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "invites";
    type Row = InviteRow;

    async fn store(to: &mut Target, rows: Vec<Old<InviteRow>>) -> Result<()> {
        let keys = to.keys();
        let key = CodeKey::load_or_make(&keys, to.db()).await?;
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let Some(invite) = row.stored() else {
                to.reject(&id, "its code isn't a digest");
                continue;
            };
            if !is_id(&row.created_by) {
                to.reject(&id, "nobody is named as its author");
                continue;
            }
            let (
                kind,
                code,
                hint,
                author,
                max_uses,
                uses,
                expires,
                revoked,
                email,
                note,
                mail_state,
                mail_error,
            ) = invite;
            sqlx::query(
                "INSERT INTO invites (id, kind, code_mac, hint, created_by, created_at,
                    max_uses, uses, expires_at, revoked_at, email, note, mail_state, mail_error)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
            )
            .bind(&id)
            .bind(kind)
            .bind(key.mac(&code))
            .bind(hint)
            .bind(author)
            .bind(created_at)
            .bind(max_uses)
            .bind(uses)
            .bind(expires)
            .bind(revoked)
            .bind(email)
            .bind(note)
            .bind(mail_state)
            .bind(mail_error)
            .execute(to.db())
            .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<InviteRow>>) -> Result<()> {
        let keys = to.keys();
        let key = CodeKey::load_or_make(&keys, to.db()).await?;
        for Old { id, row, .. } in rows {
            let mut expected = row.stored();
            if let Some(invite) = &mut expected {
                invite.1 = key.mac(&invite.1);
            }
            let stored: Option<StoredInvite> = sqlx::query_as(
                "SELECT kind, code_mac, hint, created_by, max_uses, uses, expires_at,
                    revoked_at, email, note, mail_state, mail_error FROM invites WHERE id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            if stored.is_none() || stored != expected {
                to.differs(&id, "the invite isn't the same");
            }
        }
        Ok(())
    }
}

struct Redemptions;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RedemptionRow {
    invite_id: String,
    user_id: String,
    at: Ms,
}

impl Import for Redemptions {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "inviteRedemptions";
    const REFERENCES: &'static [Reference] = &[Reference::needs("inviteId", FEATURE, "invites")];
    type Row = RedemptionRow;

    async fn store(to: &mut Target, rows: Vec<Old<RedemptionRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            if !is_id(&row.user_id) {
                to.reject(&id, "nobody is named in it");
                continue;
            }
            sqlx::query("INSERT INTO invite_redemptions VALUES ($1, $2, $3)")
                .bind(&row.invite_id)
                .bind(&row.user_id)
                .bind(row.at.0)
                .execute(to.db())
                .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<RedemptionRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let found: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM invite_redemptions
                    WHERE invite_id = $1 AND user_id = $2 AND at = $3)",
            )
            .bind(&row.invite_id)
            .bind(&row.user_id)
            .bind(row.at.0)
            .fetch_one(to.db())
            .await?;
            if !found {
                to.differs(&id, "nobody knows who used the invite");
            }
        }
        Ok(())
    }
}

struct Allowlist;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AllowedRow {
    pattern: String,
    added_by: String,
    note: Option<String>,
    added_at: Ms,
}

impl Import for Allowlist {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "inviteAllowlist";
    type Row = AllowedRow;

    async fn store(to: &mut Target, rows: Vec<Old<AllowedRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            if !is_id(&row.added_by) {
                to.reject(&id, "nobody is named as its author");
                continue;
            }
            let done = sqlx::query(
                "INSERT INTO allowlist VALUES ($1, $2, $3, $4, $5)
                 ON CONFLICT (pattern) DO NOTHING",
            )
            .bind(&id)
            .bind(row.pattern.trim().to_lowercase())
            .bind(&row.note)
            .bind(&row.added_by)
            .bind(row.added_at.0)
            .execute(to.db())
            .await?;
            if done.rows_affected() == 0 {
                to.leave(&id, "the same address is allowed already");
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<AllowedRow>>) -> Result<()> {
        type Stored = (String, Option<String>, String, i64);
        for Old { id, row, .. } in rows {
            let stored: Option<Stored> = sqlx::query_as(
                "SELECT pattern, note, added_by, added_at FROM allowlist WHERE id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            let expected = (
                row.pattern.trim().to_lowercase(),
                row.note,
                row.added_by,
                row.added_at.0,
            );
            if stored != Some(expected) {
                to.differs(&id, "the allowed address isn't the same");
            }
        }
        Ok(())
    }
}

struct AuditLog;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuditRow {
    actor_id: String,
    action: String,
    target_id: Option<String>,
    meta: Option<String>,
    at: Ms,
}

impl AuditRow {
    /// Null for the server itself. 1.x had names for that.
    fn actor(&self) -> Option<&str> {
        let actor = self.actor_id.as_str();
        (is_id(actor) && actor != "system").then_some(actor)
    }

    /// 1.x kept the details as text, which is JSON unless something went wrong.
    fn metadata(&self) -> Value {
        let meta = self.meta.as_deref().unwrap_or("{}");
        let mut value = match serde_json::from_str(meta) {
            Ok(value @ Value::Object(_)) => value,
            _ => json!({ "text": meta }),
        };
        super::fields::clean(&mut value);
        if self.actor().is_none() {
            value["by"] = json!(self.actor_id);
        }
        value
    }
}

impl Import for AuditLog {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "auditLog";
    type Row = AuditRow;

    async fn store(to: &mut Target, rows: Vec<Old<AuditRow>>) -> Result<()> {
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        let actors: Vec<Option<&str>> = rows.iter().map(|r| r.row.actor()).collect();
        let actions: Vec<&str> = rows.iter().map(|r| r.row.action.as_str()).collect();
        let targets: Vec<Option<&str>> = rows.iter().map(|r| r.row.target_id.as_deref()).collect();
        let metadata: Vec<Value> = rows.iter().map(|r| r.row.metadata()).collect();
        let times: Vec<i64> = rows.iter().map(|r| r.row.at.0).collect();
        sqlx::query(
            "INSERT INTO audit_log (id, actor, action, target, metadata, at)
             SELECT * FROM unnest($1::text[], $2::text[], $3::text[], $4::text[], $5::jsonb[],
                $6::bigint[])",
        )
        .bind(ids)
        .bind(actors)
        .bind(actions)
        .bind(targets)
        .bind(metadata)
        .bind(times)
        .execute(to.db())
        .await?;
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<AuditRow>>) -> Result<()> {
        type Stored = (String, Option<String>, String, Option<String>, Value, i64);
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        let stored: Vec<Stored> = sqlx::query_as(
            "SELECT id, actor, action, target, metadata, at FROM audit_log WHERE id = ANY($1)",
        )
        .bind(ids)
        .fetch_all(to.db())
        .await?;
        let mut stored: HashMap<String, _> = stored
            .into_iter()
            .map(|(id, actor, action, target, metadata, at)| {
                (id, (actor, action, target, metadata, at))
            })
            .collect();
        for Old { id, row, .. } in rows {
            let expected = (
                row.actor().map(str::to_owned),
                row.action.clone(),
                row.target_id.clone(),
                row.metadata(),
                row.at.0,
            );
            if stored.remove(&id) != Some(expected) {
                to.differs(&id, "the entry in the log isn't the same");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retention_means_what_it_meant() {
        assert_eq!(retention(None), None);
        for (value, days) in [
            ("180", 180),
            ("0", 0),
            ("-1", 0),
            ("forever", 0),
            ("0.5", 1),
            ("NaN", 0),
        ] {
            assert_eq!(retention(Some(value)), Some(days), "{value}");
        }
    }

    #[test]
    fn several_entries_for_one_target_become_one_with_the_same_effect() {
        let entry = |id: &str, target_type, allow, deny| Overwrite {
            target_id: id.into(),
            target_type,
            allow: Mask(allow),
            deny: Mask(deny),
        };
        let merged = merged(&[
            entry("@everyone", TargetType::Role, 1, 6),
            entry("everyone", TargetType::Role, 2, 8),
            entry("u", TargetType::Member, 0, 1),
        ]);
        let role = (TargetType::Role, "everyone".to_owned());
        assert_eq!(merged[&role], (3, 12));
        assert_eq!(merged[&(TargetType::Member, "u".to_owned())], (0, 1));
    }

    #[test]
    fn an_invite_keeps_what_decides_who_can_use_it() {
        let invite = |kind: Option<&str>, email: Option<&str>, max_uses, uses| InviteRow {
            code: "ab".repeat(32),
            created_by: "u".into(),
            max_uses: Whole(max_uses),
            uses: Whole(uses),
            expires_at: None,
            revoked_at: None,
            kind: kind.map(str::to_owned),
            restricted_email: email.map(str::to_owned),
            note: None,
            code_hint: None,
            email_status: Some("queued".into()),
        };
        let shape = |invite: InviteRow| {
            let stored = invite.stored().unwrap();
            (stored.0, stored.8, stored.4, stored.5)
        };
        let mail = Some("Sam@Example.com");
        let lower = Some("sam@example.com".to_owned());
        // Rows from before there were kinds are links.
        assert_eq!(shape(invite(None, None, 0, 9)), ("link".into(), None, 0, 9));
        assert_eq!(
            shape(invite(Some("email"), mail, 1, 0)),
            ("email".into(), lower.clone(), 1, 0)
        );
        // It still only works for the address.
        assert_eq!(
            shape(invite(Some("email"), mail, 3, 5)),
            ("link".into(), lower, 3, 3)
        );
        // Only what was mailed says so, and nothing waits for a mail from 1.x.
        let state = |invite: InviteRow| invite.stored().unwrap().10;
        assert_eq!(state(invite(Some("email"), mail, 3, 5)), None);
        let waited = state(invite(Some("email"), mail, 1, 0));
        assert_eq!(waited.as_deref(), Some("failed"));
        let mut bad = invite(None, None, 0, 0);
        bad.code = "xyz".into();
        assert!(bad.stored().is_none());
        bad.code = "g".repeat(64);
        assert!(bad.stored().is_none());
    }

    #[test]
    fn details_of_the_log_stay_readable() {
        let row = |actor: &str, meta: Option<&str>| AuditRow {
            actor_id: actor.into(),
            action: "role.create".into(),
            target_id: None,
            meta: meta.map(str::to_owned),
            at: Ms(1),
        };
        assert_eq!(row("u1", Some(r#"{"a":1}"#)).metadata(), json!({"a": 1}));
        assert_eq!(row("u1", None).metadata(), json!({}));
        assert_eq!(row("u1", Some("oops")).metadata(), json!({"text": "oops"}));
        let server = row("setup:anonymous", None);
        assert_eq!(server.actor(), None);
        assert_eq!(server.metadata(), json!({"by": "setup:anonymous"}));
        assert_eq!(row("system", None).actor(), None);
    }
}
