//! Loads what the rules need, and locks it.
use super::policy::{self, Bot, Held, Layer, Person};
use crate::{Error, Result, stored_id};
use aulora_api::{
    Code, Id,
    access::{
        ChannelKind, EVERYONE, Explanation, Override, Permission, Permissions, Scope, Target,
    },
};
use sqlx::PgConnection;
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

/// The advisory lock that stands for every policy row at once: workspace,
/// roles, members, bans, categories, channels, memberships and overrides.
///
/// One lock instead of row locks, for two reasons. A row lock can't hold what
/// isn't there yet, such as a ban or an override. And Postgres lets new row
/// readers pass a waiting writer, so a busy channel could hold up a ban.
/// Waiting for an advisory lock is a queue.
///
/// Commands take it shared, and only changes of policy take it alone. Never
/// make a network call while a transaction holds it.
const POLICY: i64 = 0x6163_6365_7373;

/// Policy can't change until this transaction ends.
pub(crate) async fn hold(db: &mut PgConnection) -> Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock_shared($1)")
        .bind(POLICY)
        .execute(db)
        .await?;
    Ok(())
}

/// Take this before anything else in a command that changes policy. Reading
/// first and changing later can deadlock, although the command is then retried.
///
/// Commands that come while a change waits have to queue behind it. So that one
/// slow command can't hold them all up, the change waits only [`TURN`] at a
/// time and lets the others pass before its next turn.
pub(crate) async fn change(db: &mut PgConnection) -> Result<()> {
    for _ in 0..TURNS {
        // A refused lock would otherwise end the whole transaction.
        run(db, "SAVEPOINT policy").await?;
        run(db, TURN).await?;
        let locked = sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(POLICY)
            .execute(&mut *db)
            .await;
        match locked {
            Ok(_) => {
                run(db, "SET LOCAL lock_timeout TO DEFAULT").await?;
                return run(db, "RELEASE SAVEPOINT policy").await;
            }
            Err(sqlx::Error::Database(e)) if e.code().as_deref() == Some("55P03") => {
                run(db, "ROLLBACK TO SAVEPOINT policy").await?;
                run(db, "RELEASE SAVEPOINT policy").await?;
                let pause = rand::random_range(50..150);
                tokio::time::sleep(Duration::from_millis(pause)).await;
            }
            Err(e) => return Err(e.into()),
        }
    }
    Err(Error::new(
        Code::Unavailable,
        "The workspace is busy. Try again in a moment.",
    ))
}

/// How long new commands may queue behind a change that waits.
const TURN: &str = "SET LOCAL lock_timeout = '250ms'";
/// Some 15 seconds in all.
const TURNS: usize = 40;

async fn run(db: &mut PgConnection, sql: &'static str) -> Result<()> {
    sqlx::query(sql).execute(db).await?;
    Ok(())
}

pub(super) fn mask(bits: i64) -> Permissions {
    Permissions::from_bits(bits as u64)
}
pub(super) fn bits(mask: Permissions) -> i64 {
    mask.bits() as i64
}

pub(super) fn kind(name: &str) -> Result<ChannelKind> {
    Ok(match name {
        "text" => ChannelKind::Text,
        "announcement" => ChannelKind::Announcement,
        "voice" => ChannelKind::Voice,
        "dm" => ChannelKind::Dm,
        "group_dm" => ChannelKind::GroupDm,
        _ => return Err(anyhow::anyhow!("a stored channel kind is unknown").into()),
    })
}

/// Where a channel stands, for one person.
#[derive(Clone, Debug)]
pub(super) struct Place {
    pub id: Id,
    pub kind: ChannelKind,
    pub category: Option<Id>,
    pub private: bool,
    pub archived: bool,
    /// Has a row in `channel_members`.
    pub joined: bool,
}

impl Place {
    /// Whether it is listed. A public channel needs `ViewChannel`. A private one
    /// and a conversation need membership and nothing else, even from an owner.
    fn shows(&self, permissions: Permissions) -> bool {
        if self.private || self.kind.is_direct() {
            self.joined
        } else {
            permissions.has(Permission::ViewChannel)
        }
    }

    /// A bot that is limited to other channels isn't in this private one either, although it is
    /// still among its people. So limiting it takes everything there away.
    fn to(mut self, person: &Person) -> Self {
        let limit = person.bot.as_ref().and_then(|bot| bot.channels.as_ref());
        if self.private && limit.is_some_and(|only| !only.contains(&self.id)) {
            self.joined = false;
        }
        self
    }

    /// Whether its messages can be read. `ViewChannel` doesn't matter here.
    fn reads(&self, permissions: Permissions) -> bool {
        self.shows(permissions) && permissions.has(Permission::ReadHistory)
    }
}

