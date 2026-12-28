use anyhow::{anyhow, bail};
use aulora_backend::{
    Error, PAGE_WORKER, Settings, State, WORKER, WorkerHealth, document_worker, examine_workers,
    import, issue_setup_token, modules,
    operations::{self, cli},
    page_worker, recover_factor, seed_owner, spawn_workers, start, start_serving, stopped,
    stopping,
};
use sqlx::PgPool;
use std::{net::SocketAddr, path::Path, process::ExitCode, time::Duration};
use tokio::sync::oneshot;

/// The server starts this program again for each file that it reads, with this argument.
/// That process gets no settings and must not look for any.
fn main() -> anyhow::Result<ExitCode> {
    // Nosemgrep: a fixed word and two numbers are accepted.
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((first, limits)) if first == WORKER => Ok(document_worker(limits)),
        Some((first, _)) if first == PAGE_WORKER => Ok(page_worker()),
        _ => {
            let runtime = tokio::runtime::Runtime::new()?;
            let result = runtime.block_on(serve());
            // Dropping it would wait for every thread, however long its work takes.
            runtime.shutdown_timeout(stopping::THREADS);
            result.map(|()| ExitCode::SUCCESS)
        }
    }
}

async fn serve() -> anyhow::Result<()> {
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
        // Whoever waits longer is told to come back. That is better than a server that
        // answers nobody for half a minute.
        .acquire_timeout(Duration::from_secs(5))
        .connect(&url)
        .await?;
    // Before the server is built, because that refuses while an import is open.
    if let ["import", rest @ ..] = &args[..] {
        return move_from_1x(&pool, &settings, rest).await;
    }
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
    if import::open(&state).await? {
        spawn_workers(&state);
    } else {
        eprintln!("this is a rehearsal of an import, so no job runs and no mail leaves");
    }
    operations::watch_calls(&state).await;
    println!("listening on {address}");
    // Once, for those who never run `doctor`. Nobody waits for it.
    let looked_at = state.clone();
    tokio::spawn(async move {
        match examine_workers(&looked_at).await {
            (WorkerHealth::Ok, said) => println!("{said}"),
            (_, said) => eprintln!("warning: {said}"),
        }
    });
    let (asked, told) = oneshot::channel();
    let serving = axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        stopped().await;
        let _ = asked.send(());
    });
    let asked = async {
        let _ = told.await;
    };
    stopping::serve(serving.into_future(), asked, stopping::REQUESTS).await?;
    stopping::close(&pool).await;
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

const IMPORT_USAGE: &str =
    "usage: aulora import <directory> --digest <sha256> [--rehearsal] [--json]
       aulora import --verify <directory> [--accept-rejected <number>] [--json]
       aulora import --status";

/// Moves the export of a frozen 1.x server into an empty database.
async fn move_from_1x(pool: &PgPool, settings: &Settings, args: &[&str]) -> anyhow::Result<()> {
    let (mut directory, mut digest, mut accepted) = (None, None, 0);
    let (mut verify, mut rehearsal, mut json) = (false, false, false);
    let usage = || anyhow!(IMPORT_USAGE);
    if args == ["--status"] {
        if let Some(why) = import::refusal(pool, settings).await? {
            println!("{why}");
        }
        return Ok(());
    }
    let mut args = args.iter().copied();
    while let Some(arg) = args.next() {
        match arg {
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
