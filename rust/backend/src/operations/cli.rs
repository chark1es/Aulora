//! `aulora <command>`: what an operator does at the machine. In the containers
//! it runs with `docker compose exec server /aulora …` or, for what needs the
//! owner of the database, `docker compose run --rm operator …`.
use super::{
    archive, backup, database, doctor, host, jobs, replaced, restore, restore::Mode, store,
    store::Store,
};
use crate::{Clock, Env, State, installation, mail, reseal, stopping};
use anyhow::{Context as _, anyhow, bail, ensure};
use aulora_operator::key::MERGE;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::json;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub const USAGE: &str = "\
usage: aulora [command]

Without a command it serves.

In the running server:
  setup-token [--rotate]          a token for the first owner
  recover-factor <email>          remove a lost second factor
  test-mail <email>               send a test mail and finish the setup
  doctor [--json]                 check everything and say what is wrong
  jobs [dead]                     background work, or what gave up
  jobs retry|discard <id|kind>    queue or remove jobs that gave up
  rotate-key                      seal new data with the configured key version
  keys [--json]                   every key version, and what still needs an older one
  prove-key <version>             whether what it is given to read opens that version
  remove-key <version>            forget an older one that nothing here needs
  held                            whether it sends nothing on purpose, and why
  go-live                         let a restored copy act as the real server

In a container of its own:
  import <folder> --digest <sha256>   move the export of a 1.x server in
  import --verify <folder>            compare it with the export
  import --status                     say why no server may start on it
  setup-database                  roles, database, migrations and rights
  schema                          the newest migration, how many ran, and a digest of all
  backup run|watch|list           make one, serve requests and nights, list
  backup list --here              only those on this machine
  backup fetch <name>             bring one back from off site
  backup pin [<name>…]            retention leaves these alone, and no others
  backup vault [<name>]           the closed storage of the bundled Vault, or whether
                                  the newest one has it
  restore <name>                  try a backup and throw the copy away
  restore <name> --replace        put it in place of the live database
  restore <name> --rewind         for auloractl alone: undo an update that is still on
                                  trial. It takes only the backup from before that
      --force                     even if the backup isn't whole. It needs its active key
  restore undo                    go back to the database from before a restore
      --force                     even if stored files are lost, for good, or an older
                                  key isn't here
  restore forget                  remove databases that restores replaced
  trial begin|end                 let a new version prove itself, or accept it

  health                          exit with 0 if the server is ready
      --open                      and lets people in, so isn't on trial
  settings                        every setting, as Markdown
  files                           the files of this version's deployment";

/// Why not even `--force` puts this database in place.
fn locked() -> String {
    format!(
        "the key that this database seals with isn't here, so nothing was changed. No server starts \
         without it, so --force doesn't help either. If `auloractl key remove` took it out, first \
         {MERGE}. If a key manager has it, that has to be open"
    )
}

/// Commands that need no running server. `None` if it isn't one of them.
pub async fn alone(args: &[&str]) -> Option<anyhow::Result<()>> {
    let env = Env::process();
    Some(match args {
        ["help" | "--help" | "-h"] => {
            println!("{USAGE}");
            Ok(())
        }
        ["health"] => health(&env, false).await,
        ["health", "--open"] => health(&env, true).await,
        ["trial", "begin"] => trial(&env, Some(Clock::System.now())).await,
        ["trial", "end"] => trial(&env, None).await,
        ["settings"] => {
            print!("{}", aulora_operator::settings::markdown());
            Ok(())
        }
        ["files"] => {
            println!("{}", aulora_operator::files::json());
            Ok(())
        }
        ["setup-database"] => setup(&env).await,
        ["schema"] => schema(&env).await,
        ["backup", rest @ ..] => backups(&env, rest).await,
        ["restore", rest @ ..] => restores(&env, rest).await,
        _ => return None,
    })
}

