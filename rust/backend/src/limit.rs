use crate::{Address, Caller, Error, Guesses, Result, State};
use sqlx::PgConnection;

/// Takes one token from a bucket that holds `burst` and refills at `per_minute`.
///
/// Inside a command, a refused or failed command puts its token back with the
/// rest of the transaction. To count failures too, such as wrong passwords,
/// call this before the transaction begins, on a connection that you give back
/// first. Commands and queries only name their [`Guesses`].
pub async fn take(
    db: &mut PgConnection,
    now: i64,
    key: &str,
    burst: u32,
    per_minute: u32,
) -> Result<()> {
    refill(db, now, key, burst, f64::from(per_minute) / 60_000.0).await
}

/// [`take`] for a place on the Internet. With IPv6 it also counts for the wider networks
/// around it, because somebody with one of those has thousands of places. Use this for
/// every limit by address.
pub(crate) async fn take_from(
    db: &mut PgConnection,
    now: i64,
    what: &str,
    from: &Address,
    burst: u32,
    per_minute: u32,
) -> Result<()> {
    for (network, times) in from.networks() {
        let (burst, per_minute) = (
            burst.saturating_mul(times),
            per_minute.saturating_mul(times),
        );
        take(db, now, &format!("{what}:{network}"), burst, per_minute).await?;
    }
    Ok(())
}

/// Counts a try of this account, and gives the connection back.
pub(crate) async fn guess(state: &State, caller: &Caller, name: Guesses) -> Result<()> {
    let Some(name) = name else {
        return Ok(());
    };
    let mut db = state.pool().acquire().await?;
    let key = format!("{name}:{}", caller.user);
    take(&mut db, state.now(), &key, 10, 1).await
}

/// Like [`take`], for what may happen only a few times an hour.
pub async fn take_hourly(
    db: &mut PgConnection,
    now: i64,
    key: &str,
    burst: u32,
    per_hour: u32,
) -> Result<()> {
    refill(db, now, key, burst, f64::from(per_hour) / 3_600_000.0).await
}

async fn refill(db: &mut PgConnection, now: i64, key: &str, burst: u32, per_ms: f64) -> Result<()> {
    assert!(burst > 0 && per_ms > 0.0, "an empty bucket never refills");
    let left = sqlx::query_scalar::<_, f64>(
        "INSERT INTO rate_limits AS r (key, tokens, at) VALUES ($1, $2 - 1, $3)
         ON CONFLICT (key) DO UPDATE SET at = greatest(r.at, $3),
            tokens = least($2, r.tokens + greatest($3 - r.at, 0) * $4) - 1
         WHERE least($2, r.tokens + greatest($3 - r.at, 0) * $4) >= 1
         RETURNING tokens",
    )
    .bind(key)
    .bind(f64::from(burst))
    .bind(now)
    .bind(per_ms)
    .fetch_optional(db)
    .await?;
    match left {
        Some(_) => Ok(()),
        None => Err(Error::rate_limited((1.0 / per_ms).ceil() as u64)),
    }
}
