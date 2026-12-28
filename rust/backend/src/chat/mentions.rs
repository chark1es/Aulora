//! Whom and what a message names.
use super::broadcast;
use crate::{
    Ctx, Error, Result,
    access::{Member, Permission, readers_of, visible_channels},
    limit,
};
use aulora_api::{Code, Id, chat::Mentions};
use std::collections::{BTreeSet, HashSet};

/// Of each kind in one message. A role counts once, however many hold it.
const MAX_NAMED: usize = 500;

/// What is left of the author's wishes.
#[derive(Default)]
pub(super) struct Named {
    /// As the message shows it.
    pub shown: Mentions,
    /// Everyone who is told, roles included and the author left out.
    pub people: Vec<String>,
}

pub(super) fn names(ids: &[Id]) -> Vec<String> {
    ids.iter().map(|id| id.to_string()).collect()
}

/// Keeps the first of each, in order, if it is among the known ones.
fn keep(wanted: Vec<Id>, known: &HashSet<String>) -> Vec<Id> {
    let mut seen = HashSet::new();
    wanted
        .into_iter()
        .filter(|id| known.contains(id.as_str()) && seen.insert(id.clone()))
        .collect()
}

/// Who may call everybody, and only in the channel itself: not in a thread, and
/// not in a conversation. Whoever may do it can write the words three times a
/// minute, wherever they stand.
async fn broadcast(
    ctx: &mut Ctx,
    author: &Member,
    body: &str,
    in_thread: bool,
    wanted: &Mentions,
) -> Result<(bool, bool)> {
    let direct = author.channel_kind().is_some_and(|kind| kind.is_direct());
    if direct || !author.has(Permission::MentionEveryone) {
        return Ok((false, false));
    }
    let said = broadcast::find(body);
    if said.everyone || said.here {
        let (now, key) = (ctx.now, format!("chat.everyone:{}", author.user()));
        let taken = limit::take(ctx.db(), now, &key, 3, 3).await;
        taken.map_err(|error| match error {
            Error::Failure(mut failure) if failure.code == Code::RateLimited => {
                failure.message =
                    "You're mentioning everyone too often. Try again in a minute.".into();
                Error::Failure(failure)
            }
            other => other,
        })?;
    }
    Ok((
        !in_thread && wanted.everyone && said.everyone,
        !in_thread && wanted.here && said.here,
    ))
}

/// Drops whom and what the author can't name. A mention that leads nowhere is
/// no error, because the text still says what it says. That is also why nobody
/// learns from it whether something hidden exists.
pub(super) async fn resolve(
    ctx: &mut Ctx,
    author: &Member,
    channel: &Id,
    body: &str,
    in_thread: bool,
    wanted: Mentions,
) -> Result<Named> {
    for list in [
        &wanted.users,
        &wanted.roles,
        &wanted.channels,
        &wanted.categories,
    ] {
        if list.len() > MAX_NAMED {
            return Err(Error::invalid("That message mentions too many at once."));
        }
    }
    let (everyone, here) = broadcast(ctx, author, body, in_thread, &wanted).await?;
    let now = ctx.now;
    let mut people = BTreeSet::new();
    let mut users = Vec::new();
    if !wanted.users.is_empty() {
        let members: Vec<String> =
            sqlx::query_scalar("SELECT user_id FROM members WHERE user_id = ANY($1)")
                .bind(names(&wanted.users))
                .fetch_all(ctx.db())
                .await?;
        users = keep(wanted.users, &members.into_iter().collect());
        people.extend(names(&users));
    }
    let mut roles = Vec::new();
    if !wanted.roles.is_empty() {
        let open: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM roles WHERE id = ANY($1) AND mentionable AND id <> 'everyone'",
        )
        .bind(names(&wanted.roles))
        .fetch_all(ctx.db())
        .await?;
        roles = keep(wanted.roles, &open.into_iter().collect());
        let holders: Vec<String> =
            sqlx::query_scalar("SELECT DISTINCT user_id FROM member_roles WHERE role_id = ANY($1)")
                .bind(names(&roles))
                .fetch_all(ctx.db())
                .await?;
        if !holders.is_empty() {
            let readers = readers_of(ctx.db(), channel, now).await?;
            let readers: HashSet<String> = names(&readers).into_iter().collect();
            people.extend(holders.into_iter().filter(|user| readers.contains(user)));
        }
    }
    let (channels, categories) =
        places(ctx, author.user(), wanted.channels, wanted.categories).await?;
    people.remove(author.user().as_str());
    Ok(Named {
        shown: Mentions {
            users,
            roles,
            channels,
            categories,
            everyone,
            here,
        },
        people: people.into_iter().collect(),
    })
}

/// The channels that the author sees, and the categories in which they see
/// every channel.
async fn places(
    ctx: &mut Ctx,
    author: &Id,
    channels: Vec<Id>,
    categories: Vec<Id>,
) -> Result<(Vec<Id>, Vec<Id>)> {
    if channels.is_empty() && categories.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let now = ctx.now;
    let seen: Vec<Id> = visible_channels(ctx.db(), author, now)
        .await?
        .into_iter()
        .filter(|(_, permissions)| permissions.has(Permission::ViewChannel))
        .map(|(channel, _)| channel)
        .collect();
    let seen = names(&seen);
    let whole: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM categories k WHERE id = ANY($1) AND NOT EXISTS (
            SELECT 1 FROM channels c WHERE c.category_id = k.id AND c.id <> ALL($2))",
    )
    .bind(names(&categories))
    .bind(&seen)
    .fetch_all(ctx.db())
    .await?;
    Ok((
        keep(channels, &seen.into_iter().collect()),
        keep(categories, &whole.into_iter().collect()),
    ))
}