type PersonRow = (
    bool,
    bool,
    Option<i64>,
    Option<Vec<String>>,
    Option<i64>,
    bool,
    Vec<String>,
    Vec<i32>,
    Vec<i64>,
);

/// Anyone, member or not. An unknown or disabled account is no member.
pub(super) async fn person(db: &mut PgConnection, user: &Id, now: i64) -> Result<Person> {
    let row = sqlx::query_as::<_, PersonRow>(
        "SELECT m.user_id IS NOT NULL AND u.disabled_at IS NULL, coalesce(m.owner, false),
            m.bot_grants,
            CASE WHEN m.bot_scoped THEN
                ARRAY(SELECT channel_id FROM bot_channels WHERE user_id = u.id) END,
            m.timeout_until,
            EXISTS (SELECT 1 FROM bans b WHERE b.user_id = u.id
                AND (b.expires_at IS NULL OR b.expires_at > $2)),
            held.ids, held.positions, held.masks
         FROM users u LEFT JOIN members m ON m.user_id = u.id
         CROSS JOIN LATERAL (
            SELECT coalesce(array_agg(r.id ORDER BY r.position DESC, r.id), '{}') AS ids,
                coalesce(array_agg(r.position ORDER BY r.position DESC, r.id), '{}') AS positions,
                coalesce(array_agg(r.permissions ORDER BY r.position DESC, r.id), '{}') AS masks
            FROM roles r WHERE m.bot_grants IS NULL AND (r.id = $3
                OR r.id IN (SELECT role_id FROM member_roles WHERE user_id = u.id))
         ) held WHERE u.id = $1",
    )
    .bind(user.as_str())
    .bind(now)
    .bind(EVERYONE)
    .fetch_optional(db)
    .await?;
    let Some((member, owner, grants, channels, timeout_until, banned, ids, positions, masks)) = row
    else {
        return Ok(Person {
            user: user.clone(),
            member: false,
            owner: false,
            banned: false,
            timeout_until: None,
            bot: None,
            roles: Vec::new(),
        });
    };
    let bot = match grants {
        Some(grants) => Some(Bot {
            grants: mask(grants),
            channels: channels
                .map(|ids| ids.into_iter().map(stored_id).collect::<Result<_>>())
                .transpose()?,
        }),
        None => None,
    };
    let mut roles = Vec::with_capacity(ids.len());
    for ((id, position), permissions) in ids.into_iter().zip(positions).zip(masks) {
        roles.push(Held {
            id: stored_id(id)?,
            position,
            permissions: mask(permissions),
        });
    }
    Ok(Person {
        user: user.clone(),
        member,
        owner: member && owner,
        banned,
        timeout_until,
        bot,
        roles,
    })
}

/// The highest [`Person::rank`] among these.
pub(super) async fn highest(db: &mut PgConnection, people: &[Id]) -> Result<i64> {
    let people: Vec<&str> = people.iter().map(Id::as_str).collect();
    let (owner, position): (bool, i32) = sqlx::query_as(
        "SELECT
            EXISTS (SELECT 1 FROM members WHERE user_id = ANY($1) AND owner),
            coalesce((SELECT max(r.position) FROM member_roles h
                JOIN roles r ON r.id = h.role_id WHERE h.user_id = ANY($1)), 0)",
    )
    .bind(people)
    .fetch_one(db)
    .await?;
    Ok(if owner { i64::MAX } else { position.into() })
}

pub(super) async fn place(db: &mut PgConnection, channel: &Id, user: &Id) -> Result<Option<Place>> {
    let row = sqlx::query_as::<_, (String, Option<String>, bool, bool, bool)>(
        "SELECT c.kind, c.category_id, c.private, c.archived,
            EXISTS (SELECT 1 FROM channel_members WHERE channel_id = c.id AND user_id = $2)
         FROM channels c WHERE c.id = $1",
    )
    .bind(channel.as_str())
    .bind(user.as_str())
    .fetch_optional(db)
    .await?;
    let Some((name, category, private, archived, joined)) = row else {
        return Ok(None);
    };
    Ok(Some(Place {
        id: channel.clone(),
        kind: kind(&name)?,
        category: category.map(stored_id).transpose()?,
        private,
        archived,
        joined,
    }))
}

type OverrideRow = (Option<String>, Option<String>, i64, i64);

fn entry((role, user, allow, deny): OverrideRow) -> Result<Override> {
    let target = match (role, user) {
        (Some(id), None) => Target::Role(stored_id(id)?),
        (None, Some(id)) => Target::Member(stored_id(id)?),
        _ => return Err(anyhow::anyhow!("a stored override has no single target").into()),
    };
    Ok(Override {
        target,
        allow: mask(allow),
        deny: mask(deny),
    })
}

