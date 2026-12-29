//! What `auloractl watch` asks and reports. It runs `aulora updates …` inside
//! the server's container, so there is no address or password to protect.
use anyhow::ensure;
use aulora_operator::watch::Report;
use sqlx::PgPool;

/// Takes the owner's request, if there is one, and notes that the host lives.
pub(super) async fn poll(pool: &PgPool, now: i64) -> anyhow::Result<Option<String>> {
    let mut tx = pool.begin().await?;
    let (mut request, is_offered) = sqlx::query_as::<_, (Option<String>, bool)>(
        "SELECT request, coalesce(approved_version = latest_version, false) FROM host_updates
         FOR UPDATE",
    )
    .fetch_one(&mut *tx)
    .await?;
    // The host can have found another version since somebody approved of one.
    if request.as_deref() == Some("install") && !is_offered {
        request = None;
        sqlx::query(
            "UPDATE host_updates SET error = 'Another version was offered before the installation \
             began, so nothing was changed. Read what is new in it, and install it then.'",
        )
        .execute(&mut *tx)
        .await?;
    }
    // The host's first report comes a moment later.
    sqlx::query(
        "UPDATE host_updates SET request = NULL, seen_at = $1, phase = coalesce($2, phase)",
    )
    .bind(now)
    .bind(request.as_deref().map(super::working))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(request)
}

/// The version that the installation was approved for. The host compares it with what it has,
/// because its last report may never have arrived here.
pub(super) async fn approved(pool: &PgPool) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar("SELECT approved_version FROM host_updates")
        .fetch_one(pool)
        .await
}

pub(super) async fn report(pool: &PgPool, text: &str, now: i64) -> anyhow::Result<()> {
    let report: Report = serde_json::from_str(text)?;
    let short = |text: Option<String>, max: usize| -> Option<String> {
        text.map(|text| text.chars().take(max).collect())
    };
    let done = sqlx::query(
        "UPDATE host_updates SET phase = $1, step = $2, latest_version = $3, notes = $4,
            error = $5, automatic = $6, checked_at = coalesce($7, checked_at), seen_at = $8",
    )
    .bind(report.phase.name())
    .bind(short(report.step, 200))
    .bind(short(report.latest_version, 64))
    .bind(short(report.notes, 20_000))
    .bind(short(report.error, 1000))
    .bind(report.automatic)
    .bind(report.checked_at)
    .bind(now)
    .execute(pool)
    .await?;
    ensure!(done.rows_affected() == 1, "the update state is missing");
    Ok(())
}
