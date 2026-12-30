use crate::{Error, Result, licensing};
use aulora_api::{Id, SessionOver};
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
        const FIND: &str = "SELECT s.user_id, s.id, s.expires_at, s.revoked_at, s.reason,
            u.disabled_at IS NOT NULL FROM sessions s JOIN users u ON u.id = s.user_id
            WHERE s.token_hash = $1";
        const LOCK: &str = "SELECT s.user_id, s.id, s.expires_at, s.revoked_at, s.reason,
            u.disabled_at IS NOT NULL FROM sessions s JOIN users u ON u.id = s.user_id
            WHERE s.token_hash = $1 FOR SHARE OF s, u";
        type Row = (String, String, i64, Option<i64>, Option<String>, bool);
        let row = sqlx::query_as::<_, Row>(if lock { LOCK } else { FIND })
            .bind(&token_hash)
            .fetch_optional(&mut *db)
            .await?;
        // Whoever made a token up learns nothing else than somebody without any.
        let (user, session, expires_at, revoked_at, reason, disabled) =
            row.ok_or_else(Error::sign_in)?;
        if disabled || revoked_at.is_some() || expires_at <= now {
            let reason = match revoked_at {
                Some(_) => reason.as_deref().and_then(SessionOver::named),
                None => Some(SessionOver::RanOut),
            };
            return Err(match (disabled, reason) {
                (true, _) => Error::signed_out(Some(SessionOver::Ended)),
                (false, reason) => {
                    let at = revoked_at.unwrap_or(now);
                    Error::signed_out(since(db, &user, at, reason).await?)
                }
            });
        }
        Ok(Self {
            user: stored_id(user)?,
            session: stored_id(session)?,
            token_hash,
        })
    }
}

/// The account can have been removed or banned after its session ended by itself. Then there is
/// nothing to come back to.
///
/// That counts only for a session that ended (`at`) after the last restore. For an older one, who
/// is a member is as old as the backup too, and somebody can have come back since. Then the first
/// reason stands, and without one there is none.
async fn since(
    db: &mut PgConnection,
    user: &str,
    at: i64,
    reason: Option<SessionOver>,
) -> Result<Option<SessionOver>> {
    if matches!(reason, None | Some(SessionOver::Ended)) {
        return Ok(reason);
    }
    // Every restore writes its time into `streams_from`.
    let stands: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM members WHERE user_id = $1)
            OR EXISTS (SELECT 1 FROM installation WHERE streams_from >= $2)",
    )
    .bind(user)
    .bind(at)
    .fetch_one(db)
    .await?;
    Ok(reason.filter(|_| stands).or(Some(SessionOver::Ended)))
}

/// An ID read back from the database.
pub fn stored_id(value: String) -> Result<Id> {
    Id::new(value).ok_or_else(|| Error::Internal(anyhow::anyhow!("a stored ID is malformed")))
}

/// A new ID. The first 12 digits are the time, so that new rows sit together
/// in an index, and clients can tell which channel is new. The other 80 bits are random.
pub fn new_id(now: i64) -> Id {
    let random = rand::random::<u128>() >> 48;
    Id::new(format!("{:012x}{random:020x}", now.max(0))).expect("hexadecimal is a valid ID")
}
