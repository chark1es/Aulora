use crate::{Error, Result};
use aulora_api::Id;
use sha2::{Digest, Sha256};
use sqlx::PgConnection;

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
    pub async fn authenticate(db: &mut PgConnection, token: &str, now: i64) -> Result<Self> {
        Self::find(db, token_hash(token), now, false).await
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
