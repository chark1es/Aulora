use anyhow::{anyhow, bail};
use aulora_backend::{
    Error, Settings, State, WORKER, document_worker, issue_setup_token, modules, recover_factor,
    seed_owner, spawn_workers, start,
};
use std::{net::SocketAddr, process::ExitCode};

/// The server starts this program again for each file that it reads, with this argument.
/// That process gets no settings and must not look for any.
fn main() -> anyhow::Result<ExitCode> {
    // Nosemgrep: a fixed word and two numbers are accepted.
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((first, limits)) if first == WORKER => Ok(document_worker(limits)),
        _ => serve().map(|()| ExitCode::SUCCESS),
    }
}

#[tokio::main]
async fn serve() -> anyhow::Result<()> {
    let mut settings = Settings::from_env()?;
    if let Ok(owner) = std::env::var("AULORA_MIGRATION_DATABASE_URL") {
        settings.migrations = Some(sqlx::PgPool::connect(&owner).await?);
    }
    let url = std::env::var("DATABASE_URL").map_err(|_| anyhow::anyhow!("set DATABASE_URL"))?;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(32)
        .connect(&url)
        .await?;
    let (router, state) = start(pool.clone(), settings, modules()).await?;
    // Nosemgrep: only three fixed words and an address are accepted.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        return command(&state, &args).await;
    }
    if seed_owner(&state).await.map_err(failure)? {
        println!("the owner's account was created");
    }
    spawn_workers(&state, 4);
    let address = std::env::var("AULORA_LISTEN").unwrap_or_else(|_| "127.0.0.1:38200".into());
    let listener = tokio::net::TcpListener::bind(&address).await?;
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
async fn command(state: &State, args: &[String]) -> anyhow::Result<()> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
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
        _ => bail!("usage: aulora [setup-token [--rotate] | recover-factor <email>]"),
    }
    Ok(())
}

async fn stopped() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = terminate.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
