//! What chat tells in its own transactions, as notices.
use super::spread::{Audience, Notice, notify, withdraw};
use crate::{Ctx, Happening, MessageHook, Posted, Result};
use aulora_api::notifications::NoticeKind;

pub(super) struct Messages;

impl MessageHook for Messages {
    async fn on(ctx: &mut Ctx, what: &Happening<'_>) -> Result<()> {
        match what {
            // A line such as "pinned a message" is quiet, as in 1.x.
            Happening::Posted(posted) if posted.system.is_none() => {
                notify(ctx, &message(posted)).await
            }
            Happening::Deleted { messages, .. } => withdraw(ctx, messages, None).await,
            _ => Ok(()),
        }
    }
}

/// As in 1.x, a reply in a thread concerns everyone who has joined the channel,
/// until they unfollow it.
fn message(posted: &Posted) -> Notice {
    Notice {
        kind: NoticeKind::Message,
        subject: posted.id.clone(),
        channel: Some(posted.channel.clone()),
        from: Some(posted.author.clone()),
        to: Audience {
            people: posted.people.clone(),
            members: true,
            channels: posted.channels.clone(),
            categories: posted.categories.clone(),
            everyone: posted.everyone,
            here: posted.here,
            thread: posted.thread.clone(),
        },
    }
}
