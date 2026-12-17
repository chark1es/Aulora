use sqlx::{PgConnection, PgPool};

#[derive(Clone)]
pub struct Session {
    pub author: String,
    token: String,
    pub epoch: i64,
}

impl Session {
    pub async fn authenticate(pool: &PgPool, token: &str) -> Result<Option<Self>, sqlx::Error> {
        let row = sqlx::query_as::<_, (String, i64)>(
            "SELECT member, floor(extract(epoch FROM expires))::bigint
             FROM sessions WHERE token=$1 AND expires>clock_timestamp()",
        )
        .bind(token)
        .fetch_optional(pool)
        .await?;
        Ok(row.map(|(author, epoch)| Self {
            author,
            token: token.into(),
            epoch,
        }))
    }

    pub async fn allowed(&self, db: &mut PgConnection, lock: bool) -> Result<bool, sqlx::Error> {
        // One row in each table. Lock in session, membership, channel, grant order.
        let session = if lock {
            "SELECT 1 FROM sessions WHERE token=$1 AND member=$2 AND expires>clock_timestamp()
             AND floor(extract(epoch FROM expires))::bigint=$3 FOR UPDATE"
        } else {
            "SELECT 1 FROM sessions WHERE token=$1 AND member=$2 AND expires>clock_timestamp()
             AND floor(extract(epoch FROM expires))::bigint=$3"
        };
        if sqlx::query(session)
            .bind(&self.token)
            .bind(&self.author)
            .bind(self.epoch)
            .fetch_optional(&mut *db)
            .await?
            .is_none()
        {
            return Ok(false);
        }
        if lock {
            sqlx::query("SELECT 1 FROM members WHERE name=$1 FOR UPDATE")
                .bind(&self.author)
                .fetch_one(&mut *db)
                .await?;
            sqlx::query("SELECT 1 FROM channels WHERE id='design' FOR UPDATE")
                .fetch_one(&mut *db)
                .await?;
        }
        let grant = if lock {
            "SELECT 1 FROM grants g JOIN members m ON g.member=m.name
             JOIN channels c ON c.id=g.channel AND c.workspace=m.workspace
             WHERE g.member=$1 AND g.channel='design' FOR UPDATE OF g"
        } else {
            "SELECT 1 FROM grants g JOIN members m ON g.member=m.name
             JOIN channels c ON c.id=g.channel AND c.workspace=m.workspace
             WHERE g.member=$1 AND g.channel='design'"
        };
        Ok(sqlx::query(grant)
            .bind(&self.author)
            .fetch_optional(db)
            .await?
            .is_some())
    }
}
