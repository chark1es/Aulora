//! Where other packages connect. Each function runs in the transaction of the
//! change that it reports, so whatever it writes is there exactly if the change
//! is. Most of them do nothing until the other package exists.
use super::{Token, Trouble, Whose, token};
use crate::{Ctx, Result, State};
use aulora_api::{
    Id,
    connections::{Access, Service},
};

/// **Notifications.** A grant has ended without the person, so tell them to
/// connect again. Called once for each loss.
pub(crate) async fn connection_lost(_ctx: &mut Ctx, _user: &Id, _service: Service) -> Result<()> {
    Ok(())
}

/// **Notifications.** Someone waits for this person's review. Called once for
/// each new request, and not for those that were there when they connected. The
/// title is private to them. Read it with `github::waiting` when it is shown.
pub(crate) async fn review_requested(_ctx: &mut Ctx, _user: &Id, _key: &str) -> Result<()> {
    #[cfg(test)]
    super::tests::heard(_user, _key);
    Ok(())
}

/// **Drive.** The person picked these files. `connection` is the reference that
/// the sync engine keeps as its grant. After a reconnect it is the same, and
/// only files that were picked again may go on.
pub(crate) async fn drive_picked(
    _ctx: &mut Ctx,
    _user: &Id,
    _connection: &Id,
    _files: &[String],
) -> Result<()> {
    Ok(())
}

/// **Drive.** The person disconnects after they saw `reviewed`, the links that
/// this affects. Refuse if there are others by now, and stop them otherwise.
pub(crate) async fn drive_disconnecting(
    _ctx: &mut Ctx,
    _user: &Id,
    _reviewed: &[String],
) -> Result<()> {
    Ok(())
}

/// **Drive.** The account is deleted, so every link of it stops. This can't be
/// refused.
pub(crate) async fn drive_ended(_ctx: &mut Ctx, _user: &Id) -> Result<()> {
    Ok(())
}

/// **Drive.** What the sync engine's `Tokens::access` needs. `Lost`,
/// `NotConnected`, `NotMember` and `NotConfigured` are its `Revoked`. The rest
/// is its `Unavailable`.
#[allow(dead_code)] // The Drive package calls it.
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