/// The overrides of one category or channel, in a fixed order.
pub(super) async fn overrides(db: &mut PgConnection, scope: &Scope) -> Result<Vec<Override>> {
    let (category, channel) = match scope {
        Scope::Workspace => return Ok(Vec::new()),
        Scope::Category(id) => (Some(id.as_str()), None),
        Scope::Channel(id) => (None, Some(id.as_str())),
    };
    sqlx::query_as::<_, OverrideRow>(
        "SELECT role_id, user_id, allow, deny FROM overrides
         WHERE category_id = $1 OR channel_id = $2 ORDER BY role_id, user_id",
    )
    .bind(category)
    .bind(channel)
    .fetch_all(db)
    .await?
    .into_iter()
    .map(entry)
    .collect()
}

/// The scopes whose overrides apply, outermost first, with those overrides.
async fn layers(
    db: &mut PgConnection,
    scope: &Scope,
    place: Option<&Place>,
) -> Result<Vec<(Scope, Vec<Override>)>> {
    let mut list = Vec::new();
    if let Some(category) = place.and_then(|place| place.category.clone()) {
        list.push(Scope::Category(category));
    }
    if *scope != Scope::Workspace {
        list.push(scope.clone());
    }
    let mut layers = Vec::with_capacity(list.len());
    for scope in list {
        let overrides = overrides(db, &scope).await?;
        layers.push((scope, overrides));
    }
    Ok(layers)
}

fn borrow(layers: &[(Scope, Vec<Override>)]) -> Vec<Layer<'_>> {
    layers
        .iter()
        .map(|(scope, overrides)| Layer {
            scope: scope.clone(),
            overrides,
        })
        .collect()
}

/// A member and what they may do in one place.
#[derive(Clone, Debug)]
pub(crate) struct Member {
    pub(super) person: Person,
    /// The channel, if one was asked about.
    pub(super) place: Option<Place>,
    /// In the scope that was asked about.
    pub(crate) permissions: Permissions,
    /// Without any override. The most that this member can hand out.
    pub(crate) workspace: Permissions,
}

#[allow(dead_code)] // Later packages read what they need.
impl Member {
    pub(crate) fn user(&self) -> &Id {
        &self.person.user
    }
    pub(crate) fn is_owner(&self) -> bool {
        self.person.owner
    }
    pub(crate) fn is_bot(&self) -> bool {
        self.person.bot.is_some()
    }
    /// For a second permission in the same scope. It ignores a timeout and an
    /// archived channel, which [`require`] has already looked at.
    pub(crate) fn has(&self, permission: Permission) -> bool {
        self.permissions.has(permission)
    }
    /// Whether [`require`] would allow it now, in the same scope.
    pub(crate) fn may(&self, permission: Permission, now: i64) -> bool {
        self.has(permission) && (policy::reads(permission) || !self.person.timed_out(now))
    }
    /// Whether this member may moderate the other one.
    pub(crate) fn outranks(&self, other: &Self) -> bool {
        self.person.outranks(&other.person)
    }
    pub(crate) fn channel_kind(&self) -> Option<ChannelKind> {
        self.place.as_ref().map(|place| place.kind)
    }
    pub(crate) fn is_archived(&self) -> bool {
        self.place.as_ref().is_some_and(|place| place.archived)
    }

    /// Nobody hands out what they don't have. Administrators hand out anything.
    pub(crate) fn may_grant(&self, granted: Permissions) -> Result<()> {
        if self.workspace.contains(Permission::Administrator)
            || granted.without(self.workspace).is_empty()
        {
            return Ok(());
        }
        Err(Error::new(
            Code::Denied,
            "You can't grant a permission that you don't have.",
        ))
    }
}

fn not_a_member() -> Error {
    Error::new(Code::Denied, "You're not a member of this workspace.")
}

/// The channel of a scope. A category or channel must exist.
async fn locate(db: &mut PgConnection, scope: &Scope, user: &Id) -> Result<Option<Place>> {
    let found = match scope {
        Scope::Workspace => return Ok(None),
        Scope::Channel(id) => {
            return place(db, id, user)
                .await?
                .map(Some)
                .ok_or_else(Error::not_found);
        }
        Scope::Category(id) => {
            sqlx::query("SELECT 1 FROM categories WHERE id = $1")
                .bind(id.as_str())
                .fetch_optional(db)
                .await?
        }
    };
    found.map(|_| None).ok_or_else(Error::not_found)
}

