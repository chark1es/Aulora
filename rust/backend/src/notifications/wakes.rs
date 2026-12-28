//! Who hears about a notice, and why.
use super::{
    preferences::wishes,
    spread::{Stored, kind_name, parse_kind},
};
use crate::{
    Answer, Error, Result, View,
    access::{self, Permission, Scope},
    board,
    chat::followers,
    connections, github,
    people::{Standing, standings},
    stored_id,
};
use aulora_api::{
    Id,
    notifications::{self as api, Effective, GetWake, Level, NoticeKind, Woken},
};
use sqlx::PgConnection;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reason {
    Message,
    Mention,
    Everyone,
    Here,
    Call,
}

impl Reason {
    pub fn name(self) -> &'static str {
        match self {
            Self::Message => "message",
            Self::Mention => "mention",
            Self::Everyone => "everyone",
            Self::Here => "here",
            Self::Call => "call",
        }
    }
    pub fn parse(name: &str) -> Result<Self> {
        [
            Self::Message,
            Self::Mention,
            Self::Everyone,
            Self::Here,
            Self::Call,
        ]
        .into_iter()
        .find(|reason| reason.name() == name)
        .ok_or_else(|| Error::Internal(anyhow::anyhow!("a stored reason is unknown")))
    }
    /// `direct` is for a message in a conversation, outside of its threads.
    fn wire(self, kind: NoticeKind, direct: bool) -> api::Reason {
        match self {
            // Nobody is in a channel here. They follow the card.
            Self::Message if kind == NoticeKind::Card => api::Reason::Follow,
            Self::Message => api::Reason::unnamed(direct, false),
            Self::Mention => api::Reason::Mention,
            Self::Everyone | Self::Here => api::Reason::Broadcast,
            Self::Call => api::Reason::Call,
        }
    }
}

pub(super) struct Candidate {
    pub user: String,
    pub reason: Reason,
    /// Whose preferences apply.
    pub place: Option<Id>,
}

/// The next people with a device whom the notice may concern, by ID. A short
/// page is the last one.
pub(super) async fn page(
    db: &mut PgConnection,
    notice: &Stored,
    limit: i64,
) -> Result<Vec<Candidate>> {
    let to = &notice.audience;
    let mut targets: Vec<String> = to.channels.iter().map(Id::to_string).collect();
    if !to.categories.is_empty() {
        let categories: Vec<&str> = to.categories.iter().map(Id::as_str).collect();
        let more: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM channels WHERE category_id = ANY($1) ORDER BY position, id",
        )
        .bind(categories)
        .fetch_all(&mut *db)
        .await?;
        targets.extend(more);
    }
    let source = notice.channel.as_ref().map(Id::to_string);
    let mut joined = targets.clone();
    if to.members {
        joined.extend(source.clone());
    }
    let people: Vec<String> = to.people.iter().map(Id::to_string).collect();
    let mut concerned = people.clone();
    concerned.extend(to.followers.iter().map(Id::to_string));
    let users: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT d.user_id FROM devices d
         WHERE d.kind IS NOT NULL AND d.session_id IS NOT NULL
         AND ($1::text IS NULL OR d.user_id > $1) AND d.user_id IS DISTINCT FROM $2
         AND ($3 OR d.user_id = ANY($4) OR EXISTS (SELECT 1 FROM channel_members m
            WHERE m.user_id = d.user_id AND m.channel_id = ANY($5))
            -- Whoever follows the thread doesn't have to be in its channel.
            OR EXISTS (SELECT 1 FROM thread_participants t
            WHERE t.user_id = d.user_id AND t.thread_id = $7 AND t.following))
         ORDER BY d.user_id LIMIT $6",
    )
    .bind(&notice.reached)
    .bind(&notice.sender)
    .bind(to.everyone || to.here)
    .bind(&concerned)
    .bind(&joined)
    .bind(limit)
    .bind(to.thread.as_ref().map(Id::as_str))
    .fetch_all(&mut *db)
    .await?;
    let mut inside: HashMap<String, HashSet<String>> = HashMap::new();
    let mut asked = targets.clone();
    asked.extend(source.clone());
    for (user, channel) in sqlx::query_as::<_, (String, String)>(
        "SELECT user_id, channel_id FROM channel_members
         WHERE user_id = ANY($1) AND channel_id = ANY($2)",
    )
    .bind(&users)
    .bind(&asked)
    .fetch_all(db)
    .await?
    {
        inside.entry(user).or_default().insert(channel);
    }
    let named: HashSet<&String> = people.iter().collect();
    users
        .into_iter()
        .map(|user| {
            let channels = inside.remove(&user).unwrap_or_default();
            let in_source = source.as_ref().is_some_and(|id| channels.contains(id));
            let target = targets.iter().find(|id| channels.contains(*id));
            let reason = if notice.kind == NoticeKind::Ring {
                Reason::Call
            } else if named.contains(&user) || target.is_some() {
                Reason::Mention
            } else if to.everyone {
                Reason::Everyone
            } else if to.here {
                Reason::Here
            } else {
                Reason::Message
            };
            // As in 1.x: whoever is only in a mentioned channel hears of it by
            // the preferences that they set there.
            let elsewhere = target.filter(|_| !in_source && !named.contains(&user));
            Ok(Candidate {
                user,
                reason,
                place: match elsewhere {
                    Some(id) => Some(stored_id(id.clone())?),
                    None => notice.channel.clone(),
                },
            })
        })
        .collect()
}

