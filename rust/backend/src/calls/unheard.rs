//! Whom 2.0 keeps silent. 1.x showed `Speak` in its role editor and never asked
//! for it, so an operator should know before a move whom it stops now.
use crate::{
    Result,
    access::{self, Permission, Scope},
    stored_id,
};
use aulora_api::{
    Id,
    access::{EVERYONE, Source, Target},
};
use sqlx::PgConnection;
use std::collections::{BTreeSet, HashSet};

/// What keeps people silent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Silencer {
    /// These are all the roles that they hold, and none has `Speak`. Giving it to
    /// one of them is enough.
    Roles(Vec<Id>),
    /// Their roles have `Speak`, and this override takes it away.
    Override { scope: Scope, target: Target },
    /// A bot whose own grants don't have it.
    Bot,
}

/// People who can enter calls and can't speak there, for one reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unheard {
    pub because: Silencer,
    pub people: BTreeSet<Id>,
    /// Voice channels and conversations. Not each person sees each of them.
    pub channels: BTreeSet<Id>,
}

/// Everyone who can enter a call and can't speak in it, by what decides it. Empty
/// if the enforced `Speak` changes nothing.
///
/// It reads members, roles, overrides and channels, and changes nothing. An import
/// can call it once those are stored.
pub async fn without_speak(db: &mut PgConnection, now: i64) -> Result<Vec<Unheard>> {
    let callable: Vec<String> =
        sqlx::query_scalar("SELECT id FROM channels WHERE kind IN ('voice', 'dm', 'group_dm')")
            .fetch_all(&mut *db)
            .await?;
    let callable: HashSet<String> = callable.into_iter().collect();
    let members = sqlx::query_as::<_, (String, bool, Vec<String>)>(
        "SELECT m.user_id, m.bot_grants IS NOT NULL,
            ARRAY(SELECT role_id FROM member_roles r WHERE r.user_id = m.user_id
                ORDER BY role_id)
         FROM members m ORDER BY m.user_id",
    )
    .fetch_all(&mut *db)
    .await?;
    let mut found: Vec<Unheard> = Vec::new();
    for (user, bot, roles) in members {
        let user = stored_id(user)?;
        let mut silent = access::visible_channels(db, &user, now).await?;
        silent.retain(|(channel, held)| {
            callable.contains(channel.as_str())
                && held.has(Permission::Connect)
                && !held.has(Permission::Speak)
        });
        if silent.is_empty() {
            continue;
        }
        // Without any override. This decides for every channel at once.
        let everywhere = access::effective(db, &user, &Scope::Workspace, now).await?;
        let by_roles = !everywhere.permissions.has(Permission::Speak);
        for (channel, _) in silent {
            let because = if bot {
                Silencer::Bot
            } else if by_roles {
                let held = roles.iter().cloned().chain([EVERYONE.to_owned()]);
                Silencer::Roles(held.map(stored_id).collect::<Result<_>>()?)
            } else {
                let scope = Scope::Channel(channel.clone());
                let here = access::effective(db, &user, &scope, now).await?;
                let speak = here
                    .decisions
                    .into_iter()
                    .find(|decision| decision.permission == Permission::Speak);
                match speak.map(|decision| decision.by) {
                    Some(Source::Override { scope, target }) => {
                        Silencer::Override { scope, target }
                    }
                    other => {
                        return Err(anyhow::anyhow!("{other:?} can't take Speak away").into());
                    }
                }
            };
            let at = match found.iter().position(|entry| entry.because == because) {
                Some(at) => at,
                None => {
                    found.push(Unheard {
                        because,
                        people: BTreeSet::new(),
                        channels: BTreeSet::new(),
                    });
                    found.len() - 1
                }
            };
            found[at].people.insert(user.clone());
            found[at].channels.insert(channel);
        }
    }
    Ok(found)
}