/// Refuses an outsider and anything hidden, and says nothing yet about what
/// the member may do there.
pub(crate) async fn look(
    db: &mut PgConnection,
    user: &Id,
    scope: &Scope,
    now: i64,
) -> Result<Member> {
    let person = person(db, user, now).await?;
    if !person.active() {
        return Err(match scope {
            Scope::Workspace => not_a_member(),
            _ => Error::not_found(),
        });
    }
    let place = locate(db, scope, user).await?;
    let place = place.map(|place| place.to(&person));
    let layers = layers(db, scope, place.as_ref()).await?;
    let permissions = policy::resolve(&person, &borrow(&layers), place.as_ref().map(|p| &p.id));
    if place
        .as_ref()
        .is_some_and(|place| !place.shows(permissions))
    {
        return Err(Error::not_found());
    }
    let workspace = policy::resolve(&person, &[], None);
    Ok(Member {
        person,
        place,
        permissions,
        workspace,
    })
}

/// [`look`] inside a command, for what needs no permission.
pub(crate) async fn enter(
    db: &mut PgConnection,
    user: &Id,
    scope: &Scope,
    now: i64,
) -> Result<Member> {
    hold(db).await?;
    look(db, user, scope, now).await
}

/// [`member`] inside a command that takes part, so a timeout refuses it. The
/// answer stays true until the commit.
pub(crate) async fn participant(db: &mut PgConnection, user: &Id, now: i64) -> Result<Member> {
    hold(db).await?;
    member(db, user, true, now).await
}

/// [`require`] for a [`View`](crate::View), which sees one moment and needs no lock.
pub(crate) async fn allowed(
    db: &mut PgConnection,
    user: &Id,
    permission: Permission,
    scope: &Scope,
    now: i64,
) -> Result<Member> {
    let member = look(db, user, scope, now).await?;
    if !member.permissions.has(permission) {
        return Err(Error::denied());
    }
    if !policy::reads(permission) {
        participates(&member, now)?;
    }
    if member.is_archived() && policy::posts(permission) {
        return Err(Error::new(
            Code::Denied,
            "This channel is archived. Restore it first.",
        ));
    }
    Ok(member)
}

/// Whoever is in a timeout can read, and nothing else.
pub(crate) fn participates(member: &Member, now: i64) -> Result<()> {
    if member.person.timed_out(now) {
        return Err(Error::new(
            Code::Denied,
            "You're in a timeout. You can read, but not take part.",
        ));
    }
    Ok(())
}

/// Checks a permission inside a command, and keeps the answer true until the
/// command commits. Call it before locking the feature's own rows.
///
/// What the user can't see is `not_found`. What they see and may not do is
/// `denied`. A timeout refuses everything but reading, and an archived channel
/// refuses new content.
pub(crate) async fn require(
    db: &mut PgConnection,
    user: &Id,
    permission: Permission,
    scope: &Scope,
    now: i64,
) -> Result<Member> {
    hold(db).await?;
    allowed(db, user, permission, scope, now).await
}

/// For what every member may do, whatever their roles say, such as someone's own
/// accounts elsewhere. It refuses outsiders, and with `active` also a timeout. It
/// takes no lock.
pub(crate) async fn member(
    db: &mut PgConnection,
    user: &Id,
    active: bool,
    now: i64,
) -> Result<Member> {
    let member = look(db, user, &Scope::Workspace, now).await?;
    if active {
        participates(&member, now)?;
    }
    Ok(member)
}

/// For what only owners may do.
pub(crate) async fn require_owner(db: &mut PgConnection, user: &Id, now: i64) -> Result<()> {
    hold(db).await?;
    let member = look(db, user, &Scope::Workspace, now).await?;
    if member.is_owner() {
        Ok(())
    } else {
        Err(Error::new(Code::Denied, "Only an owner can do that."))
    }
}

/// Someone's rights and what decided each of them. It doesn't check who asks.
/// A missing category or channel is `not_found`.
pub(crate) async fn effective(
    db: &mut PgConnection,
    user: &Id,
    scope: &Scope,
    now: i64,
) -> Result<Explanation> {
    let person = person(db, user, now).await?;
    let place = locate(db, scope, user).await?;
    let place = place.map(|place| place.to(&person));
    let layers = layers(db, scope, place.as_ref()).await?;
    let channel = place.as_ref().map(|place| &place.id);
    let (permissions, decisions) = policy::explain(&person, &borrow(&layers), channel);
    Ok(Explanation {
        user: user.clone(),
        member: person.member,
        owner: person.owner,
        banned: person.banned,
        timeout_until: person.timeout_until.filter(|until| *until > now),
        visible: person.member && place.as_ref().is_none_or(|p| p.shows(permissions)),
        permissions,
        decisions,
    })
}

