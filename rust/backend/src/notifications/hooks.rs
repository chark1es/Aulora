//! What chat and calls tell in their own transactions, as notices.
use super::{
    for_you::{self, Entry},
    spread::{Audience, Notice, notify, withdraw},
};
use crate::{CallInfo, CallMoment, CallWatch, Ctx, Happening, MessageHook, Posted, Result};
use aulora_api::{
    Id,
    notifications::{Deed, NoticeKind},
};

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

/// Everyone who has joined the channel is named, also for a reply in a thread. Who of them
/// follows the thread is asked when their devices would be woken.
fn message(posted: &Posted) -> Notice {
    Notice {
        kind: NoticeKind::Message,
        subject: posted.id.clone(),
        channel: Some(posted.channel.clone()),
        from: Some(posted.author.clone()),
        to: Audience {
            people: posted.people.clone(),
            followers: Vec::new(),
            members: true,
            channels: posted.channels.clone(),
            categories: posted.categories.clone(),
            everyone: posted.everyone,
            here: posted.here,
            thread: posted.thread.clone(),
        },
    }
}

/// Only follows calls. Who may be in one is for others to say.
pub(super) struct Rings;

impl CallWatch for Rings {
    async fn moment(ctx: &mut Ctx, call: &CallInfo, moment: &CallMoment) -> Result<()> {
        match moment {
            CallMoment::Ringing(people) => {
                notify(ctx, &about(call, NoticeKind::Ring, people)).await
            }
            CallMoment::RingStopped(people) => {
                withdraw(ctx, std::slice::from_ref(&call.id), Some(people)).await
            }
            CallMoment::Ended { missed, .. } => {
                // Before the missed call, which is about the same call.
                withdraw(ctx, std::slice::from_ref(&call.id), None).await?;
                if missed.is_empty() {
                    return Ok(());
                }
                notify(ctx, &about(call, NoticeKind::MissedCall, missed)).await?;
                let entry = Entry {
                    kind: NoticeKind::MissedCall,
                    subject: &call.id,
                    channel: call.channel.as_ref(),
                    deed: Deed::Missed,
                    by: Some(&call.initiator),
                };
                for_you::add(ctx, &entry, missed).await
            }
            CallMoment::Started | CallMoment::Joined(_) | CallMoment::Left(_) => Ok(()),
        }
    }
}

fn about(call: &CallInfo, kind: NoticeKind, people: &[Id]) -> Notice {
    Notice {
        kind,
        subject: call.id.clone(),
        channel: call.channel.clone(),
        from: Some(call.initiator.clone()),
        to: Audience {
            people: people.to_vec(),
            ..Audience::default()
        },
    }
}
