//! The two live feeds of this package.
use super::{
    WORKSPACE, directs, invites, store,
    views::{self, access, browse, channels},
};
use crate::{Error, Event, Result, State, Stream, View};
use aulora_api::{
    Id,
    access::{InviteChange, MemberChange, UserSnapshot, WorkspaceSnapshot},
};
use serde_json::Value;
use sqlx::PgConnection;
use std::collections::HashMap;

/// Leaves out an event when the same one follows in this batch. Each is read
/// from now, so the last one says everything that the earlier ones would.
pub(crate) fn superseded(events: &[Event], at: usize) -> bool {
    let event = &events[at];
    events[at + 1..]
        .iter()
        .any(|later| later.kind == event.kind && later.data == event.data)
}

fn subject(event: &Event) -> Option<Id> {
    Id::new(event.data["id"].as_str()?)
}

pub(super) struct Workspace;
impl Stream for Workspace {
    const PREFIX: &'static str = WORKSPACE;

    async fn authorize(view: &mut View, key: &str) -> Result<()> {
        if !key.is_empty() {
            return Err(Error::not_found());
        }
        browse(view).await
    }

    async fn snapshot(view: &mut View, _: &str) -> Result<Value> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let db = view.db();
        Ok(serde_json::to_value(WorkspaceSnapshot {
            workspace: views::workspace(db).await?,
            roles: views::roles(db).await?,
            categories: views::categories(db).await?,
            access: access(&state, db, &user, now, None).await?,
        })?)
    }

    async fn hydrate(view: &mut View, _: &str, events: &[Event]) -> Result<Vec<Option<Value>>> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let db = view.db();
        let wanted = |kind: &str| -> Vec<Id> {
            (0..events.len())
                .filter(|at| events[*at].kind == kind && !superseded(events, *at))
                .filter_map(|at| subject(&events[at]))
                .collect()
        };
        // Read once for the whole batch, not once for each event.
        let changed = wanted("channel");
        let mut seen = HashMap::new();
        if !changed.is_empty() {
            let person = store::person(db, &user, now).await?;
            let mut places = store::seen(db, &person).await?;
            places.retain(|(place, _)| changed.contains(&place.id) && !place.kind.is_direct());
            for channel in channels(&state, db, places).await? {
                seen.insert(channel.id.clone(), channel);
            }
        }
        let changed = wanted("member");
        let mut members = HashMap::new();
        if !changed.is_empty() {
            for member in views::members(db, &views::ids(&changed)).await? {
                members.insert(member.user.clone(), member);
            }
        }
        let changed = wanted("invite");
        let mut invited = None;
        if !changed.is_empty() && invites::sees(db, &user, now).await? {
            let list = invites::some(db, &changed, now).await?;
            let list = list.into_iter().map(|invite| (invite.id.clone(), invite));
            invited = Some(list.collect::<HashMap<_, _>>());
        }
        let mut data = Vec::with_capacity(events.len());
        for (at, event) in events.iter().enumerate() {
            if superseded(events, at) {
                data.push(None);
                continue;
            }
            data.push(match event.kind.as_str() {
                "workspace" => Some(serde_json::to_value(views::workspace(db).await?)?),
                "roles" => Some(serde_json::to_value(views::roles(db).await?)?),
                "categories" => Some(serde_json::to_value(views::categories(db).await?)?),
                "access" => {
                    let access = access(&state, db, &user, now, None).await?;
                    Some(serde_json::to_value(access)?)
                }
                "channel" => match subject(event).and_then(|id| seen.remove(&id)) {
                    Some(channel) => Some(serde_json::to_value(channel)?),
                    None => None,
                },
                "member" => match subject(event) {
                    Some(user) => {
                        let member = members.remove(&user);
                        Some(serde_json::to_value(MemberChange { user, member })?)
                    }
                    None => None,
                },
                "invite" => match (subject(event), &mut invited) {
                    (Some(id), Some(invited)) => {
                        let invite = invited.remove(&id);
                        Some(serde_json::to_value(InviteChange { id, invite })?)
                    }
                    _ => None,
                },
                _ => None,
            });
        }
        Ok(data)
    }
}

/// The conversations of an account, and how it arranges its channels.
async fn own(state: &State, db: &mut PgConnection, user: &Id, now: i64) -> Result<UserSnapshot> {
    let person = store::person(db, user, now).await?;
    let (directs, more) = directs::recent(state, db, &person).await?;
    let arranged = directs::preferences(db, user, None).await?;
    Ok(UserSnapshot {
        member: person.active(),
        directs,
        more,
        preferences: arranged.preferences,
        more_preferences: arranged.more,
    })
}

/// `user:<id>`, for that account alone, also before it is a member. Another
/// feature may add events of its own: unknown kinds are passed on as stored.
pub(super) struct User;
impl Stream for User {
    const PREFIX: &'static str = "user";

    async fn authorize(view: &mut View, key: &str) -> Result<()> {
        if key == view.caller.user.as_str() {
            Ok(())
        } else {
            Err(Error::not_found())
        }
    }

    async fn snapshot(view: &mut View, _: &str) -> Result<Value> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        Ok(serde_json::to_value(
            own(&state, view.db(), &user, now).await?,
        )?)
    }

    async fn hydrate(view: &mut View, _: &str, events: &[Event]) -> Result<Vec<Option<Value>>> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let db = view.db();
        let mut data = Vec::with_capacity(events.len());
        for (at, event) in events.iter().enumerate() {
            if superseded(events, at) {
                data.push(None);
                continue;
            }
            data.push(match event.kind.as_str() {
                "access" => {
                    let access = access(&state, db, &user, now, None).await?;
                    Some(serde_json::to_value(access)?)
                }
                "direct" => match subject(event) {
                    Some(id) => views::channel(&state, db, &user, &id, now)
                        .await?
                        .map(serde_json::to_value)
                        .transpose()?,
                    None => None,
                },
                "preference" => match subject(event) {
                    Some(id) => directs::preference_of(db, &user, &id)
                        .await?
                        .map(serde_json::to_value)
                        .transpose()?,
                    None => None,
                },
                "own" => Some(serde_json::to_value(own(&state, db, &user, now).await?)?),
                _ => Some(event.data.clone()),
            });
        }
        Ok(data)
    }
}
