//! Files on messages. Chat says what happens to a message, in its own transaction.
use super::store::{Holder, attach, release};
use crate::{Ctx, Happening, MessageHook, Result};
use aulora_api::{Id, attachments::Place};

const CHAT: &str = "chat";

fn message(id: &str) -> Holder<'_> {
    Holder { feature: CHAT, id }
}

pub(super) struct Files;

impl MessageHook for Files {
    const ATTACHMENTS: bool = true;

    async fn on(ctx: &mut Ctx, what: &Happening<'_>) -> Result<()> {
        let now = ctx.now;
        match what {
            Happening::Posted(posted) => {
                let place = Place::Channel(posted.channel.clone());
                // With the author's rights, who isn't always whoever runs this: a job can
                // send a message too.
                let (author, files) = (&posted.author, &posted.attachments);
                let holder = message(posted.id.as_str());
                attach(ctx.db(), author, holder, &place, files, now).await
            }
            Happening::Deleted { messages, .. } => {
                // Most messages have none, and a deleted channel has many messages.
                let ids: Vec<&str> = messages.iter().map(Id::as_str).collect();
                let holders: Vec<String> = sqlx::query_scalar(
                    "SELECT DISTINCT holder FROM attachment_uses
                     WHERE feature = $1 AND holder = ANY($2) ORDER BY holder",
                )
                .bind(CHAT)
                .bind(&ids)
                .fetch_all(ctx.db())
                .await?;
                for holder in &holders {
                    release(ctx.db(), message(holder), None, now).await?;
                }
                Ok(())
            }
            Happening::Edited { .. } | Happening::Reacted { .. } => Ok(()),
        }
    }
}
