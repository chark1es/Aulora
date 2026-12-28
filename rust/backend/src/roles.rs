//! Two database roles. One owns the tables and runs the migrations. The server
//! connects as another one, so that a mistake or an injected statement can't
//! switch off the triggers that protect second factors.
use anyhow::{Context, ensure};
use sqlx::PgPool;

/// Gives the serving role what it needs on every table, and only reading and
/// adding on the tables that a feature listed as append-only.
pub(crate) async fn grant(
    owner: &PgPool,
    serving: &PgPool,
    append_only: &[&str],
) -> anyhow::Result<()> {
    let role: String = sqlx::query_scalar("SELECT current_user::text")
        .fetch_one(serving)
        .await?;
    // A new table must never be writable for a moment and then not.
    let mut tx = owner.begin().await?;
    let mut statements = vec![
        "GRANT USAGE ON SCHEMA %1$I TO %2$I",
        "GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA %1$I TO %2$I",
        "GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA %1$I TO %2$I",
        "REVOKE ALL ON %1$I._sqlx_migrations FROM %2$I",
    ]
    .into_iter()
    .map(|sql| (sql, ""))
    .collect::<Vec<_>>();
    for table in append_only {
        statements.push(("REVOKE UPDATE, DELETE ON %1$I.%3$I FROM %2$I", table));
    }
    for (template, table) in statements {
        // Postgres quotes the names.
        let sql: String =
            sqlx::query_scalar("SELECT format($1::text, current_schema(), $2::text, $3::text)")
                .bind(template)
                .bind(&role)
                .bind(table)
                .fetch_one(&mut *tx)
                .await?;
        sqlx::raw_sql(&sql)
            .execute(&mut *tx)
            .await
            .context("couldn't grant the server its rights")?;
    }
    tx.commit().await?;
    Ok(())
}

/// Fails if the serving role owns a table or can act as its owner, as a
/// superuser can.
pub(crate) async fn check(serving: &PgPool) -> anyhow::Result<()> {
    let owned: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
         WHERE n.nspname = current_schema() AND c.relkind IN ('r', 'p')
            AND pg_has_role(current_user, c.relowner, 'MEMBER')",
    )
    .fetch_one(serving)
    .await?;
    ensure!(
        owned == 0,
        "DATABASE_URL connects as a role that owns the tables, so nothing would protect second \
         factors from it. Set AULORA_MIGRATION_DATABASE_URL to the owner and DATABASE_URL to a \
         role that owns nothing"
    );
    Ok(())
}
