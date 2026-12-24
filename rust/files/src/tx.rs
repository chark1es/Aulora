use crate::Error;
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use std::time::Duration;

const ATTEMPTS: u32 = 10;

/// Run a transaction again after a serialization failure or deadlock, with
/// bounded jitter. The caller reuses its IDs.
// Plain closures, not `async` ones, so that callers' futures stay `Send`.
pub(crate) async fn retry<T, F>(mut run: impl FnMut() -> F) -> Result<T, Error>
where
    F: Future<Output = Result<T, Error>>,
{
    let mut attempt = 1;
    loop {
        match run().await {
            Err(error) if error.retryable() && attempt < ATTEMPTS => {
                let jitter = rand::random_range(5..20 * u64::from(attempt) + 5);
                tokio::time::sleep(Duration::from_millis(jitter)).await;
                attempt += 1;
            }
            result => return result,
        }
    }
}

pub(crate) async fn serializable(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL SERIALIZABLE")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// For transactions that lock and then read: each statement after the lock sees
/// what the holder committed, whatever the pool's default isolation is.
pub(crate) async fn read_committed(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

pub(crate) async fn snapshot(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Share the gate for the rest of the transaction, so that a restore waits for
/// this writer.
pub(crate) async fn gate(db: &mut PgConnection) -> Result<(), Error> {
    let open = sqlx::query_scalar::<_, bool>("SELECT writes_open FROM gate FOR SHARE")
        .fetch_one(db)
        .await?;
    if open { Ok(()) } else { Err(Error::Closed) }
}
