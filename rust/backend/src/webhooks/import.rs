//! Moves webhooks from 1.x, once. The address stays the same, because it has
//! the row's ID and a secret of which 1.x stored the same digest.
use crate::{
    Result,
    bots::imported_token,
    import::{Import, Ms, Old, Target},
};
use aulora_api::Id;
use serde::Deserialize;
use serde_json::{Value, json};

pub(super) struct Webhooks;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct WebhookRow {
    user_id: String,
    channel_id: String,
    name: String,
    token_hash: Option<String>,
    token_last4: Option<String>,
    created_by: String,
    created_at: Ms,
    last_used_at: Option<Ms>,
    deleted_at: Option<Ms>,
}

impl WebhookRow {
    /// The digest of the secret. A deleted webhook has none, whatever is left.
    fn token(&self) -> Option<&str> {
        let live = self.deleted_at.is_none();
        self.token_hash.as_deref().filter(|_| live)
    }
}

impl Import for Webhooks {
    /// With bots, as `tables.rs` has it.
    const FEATURE: &'static str = "bots";
    const TABLE: &'static str = "webhooks";
    const AFTER: &'static [(&'static str, &'static str)] = &[("access", "channels")];
    type Row = WebhookRow;

    async fn store(to: &mut Target, rows: Vec<Old<WebhookRow>>) -> Result<()> {
        let channels: Vec<&str> = rows.iter().map(|r| r.row.channel_id.as_str()).collect();
        let channels = to.stored("access", "channels", &channels).await?;
        for Old { id, row, .. } in rows {
            let ids = [&row.user_id, &row.channel_id, &row.created_by];
            if ids.into_iter().any(|id| Id::new(id.as_str()).is_none()) {
                to.reject(&id, "its author, channel or creator is damaged");
                continue;
            }
            let token = imported_token(row.token(), row.token_last4.as_deref());
            let Some((hash, hint)) = token else {
                to.reject(&id, "the digest of its secret is damaged");
                continue;
            };
            // It stays all the same, because its messages keep its name.
            if row.deleted_at.is_none() && !channels.contains(&row.channel_id) {
                to.unresolved(&id, "its channel is gone, so it posts nowhere");
            }
            // The import of messages may have made this account already.
            sqlx::query(
                "INSERT INTO users (id, created_at, disabled_at) VALUES ($1, $2, $2)
                 ON CONFLICT DO NOTHING",
            )
            .bind(&row.user_id)
            .bind(row.created_at.0)
            .execute(to.db())
            .await?;
            sqlx::query(
                "INSERT INTO webhooks (id, user_id, channel_id, name, token_hash, token_hint,
                    created_by, created_at, last_used_at, deleted_at, token_by)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10,
                    CASE WHEN $5::bytea IS NULL THEN NULL ELSE $7 END)",
            )
            .bind(&id)
            .bind(&row.user_id)
            .bind(&row.channel_id)
            .bind(&row.name)
            .bind(hash)
            .bind(hint)
            .bind(&row.created_by)
            .bind(row.created_at.0)
            .bind(row.last_used_at.map(|at| at.0))
            .bind(row.deleted_at.map(|at| at.0))
            .execute(to.db())
            .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<WebhookRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            let stored: Option<Value> = sqlx::query_scalar(
                "SELECT to_jsonb(w) - ARRAY['token_hash', 'token_by', 'token_sees',
                    'token_lost_at'] || jsonb_build_object('token',
                    encode(w.token_hash, 'hex'), 'closed', u.disabled_at IS NOT NULL)
                 FROM webhooks w JOIN users u ON u.id = w.user_id WHERE w.id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            let hint = row.token_last4.as_deref().unwrap_or("");
            let expected = json!({
                "id": id,
                "user_id": row.user_id,
                "channel_id": row.channel_id,
                "name": row.name,
                "token": row.token().map(str::to_ascii_lowercase),
                "token_hint": row.token().map(|_| hint),
                "created_by": row.created_by,
                "created_at": row.created_at.0,
                "last_used_at": row.last_used_at.map(|at| at.0),
                "deleted_at": row.deleted_at.map(|at| at.0),
                "closed": true,
            });
            if stored != Some(expected) {
                to.differs(&id, "the webhook isn't the same");
            }
        }
        Ok(())
    }
}