type ScopedRow = (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    i64,
    i64,
);

/// The overrides that apply to somebody, by `category:<id>` and `channel:<id>`.
async fn overrides_for(
    db: &mut PgConnection,
    person: &Person,
) -> Result<HashMap<String, Vec<Override>>> {
    let roles: Vec<&str> = person.roles.iter().map(|role| role.id.as_str()).collect();
    let mut found: HashMap<String, Vec<Override>> = HashMap::new();
    for (category, channel, role, target, allow, deny) in sqlx::query_as::<_, ScopedRow>(
        "SELECT category_id, channel_id, role_id, user_id, allow, deny FROM overrides
         WHERE user_id = $1 OR role_id = ANY($2)",
    )
    .bind(person.user.as_str())
    .bind(roles)
    .fetch_all(db)
    .await?
    {
        let key = match (category, channel) {
            (Some(id), _) => format!("category:{id}"),
            (None, Some(id)) => format!("channel:{id}"),
            (None, None) => continue,
        };
        found
            .entry(key)
            .or_default()
            .push(entry((role, target, allow, deny))?);
    }
    Ok(found)
}

/// The categories that somebody may change. Everything else that a category allows or denies
/// shows in its channels.
async fn managed_categories(db: &mut PgConnection, person: &Person) -> Result<HashSet<Id>> {
    if !person.active() {
        return Ok(HashSet::new());
    }
    let ids: Vec<String> = sqlx::query_scalar("SELECT id FROM categories")
        .fetch_all(&mut *db)
        .await?;
    let found = overrides_for(db, person).await?;
    let mut managed = HashSet::new();
    for id in ids {
        let overrides = found.get(&format!("category:{id}"));
        let id = stored_id(id)?;
        let layers: Vec<Layer> = overrides
            .into_iter()
            .map(|overrides| Layer {
                scope: Scope::Category(id.clone()),
                overrides,
            })
            .collect();
        if policy::resolve(person, &layers, None).has(Permission::ManageChannels) {
            managed.insert(id);
        }
    }
    Ok(managed)
}

/// Every channel and conversation that the user sees, with their rights there.
/// Sorted by ID. Two queries, however many channels there are.
pub(super) async fn seen(
    db: &mut PgConnection,
    person: &Person,
) -> Result<Vec<(Place, Permissions)>> {
    if !person.active() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query_as::<_, (String, String, Option<String>, bool, bool, bool)>(
        "SELECT c.id, c.kind, c.category_id, c.private, c.archived, m.user_id IS NOT NULL
         FROM channels c
         LEFT JOIN channel_members m ON m.channel_id = c.id AND m.user_id = $1
         WHERE m.user_id IS NOT NULL OR NOT (c.private OR c.kind IN ('dm', 'group_dm'))",
    )
    .bind(person.user.as_str())
    .fetch_all(&mut *db)
    .await?;
    let found = overrides_for(db, person).await?;
    let mut seen = Vec::new();
    for (id, name, category, private, archived, joined) in rows {
        let place = Place {
            id: stored_id(id)?,
            kind: kind(&name)?,
            category: category.map(stored_id).transpose()?,
            private,
            archived,
            joined,
        }
        .to(person);
        let mut layers = Vec::with_capacity(2);
        if let Some(id) = &place.category
            && let Some(overrides) = found.get(&format!("category:{id}"))
        {
            let scope = Scope::Category(id.clone());
            layers.push(Layer { scope, overrides });
        }
        if let Some(overrides) = found.get(&format!("channel:{}", place.id)) {
            let scope = Scope::Channel(place.id.clone());
            layers.push(Layer { scope, overrides });
        }
        let permissions = policy::resolve(person, &layers, Some(&place.id));
        if place.shows(permissions) {
            seen.push((place, permissions));
        }
    }
    seen.sort_by(|a, b| a.0.id.cmp(&b.0.id));
    Ok(seen)
}

/// Every channel and conversation that the user sees, with their rights there.
/// They can't read the messages of each one, see [`readable_channels`].
#[allow(dead_code)] // For notifications and unread counts.
pub(crate) async fn visible_channels(
    db: &mut PgConnection,
    user: &Id,
    now: i64,
) -> Result<Vec<(Id, Permissions)>> {
    let person = person(db, user, now).await?;
    let seen = seen(db, &person).await?;
    Ok(seen
        .into_iter()
        .map(|(place, permissions)| (place.id, permissions))
        .collect())
}

/// Where the user can read messages. This is the scope of a search.
#[allow(dead_code)] // For search.
pub(crate) async fn readable_channels(
    db: &mut PgConnection,
    user: &Id,
    now: i64,
) -> Result<Vec<Id>> {
    let person = person(db, user, now).await?;
    let read = read(db, &person).await?;
    Ok(read.into_iter().map(|place| place.id).collect())
}