async fn setup(env: &Env) -> anyhow::Result<()> {
    store::check(env)?;
    database::setup(env).await?;
    if let Some(store) = Store::of_server(env)? {
        let mut tries = 0;
        while let Err(e) = store.create().await {
            // Storage starts at the same time as this does.
            if tries == 60 {
                return Err(e);
            }
            tries += 1;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
    println!("the database and storage are ready");
    Ok(())
}

/// So that an updater can tell whether a version changed the database.
async fn schema(env: &Env) -> anyhow::Result<()> {
    let owner = database::Connection::from_env(env, "AULORA_MIGRATION_DATABASE_URL")?;
    let pool = owner.pool().await?;
    let mut db = pool.acquire().await?;
    let (newest, count): (i64, i64) =
        sqlx::query_as("SELECT coalesce(max(version), 0), count(*) FROM _sqlx_migrations")
            .fetch_one(&mut *db)
            .await?;
    // More may only follow at the end: `auloractl` compares what two versions both say.
    println!(
        "{newest}:{count}:{}",
        installation::fingerprint(&mut db).await?
    );
    Ok(())
}

async fn backups(env: &Env, args: &[&str]) -> anyhow::Result<()> {
    match args {
        ["watch"] => {
            let runner = backup::Runner::from_env(env).await?;
            tokio::select! {
                result = runner.watch() => result,
                () = crate::stopped() => {
                    // Whoever makes the next one finds out by itself, only later.
                    let noted = tokio::time::timeout(stopping::LAST_WORD, runner.give_up());
                    noted.await.context("the database didn't answer")?
                }
            }
        }
        ["run"] | ["run", "--update"] => {
            let trigger = if args.len() == 2 { "update" } else { "manual" };
            let name = backup::Runner::from_env(env).await?.once(trigger).await?;
            println!("{name}");
            Ok(())
        }
        // For the way back from an update, which must not wait for a store elsewhere.
        ["list", "--here"] => {
            for name in backup::archive_of(env).names()? {
                println!("{name}");
            }
            Ok(())
        }
        ["list"] => {
            for name in backup::archive_of(env).names()? {
                println!("{name}");
            }
            for copy in backup::copies(env).await? {
                let whose = if copy.ours {
                    String::new()
                } else {
                    format!(", {}", aulora_operator::key::OF_ANOTHER)
                };
                println!("{} (off site{whose})", copy.called());
            }
            Ok(())
        }
        ["pin", names @ ..] => backup::archive_of(env).pin(names),
        ["fetch", name] => backup::bring_back(env, name).await,
        ["vault"] => {
            let archive = backup::archive_of(env);
            let newest = archive.names()?.pop().context("there is no backup yet")?;
            archive.vault(&archive.manifest(&newest)?).await?;
            println!("{newest}");
            Ok(())
        }
        // For auloractl, which puts it into the empty Vault of a new machine.
        ["vault", name] => {
            let archive = backup::archive_of(env);
            let storage = archive.vault(&archive.manifest(name)?).await?;
            println!("{}", STANDARD.encode(storage));
            Ok(())
        }
        _ => bail!("{USAGE}"),
    }
}

async fn restores(env: &Env, args: &[&str]) -> anyhow::Result<()> {
    if args == ["forget"] {
        for name in restore::Restore::new(env).await?.forget().await? {
            println!("removed {name}");
        }
        return Ok(());
    }
    if let ["undo", rest @ ..] = args {
        let force = match rest {
            [] => false,
            ["--force"] => true,
            _ => bail!("{USAGE}"),
        };
        let report = restore::Restore::new(env).await?.undo(force).await?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        ensure!(report.exchanged || !report.locked, "{}", locked());
        ensure!(
            report.exchanged || report.problems.is_empty(),
            "a key that the old database needs isn't here, so nothing was changed. If `auloractl \
             key remove` took it out, {MERGE}. --force goes back without it. Then nobody can read \
             what it sealed, and what a device sends once more from that time is refused. It also \
             gives up stored files that are missing, for good"
        );
        ensure!(
            report.exchanged,
            "stored files are missing, so nothing was changed. --force gives them up for good"
        );
        return Ok(());
    }
    let mut mode = Mode::Trial;
    let (mut name, mut force) = (None, false);
    for arg in args {
        match *arg {
            "--replace" => mode = Mode::Replace,
            "--rewind" => mode = Mode::Rewind,
            "--force" => force = true,
            other if name.is_none() && !other.starts_with('-') => name = Some(other),
            _ => bail!("{USAGE}"),
        }
    }
    let name = name.ok_or_else(|| anyhow!("{USAGE}"))?;
    let report = restore::Restore::new(env)
        .await?
        .run(name, mode, force)
        .await?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    if mode == Mode::Trial {
        restore::note(env, &report).await;
    }
    let done = if mode == Mode::Trial {
        report.passed()
    } else {
        report.exchanged
    };
    ensure!(done || !report.locked, "{}", locked());
    ensure!(done, "the backup isn't whole, so nothing was changed");
    Ok(())
}

/// What `auloractl` says about a new version. See `waiting.rs`.
async fn trial(env: &Env, since: Option<i64>) -> anyhow::Result<()> {
    let owner = database::Connection::from_env(env, "AULORA_MIGRATION_DATABASE_URL")?;
    installation::set_trial(&owner.pool().await?, since).await
}

/// Asks the server in this container, which has no other program to do it. One
/// that is on trial is well, but not `open`.
async fn health(env: &Env, open: bool) -> anyhow::Result<()> {
    let listen = env.get("AULORA_LISTEN").unwrap_or("127.0.0.1:38200");
    let port = listen.rsplit(':').next().unwrap_or("38200");
    let ask = async {
        let mut stream = tokio::net::TcpStream::connect(format!("127.0.0.1:{port}")).await?;
        let request = "GET /health/ready HTTP/1.0\r\nhost: localhost\r\n\r\n";
        stream.write_all(request.as_bytes()).await?;
        let mut answer = Vec::new();
        stream.take(64).read_to_end(&mut answer).await?;
        std::io::Result::Ok(answer)
    };
    let answer = tokio::time::timeout(Duration::from_secs(4), ask).await??;
    let status = answer.split(|byte| *byte == b' ').nth(1);
    let on_trial = !open && status == Some(b"202".as_slice());
    ensure!(on_trial || status == Some(b"200".as_slice()), "not ready");
    Ok(())
}

/// What somebody gave it to read, so that it is in no list of processes.
async fn told() -> anyhow::Result<String> {
    let read = tokio::task::spawn_blocking(|| {
        use std::io::Read;
        let mut text = String::new();
        std::io::stdin().take(64 * 1024).read_to_string(&mut text)?;
        std::io::Result::Ok(text)
    });
    Ok(read.await??)
}

/// Commands that use the running server's settings and keys.
pub async fn with_state(state: &State, args: &[&str]) -> Option<anyhow::Result<()>> {
    Some(match args {
        ["test-mail", to] => test_mail(state, to).await,
        ["doctor"] => examine(state, false).await,
        ["doctor", "--json"] => examine(state, true).await,
        ["held"] => {
            // For auloractl: what it is, and in the second line why.
            if let Some(why) = state.held() {
                let what = if state.is_rehearsal() {
                    "rehearsal"
                } else {
                    "copy"
                };
                println!("{what}\n{why}");
            }
            Ok(())
        }
        ["go-live"] => go_live(state).await,
        ["rotate-key"] => rotate_key(state).await,
        ["keys"] => keys(state, false).await,
        ["keys", "--json"] => keys(state, true).await,
        ["prove-key", version] => prove_key(state, version).await,
        ["remove-key", version] => remove_key(state, version).await,
        ["jobs", rest @ ..] => work(state, rest).await,
        ["updates", rest @ ..] => updates(state, rest).await,
        _ => return None,
    })
}

async fn test_mail(state: &State, to: &str) -> anyhow::Result<()> {
    mail::send_test(state, None, to)
        .await
        .map_err(|e| anyhow!(e.into_failure().message))?;
    println!("the relay accepted a test mail to {to}");
    Ok(())
}

async fn examine(state: &State, json: bool) -> anyhow::Result<()> {
    use doctor::Level;
    let findings = doctor::examine(state, doctor::Effort::Full).await;
    if json {
        println!("{}", serde_json::to_string_pretty(&findings)?);
    } else {
        for finding in &findings {
            let mark = match finding.level {
                Level::Ok => "ok     ",
                Level::Warning => "warning",
                Level::Broken => "BROKEN ",
                Level::Off => "off    ",
            };
            println!("{mark}  {}: {}", finding.what, finding.detail);
        }
    }
    let broken = findings.iter().any(|f| f.level == Level::Broken);
    ensure!(!broken, "something is broken, see above");
    Ok(())
}

async fn go_live(state: &State) -> anyhow::Result<()> {
    ensure!(
        !state.is_rehearsal(),
        "this is a rehearsal of the move from 1.x, and it can never become the real server. Remove \
         its data and import the final export without --rehearsal"
    );
    if installation::go_live(state.pool(), &state.settings().origin).await? {
        println!("After a restore:");
        for line in restore::returned(state.pool(), state.now()).await? {
            println!("- {line}");
        }
        println!("this is the real server now. Restart it so that it sends again");
    } else {
        println!("nothing was held back");
    }
    Ok(())
}

async fn rotate_key(state: &State) -> anyhow::Result<()> {
    let version = crate::keys::rotate_now(state.pool(), state.settings()).await?;
    println!(
        "version {version} is active. Every running server uses it within a minute, and then \
         seals again what an older one has sealed. Older versions must stay configured until \
         `aulora keys` says that nothing needs them, and longer for backups"
    );
    Ok(())
}

async fn keys(state: &State, json: bool) -> anyhow::Result<()> {
    let list = async {
        let mut db = state.pool().acquire().await?;
        let progress = reseal::progress(state, &mut db).await?;
        Ok::<_, crate::Error>((reseal::older(&mut db).await?, progress))
    };
    let (older, progress) = list.await.map_err(|e| anyhow!(e.into_failure().message))?;
    let active = state.keys().active_version();
    // They can have what was sealed before anybody changed the key.
    let kept = replaced::put_aside(state.pool()).await?;
    if json {
        let list: Vec<_> = older
            .iter()
            .map(|key| {
                json!({
                    "version": key.version, "unusedSince": key.unused_since,
                    "backupsBefore": key.unused_since.map(archive::name),
                    "checkedAt": key.checked_at, "usedBy": key.used_by,
                })
            })
            .collect();
        println!("{}", json!({"active": active, "older": list, "kept": kept}));
        return Ok(());
    }
    println!("version {} is active", active.as_deref().unwrap_or("?"));
    if let Some(now) = progress.filter(|now| now.finished < now.places) {
        println!(
            "everything is being sealed again with it: {} of {} places are done",
            now.finished, now.places
        );
    }
    if !older.is_empty() && !kept.is_empty() {
        println!("{}", also_in(&kept));
    }
    for key in older {
        let version = &key.version;
        match key.unused_since {
            Some(since) => println!(
                "version {version}: nothing here needs it. Backups from before {} still do",
                reseal::day(since)
            ),
            None if key.used_by.is_empty() => println!("version {version}: still needed"),
            None => println!(
                "version {version}: still needed for {}",
                reseal::told(&key.used_by)
            ),
        }
    }
    Ok(())
}

/// Who else can need an older key, and nobody has looked there.
fn also_in(kept: &[String]) -> String {
    format!(
        "these databases from before a restore or an update are still here, and may need every \
         older version: {}",
        kept.join(", ")
    )
}

/// `auloractl key remove` asks this about the file that it is going to leave behind.
async fn prove_key(state: &State, version: &str) -> anyhow::Result<()> {
    crate::keys::proves(state.pool(), state.settings(), version, &told().await?).await?;
    println!("this is the key of version {version}");
    Ok(())
}

/// `auloractl key remove` calls it, and then takes the key out of the settings.
async fn remove_key(state: &State, version: &str) -> anyhow::Result<()> {
    let since = reseal::remove(state, version).await?;
    println!(
        "version {version} is removed. Every backup from before {} still needs it. Keep the key \
         for as long as you keep one of them",
        reseal::day(since)
    );
    let kept = replaced::put_aside(state.pool()).await?;
    if !kept.is_empty() {
        println!("{}. Keep the key for them too", also_in(&kept));
    }
    Ok(())
}

async fn work(state: &State, args: &[&str]) -> anyhow::Result<()> {
    let (pool, now) = (state.pool(), state.now());
    match args {
        [] => println!("{}", jobs::summary(pool, now).await?.join("\n")),
        ["dead"] => println!("{}", jobs::dead(pool).await?.join("\n")),
        ["retry", which] => println!("{} queued again", jobs::retry(pool, which, now).await?),
        ["discard", which] => println!("{} removed", jobs::discard(pool, which).await?),
        _ => bail!("{USAGE}"),
    }
    Ok(())
}

async fn updates(state: &State, args: &[&str]) -> anyhow::Result<()> {
    match args {
        ["poll"] => {
            if let Some(request) = host::poll(state.pool(), state.now()).await? {
                println!("{request}");
            }
            Ok(())
        }
        ["approved"] => {
            let version = host::approved(state.pool()).await?;
            println!("{}", version.context("nobody has approved of a version")?);
            Ok(())
        }
        ["report"] => host::report(state.pool(), &told().await?, state.now()).await,
        _ => bail!("{USAGE}"),
    }
}
