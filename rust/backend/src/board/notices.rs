//! Tells people that something on a board concerns them. 1.x told nobody.
//!
//! The notice goes on the person's own stream in the same transaction, for the
//! devices that are connected, and on their list "For you". The notifications feature wakes the others, by
//! each person's preferences. Both carry IDs only.
use super::{Board, texts_of};
use crate::{
    Ctx, Result,
    access::{self, Permission},
    notifications::{self, Audience},
};
use aulora_api::{
    Id,
    board::Notice,
    notifications::{Deed, NoticeKind},
};

/// Comments wake a person once in this time for each card. The app shows all.
const PAUSE_MS: i64 = 60 * 60 * 1000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// They were put on a card.
    Assigned,
    Mentioned,
    /// There is a comment on a card that they have or made.
    Commented,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Assigned => "board.assigned",
            Self::Mentioned => "board.mentioned",
            Self::Commented => "board.commented",
        }
    }
}

/// Leaves out whoever did it, and everyone who can't see the board now.
pub(super) async fn tell(
    ctx: &mut Ctx,
    kind: Kind,
    board: &Board,
    card: &Id,
    comment: Option<&Id>,
    people: Vec<Id>,
) -> Result<()> {
    let (actor, now) = (ctx.user()?, ctx.now);
    let people = access::members_among(ctx.db(), &texts_of(&people), now).await?;
    let mut told = Vec::new();
    for person in people {
        if *person.user() == actor || !person.has(Permission::ViewKanban) || !board.shows(&person) {
            continue;
        }
        let notice = Notice {
            board: board.id.clone(),
            card: card.clone(),
            comment: comment.cloned(),
            actor: actor.clone(),
        };
        let data = serde_json::to_value(notice)?;
        ctx.emit(format!("user:{}", person.user()), kind.name(), data);
        told.push(person.user().clone());
    }
    // Every comment, also those that wake nobody.
    let entry = notifications::Entry {
        kind: NoticeKind::Card,
        subject: card,
        channel: None,
        deed: match kind {
            Kind::Assigned => Deed::Assigned,
            Kind::Mentioned => Deed::Mentioned,
            Kind::Commented => Deed::Commented,
        },
        by: Some(&actor),
    };
    notifications::wait_for(ctx, &entry, &told).await?;
    wake(ctx, kind, card, actor, told).await
}

/// Wakes the devices of whoever isn't looking. An assignment and a mention are
/// for that person. A comment is only something that they follow, which is the
/// quietest that there is.
async fn wake(ctx: &mut Ctx, kind: Kind, card: &Id, actor: Id, mut told: Vec<Id>) -> Result<()> {
    let to = if kind == Kind::Commented {
        let since = ctx.now - PAUSE_MS;
        let lately = notifications::told_since(ctx.db(), card, since).await?;
        told.retain(|user| !lately.contains(user));
        Audience {
            followers: told,
            ..Audience::default()
        }
    } else {
        Audience {
            people: told,
            ..Audience::default()
        }
    };
    if to == Audience::default() {
        return Ok(());
    }
    let notice = notifications::Notice {
        kind: NoticeKind::Card,
        subject: card.clone(),
        channel: None,
        from: Some(actor),
        to,
    };
    notifications::notify(ctx, &notice).await
}