pub(super) struct Reached {
    pub reason: Reason,
    pub place: Option<Id>,
}

/// Whether someone may see at this moment what the notice is about.
async fn sees(
    db: &mut PgConnection,
    user: &Id,
    kind: NoticeKind,
    subject: &Id,
    channel: Option<&Id>,
    now: i64,
) -> Result<bool> {
    let scope = channel.map_or(Scope::Workspace, |id| Scope::Channel(id.clone()));
    let answer = match kind {
        NoticeKind::Message => access::allowed(db, user, Permission::ReadHistory, &scope, now)
            .await
            .map(drop),
        // The board may be private, or the card gone.
        NoticeKind::Card => board::may_see_card(db, user, subject, now).await,
        _ => access::look(db, user, &scope, now).await.map(drop),
    };
    if answer.is_ok() {
        // Done, or connected again, and then there is nothing to say any more.
        match kind {
            NoticeKind::Review => return github::still_waiting(db, user, subject).await,
            NoticeKind::Connection => return connections::is_lost(db, user, subject).await,
            _ => {}
        }
    }
    match answer {
        Ok(()) => Ok(true),
        Err(Error::Failure(_)) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Whose devices should be woken.
#[derive(Default)]
pub(super) struct Wanted {
    pub now: HashSet<String>,
    /// Only that they seem to be at a device keeps it back. The value says whether it names
    /// them or is only for them.
    pub there: HashMap<String, bool>,
}

/// Those of these people who have seen what the notice is about since, on any device.
async fn seen(
    db: &mut PgConnection,
    notice: &Stored,
    users: &HashSet<String>,
) -> Result<HashSet<String>> {
    // Whoever answers a call, or lets it be, ends its ringing.
    if users.is_empty() || notice.kind == NoticeKind::Ring {
        return Ok(HashSet::new());
    }
    let users: Vec<&str> = users.iter().map(String::as_str).collect();
    let seen: Vec<String> = match notice.kind {
        NoticeKind::Message => {
            sqlx::query_scalar(
                "SELECT r.user_id FROM messages m JOIN read_states r
                    ON r.channel_id = m.channel_id AND r.seq >= m.seq
                 WHERE m.id = $1 AND m.thread_id IS NULL AND r.user_id = ANY($2)
                 UNION ALL
                 SELECT p.user_id FROM messages m JOIN thread_participants p
                    ON p.thread_id = m.thread_id AND p.seen_seq >= m.seq
                 WHERE m.id = $1 AND p.user_id = ANY($2)",
            )
            .bind(notice.subject.as_str())
            .bind(users)
            .fetch_all(db)
            .await?
        }
        // What was seen before is about something older.
        kind => {
            sqlx::query_scalar(
                "SELECT user_id FROM for_you WHERE subject = $1 AND user_id = ANY($2)
                 AND kind = $3 AND seen_at >= $4",
            )
            .bind(notice.subject.as_str())
            .bind(users)
            .bind(kind_name(kind))
            .bind(notice.created_at)
            .fetch_all(db)
            .await?
        }
    };
    Ok(seen.into_iter().collect())
}

/// Decides for each of these people at this moment.
pub(super) async fn wanted(
    db: &mut PgConnection,
    notice: &Stored,
    people: &HashMap<String, Reached>,
    now: i64,
) -> Result<Wanted> {
    let users: Vec<String> = people.keys().cloned().collect();
    let places: Vec<String> = people
        .values()
        .filter_map(|reached| reached.place.as_ref().map(Id::to_string))
        .collect();
    let standings = standings(db, &users, now).await?;
    let mut wishes = wishes(db, &users, &places).await?;
    let to = &notice.audience;
    let follow = match &to.thread {
        Some(thread) => followers(db, thread, &users).await?,
        None => HashMap::new(),
    };
    let direct = match &notice.channel {
        Some(channel) if notice.kind == NoticeKind::Message && to.thread.is_none() => {
            is_direct(db, channel).await?
        }
        _ => false,
    };
    let mut wanted = Wanted::default();
    for (name, reached) in people {
        let user = stored_id(name.clone())?;
        let standing = standings.get(&user).copied().unwrap_or_default();
        let own = wishes.remove(&user).unwrap_or_default();
        let place = reached.place.as_ref().and_then(|id| own.places.get(id));
        let reason = reached.reason.wire(notice.kind, direct);
        let unwanted = match notice.kind {
            NoticeKind::Review => own.no_reviews,
            NoticeKind::Connection => own.no_connections,
            _ => false,
        };
        let named = to.people.contains(&user);
        // What they chose for this channel, and not what applies there by itself.
        let all = place.is_some_and(|place| place.level == Some(Level::All));
        let follows = follow.get(name).copied();
        let elsewhere = to.thread.is_some() && !concerns(reached.reason, follows, named, all);
        let silent = notice.withdrawn.contains(name)
            || unwanted
            || elsewhere
            || !Effective::of(&own.workspace, place, now).wants(reason)
            || (standing.dnd && own.dnd.silences(reason));
        if silent {
            continue;
        }
        if !hears(reached.reason, standing) {
            let gone = Standing {
                at_device: false,
                ..standing
            };
            if hears(reached.reason, gone) {
                let is_meant = matches!(reason, api::Reason::Mention | api::Reason::Direct);
                wanted.there.insert(name.clone(), is_meant);
            }
            continue;
        }
        let (kind, channel) = (notice.kind, notice.channel.as_ref());
        if sees(db, &user, kind, &notice.subject, channel, now).await? {
            wanted.now.insert(name.clone());
        }
    }
    let seen = seen(db, notice, &wanted.now).await?;
    wanted.now.retain(|user| !seen.contains(user));
    Ok(wanted)
}

/// Whether this is a conversation, with one person or with a group.
async fn is_direct(db: &mut PgConnection, channel: &Id) -> Result<bool> {
    let found: Option<bool> =
        sqlx::query_scalar("SELECT kind IN ('dm', 'group_dm') FROM channels WHERE id = $1")
            .bind(channel.as_str())
            .fetch_optional(db)
            .await?;
    Ok(found.unwrap_or_default())
}

/// Whether a reply in a thread is for someone. If it names nobody, only for whoever follows the
/// thread or wants `all` messages of its channel. Whoever unfollowed it hears only of their own
/// name, whatever they chose for the channel.
fn concerns(reason: Reason, follows: Option<bool>, named: bool, all: bool) -> bool {
    match (reason, follows) {
        (_, Some(false)) => named,
        (Reason::Message, None) => all,
        _ => true,
    }
}

/// Whoever is at a device sees it there. A call rings everywhere, because the
/// phone may be nearer. `@here` is only for those who are there.
fn hears(reason: Reason, standing: Standing) -> bool {
    match reason {
        Reason::Call => true,
        Reason::Here => standing.present && !standing.at_device,
        _ => !standing.at_device,
    }
}

type Row = (String, String, String, Option<String>, i64);

/// It can be for another device of the same person, also one that is signed out.
const NAMED: &str = "SELECT n.id, n.kind, n.subject, n.channel_id, n.created_at
    FROM wakes w JOIN notices n ON n.id = w.notice_id
    WHERE w.user_id = $1 AND w.notice_id = $2 AND w.state = 'sent'
    AND NOT $1 = ANY(n.withdrawn) LIMIT 1";
/// An empty push was for the device that asks.
const NEWEST: &str = "SELECT n.id, n.kind, n.subject, n.channel_id, n.created_at
    FROM wakes w JOIN notices n ON n.id = w.notice_id JOIN devices d ON d.id = w.device_id
    WHERE w.user_id = $1 AND d.session_id = $2 AND w.state = 'sent'
    AND NOT $1 = ANY(n.withdrawn) ORDER BY n.created_at DESC, n.id DESC LIMIT 20";

impl Answer for GetWake {
    async fn run(self, view: &mut View) -> Result<Option<Woken>> {
        let (caller, now) = (view.caller.clone(), view.now);
        let (sql, key) = match &self.wake {
            Some(wake) => (NAMED, wake),
            None => (NEWEST, &caller.session),
        };
        let rows = sqlx::query_as::<_, Row>(sql)
            .bind(caller.user.as_str())
            .bind(key.as_str())
            .fetch_all(view.db())
            .await?;
        // One that is over gives way to the one before it, which its
        // notification may have replaced.
        for (id, kind, subject, channel, at) in rows {
            let kind = parse_kind(&kind)?;
            let channel = channel.map(stored_id).transpose()?;
            let (user, subject) = (&caller.user, stored_id(subject)?);
            if sees(view.db(), user, kind, &subject, channel.as_ref(), now).await? {
                return Ok(Some(Woken {
                    wake: stored_id(id)?,
                    kind,
                    subject,
                    channel,
                    at,
                }));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_is_for_those_who_follow_the_thread() {
        assert!(concerns(Reason::Message, Some(true), false, false));
        assert!(!concerns(Reason::Message, None, false, false));
        assert!(!concerns(Reason::Message, Some(false), false, false));
        // A mention of the channel names whoever is in it, unless they said no.
        assert!(concerns(Reason::Mention, None, false, false));
        assert!(!concerns(Reason::Mention, Some(false), false, false));
        assert!(concerns(Reason::Mention, Some(false), true, false));
        // All messages of a channel are also those in its threads. One can still leave a
        // single thread.
        assert!(concerns(Reason::Message, None, false, true));
        assert!(!concerns(Reason::Message, Some(false), false, true));
    }

    #[test]
    fn presence_decides_who_hears_what() {
        let away = Standing::default();
        let idle = Standing {
            present: true,
            ..away
        };
        let busy = Standing {
            at_device: true,
            ..idle
        };
        let hears = |standing| {
            [
                Reason::Message,
                Reason::Mention,
                Reason::Everyone,
                Reason::Here,
                Reason::Call,
            ]
            .map(|reason| super::hears(reason, standing))
        };
        assert_eq!(hears(away), [true, true, true, false, true]);
        assert_eq!(hears(idle), [true; 5]);
        assert_eq!(hears(busy), [false, false, false, false, true]);
    }
}
