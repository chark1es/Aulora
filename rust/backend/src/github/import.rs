//! Pasted tokens of 1.x. 2.0 has no use for them, so only the fact that someone
//! had connected GitHub moves, and they are asked to connect it again.
use crate::{
    Result,
    import::{Import, Old, Reference, Target},
};
use serde::Deserialize;

pub(super) struct Tokens;

/// The token itself isn't read. It stays in the export.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TokenRow {
    user_id: String,
}

impl Import for Tokens {
    const FEATURE: &'static str = "github";
    const TABLE: &'static str = "kanbanGithub";
    const REFERENCES: &'static [Reference] = &[Reference::needs_person("userId")];
    type Row = TokenRow;

    async fn store(to: &mut Target, rows: Vec<Old<TokenRow>>) -> Result<()> {
        for old in rows {
            let done = sqlx::query(
                "INSERT INTO connections (id, user_id, service, lost, created_at, updated_at)
                 VALUES ($1, $2, 'github', 'retired', $3, $3)
                 ON CONFLICT (user_id, service) DO NOTHING",
            )
            .bind(&old.id)
            .bind(&old.row.user_id)
            .bind(old.created_at)
            .execute(to.db())
            .await?;
            if done.rows_affected() == 0 {
                to.leave(&old.id, "the same person has a token already");
                continue;
            }
            to.noted(
                &old.id,
                format!("{} has to connect GitHub again", old.row.user_id),
            );
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<TokenRow>>) -> Result<()> {
        for old in rows {
            let stored: Option<(String, i64, bool)> = sqlx::query_as(
                "SELECT user_id, created_at,
                    service = 'github' AND lost IS NOT DISTINCT FROM 'retired' AND tokens IS NULL
                 FROM connections WHERE id = $1",
            )
            .bind(&old.id)
            .fetch_optional(to.db())
            .await?;
            if stored != Some((old.row.user_id, old.created_at, true)) {
                to.differs(
                    &old.id,
                    "the connection isn't the retired one of this person",
                );
            }
        }
        Ok(())
    }
}
