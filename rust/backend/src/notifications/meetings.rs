//! What meetings tell in their own transactions, as notices.
use super::spread::{Audience, Notice, notify, withdraw};
use crate::{Ctx, MeetingInfo, MeetingMoment, MeetingWatch, Result};
use aulora_api::{Id, notifications::NoticeKind};

pub(super) struct Reminders;

impl MeetingWatch for Reminders {
    async fn moment(ctx: &mut Ctx, meeting: &MeetingInfo, moment: &MeetingMoment) -> Result<()> {
        match moment {
            // `Opened` is the reminder. A meeting opens once, whichever server does it.
            MeetingMoment::Planned { people }
            | MeetingMoment::Changed { people }
            | MeetingMoment::Opened { people } => tell(ctx, meeting, None, people).await,
            MeetingMoment::Knocked { by, hosts } => tell(ctx, meeting, Some(by), hosts).await,
            MeetingMoment::Cancelled { people } => {
                withdraw(ctx, std::slice::from_ref(&meeting.id), None).await?;
                tell(ctx, meeting, None, people).await
            }
            MeetingMoment::Ended => withdraw(ctx, std::slice::from_ref(&meeting.id), None).await,
        }
    }
}

/// Without the channel, because a list can be narrower than the channel is. So only
/// the people themselves are named, and nobody is woken through the channel.
async fn tell(
    ctx: &mut Ctx,
    meeting: &MeetingInfo,
    from: Option<&Id>,
    people: &[Id],
) -> Result<()> {
    if people.is_empty() {
        return Ok(());
    }
    let notice = Notice {
        kind: NoticeKind::Meeting,
        subject: meeting.id.clone(),
        channel: None,
        from: from.cloned(),
        to: Audience {
            people: people.to_vec(),
            ..Audience::default()
        },
    };
    notify(ctx, &notice).await
}
