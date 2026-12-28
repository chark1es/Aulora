//! Tells people that something on a board concerns them. 1.x told nobody.
//!
//! The notice goes on the person's own stream in the same transaction, with IDs
//! only. The notifications feature decides about badges, mail and push.
use super::{Board, texts_of};
use crate::{
    Ctx, Result,
    access::{self, Permission},
};
use aulora_api::{Id, board::Notice};

#[derive(Clone, Copy)]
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
    }
    Ok(())
}
