use anyhow::{anyhow, bail};
use aulora_backend::{
    Error, Settings, State, WORKER, WorkerHealth, document_worker, examine_workers, import,
    issue_setup_token, modules, recover_factor, seed_owner, spawn_workers, start,
};
use sqlx::PgPool;
use std::{net::SocketAddr, path::Path, process::ExitCode};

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
    // Nosemgrep: only fixed words, an address, a directory and a digest are accepted.
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Before the server is built, because that refuses while an import is open.
    if args.first().is_some_and(|word| word == "import") {
        return move_from_1x(&pool, &settings, &args[1..]).await;
    }
    let (router, state) = start(pool.clone(), settings, modules()).await?;
    if !args.is_empty() {
        return command(&state, &args).await;
    }
    if seed_owner(&state).await.map_err(failure)? {
        println!("the owner's account was created");
    }
    if import::open(&state).await? {
        spawn_workers(&state, 4);
    } else {
        eprintln!("this is a rehearsal of an import, so no job runs and no mail leaves");
    }
    let address = std::env::var("AULORA_LISTEN").unwrap_or_else(|_| "127.0.0.1:38200".into());
    let listener = tokio::net::TcpListener::bind(&address).await?;
    println!("listening on {address}");
    // Once, for those who never run `doctor`. Nobody waits for it.
    let looked_at = state.clone();
    tokio::spawn(async move {
        match examine_workers(&looked_at).await {
            (WorkerHealth::Ok, said) => println!("{said}"),
            (_, said) => eprintln!("warning: {said}"),
        }
    });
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
        _ => bail!(
            "usage: aulora [setup-token [--rotate] | recover-factor <email> | import <directory> ...]"
        ),
    }
    Ok(())
}

const IMPORT_USAGE: &str =
    "usage: aulora import <directory> --digest <sha256> [--rehearsal] [--json]
       aulora import --verify <directory> [--accept-rejected <number>] [--json]";

/// Moves the export of a frozen 1.x server into an empty database.
async fn move_from_1x(pool: &PgPool, settings: &Settings, args: &[String]) -> anyhow::Result<()> {
    let (mut directory, mut digest, mut accepted) = (None, None, 0);
    let (mut verify, mut rehearsal, mut json) = (false, false, false);
    let usage = || anyhow!(IMPORT_USAGE);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--verify" => verify = true,
            "--rehearsal" => rehearsal = true,
            "--json" => json = true,
            "--digest" => digest = Some(args.next().ok_or_else(usage)?),
            "--accept-rejected" => {
                let number = args.next().ok_or_else(usage)?;
                accepted = number.parse().map_err(|_| usage())?;
            }
            option if option.starts_with("--") => return Err(usage()),
            path if directory.is_none() => directory = Some(Path::new(path)),
            _ => return Err(usage()),
        }
    }
    let directory = directory.ok_or_else(usage)?;
    let report = if verify {
        if digest.is_some() || rehearsal {
            return Err(usage());
        }
        import::verify(pool, settings, modules(), directory, accepted).await?
    } else {
        let mut options = import::Options::new(digest.ok_or_else(usage)?);
        options.rehearsal = rehearsal;
        import::run(pool, settings, modules(), directory, &options).await?
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print!("{report}");
    }
    if verify && !report.verified {
        bail!("the import isn't verified");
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
