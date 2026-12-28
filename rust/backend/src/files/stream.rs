//! Live news: of one file, and of the lists that files are in. Events only say that
//! something changed, and a client asks for the rest.
use super::list::{one, open_conflicts, page};
use crate::{Error, Result, Stream, View, access};
use access::{Permission, Scope};
use aulora_api::{Id, files as api};
use serde_json::{Value, json};

/// `file:<id>`. Its events are `created`, `head`, `conflict` and `resolved`, with the
/// version and the conflict they are about, and `details` and `access`.
pub(super) struct OneFile;

fn id(key: &str) -> Result<Id> {
    Id::new(key).ok_or_else(Error::not_found)
}

impl Stream for OneFile {
    const PREFIX: &'static str = "file";

    async fn authorize(view: &mut View, key: &str) -> Result<()> {
        let (user, now) = (view.caller.user.clone(), view.now);
        let hold = super::rights::Hold::No;
        super::rights::reads(view.db(), &user, key, hold, now)
            .await
            .map(drop)
    }

    async fn snapshot(view: &mut View, key: &str) -> Result<Value> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let file = id(key)?;
        let seen = one(&state, view.db(), &user, &file, now).await?;
        let conflicts = open_conflicts(view.db(), &file).await?;
        Ok(json!({"file": seen, "conflicts": conflicts}))
    }
}

/// `files:channel:<id>` and `files:user:<id>`, one's own. The event `file` names a file
/// that is new there, changed or gone.
pub(super) struct Shelf;

fn shelf(view: &View, key: &str) -> Result<api::Shelf> {
    match key.split_once(':') {
        Some(("channel", channel)) => Ok(api::Shelf::Channel(id(channel)?)),
        Some(("user", user)) if user == view.caller.user.as_str() => Ok(api::Shelf::Mine),
        _ => Err(Error::not_found()),
    }
}

impl Stream for Shelf {
    const PREFIX: &'static str = "files";

    async fn authorize(view: &mut View, key: &str) -> Result<()> {
        let (user, now) = (view.caller.user.clone(), view.now);
        match shelf(view, key)? {
            api::Shelf::Channel(channel) => {
                let scope = Scope::Channel(channel);
                access::allowed(view.db(), &user, Permission::ViewChannel, &scope, now)
                    .await
                    .map(drop)
            }
            _ => access::member(view.db(), &user, false, now).await.map(drop),
        }
    }

    async fn snapshot(view: &mut View, key: &str) -> Result<Value> {
        let shelf = shelf(view, key)?;
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let first = page(&state, view.db(), &user, &shelf, None, now).await?;
        Ok(serde_json::to_value(first)?)
    }
}
