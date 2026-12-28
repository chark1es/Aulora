//! What a restore has to do with the log, on a restored database that no server has
//! opened yet. See the README for when.
use super::{Log, Storage, open};
use crate::{Error, Settings};
use aulora_crypto::Keyring;
use aulora_files::{Loss, Restored};
use sqlx::PgPool;
use std::sync::Weak;

/// What [`verify_restore`] found.
#[derive(Debug)]
pub(crate) enum Checked {
    /// Files can be changed again.
    Open(Restored),
    /// These are missing or altered, and not all of them were accepted. Nothing was
    /// changed, and files stay closed.
    Lost(Vec<Loss>),
}

/// Closes the log until [`verify_restore`] has been through it. Never on a live database.
pub(crate) async fn mark_restored(pool: &PgPool) -> anyhow::Result<()> {
    Ok(aulora_files::mark_restored(pool).await?)
}

/// Reads every object that a version needs. If all are whole, files open again. Those
/// that are not are given up if their keys are in `accepted`: their versions then say
/// that they are lost, for good.
pub(crate) async fn verify_restore(
    pool: &PgPool,
    keys: &Keyring,
    settings: &Settings,
    accepted: &[String],
) -> anyhow::Result<Checked> {
    let log = without_server(pool, keys, settings).await;
    // The details go to the log of this process, as they would from a server.
    let log = log.map_err(|e| anyhow::anyhow!(e.into_failure().message))?;
    match log.accept_losses(accepted).await {
        Ok(restored) => Ok(Checked::Open(restored)),
        Err(aulora_files::Error::Losses(losses)) => Ok(Checked::Lost(losses)),
        Err(e) => Err(e.into()),
    }
}

/// Gives the objects that [`verify_restore`] took over their size in the bucket, so that
/// they count as deleted bytes. Before sealing they were a few bytes less.
pub(crate) async fn measure(pool: &PgPool, bucket: &[(String, i64)]) -> sqlx::Result<()> {
    let (keys, sizes): (Vec<&str>, Vec<i64>) = bucket
        .iter()
        .map(|(key, size)| (key.as_str(), *size))
        .unzip();
    sqlx::query(
        "UPDATE file_objects o SET length = b.size
         FROM unnest($1::text[], $2::bigint[]) AS b(key, size)
         WHERE o.key = b.key AND o.state = 'void' AND o.length IS NULL",
    )
    .bind(&keys)
    .bind(&sizes)
    .execute(pool)
    .await?;
    Ok(())
}

async fn without_server(pool: &PgPool, keys: &Keyring, settings: &Settings) -> Result<Log, Error> {
    let storage = match settings.env.get("S3_ENDPOINT_URL") {
        Some(_) => Some(Storage::new(settings)?),
        None => None,
    };
    open(pool, keys, settings, storage, Weak::new()).await
}
