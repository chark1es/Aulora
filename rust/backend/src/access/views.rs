//! What clients see, built for one reader at a time.
use super::{
    Permission, Permissions, Scope, directs,
    policy::{self, Person},
    seal,
    settings::load,
    store::{self, Place, mask},
};
use crate::{Answer, Error, Result, State, View, stored_id};
use aulora_api::{
    Id,
    access::{
        Access, Addon, Category, Channel, ChannelMembers, Channels, Cursor, Directs, GetChannel,
        Me, MemberView, Page, Readers, Role, Section, SectionState, Settings, Workspace,
    },
};
use sqlx::PgConnection;
use std::collections::HashMap;

/// Rows on one page of a query.
pub(crate) const PAGE: i64 = 100;
/// Channels in a snapshot. With the longest names and topics they still fit
/// in one frame.
const CHANNELS: usize = 400;

pub(super) fn ids(ids: &[Id]) -> Vec<String> {
    ids.iter().map(|id| id.as_str().to_owned()).collect()
}

/// A cursor as two values for a row comparison.
pub(crate) fn position(cursor: Option<Cursor>) -> (Option<i64>, Option<String>) {
    cursor.map(|c| (c.at, c.id)).unzip()
}

/// Cuts off the row that was read to see whether there are more.
pub(crate) fn page<T>(mut items: Vec<T>, place: impl Fn(&T) -> (i64, String)) -> Page<T> {
    let more = items.len() > PAGE as usize;
    items.truncate(PAGE as usize);
    let next = items.last().filter(|_| more).map(|last| {
        let (at, id) = place(last);
        Cursor { at, id }
    });
    Page { items, next }
}

/// For lists that any member may read. A bot needs `ViewChannel` for them.
pub(crate) async fn browse(view: &mut View) -> Result<()> {
    let (user, now) = (view.caller.user.clone(), view.now);
    let member = store::look(view.db(), &user, &Scope::Workspace, now).await?;
    if member.is_bot() && !member.has(Permission::ViewChannel) {
        return Err(Error::denied());
    }
    Ok(())
}

pub(super) async fn workspace(db: &mut PgConnection) -> Result<Workspace> {
    let (id, name, description, icon_seed, logo) =
        sqlx::query_as::<_, (Option<String>, String, String, String, Option<String>)>(
            "SELECT id, name, description, icon_seed, logo FROM workspace",
        )
        .fetch_one(&mut *db)
        .await?;
    let owners: Vec<String> =
        sqlx::query_scalar("SELECT user_id FROM members WHERE owner ORDER BY joined_at, user_id")
            .fetch_all(&mut *db)
            .await?;
    let settings = load(db).await?;
    Ok(Workspace {
        id: stored_id(id.ok_or_else(Error::not_found)?)?,
        name,
        description,
        icon_seed,
        logo: logo.map(stored_id).transpose()?,
        owners: owners.into_iter().map(stored_id).collect::<Result<_>>()?,
        invite_only: settings.invite_only,
        voice_enabled: settings.voice_enabled,
        video_enabled: settings.video_enabled,
        screen_share_enabled: settings.screen_share_enabled,
        pip_video_enabled: settings.pip_video_enabled,
        video_reduction_enabled: settings.video_reduction_enabled,
        max_call_participants: settings.max_call_participants,
        addons: settings.addons,
    })
}

type RoleRow = (String, String, Option<String>, i32, i64, bool, bool);

