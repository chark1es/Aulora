//! Removes the history of a deleted note. Nobody can read it by then.
use crate::{Job, Result, Run};
use aulora_api::Id;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub(super) struct PurgeNote {
    pub note: Id,
}

impl Job for PurgeNote {
    const KIND: &'static str = "notes.purge";

    async fn run(self, run: &Run) -> Result<()> {
        loop {
            // A row can hold two whole notes, so the batches are small.
            let done = sqlx::query(
                "DELETE FROM note_revisions WHERE id = ANY(ARRAY(
                    SELECT id FROM note_revisions WHERE note_id = $1 LIMIT 25))",
            )
            .bind(self.note.as_str())
            .execute(run.state.pool())
            .await?;
            if done.rows_affected() == 0 {
                return Ok(());
            }
        }
    }
}
