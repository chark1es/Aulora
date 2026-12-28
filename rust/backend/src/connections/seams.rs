//! Where other packages connect. Each function runs in the transaction of the
//! change that it reports, so whatever it writes is there exactly if the change
//! is. Most of them do nothing until the other package exists.
use super::{Token, Trouble, Whose, provider::from_env, token};
use crate::{
    Ctx, Error, Result, State, files,
    notifications::{Audience, Entry, Notice, notify, wait_for},
};
use aulora_api::{
    Id,
    connections::{Access, Service},
    notifications::{Deed, NoticeKind},
};
use std::sync::Arc;

/// **Notifications.** A grant has ended without the person, so they are told to
/// connect again. Called once for each loss.
pub(crate) async fn connection_lost(ctx: &mut Ctx, user: &Id, connection: &Id) -> Result<()> {
    tell(ctx, NoticeKind::Connection, user, connection).await
}

/// **Notifications.** Someone waits for this person's review. Called once for
/// each new request, and not for those that were there when they connected. The
/// title is private to them, so the notice has only the ID of the queue's `entry`.
pub(crate) async fn review_requested(ctx: &mut Ctx, user: &Id, entry: &Id) -> Result<()> {
    #[cfg(test)]
    super::tests::heard(user, entry.as_str());
    tell(ctx, NoticeKind::Review, user, entry).await
}

async fn tell(ctx: &mut Ctx, kind: NoticeKind, user: &Id, subject: &Id) -> Result<()> {
    let notice = Notice {
        kind,
        subject: subject.clone(),
        channel: None,
        from: None,
        to: Audience {
            people: vec![user.clone()],
            ..Audience::default()
        },
    };
    notify(ctx, &notice).await?;
    let entry = Entry {
        kind,
        subject,
        channel: None,
        deed: match kind {
            NoticeKind::Connection => Deed::Lost,
            _ => Deed::Requested,
        },
        by: None,
    };
    wait_for(ctx, &entry, std::slice::from_ref(user)).await
}

/// **Drive.** The person picked these files. `connection` is the reference that
/// the sync engine keeps as its grant. After a reconnect it is the same, and
/// only files that were picked again may go on.
pub(crate) async fn drive_picked(
    ctx: &mut Ctx,
    user: &Id,
    connection: &Id,
    picked: &[String],
) -> Result<()> {
    files::picked(ctx, user, connection, picked).await
}

/// **Drive.** The person disconnects after they saw `reviewed`, the links that
/// this affects. Refused if there are others by now, and they stop otherwise.
pub(crate) async fn drive_disconnecting(
    ctx: &mut Ctx,
    user: &Id,
    reviewed: &[String],
) -> Result<()> {
    files::disconnecting(ctx, user, reviewed).await
}

/// **Drive.** What the sync engine's `Tokens::access` needs. `Lost`,
/// `NotConnected`, `NotMember` and `NotConfigured` are its `Revoked`. The rest
/// is its `Unavailable`, also `SwitchedOff`, so that the links stay.
pub(crate) async fn drive_token(
    state: &State,
    connection: &Id,
    rejected: Option<&str>,
) -> Result<Token, Trouble> {
    token(
        state,
        Whose::Connection(connection),
        Access::Write,
        rejected,
    )
    .await
}

/// **Drive.** Lets the sync engine use people's connections. A server without the
/// two settings for Drive has none, and then no file can be linked.
pub(crate) fn join_drive(state: &State) {
    if from_env(state, Service::GoogleDrive).is_some() {
        files::use_grants(state, Arc::new(Drive));
    }
}

struct Drive;

impl files::Grants for Drive {
    fn owns<'a>(
        &'a self,
        state: &'a State,
        user: &'a Id,
        connection: &'a Id,
    ) -> files::Asked<'a, ()> {
        Box::pin(async move {
            let own: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM connections WHERE id = $1 AND user_id = $2
                    AND service = 'google_drive' AND lost IS NULL)",
            )
            .bind(connection.as_str())
            .bind(user.as_str())
            .fetch_one(state.pool())
            .await?;
            if own { Ok(()) } else { Err(Error::not_found()) }
        })
    }

    fn token<'a>(
        &'a self,
        state: &'a State,
        connection: &'a Id,
        rejected: Option<&'a str>,
    ) -> files::Asked<'a, String, files::TokenError> {
        Box::pin(async move {
            match drive_token(state, connection, rejected).await {
                Ok(token) => Ok(token.value),
                Err(
                    Trouble::Lost
                    | Trouble::NotConnected
                    | Trouble::NotMember
                    | Trouble::NotConfigured,
                ) => Err(files::TokenError::Revoked),
                Err(_) => Err(files::TokenError::Unavailable),
            }
        })
    }
}