/// Highest first.
pub(super) async fn roles(db: &mut PgConnection) -> Result<Vec<Role>> {
    sqlx::query_as::<_, RoleRow>(
        "SELECT id, name, color, position, permissions, hoisted, mentionable FROM roles
         ORDER BY position DESC, id",
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(
        |(id, name, color, position, permissions, hoisted, mentionable)| {
            Ok(Role {
                id: stored_id(id)?,
                name,
                color,
                position,
                permissions: mask(permissions),
                hoisted,
                mentionable,
            })
        },
    )
    .collect()
}

pub(super) async fn categories(db: &mut PgConnection) -> Result<Vec<Category>> {
    sqlx::query_as::<_, (String, String, i32)>(
        "SELECT id, name, position FROM categories ORDER BY position, id",
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|(id, name, position)| {
        Ok(Category {
            id: stored_id(id)?,
            name,
            position,
        })
    })
    .collect()
}

type MemberRow = (
    String,
    bool,
    bool,
    Option<String>,
    Vec<String>,
    i64,
    Option<i64>,
);

/// Those of `users` who are members, in the order they joined.
pub(crate) async fn members(db: &mut PgConnection, users: &[String]) -> Result<Vec<MemberView>> {
    sqlx::query_as::<_, MemberRow>(
        "SELECT m.user_id, m.owner, m.bot_grants IS NOT NULL, m.nickname,
            ARRAY(SELECT r.id FROM member_roles h JOIN roles r ON r.id = h.role_id
                WHERE h.user_id = m.user_id ORDER BY r.position DESC, r.id),
            m.joined_at, m.timeout_until
         FROM members m WHERE m.user_id = ANY($1) ORDER BY m.joined_at, m.user_id",
    )
    .bind(users)
    .fetch_all(db)
    .await?
    .into_iter()
    .map(
        |(user, owner, bot, nickname, roles, joined_at, timeout_until)| {
            Ok(MemberView {
                user: stored_id(user)?,
                owner,
                bot,
                nickname,
                roles: roles.into_iter().map(stored_id).collect::<Result<_>>()?,
                joined_at,
                timeout_until,
            })
        },
    )
    .collect()
}

/// Whether each section is there for this member and, if not, whose choice
/// that is.
fn sections(settings: &Settings, held: Permissions) -> Vec<(Section, SectionState)> {
    let state = |on: bool, any: &[Permission]| {
        if !on {
            SectionState::Disabled
        } else if any.is_empty() || any.iter().any(|permission| held.has(*permission)) {
            SectionState::Available
        } else {
            SectionState::NoAccess
        }
    };
    let on = |addon: Addon| settings.addons.contains(&addon);
    let meetings = on(Addon::ScheduledCalls) || on(Addon::GuestCalls) || on(Addon::Transcription);
    vec![
        (Section::Chat, SectionState::Available),
        (
            Section::Meetings,
            state(
                meetings,
                &[
                    Permission::ViewScheduledCalls,
                    Permission::ScheduleCalls,
                    Permission::ManageScheduledCalls,
                    Permission::ViewTranscripts,
                    Permission::ManageTranscription,
                    Permission::CreateGuestLinks,
                    Permission::ManageGuestAccess,
                ],
            ),
        ),
        (
            Section::Board,
            state(on(Addon::Kanban), &[Permission::ViewKanban]),
        ),
        (
            Section::Notes,
            state(on(Addon::Notes), &[Permission::ViewNotes]),
        ),
        (Section::Github, state(on(Addon::Github), &[])),
        (Section::Calendar, state(on(Addon::Calendar), &[])),
        (Section::Drive, state(on(Addon::Drive), &[])),
    ]
}

async fn me(db: &mut PgConnection, person: &Person, now: i64) -> Result<Option<Me>> {
    if !person.active() {
        return Ok(None);
    }
    let nickname = sqlx::query_scalar("SELECT nickname FROM members WHERE user_id = $1")
        .bind(person.user.as_str())
        .fetch_one(&mut *db)
        .await?;
    let settings = load(db).await?;
    let permissions = policy::resolve(person, &[], None);
    Ok(Some(Me {
        user: person.user.clone(),
        owner: person.owner,
        nickname,
        roles: person
            .roles
            .iter()
            .map(|role| role.id.clone())
            .filter(|id| !policy::is_everyone(id))
            .collect(),
        timeout_until: person.timeout_until.filter(|until| *until > now),
        permissions,
        sections: sections(&settings, permissions),
    }))
}

/// The reader's own rights and a page of their channels.
pub(super) async fn access(
    state: &State,
    db: &mut PgConnection,
    user: &Id,
    now: i64,
    after: Option<&Id>,
) -> Result<Access> {
    let person = store::person(db, user, now).await?;
    let me = me(db, &person, now).await?;
    let mut seen = store::seen(db, &person).await?;
    seen.retain(|(place, _)| {
        !place.kind.is_direct() && after.is_none_or(|after| place.id > *after)
    });
    let more = seen.len() > CHANNELS;
    seen.truncate(CHANNELS);
    Ok(Access {
        me,
        channels: channels(state, db, seen).await?,
        more,
    })
}

/// Name and topic as stored, position and people.
type Texts = (Option<String>, Option<String>, i32, Vec<String>);

/// Fills in what a reader may know about channels that they see.
pub(super) async fn channels(
    state: &State,
    db: &mut PgConnection,
    seen: Vec<(Place, Permissions)>,
) -> Result<Vec<Channel>> {
    if seen.is_empty() {
        return Ok(Vec::new());
    }
    let wanted: Vec<&str> = seen.iter().map(|(place, _)| place.id.as_str()).collect();
    let mut rows: HashMap<String, Texts> =
        sqlx::query_as::<_, (String, Option<String>, Option<String>, i32, Vec<String>)>(
            "SELECT c.id, c.name, c.topic, c.position,
                CASE WHEN c.dm_key IS NULL THEN '{}'
                ELSE ARRAY(SELECT user_id FROM channel_members m WHERE m.channel_id = c.id
                    -- Whom it was with, also after a bot has left.
                    UNION SELECT f.bot_id FROM bot_farewells f
                    WHERE f.channel_id = c.id AND c.kind = 'dm' ORDER BY 1) END
             FROM channels c WHERE c.id = ANY($1)",
        )
        .bind(wanted)
        .fetch_all(db)
        .await?
        .into_iter()
        .map(|(id, name, topic, position, people)| (id, (name, topic, position, people)))
        .collect();
    let mut channels = Vec::with_capacity(seen.len());
    for (place, permissions) in seen {
        let Some((name, topic, position, people)) = rows.remove(place.id.as_str()) else {
            continue;
        };
        channels.push(Channel {
            id: place.id,
            kind: place.kind,
            category: place.category,
            name: name.and_then(|text| seal::open(state, seal::NAME, &text)),
            topic: topic.and_then(|text| seal::open(state, seal::TOPIC, &text)),
            position,
            private: place.private,
            archived: place.archived,
            joined: place.joined,
            permissions,
            people: people.into_iter().map(stored_id).collect::<Result<_>>()?,
        });
    }
    Ok(channels)
}

/// One channel as the reader sees it, or `None` if they don't.
pub(super) async fn channel(
    state: &State,
    db: &mut PgConnection,
    user: &Id,
    channel: &Id,
    now: i64,
) -> Result<Option<Channel>> {
    let member = match store::look(db, user, &Scope::Channel(channel.clone()), now).await {
        Ok(member) => member,
        Err(e) if e.code() == aulora_api::Code::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let Some(place) = member.place else {
        return Ok(None);
    };
    let found = channels(state, db, vec![(place, member.permissions)]).await?;
    Ok(found.into_iter().next())
}

impl Answer for GetChannel {
    async fn run(self, view: &mut View) -> Result<Channel> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        channel(&state, view.db(), &user, &self.channel, now)
            .await?
            .ok_or_else(Error::not_found)
    }
}

impl Answer for Channels {
    async fn run(self, view: &mut View) -> Result<Access> {
        browse(view).await?;
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        access(&state, view.db(), &user, now, self.after.as_ref()).await
    }
}

impl Answer for Directs {
    async fn run(self, view: &mut View) -> Result<Page<Channel>> {
        browse(view).await?;
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let person = store::person(view.db(), &user, now).await?;
        let (at, id) = position(self.before);
        let rows = sqlx::query_as::<_, (String, i64)>(
            "SELECT m.channel_id, m.joined_at FROM channel_members m
             JOIN channels c ON c.id = m.channel_id
             WHERE m.user_id = $1 AND c.dm_key IS NOT NULL
             AND ($2::bigint IS NULL OR (m.joined_at, m.channel_id) < ($2, $3))
             ORDER BY m.joined_at DESC, m.channel_id DESC LIMIT $4",
        )
        .bind(user.as_str())
        .bind(at)
        .bind(id)
        .bind(PAGE + 1)
        .fetch_all(view.db())
        .await?;
        let rows = page(rows, |(id, at)| (*at, id.clone()));
        let wanted: Vec<String> = rows.items.into_iter().map(|(id, _)| id).collect();
        Ok(Page {
            items: directs::load(&state, view.db(), &person, &wanted).await?,
            next: rows.next,
        })
    }
}

impl Answer for ChannelMembers {
    async fn run(self, view: &mut View) -> Result<Page<Id>> {
        let (user, now) = (view.caller.user.clone(), view.now);
        let scope = Scope::Channel(self.channel.clone());
        store::look(view.db(), &user, &scope, now).await?;
        let (at, id) = position(self.before);
        let rows = sqlx::query_as::<_, (String, i64)>(
            "SELECT user_id, joined_at FROM channel_members WHERE channel_id = $1
             AND ($2::bigint IS NULL OR (joined_at, user_id) < ($2, $3))
             ORDER BY joined_at DESC, user_id DESC LIMIT $4",
        )
        .bind(self.channel.as_str())
        .bind(at)
        .bind(id)
        .bind(PAGE + 1)
        .fetch_all(view.db())
        .await?;
        let rows = page(rows, |(id, at)| (*at, id.clone()));
        let items = rows.items.into_iter().map(|(id, _)| stored_id(id));
        Ok(Page {
            items: items.collect::<Result<_>>()?,
            next: rows.next,
        })
    }
}

impl Answer for Readers {
    async fn run(self, view: &mut View) -> Result<Vec<Id>> {
        let (user, now) = (view.caller.user.clone(), view.now);
        let scope = Scope::Channel(self.channel.clone());
        store::look(view.db(), &user, &scope, now).await?;
        store::viewers_of(view.db(), &self.channel, now).await
    }
}
