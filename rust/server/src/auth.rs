use crate::delivery::{Delivery, INSTANCE};
use sha2::{Digest, Sha256};
use sqlx::{AssertSqlSafe, PgConnection, PgPool, SqlSafeStr as _, SqlStr};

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
    AND s.revoked_at IS NULL AND m.revoked_at IS NULL AND g.revoked_at IS NULL
    AND s.expires>clock_timestamp() AND floor(extract(epoch FROM s.expires))::bigint=$3";

impl Session {
    pub async fn authenticate(
        pool: &PgPool,
        token: &str,
    ) -> Result<Result<Self, &'static str>, sqlx::Error> {
        Self::lookup(pool, Sha256::digest(token).to_vec()).await
    }

    async fn lookup(
        pool: &PgPool,
        token_hash: Vec<u8>,
    ) -> Result<Result<Self, &'static str>, sqlx::Error> {
        let row = sqlx::query_as::<_, (String, i64, bool, bool)>(
            "SELECT s.member, floor(extract(epoch FROM expires))::bigint,
             s.revoked_at IS NOT NULL OR m.revoked_at IS NOT NULL OR g.revoked_at IS NOT NULL,
             expires <= clock_timestamp()
             FROM sessions s JOIN members m ON s.member=m.name
             LEFT JOIN grants g ON g.member=m.name AND g.channel='design'
             WHERE token_hash=$1",
        )
        .bind(&token_hash)
        .fetch_optional(pool)
        .await?;
        Ok(match row {
            None => Err("invalid"),
            Some((_, _, true, _)) => Err("revoked"),
            Some((_, _, _, true)) => Err("expired"),
            Some((author, epoch, _, _)) => Ok(Self {
                author,
                token_hash,
                epoch,
            }),
        })
    }

    pub(super) async fn rejection(
        &self,
        pool: &PgPool,
    ) -> Result<aulora_protocol::Reply, sqlx::Error> {
        use aulora_protocol::Reply;
        Ok(match Self::lookup(pool, self.token_hash.clone()).await? {
            Err("revoked") => Reply::Denied,
            Ok(current) if current.epoch == self.epoch && current.author == self.author => {
                Reply::Denied
            }
            _ => Reply::SignInRequired,
        })
    }

    pub async fn allowed(&self, db: &mut PgConnection, lock: bool) -> Result<bool, sqlx::Error> {
        let query = if lock {
            AssertSqlSafe(format!("{ACCESS} FOR SHARE OF s,m,g FOR KEY SHARE OF c")).into_sql_str()
        } else {
            SqlStr::from_static(ACCESS)
        };
        Ok(sqlx::query(query)
            .bind(&self.token_hash)
            .bind(&self.author)
            .bind(self.epoch)
            .fetch_optional(db)
            .await?
            .is_some())
    }

    pub async fn begin_delivery(&self, pool: &PgPool) -> Result<Option<Delivery>, sqlx::Error> {
        let mut tx = pool.begin().await?;
        if !self.allowed(&mut tx, true).await? {
            return Ok(None);
        }
        // Charge neither pool acquisition nor policy lock waits to the write.
        // Sample before INSERT so even a slow commit cannot extend the lease.
        let start = tokio::time::Instant::now();
        let (id, remaining) = sqlx::query_as::<_, (i64,i64)>(
            "INSERT INTO deliveries(token_hash,member,expires,workspace,channel,instance_id)
             SELECT token_hash,member,expires,workspace,'design',$2
             FROM sessions JOIN members ON member=name WHERE token_hash=$1
             RETURNING id, floor(extract(epoch FROM (expires-clock_timestamp())) * 1000000)::bigint",
        )
        .bind(&self.token_hash)
        .bind(&*INSTANCE)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Some(Delivery {
            id,
            pool: pool.clone(),
            deadline: start
                + std::time::Duration::from_micros(remaining.clamp(0, 2_000_000) as u64),
        }))
    }
}
