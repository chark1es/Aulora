//! How other features take part in messages.
use super::store::Stored;
use crate::{Ctx, Error, Result, State};
use aulora_api::{Id, chat::System};
use sqlx::PgConnection;
use std::pin::Pin;

/// Takes part in every change of messages, inside its transaction. An error
/// refuses the whole change. For anything slow, enqueue a job here and do it
/// there: the sender waits, and so does everyone else who writes in the channel.
///
/// `body` and `emoji` are what people wrote. Never log or store them unsealed.
pub trait MessageHook: Send + Sync + 'static {
    /// For the one feature that owns uploads. It checks in [`Happening::Posted`]
    /// that the author may use each of the attachments there, and binds them to
    /// the message. Without such a feature nothing can be attached.
    const ATTACHMENTS: bool = false;

    fn on(ctx: &mut Ctx, what: &Happening<'_>) -> impl Future<Output = Result<()>> + Send;
}

pub enum Happening<'a> {
    Posted(&'a Posted),
    Edited {
        channel: &'a Id,
        message: &'a Id,
        body: &'a str,
    },
    /// These are gone for good, together with their attachments.
    Deleted {
        channel: &'a Id,
        messages: &'a [Id],
    },
    Reacted {
        channel: &'a Id,
        message: &'a Id,
        user: &'a Id,
        emoji: &'a str,
        added: bool,
    },
}

/// A message as other features need it.
#[derive(Clone, Debug, PartialEq)]
pub struct Posted {
    pub id: Id,
    pub channel: Id,
    pub seq: i64,
    pub at: i64,
    pub author: Id,
    /// Empty if it can't be opened any more.
    pub body: String,
    pub thread: Option<Id>,
    pub reply_to: Option<Id>,
    pub attachments: Vec<Id>,
    /// Whom it names, directly or through a role. Not all of them can read the
    /// channel, so check that before you tell them anything.
    pub people: Vec<Id>,
    /// Channels and categories whose people it calls.
    pub channels: Vec<Id>,
    pub categories: Vec<Id>,
    pub everyone: bool,
    pub here: bool,
    pub system: Option<System>,
}

type HookFn = for<'a> fn(
    &'a mut Ctx,
    &'a Happening<'a>,
) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>>;

#[derive(Clone, Copy)]
pub(crate) struct HookEntry {
    run: HookFn,
    attachments: bool,
}

fn run<'a, H: MessageHook>(
    ctx: &'a mut Ctx,
    what: &'a Happening<'a>,
) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>> {
    Box::pin(H::on(ctx, what))
}

impl HookEntry {
    pub fn of<H: MessageHook>() -> Self {
        Self {
            run: run::<H>,
            attachments: H::ATTACHMENTS,
        }
    }
}

pub(super) async fn tell(ctx: &mut Ctx, what: Happening<'_>) -> Result<()> {
    let state = ctx.state.clone();
    for hook in &state.registry().message_hooks {
        (hook.run)(ctx, &what).await?;
    }
    Ok(())
}

/// Refuses attachments that no feature would check.
pub(super) fn takes_attachments(state: &State) -> Result<()> {
    if state.registry().message_hooks.iter().any(|h| h.attachments) {
        return Ok(());
    }
    Err(Error::invalid("This server can't take attachments."))
}

/// A message for a job that was enqueued when it was posted. `None` once it is
/// deleted. Its people are those that it named when it was sent.
#[allow(dead_code)] // For notifications.
pub(crate) async fn recall(
    state: &State,
    db: &mut PgConnection,
    message: &Id,
) -> Result<Option<Posted>> {
    let Some(found) = Stored::one(db, message).await? else {
        return Ok(None);
    };
    if found.deleted_at.is_some() {
        return Ok(None);
    }
    let people: Vec<String> = sqlx::query_scalar(
        "SELECT user_id FROM message_mentions WHERE message_id = $1 ORDER BY user_id",
    )
    .bind(message.as_str())
    .fetch_all(db)
    .await?;
    found.posted(state, people).map(Some)
}
