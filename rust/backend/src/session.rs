use crate::{Error, Result, licensing};
use aulora_api::Id;
use sha2::{Digest, Sha256};
use sqlx::PgConnection;

/// How long a session lasts without activity, as in 1.x.
pub(crate) const SESSION_MS: i64 = 30 * 24 * 60 * 60 * 1000;
const TOUCH_MS: i64 = 5 * 60 * 1000;

/// The signed-in account behind a request. Proven again in every transaction.
#[derive(Clone, Debug)]
pub struct Caller {
    pub user: Id,
    pub session: Id,
    token_hash: Vec<u8>,
}

pub fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

impl Caller {
    /// Under which name it takes places for what costs much memory.
    pub(crate) fn places(&self) -> String {
        format!("user:{}", self.user)
    }

    pub async fn authenticate(db: &mut PgConnection, token: &str, now: i64) -> Result<Self> {
        let caller = Self::find(db, token_hash(token), now, false).await?;
        caller.touch(db, now).await?;
        Ok(caller)
    }

    /// Notes the activity and extends the session, so that people stay signed
    /// in while they use Aulora. A row that is busy is left for the next time.
    /// A bot's session was never proven by a person, and ends when it ends.
    async fn touch(&self, db: &mut PgConnection, now: i64) -> Result<()> {
        let touched = sqlx::query(
            "UPDATE sessions SET seen_at = $2, expires_at = CASE WHEN proven_at IS NULL
                THEN expires_at ELSE greatest(expires_at, $2 + $3) END
             WHERE id = (SELECT id FROM sessions WHERE id = $1 AND revoked_at IS NULL
                AND (seen_at IS NULL OR seen_at <= $2 - $4) FOR UPDATE SKIP LOCKED)",
        )
        .bind(self.session.as_str())
        .bind(now)
        .bind(SESSION_MS)
        .bind(TOUCH_MS)
        .execute(&mut *db)
        .await?;
        if touched.rows_affected() > 0 {
            licensing::seen(db, &self.user, now).await;
        }
        Ok(())
    }

    /// Reads the session again. With `lock`, a revocation waits for this
    /// transaction to end, or this transaction sees the revocation.
    pub(crate) async fn again(&self, db: &mut PgConnection, now: i64, lock: bool) -> Result<()> {
        let current = Self::find(db, self.token_hash.clone(), now, lock).await?;
        if current.user == self.user && current.session == self.session {
            Ok(())
        } else {
            Err(Error::sign_in())
        }
    }

    async fn find(
        db: &mut PgConnection,
        token_hash: Vec<u8>,
        now: i64,
        lock: bool,
    ) -> Result<Self> {
        const FIND: &str = "SELECT s.user_id, s.id FROM sessions s JOIN users u ON u.id = s.user_id
            WHERE s.token_hash = $1 AND s.revoked_at IS NULL AND s.expires_at > $2
            AND u.disabled_at IS NULL";
        const LOCK: &str = "SELECT s.user_id, s.id FROM sessions s JOIN users u ON u.id = s.user_id
            WHERE s.token_hash = $1 AND s.revoked_at IS NULL AND s.expires_at > $2
            AND u.disabled_at IS NULL FOR SHARE OF s, u";
        let (user, session) = sqlx::query_as::<_, (String, String)>(if lock { LOCK } else { FIND })
            .bind(&token_hash)
            .bind(now)
            .fetch_optional(db)
            .await?
            .ok_or_else(Error::sign_in)?;
        Ok(Self {
            user: stored_id(user)?,
            session: stored_id(session)?,
            token_hash,
        })
    }
}

/// An ID read back from the database.
pub fn stored_id(value: String) -> Result<Id> {
    Id::new(value).ok_or_else(|| Error::Internal(anyhow::anyhow!("a stored ID is malformed")))
}

/// A new ID. The first 12 digits are the time, so that new rows sit together
/// in an index. The other 80 bits are random.
pub fn new_id(now: i64) -> Id {
    let random = rand::random::<u128>() >> 48;
    Id::new(format!("{:012x}{random:020x}", now.max(0))).expect("hexadecimal is a valid ID")
}
