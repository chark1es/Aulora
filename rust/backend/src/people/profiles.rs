//! Names, pictures and texts, and the lists that show them.
use super::{
    open,
    presence::{Columns, presence},
    profile_changed, seal,
};
use crate::{
    Answer, Ctx, Error, Handle, Result, State, View,
    access::{self, Permission, Scope},
    identity, stored_id,
};
use aulora_api::{
    Id,
    people::{
        After, Directory, DirectoryPage, GetProfile, MAX_BIO, MAX_LOOKUP, PeopleById, Person,
        Presence, Profile, RemoveAvatar, Section, SectionCount, Sections, SetBio, SetName, Status,
    },
};
use aulora_crypto::{Context, scope};
use sqlx::PgConnection;
use std::collections::{HashMap, HashSet};

const PAGE: usize = 100;
const MAX_SEARCH: usize = 100;

fn bio_context() -> Context {
    Context::new(scope::MEMBER_BIO)
}

/// Opens a command that changes what others see of the caller. Someone in a
/// timeout can't.
async fn show(ctx: &mut Ctx) -> Result<Id> {
    let (user, now) = (ctx.user()?, ctx.now);
    let member = access::enter(ctx.db(), &user, &Scope::Workspace, now).await?;
    access::participates(&member, now)?;
    Ok(user)
}

impl Handle for SetName {
    /// The same right as for a nickname. Otherwise this would be the way around it.
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        let permission = Permission::ChangeOwnNickname;
        access::require(ctx.db(), &user, permission, &Scope::Workspace, now).await?;
        identity::rename(ctx, &user, &self.name).await?;
        profile_changed(ctx, &user);
        Ok(())
    }
}

impl Handle for SetBio {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let user = show(ctx).await?;
        let sealed = access::maybe(Some(&self.bio), "The bio", MAX_BIO, true)?
            .map(|bio| seal(&ctx.state, &bio_context(), &bio))
            .transpose()?;
        sqlx::query(
            "INSERT INTO profiles (user_id, bio) VALUES ($1, $2)
             ON CONFLICT (user_id) DO UPDATE SET bio = $2",
        )
        .bind(user.as_str())
        .bind(sealed)
        .execute(ctx.db())
        .await?;
        profile_changed(ctx, &user);
        Ok(())
    }
}

impl Handle for RemoveAvatar {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        set_avatar(ctx, None).await
    }
}

/// Sets or removes the caller's picture. Files calls this after it has checked
/// that the file is an image, small enough and the caller's own. A file that no
/// profile shows any more, see [`is_avatar`], can then be deleted.
pub(crate) async fn set_avatar(ctx: &mut Ctx, file: Option<&Id>) -> Result<()> {
    let user = show(ctx).await?;
    sqlx::query(
        "INSERT INTO profiles (user_id, avatar) VALUES ($1, $2)
         ON CONFLICT (user_id) DO UPDATE SET avatar = $2",
    )
    .bind(user.as_str())
    .bind(file.map(Id::as_str))
    .execute(ctx.db())
    .await?;
    profile_changed(ctx, &user);
    Ok(())
}

/// Whether a file is somebody's picture. Every member may then download it.
#[allow(dead_code)] // For files.
pub(crate) async fn is_avatar(db: &mut PgConnection, file: &Id) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM profiles WHERE avatar = $1)")
            .bind(file.as_str())
            .fetch_one(db)
            .await?,
    )
}

/// The name that people see for a bot. The bots package has checked it.
pub(crate) async fn set_bot_name(ctx: &mut Ctx, bot: &Id, name: &str) -> Result<()> {
    store_bot_name(ctx.db(), bot.as_str(), name).await?;
    profile_changed(ctx, bot);
    Ok(())
}

/// The same for the import, which tells nobody.
pub(crate) async fn store_bot_name(db: &mut PgConnection, bot: &str, name: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO profiles (user_id, bot_name) VALUES ($1, $2)
         ON CONFLICT (user_id) DO UPDATE SET bot_name = $2",
    )
    .bind(bot)
    .bind(name)
    .execute(db)
    .await?;
    Ok(())
}

type Row = (
    String,
    Option<String>,
    Option<String>,
    String,
    Option<String>,
    Option<i64>,
    i64,
);

/// These people in this order. Unknown IDs are left out. The presence of someone
/// who isn't a member isn't told.
pub(super) async fn persons(
    state: &State,
    db: &mut PgConnection,
    users: &[String],
    now: i64,
) -> Result<Vec<Person>> {
    let mut members: HashMap<Id, _> = access::member_views(db, users)
        .await?
        .into_iter()
        .map(|member| (member.user.clone(), member))
        .collect();
    let rows = sqlx::query_as::<_, Row>(
        "SELECT u.id, coalesce(a.name, p.bot_name), p.avatar, coalesce(s.status, 'offline'),
            s.text, s.text_until, coalesce(s.version, 0)
         FROM unnest($1::text[]) WITH ORDINALITY AS w(id, place) JOIN users u ON u.id = w.id
         LEFT JOIN accounts a ON a.user_id = u.id
         LEFT JOIN profiles p ON p.user_id = u.id
         LEFT JOIN presence s ON s.user_id = u.id ORDER BY w.place",
    )
    .bind(users)
    .fetch_all(db)
    .await?;
    rows.into_iter()
        .map(|(id, name, avatar, status, text, until, version)| {
            let user = stored_id(id)?;
            let member = members.remove(&user);
            let columns: Columns = (status, text, until, version);
            Ok(Person {
                presence: match member {
                    Some(_) => presence(state, user.clone(), columns, now)?,
                    None => Presence {
                        user: user.clone(),
                        status: Status::Offline,
                        text: None,
                        version: 0,
                    },
                },
                user,
                name,
                avatar: avatar.map(stored_id).transpose()?,
                member,
            })
        })
        .collect()
}