async fn read(db: &mut PgConnection, person: &Person) -> Result<Vec<Place>> {
    let mut seen = seen(db, person).await?;
    seen.retain(|(place, permissions)| place.reads(*permissions));
    Ok(seen.into_iter().map(|(place, _)| place).collect())
}

/// What it means in a channel that a bot has a right which somebody else doesn't have there.
#[derive(Clone, Copy)]
enum InChannel {
    /// It opens something: what is there, or what is said.
    Shows,
    /// It decides about what others made or do there.
    Decides,
    /// It only adds something, in the bot's name.
    Adds,
    /// Nothing, because the server asks for it in the whole workspace, or because no bot can
    /// have it. There nobody gives a bot more than they hold.
    Nothing,
}

/// There is no arm for the rest, so that whoever adds a right decides this too. The README of
/// bots says it for people.
const fn in_channel(permission: Permission) -> InChannel {
    use Permission as P;
    match permission {
        P::ViewChannel | P::ReadHistory | P::Connect | P::ViewScheduledCalls => InChannel::Shows,
        // It lists and opens the files that were deleted there.
        P::ManageMessages => InChannel::Shows,
        P::ManageChannels | P::PinMessages | P::MuteMembers | P::MoveMembers | P::ModerateAudio => {
            InChannel::Decides
        }
        P::SendMessages
        | P::SendInThreads
        | P::CreateThreads
        | P::AttachFiles
        | P::AddReactions
        | P::MentionEveryone
        | P::Speak
        | P::Stream
        | P::UseVideo => InChannel::Adds,
        P::ManageRoles
        | P::ManageWorkspace
        | P::ViewAuditLog
        | P::CreateInvites
        | P::ManageEmoji
        | P::Kick
        | P::Ban
        | P::Timeout
        | P::ChangeOwnNickname
        | P::ManageNicknames
        | P::EmbedLinks
        | P::Administrator
        | P::DeafenMembers
        | P::ViewKanban
        | P::EditKanban
        | P::CommentKanban
        | P::ManageKanban
        | P::ViewNotes
        | P::CreateNotes
        | P::EditNotes
        | P::DeleteNotes
        | P::ManageNotes
        | P::DeleteInvites
        | P::ManageBots
        | P::ManageWebhooks
        | P::StartTranscription
        | P::ViewTranscripts
        | P::ManageTranscription
        | P::CreateGuestLinks
        | P::ManageGuestAccess
        | P::ScheduleCalls
        | P::ManageScheduledCalls => InChannel::Nothing,
    }
}

const fn all_that(wanted: InChannel) -> Permissions {
    let mut found = Permissions::NONE;
    let mut i = 0;
    while i < Permission::ALL.len() {
        let permission = Permission::ALL[i];
        if in_channel(permission) as u8 == wanted as u8 {
            found = found.with(Permissions::of(&[permission]));
        }
        i += 1;
    }
    found
}

/// Rights that open something in a channel.
pub(crate) const SHOWS: Permissions = all_that(InChannel::Shows);
/// Everything that a bot mustn't have in a channel where whoever holds it doesn't.
const COMPARED: Permissions = SHOWS.with(all_that(InChannel::Decides));
/// What lets somebody into a channel, its messages and its calls at all.
pub(crate) const ENTERS: Permissions = Permissions::of(&[
    Permission::ViewChannel,
    Permission::ReadHistory,
    Permission::Connect,
]);

/// Administrators may give anybody each of these, also `ModerateAudio`, which they don't hold
/// themselves until a role names it. So a bot gets no further than they do.
fn compared(permissions: Permissions) -> Permissions {
    let held = match permissions.contains(Permission::Administrator) {
        true => permissions.with(Permissions::KNOWN),
        false => permissions,
    };
    held.both(COMPARED)
}

pub(crate) enum At {
    Channel(Id),
    Conversation(Id),
    /// Only `ManageChannels` counts there by itself.
    Category(Id),
}

/// A place where a bot gets further than somebody else.
pub(crate) struct Further {
    pub at: At,
    /// What only the bot may do there.
    pub more: Permissions,
}

/// A bot beside another account.
pub(crate) struct Compared {
    /// Whether the other one is a member. A timeout doesn't count, because it ends by itself.
    pub is_member: bool,
    /// What the bot was granted, and what the other one holds in the workspace.
    pub grants: Permissions,
    pub held: Permissions,
    pub further: Vec<Further>,
    /// The channels whose files the other one sees.
    pub seen: Vec<Id>,
}

