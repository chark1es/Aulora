//! What a letter is about, if that can be over before the letter goes out. With a relay that is
//! down it waits for hours, and by then a code was replaced or an invite revoked.
//!
//! Right before each try the mail job asks whoever wrote the letter whether it still counts, and
//! tells them afterwards what became of it. News, such as a changed password, stays true, so
//! it is about nothing here.
use crate::{Ctx, Result, State, access, administration::Alarm, bots, identity};
use aulora_api::{Id, access::InviteMail};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;

/// It waits beside the sealed letter and not in it, so it holds no secret.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum About {
    Invite(Id),
    /// A code that proves an address: the digest of the client's secret, and which of its codes
    /// this is.
    Code {
        proof: String,
        number: i32,
    },
    /// A link for a new password, by the digest of its token.
    Reset(String),
    /// Trouble with the server that this owner should do something about.
    Alarm {
        alarm: Alarm,
        owner: Id,
    },
    /// Bots that somebody has to give a new token or deploy again.
    Bots(Vec<Id>),
}

/// What became of a letter. A `reason` is a sentence for people.
pub(super) enum Fate {
    /// The relay has taken it.
    Sent,
    /// There will be another try.
    Waiting { reason: String },
    /// Nobody tries again.
    Failed { reason: String },
    /// Its time was over first.
    Expired,
    /// It didn't count any more.
    Void,
}

impl About {
    /// At most one letter with a key waits at a time. One that says the same again takes its place.
    pub(super) fn key(&self) -> Option<String> {
        match self {
            Self::Alarm { alarm, owner } => Some(format!("{}:{owner}", alarm.name())),
            Self::Invite(_) | Self::Code { .. } | Self::Reset(_) | Self::Bots(_) => None,
        }
    }

    pub(super) async fn counts(&self, state: &State, db: &mut PgConnection) -> Result<bool> {
        match self {
            Self::Invite(invite) => access::invite_counts(db, invite, state.now()).await,
            Self::Code { proof, number } => identity::code_counts(db, proof, *number).await,
            Self::Reset(token) => identity::reset_counts(db, token).await,
            Self::Alarm { alarm, owner } => alarm.counts(state, db, owner).await,
            Self::Bots(waiting) => bots::wait(db, waiting).await,
        }
    }

    pub(super) async fn became(&self, ctx: &mut Ctx, fate: Fate) -> Result<()> {
        match self {
            Self::Invite(invite) => {
                let mail = match fate {
                    Fate::Sent => Some(InviteMail::Sent),
                    Fate::Waiting { reason } => Some(InviteMail::Waiting {
                        reason: Some(reason),
                    }),
                    Fate::Failed { reason } => Some(InviteMail::Failed { reason }),
                    Fate::Expired => Some(InviteMail::Failed {
                        reason: "It expired before it could be sent.".into(),
                    }),
                    Fate::Void => None,
                };
                access::invite_mailed(ctx, invite, mail.as_ref()).await
            }
            Self::Alarm { alarm, .. } if matches!(fate, Fate::Sent) => alarm.heard(ctx).await,
            Self::Alarm { .. } | Self::Code { .. } | Self::Reset(_) | Self::Bots(_) => Ok(()),
        }
    }
}
