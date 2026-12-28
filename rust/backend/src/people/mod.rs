//! Who people are and whether they are there: profiles, the member directory,
//! private notes and presence. See the README beside this file.
mod import;
mod notes;
mod presence;
mod profiles;
mod stream;
#[cfg(test)]
mod tests;

pub(crate) use presence::{BEHIND_MS, Connection, Connections, GRACE_MS, Standing, standings};
pub(crate) use profiles::{is_avatar, set_avatar, set_bot_name, store_bot_name};

use crate::{Cleanup, Ctx, Module, Result, State};
use aulora_api::{Id, people as api};
use aulora_crypto::{Context, scope};
use serde_json::json;

const PEOPLE: &str = "people";

pub fn module() -> Module {
    Module::new()
        .migration(
            600,
            "people",
            include_str!("../../migrations/0600_people.sql"),
        )
        .sealed("profiles", "bio", scope::MEMBER_BIO, "''")
        .sealed("presence", "text", scope::PRESENCE_STATUS, "''")
        // `Context::user_note` in SQL. IDs are ASCII.
        .sealed(
            "member_notes",
            "body",
            scope::USER_NOTE,
            "length(author_id) || ':' || author_id || ':' || about_id",
        )
        .stream::<stream::People>()
        .job::<presence::Settle>()
        .job::<presence::Sweep>()
        .cleanup::<Personal>()
        .import::<import::Profiles>()
        .import::<import::Notes>()
        .import::<import::Statuses>()
        .command::<api::SetName>()
        .command::<api::SetBio>()
        .command::<api::RemoveAvatar>()
        .command::<api::SetStatus>()
        .command::<api::SetStatusText>()
        .command::<api::WriteNote>()
        .query::<api::GetProfile>()
        .query::<api::PeopleById>()
        .query::<api::Directory>()
        .query::<api::Sections>()
        .query::<api::GetPresence>()
        .query::<api::GetStatus>()
        .query::<api::GetNote>()
        .query::<api::Notes>()
}

fn profile_changed(ctx: &mut Ctx, user: &Id) {
    ctx.emit(PEOPLE, "profile", json!({"id": user}));
}

/// Tells the other devices of the same account.
fn tell(ctx: &mut Ctx, user: &Id, kind: &'static str, data: serde_json::Value) {
    ctx.emit(format!("user:{user}"), kind, data);
}

fn seal(state: &State, context: &Context, text: &str) -> Result<String> {
    let sealed = state.keys().seal_string(context, text);
    Ok(sealed.map_err(anyhow::Error::from)?)
}

/// `None` if it can't be opened. One damaged text must not hide a whole list.
fn open(state: &State, context: &Context, what: &str, sealed: &str) -> Option<String> {
    match state.keys().open_string(context, sealed) {
        Ok(text) => Some(text),
        Err(e) => {
            eprintln!("a stored {what} can't be opened: {e}");
            None
        }
    }
}

/// Removes everything here that is about a deleted account, also what others
/// noted about it, as in 1.x.
struct Personal;
impl Cleanup for Personal {
    async fn account(ctx: &mut Ctx, user: &Id) -> Result<()> {
        // Presence first, because a socket locks it before its connections.
        for sql in [
            "DELETE FROM presence WHERE user_id = $1",
            "DELETE FROM presence_connections WHERE user_id = $1",
            "DELETE FROM profiles WHERE user_id = $1",
            "DELETE FROM member_notes WHERE author_id = $1 OR about_id = $1",
        ] {
            sqlx::query(sql)
                .bind(user.as_str())
                .execute(ctx.db())
                .await?;
        }
        Ok(())
    }
}