/// Ask it before somebody gets to act as the bot, because they get wherever it does. A bot that
/// is switched off counts as if it were on.
pub(crate) async fn compare(
    db: &mut PgConnection,
    bot: &Id,
    other: &Id,
    now: i64,
) -> Result<Compared> {
    let them = person(&mut *db, other, now).await?;
    let mut account = person(&mut *db, bot, now).await?;
    let theirs: HashMap<Id, Permissions> = seen(&mut *db, &them)
        .await?
        .into_iter()
        .map(|(place, permissions)| (place.id, compared(permissions)))
        .collect();
    let grants = account.bot.as_ref().map(|bot| bot.grants);
    account.member = grants.is_some();
    account.banned = false;
    let grants = grants.unwrap_or(Permissions::NONE);
    let mut further: Vec<Further> = seen(&mut *db, &account)
        .await?
        .into_iter()
        .filter_map(|(place, permissions)| {
            let own = compared(permissions);
            let more = match theirs.get(&place.id) {
                Some(theirs) => own.without(*theirs),
                // The bot at least knows that it is there, what it is called and who is in it.
                None => own.with(Permissions::of(&[Permission::ViewChannel])),
            };
            let at = match place.kind.is_direct() {
                true => At::Conversation(place.id),
                false => At::Channel(place.id),
            };
            (!more.is_empty()).then_some(Further { at, more })
        })
        .collect();
    // A list of channels doesn't limit a bot here. Whoever deletes a category opens its channels
    // to those whom it kept out.
    if grants.has(Permission::ManageChannels) {
        let own = managed_categories(&mut *db, &account).await?;
        let known = managed_categories(db, &them).await?;
        further.extend(own.difference(&known).map(|category| Further {
            at: At::Category(category.clone()),
            more: Permissions::of(&[Permission::ManageChannels]),
        }));
    }
    let seen = theirs.into_iter();
    let seen = seen.filter(|(_, held)| held.contains(Permission::ViewChannel));
    Ok(Compared {
        is_member: them.active(),
        grants,
        held: policy::resolve(&them, &[], None),
        further,
        seen: seen.map(|(channel, _)| channel).collect(),
    })
}

/// Everyone who sees a channel, bots included. Not all of them can read it.
pub(crate) async fn viewers_of(db: &mut PgConnection, channel: &Id, now: i64) -> Result<Vec<Id>> {
    let audience = audience(db, channel, now).await?;
    Ok(audience.into_iter().map(|one| one.user).collect())
}

/// Everyone who can read a channel's messages, bots included. Send content to
/// nobody else.
#[allow(dead_code)] // For the fan-out of messages.
pub(crate) async fn readers_of(db: &mut PgConnection, channel: &Id, now: i64) -> Result<Vec<Id>> {
    let audience = audience(db, channel, now).await?;
    Ok(audience
        .into_iter()
        .filter_map(|one| one.reads.then_some(one.user))
        .collect())
}

async fn all_roles(db: &mut PgConnection) -> Result<HashMap<String, Held>> {
    let mut roles = HashMap::new();
    for (id, position, permissions) in
        sqlx::query_as::<_, (String, i32, i64)>("SELECT id, position, permissions FROM roles")
            .fetch_all(db)
            .await?
    {
        let held = Held {
            id: stored_id(id.clone())?,
            position,
            permissions: mask(permissions),
        };
        roles.insert(id, held);
    }
    Ok(roles)
}

/// Several people at once, with their rights in the workspace, by ID. Whoever
/// isn't a member now is left out. Two queries, however many people there are.
pub(crate) async fn members_among(
    db: &mut PgConnection,
    users: &[String],
    now: i64,
) -> Result<Vec<Member>> {
    if users.is_empty() {
        return Ok(Vec::new());
    }
    let roles = all_roles(db).await?;
    let rows = sqlx::query_as::<_, (String, bool, Option<i64>, Option<i64>, Vec<String>)>(
        "SELECT m.user_id, m.owner, m.bot_grants, m.timeout_until,
            ARRAY(SELECT role_id FROM member_roles r WHERE r.user_id = m.user_id)
         FROM members m JOIN users u ON u.id = m.user_id
         WHERE m.user_id = ANY($1) AND u.disabled_at IS NULL
         AND NOT EXISTS (SELECT 1 FROM bans b WHERE b.user_id = m.user_id
            AND (b.expires_at IS NULL OR b.expires_at > $2))
         ORDER BY m.user_id",
    )
    .bind(users)
    .bind(now)
    .fetch_all(db)
    .await?;
    let mut members = Vec::with_capacity(rows.len());
    for (user, owner, grants, timeout_until, held) in rows {
        let held = held.iter().map(String::as_str).chain([EVERYONE]);
        let person = Person {
            user: stored_id(user)?,
            member: true,
            owner,
            banned: false,
            timeout_until,
            roles: match grants {
                Some(_) => Vec::new(),
                None => held.filter_map(|id| roles.get(id).cloned()).collect(),
            },
            // The channels of a bot don't matter outside of channels.
            bot: grants.map(|grants| Bot {
                grants: mask(grants),
                channels: None,
            }),
        };
        let permissions = policy::resolve(&person, &[], None);
        members.push(Member {
            person,
            place: None,
            permissions,
            workspace: permissions,
        });
    }
    Ok(members)
}

