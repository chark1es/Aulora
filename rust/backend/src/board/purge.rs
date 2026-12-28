//! Removes what a deleted card or board leaves behind, in small batches. Nobody
//! can see any of it by then. Every step can be repeated.
use crate::{Job, Result, Run};
use aulora_api::Id;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

const BATCH: i64 = 1000;
const CARDS: i64 = 50;

/// The comments and the activity of these cards.
async fn empty(pool: &PgPool, cards: &[String]) -> Result<()> {
    for sql in [
        "DELETE FROM card_comments WHERE id = ANY(ARRAY(
            SELECT id FROM card_comments WHERE card_id = ANY($1) LIMIT $2))",
        "DELETE FROM card_activity WHERE id = ANY(ARRAY(
            SELECT id FROM card_activity WHERE card_id = ANY($1) LIMIT $2))",
    ] {
        loop {
            let done = sqlx::query(sql)
                .bind(cards)
                .bind(BATCH)
                .execute(pool)
                .await?;
            if done.rows_affected() < BATCH as u64 {
                break;
            }
        }
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
pub(super) struct PurgeCard {
    pub card: Id,
}

impl Job for PurgeCard {
    const KIND: &'static str = "board.purge_card";

    async fn run(self, run: &Run) -> Result<()> {
        empty(run.state.pool(), &[self.card.to_string()]).await
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct PurgeBoard {
    pub board: Id,
}

impl Job for PurgeBoard {
    const KIND: &'static str = "board.purge";

    async fn run(self, run: &Run) -> Result<()> {
        let (pool, board) = (run.state.pool(), self.board.as_str());
        loop {
            let cards: Vec<String> = sqlx::query_scalar(
                "SELECT c.id FROM cards c JOIN boards b ON b.id = c.board_id
                 WHERE b.id = $1 AND b.deleted_at IS NOT NULL ORDER BY c.id LIMIT $2",
            )
            .bind(board)
            .bind(CARDS)
            .fetch_all(pool)
            .await?;
            if cards.is_empty() {
                break;
            }
            // The cards last, or a stop in between would forget their comments.
            empty(pool, &cards).await?;
            sqlx::query("DELETE FROM cards WHERE id = ANY($1)")
                .bind(&cards)
                .execute(pool)
                .await?;
        }
        let now = run.state.now();
        loop {
            let done = sqlx::query(
                "WITH gone AS (DELETE FROM board_files WHERE file_id = ANY(ARRAY(
                    SELECT f.file_id FROM board_files f JOIN boards b ON b.id = f.board_id
                    WHERE b.id = $1 AND b.deleted_at IS NOT NULL LIMIT $2)) RETURNING file_id)
                 INSERT INTO board_files_released SELECT file_id, $3 FROM gone
                 ON CONFLICT DO NOTHING",
            )
            .bind(board)
            .bind(BATCH)
            .bind(now)
            .execute(pool)
            .await?;
            if done.rows_affected() == 0 {
                break;
            }
        }
        sqlx::query("DELETE FROM boards WHERE id = $1 AND deleted_at IS NOT NULL")
            .bind(board)
            .execute(pool)
            .await?;
        Ok(())
    }
}
