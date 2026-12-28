use anyhow::{anyhow, bail};
use aulora_backend::{
    Error, Settings, State, issue_setup_token, modules, operations::cli, recover_factor,
    seed_owner, spawn_workers, start, start_serving, stopped,
};
use std::net::SocketAddr;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Nosemgrep: only fixed words, an address, a backup's name and an ID are accepted.
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if let Some(result) = cli::alone(&args).await {
        return result;
    }
    let mut settings = Settings::from_env()?;
    if let Ok(owner) = std::env::var("AULORA_MIGRATION_DATABASE_URL") {
        settings.migrations = Some(sqlx::PgPool::connect(&owner).await?);
    }
    let url = std::env::var("DATABASE_URL").map_err(|_| anyhow::anyhow!("set DATABASE_URL"))?;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(32)
        .connect(&url)
        .await?;
    if !args.is_empty() {
        settings.without_keys = true;
        let (_, state) = start(pool, settings, modules()).await?;
        return command(&state, &args).await;
    }
    let address = std::env::var("AULORA_LISTEN").unwrap_or_else(|_| "127.0.0.1:38200".into());
    let started = start_serving(&pool, &settings, modules, &address).await?;
    let Some((router, state, listener)) = started else {
        return Ok(());
    };
    if seed_owner(&state).await.map_err(failure)? {
        println!("the owner's account was created");
    }
    spawn_workers(&state, 4);
    println!("listening on {address}");
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(stopped())
    .await?;
    pool.close().await;
    Ok(())
}

fn failure(e: Error) -> anyhow::Error {
    anyhow!(e.into_failure().message)
}

/// What an operator can do from the machine itself.
async fn command(state: &State, args: &[&str]) -> anyhow::Result<()> {
    if let Some(result) = cli::with_state(state, args).await {
        return result;
    }
    match args {
        ["setup-token"] | ["setup-token", "--rotate"] => {
            let token = issue_setup_token(state, args.len() == 2).await;
            match token.map_err(failure)? {
                Some(token) => println!("{token}"),
                None => eprintln!(
                    "no new token: the server has an owner, SETUP_TOKEN is set, or an earlier \
                     token still works (use --rotate to replace it)"
                ),
            }
        }
        ["recover-factor", email] => {
            recover_factor(state, email).await.map_err(failure)?;
            println!("the second factor was removed and every session ended");
        }
        _ => bail!("{}", cli::USAGE),
    }
    Ok(())
}
