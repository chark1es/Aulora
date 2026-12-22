#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(32)
        .connect(&std::env::var("DATABASE_URL")?)
        .await?;
    let app = aulora_server::app(pool.clone()).await?;
    let _instance = aulora_server::reclaim(&pool).await?;
    // TLS terminates at the test ingress. Never expose fixture sessions publicly.
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 38124)).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
