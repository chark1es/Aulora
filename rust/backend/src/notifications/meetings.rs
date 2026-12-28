//! What meetings tell in their own transactions, as notices.
use super::{
    for_you::{self, Entry},
    spread::{Audience, Notice, notify, withdraw},
};
use crate::{Ctx, MeetingInfo, MeetingMoment, MeetingWatch, Result};
use aulora_api::{
    Id,
    notifications::{Deed, NoticeKind},
};

pub(super) struct Reminders;

impl MeetingWatch for Reminders {
    async fn moment(ctx: &mut Ctx, meeting: &MeetingInfo, moment: &MeetingMoment) -> Result<()> {
        let on_the_list = match moment {
            MeetingMoment::Planned { people } => Some((Deed::Planned, people)),
            MeetingMoment::Changed { people } => Some((Deed::Moved, people)),
            MeetingMoment::Opened { people } => Some((Deed::Opened, people)),
            MeetingMoment::Cancelled { people } => Some((Deed::Cancelled, people)),
            // Hosts see who is at the door for as long as someone is.
            MeetingMoment::Knocked { .. } | MeetingMoment::Ended => None,
        };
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
        }?;
        let Some((deed, people)) = on_the_list else {
            return Ok(());
        };
        let entry = Entry {
            kind: NoticeKind::Meeting,
            subject: &meeting.id,
            channel: None,
            deed,
            by: None,
        };
        for_you::add(ctx, &entry, people).await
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
