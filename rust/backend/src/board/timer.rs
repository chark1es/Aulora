//! The work timer: one for each card, and one for each person.
use super::{activity, card_changed, cards, demand};
use crate::{
    Cleanup, Ctx, Error, Handle, Result,
    access::{self, Permission},
    stored_id,
};
use aulora_api::{
    Code, Id,
    access::Addon,
    board::{StartTimer, StopTimer},
};
use sqlx::{AssertSqlSafe, PgConnection};
use std::collections::HashMap;

/// Adds the time that has passed and stops. The clock can't run backwards.
const STOP: &str = "UPDATE cards SET tracked_ms = tracked_ms + greatest(0, $1 - timer_since),
    timer_user = NULL, timer_since = NULL WHERE timer_user IS NOT NULL AND";

async fn stop(ctx: &mut Ctx, only: &'static str, of: Vec<String>) -> Result<()> {
    let now = ctx.now;
    let sql = format!("{STOP} {only} = ANY($2) RETURNING id, board_id");
    let stopped: Vec<(String, String)> = sqlx::query_as(AssertSqlSafe(sql))
        .bind(now)
        .bind(of)
        .fetch_all(ctx.db())
        .await?;
    for (card, board) in stopped {
        card_changed(ctx, &stored_id(board)?, &stored_id(card)?);
    }
    Ok(())
}

pub(super) async fn stop_card(ctx: &mut Ctx, card: &Id) -> Result<()> {
    stop(ctx, "id", vec![card.to_string()]).await
}

pub(super) async fn stop_board(ctx: &mut Ctx, board: &Id) -> Result<()> {
    stop(ctx, "board_id", vec![board.to_string()]).await
}

impl Handle for StartTimer {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (member, board, card) = cards::enter(ctx, &self.card, Permission::EditKanban).await?;
        board.active()?;
        card.active()?;
        if card.timer_user.is_some() {
            return Err(Error::conflict("A timer is already running on this card."));
        }
        let now = ctx.now;
        // The index holds everyone to one timer, also when two start at once.
        sqlx::query(
            "UPDATE cards SET timer_user = $2, timer_since = $3, changes = changes + 1
             WHERE id = $1",
        )
        .bind(card.id.as_str())
        .bind(member.user().as_str())
        .bind(now)
        .execute(ctx.db())
        .await
        .map_err(|e| match &e {
            sqlx::Error::Database(cause) if cause.constraint() == Some("cards_timer") => {
                Error::conflict("Stop your other timer first.")
            }
            _ => e.into(),
        })?;
        card_changed(ctx, &board.id, &card.id);
        activity(ctx, &card.id, "Started work timer").await
    }
}

impl Handle for StopTimer {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (member, _, card) = cards::enter(ctx, &self.card, Permission::ViewKanban).await?;
        let Some(owner) = &card.timer_user else {
            return Ok(());
        };
        let own = owner == member.user();
        demand(
            ctx,
            if own {
                Permission::EditKanban
            } else {
                Permission::ManageKanban
            },
        )
        .await?;
        stop_card(ctx, &card.id).await?;
        activity(ctx, &card.id, "Stopped work timer").await
    }
}

type Running = (String, String, bool);

/// The cards with a timer whose owner couldn't start it any more.
pub(super) async fn lost(
    db: &mut PgConnection,
    user: Option<&Id>,
    now: i64,
) -> Result<Vec<String>> {
    let running: Vec<Running> = sqlx::query_as(
        "SELECT c.id, c.timer_user, NOT b.private OR EXISTS (SELECT 1 FROM board_members m
            WHERE m.board_id = b.id AND m.user_id = c.timer_user)
         FROM cards c JOIN boards b ON b.id = c.board_id
         WHERE c.timer_user IS NOT NULL AND ($1::text IS NULL OR c.timer_user = $1)
         ORDER BY c.id",
    )
    .bind(user.map(Id::as_str))
    .fetch_all(&mut *db)
    .await?;
    if running.is_empty() {
        return Ok(Vec::new());
    }
    let on = match access::require_addon(db, Addon::Kanban).await {
        Ok(()) => true,
        Err(e) if e.code() == Code::Denied => false,
        Err(e) => return Err(e),
    };
    let owners: Vec<String> = running.iter().map(|(_, user, _)| user.clone()).collect();
    let members: HashMap<String, access::Member> = access::members_among(db, &owners, now)
        .await?
        .into_iter()
        .map(|member| (member.user().to_string(), member))
        .collect();
    let stays = |user: &String, listed: bool| {
        on && members.get(user).is_some_and(|member| {
            member.has(Permission::ViewKanban)
                && member.may(Permission::EditKanban, now)
                && (listed || member.has(Permission::ManageKanban))
        })
    };
    Ok(running
        .iter()
        .filter(|(_, user, listed)| !stays(user, *listed))
        .map(|(card, _, _)| card.clone())
        .collect())
}

/// Stops a timer as soon as its owner couldn't start it any more. Otherwise it
/// would run on where they can't see it.
pub(super) struct Standing;
impl Cleanup for Standing {
    async fn access(ctx: &mut Ctx, user: Option<&Id>) -> Result<()> {
        let now = ctx.now;
        let lost = lost(ctx.db(), user, now).await?;
        if lost.is_empty() {
            return Ok(());
        }
        stop(ctx, "id", lost).await
    }

    /// Their cards and comments stay, as in 1.x. Their place on a board is their
    /// own and goes.
    async fn account(ctx: &mut Ctx, user: &Id) -> Result<()> {
        let boards: Vec<String> = sqlx::query_scalar(
            "WITH gone AS (DELETE FROM board_members WHERE user_id = $1 RETURNING board_id)
             UPDATE boards SET revision = revision + 1 FROM gone WHERE id = gone.board_id
             RETURNING id",
        )
        .bind(user.as_str())
        .fetch_all(ctx.db())
        .await?;
        for board in boards {
            super::board_changed(ctx, &stored_id(board)?);
        }
        Ok(())
    }
}