/// Somebody who sees a channel, and what they may do there.
struct Viewer {
    user: Id,
    reads: bool,
    adds: bool,
}

/// Who sees a channel that isn't open to the whole workspace, by ID, and whether they may add
/// files. A timeout ends by itself, so it changes nothing here. `None` if everybody who joins
/// the workspace sees it.
pub(crate) async fn insiders_of(
    db: &mut PgConnection,
    channel: &Id,
    now: i64,
) -> Result<Option<Vec<(Id, bool)>>> {
    let nobody = Id::new("nobody").expect("a valid ID");
    if let Some(place) = place(db, channel, &nobody).await? {
        let layers = layers(db, &Scope::Channel(channel.clone()), Some(&place)).await?;
        let everyone = all_roles(db).await?.remove(EVERYONE);
        let newcomer = Person {
            user: nobody,
            member: true,
            owner: false,
            banned: false,
            timeout_until: None,
            roles: everyone.into_iter().collect(),
            bot: None,
        };
        let permissions = policy::resolve(&newcomer, &borrow(&layers), Some(channel));
        if place.shows(permissions) {
            return Ok(None);
        }
    }
    let audience = audience(db, channel, now).await?;
    let all = audience.into_iter().map(|one| (one.user, one.adds));
    Ok(Some(all.collect()))
}

/// Everyone who sees a channel, and whether they can read it. A missing channel
/// has nobody. The number of queries doesn't grow with the members.
async fn audience(db: &mut PgConnection, channel: &Id, now: i64) -> Result<Vec<Viewer>> {
    let nobody = Id::new("nobody").expect("a valid ID");
    let Some(place) = place(db, channel, &nobody).await? else {
        return Ok(Vec::new());
    };
    let layers = layers(db, &Scope::Channel(channel.clone()), Some(&place)).await?;
    let layers = borrow(&layers);
    let roles = all_roles(db).await?;
    let rows = sqlx::query_as::<_, (String, bool, Option<i64>, bool, bool, Vec<String>)>(
        "SELECT m.user_id, m.owner, m.bot_grants,
            m.bot_scoped AND NOT EXISTS (SELECT 1 FROM bot_channels b
                WHERE b.user_id = m.user_id AND b.channel_id = $1),
            c.user_id IS NOT NULL,
            ARRAY(SELECT role_id FROM member_roles r WHERE r.user_id = m.user_id)
         FROM members m JOIN users u ON u.id = m.user_id
         LEFT JOIN channel_members c ON c.channel_id = $1 AND c.user_id = m.user_id
         WHERE u.disabled_at IS NULL AND (c.user_id IS NOT NULL OR NOT $2)
         AND NOT EXISTS (SELECT 1 FROM bans b WHERE b.user_id = m.user_id
            AND (b.expires_at IS NULL OR b.expires_at > $3))
         ORDER BY m.user_id",
    )
    .bind(channel.as_str())
    .bind(place.private || place.kind.is_direct())
    .bind(now)
    .fetch_all(db)
    .await?;
    let mut audience = Vec::new();
    for (user, owner, grants, elsewhere, joined, held) in rows {
        let bot = grants.map(|grants| Bot {
            grants: mask(grants),
            channels: elsewhere.then(HashSet::new),
        });
        let held = held.iter().map(String::as_str).chain([EVERYONE]);
        let person = Person {
            user: stored_id(user)?,
            member: true,
            owner,
            banned: false,
            timeout_until: None,
            roles: match bot {
                Some(_) => Vec::new(),
                None => held.filter_map(|id| roles.get(id).cloned()).collect(),
            },
            bot,
        };
        let permissions = policy::resolve(&person, &layers, Some(channel));
        let place = Place {
            joined,
            ..place.clone()
        }
        .to(&person);
        if place.shows(permissions) {
            audience.push(Viewer {
                user: person.user,
                reads: place.reads(permissions),
                adds: permissions.has(Permission::AttachFiles),
            });
        }
    }
    Ok(audience)
}
