use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};

#[derive(Clone)]
pub struct Session {
    pub author: String,
    token_hash: Vec<u8>,
    pub epoch: i64,
}

const ACCESS: &str = "SELECT 1 FROM sessions s
    JOIN members m ON s.member=m.name
    JOIN grants g ON g.member=m.name
    JOIN channels c ON c.id=g.channel AND c.workspace=m.workspace
    WHERE s.token_hash=$1 AND s.member=$2 AND g.channel='design'
    AND s.expires>clock_timestamp() AND floor(extract(epoch FROM s.expires))::bigint=$3";

impl Session {
    pub async fn authenticate(pool: &PgPool, token: &str) -> Result<Option<Self>, sqlx::Error> {
        let token_hash = Sha256::digest(token).to_vec();
        let row = sqlx::query_as::<_, (String, i64)>(
            "SELECT member, floor(extract(epoch FROM expires))::bigint
             FROM sessions WHERE token_hash=$1 AND expires>clock_timestamp()",
        )
        .bind(&token_hash)
        .fetch_optional(pool)
        .await?;
        Ok(row.map(|(author, epoch)| Self {
            author,
            token_hash,
            epoch,
        }))
    }

    pub async fn allowed(&self, db: &mut PgConnection, lock: bool) -> Result<bool, sqlx::Error> {
        let locked;
        let query = if lock {
            locked = format!("{ACCESS} FOR SHARE OF s,m,g FOR KEY SHARE OF c");
            &locked
        } else {
            ACCESS
        };
        Ok(sqlx::query(query)
            .bind(&self.token_hash)
            .bind(&self.author)
            .bind(self.epoch)
            .fetch_optional(db)
            .await?
            .is_some())
    }

    pub async fn begin_delivery(&self, pool: &PgPool) -> Result<Option<i64>, sqlx::Error> {
        let mut tx = pool.begin().await?;
        if !self.allowed(&mut tx, true).await? {
            return Ok(None);
        }
        let id = sqlx::query_scalar(
            "INSERT INTO deliveries(token_hash,member,expires,workspace,channel)
             SELECT token_hash,member,expires,workspace,'design'
             FROM sessions JOIN members ON member=name WHERE token_hash=$1
             RETURNING id",
        )
        .bind(&self.token_hash)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Some(id))
    }
}

pub async fn finish_delivery(pool: &PgPool, id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM deliveries WHERE id=$1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}