impl Answer for GetProfile {
    async fn run(self, view: &mut View) -> Result<Profile> {
        access::browse(view).await?;
        let (state, now) = (view.state.clone(), view.now);
        let person = persons(&state, view.db(), &[self.user.to_string()], now)
            .await?
            .pop()
            .filter(|person| person.member.is_some())
            .ok_or_else(Error::not_found)?;
        let (bio, last, connected) = sqlx::query_as::<_, (Option<String>, Option<i64>, bool)>(
            "SELECT (SELECT bio FROM profiles WHERE user_id = $1),
                (SELECT last_online_at FROM presence WHERE user_id = $1),
                EXISTS (SELECT 1 FROM presence_connections c JOIN presence p USING (user_id)
                    WHERE c.user_id = $1 AND p.choice <> 'invisible')",
        )
        .bind(self.user.as_str())
        .fetch_one(view.db())
        .await?;
        Ok(Profile {
            person,
            bio: bio.and_then(|sealed| open(&state, &bio_context(), "bio", &sealed)),
            last_online_at: if connected { Some(now) } else { last },
        })
    }
}

impl Answer for PeopleById {
    async fn run(self, view: &mut View) -> Result<Vec<Person>> {
        access::browse(view).await?;
        if self.users.len() > MAX_LOOKUP {
            return Err(Error::invalid("Ask for fewer people at once."));
        }
        let (state, caller, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let member = access::look(view.db(), &caller, &Scope::Workspace, now).await?;
        // Their lists name people who have left.
        let everyone = member.has(Permission::Ban) || member.has(Permission::ViewAuditLog);
        let mut asked = HashSet::new();
        let users: Vec<String> = self
            .users
            .iter()
            .filter(|user| asked.insert(*user))
            .map(Id::to_string)
            .collect();
        let mut people = persons(&state, view.db(), &users, now).await?;
        people.retain(|person| everyone || person.member.is_some());
        Ok(people)
    }
}

/// Every member with the section that they are in, in front of a query.
macro_rules! listed {
    ($query:literal) => {
        concat!(
            "WITH listed AS (
                SELECT m.user_id, lower(coalesce(m.nickname, '')) AS nickname,
                    lower(coalesce(a.name, p.bot_name, '')) AS name,
                    lower(coalesce(m.nickname, a.name, p.bot_name, '')) AS label,
                    coalesce(s.status, 'offline') <> 'offline' AS online,
                    (SELECT r.id FROM member_roles h JOIN roles r ON r.id = h.role_id
                        WHERE h.user_id = m.user_id AND r.hoisted
                        ORDER BY r.position DESC, r.id LIMIT 1) AS role
                FROM members m JOIN users u ON u.id = m.user_id AND u.disabled_at IS NULL
                LEFT JOIN accounts a ON a.user_id = m.user_id
                LEFT JOIN profiles p ON p.user_id = m.user_id
                LEFT JOIN presence s ON s.user_id = m.user_id) ",
            $query
        )
    };
}

impl Answer for Directory {
    async fn run(self, view: &mut View) -> Result<DirectoryPage> {
        access::browse(view).await?;
        let search = access::maybe(self.search.as_deref(), "The search", MAX_SEARCH, false)?;
        let (section, role) = match &self.section {
            Section::All => ("all", None),
            Section::Role(role) => ("role", Some(role.as_str())),
            Section::Online => ("online", None),
            Section::Offline => ("offline", None),
        };
        let (label, user) = self.after.map(|at| (at.label, at.user.to_string())).unzip();
        let mut rows = sqlx::query_as::<_, (String, String)>(listed!(
            "SELECT user_id, label FROM listed WHERE CASE $1
                WHEN 'all' THEN true WHEN 'role' THEN online AND role = $2
                WHEN 'online' THEN online AND role IS NULL ELSE NOT online END
             AND ($3::text IS NULL OR strpos(nickname, lower($3)) > 0
                OR strpos(name, lower($3)) > 0)
             AND ($4::text IS NULL OR (label, user_id) > ($4, $5))
             ORDER BY label, user_id LIMIT $6"
        ))
        .bind(section)
        .bind(role)
        .bind(search)
        .bind(label)
        .bind(user)
        .bind(PAGE as i64 + 1)
        .fetch_all(view.db())
        .await?;
        let more = rows.len() > PAGE;
        rows.truncate(PAGE);
        let next = match rows.last().filter(|_| more) {
            Some((user, label)) => Some(After {
                label: label.clone(),
                user: stored_id(user.clone())?,
            }),
            None => None,
        };
        let users: Vec<String> = rows.into_iter().map(|(user, _)| user).collect();
        let (state, now) = (view.state.clone(), view.now);
        Ok(DirectoryPage {
            items: persons(&state, view.db(), &users, now).await?,
            next,
        })
    }
}

impl Answer for Sections {
    async fn run(self, view: &mut View) -> Result<Vec<SectionCount>> {
        access::browse(view).await?;
        let rows = sqlx::query_as::<_, (bool, Option<String>, i64)>(listed!(
            "SELECT l.online, r.id, count(*) FROM listed l
             LEFT JOIN roles r ON r.id = l.role AND l.online
             GROUP BY l.online, r.id, r.position
             ORDER BY l.online DESC, r.position DESC NULLS LAST, r.id"
        ))
        .fetch_all(view.db())
        .await?;
        rows.into_iter()
            .map(|(online, role, count)| {
                let section = match role {
                    Some(role) => Section::Role(stored_id(role)?),
                    None if online => Section::Online,
                    None => Section::Offline,
                };
                Ok(SectionCount { section, count })
            })
            .collect()
    }
}
