//! The move from 1.x. The server's own importer does the work, in a container
//! that sees the export and the database while nothing else writes to either.
use crate::{
    check,
    host::{Folder, Machine, download},
    old_env::{self, Ask},
    push,
    update::Updater,
};
use anyhow::{Context, ensure};
use std::path::Path;

const RUN: [&str; 4] = ["compose", "run", "--rm", "-T"];

#[derive(Clone, Debug)]
pub enum Step {
    /// Copies the export into the empty database, or goes on with it.
    Copy { digest: String, rehearsal: bool },
    /// Compares the database with the export. Only then may a server start.
    Verify { accept_rejected: Option<String> },
}

/// Why no server may start on this database, if an import isn't complete. A
/// database that can't be asked has another problem, which will show by itself.
pub fn refusal(machine: &dyn Machine) -> Option<String> {
    let status = [&RUN[..], &["operator", "import", "--status"]].concat();
    let why = machine.docker(&status, None).ok()?;
    let why = why.trim();
    (!why.is_empty()).then(|| format!("{why}\nOn this machine that is `auloractl import <folder>`"))
}

/// Private files of an export can be read by their owner alone, so the
/// container runs as that. Docker Desktop does this by itself.
fn owner_of(file: &Path) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        let facts = std::fs::metadata(file).ok()?;
        Some(format!("{}:{}", facts.uid(), facts.gid()))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = file;
        None
    }
}

pub fn run(
    machine: &dyn Machine,
    folder: &Folder,
    export: &Path,
    step: &Step,
    json: bool,
    old: Option<(&Path, Ask<'_>)>,
) -> anyhow::Result<()> {
    let first = "write the settings first, with auloractl install --no-start";
    folder.load().context(first)?;
    let _lock = folder.lock()?;
    if let Some((file, ask)) = old {
        old_env::run(machine, folder, file, ask)?;
    }
    let env = folder.load().context(first)?;
    // Nothing else would say that everyone's browser stays silent from now on.
    ensure!(
        env.get(push::PUBLIC).is_some() && env.get(push::PRIVATE).is_some(),
        "VAPID_PUBLIC_KEY and VAPID_PRIVATE_KEY are missing. Copy both from the old server's .env, \
         because browsers know the server by them"
    );
    let updater = Updater {
        machine,
        folder,
        progress: &|_| {},
    };
    updater.undisturbed()?;
    let export = std::path::absolute(export)?;
    let manifest = export.join("manifest.json");
    for file in [&manifest, &export.join("convex.zip")] {
        ensure!(file.is_file(), "there is no {}", file.display());
    }

    if matches!(step, Step::Copy { .. }) {
        // The files go into the storage, and once more into the first backup.
        let files = std::fs::metadata(export.join("convex.zip"))?.len();
        for warning in check::scarce(machine, files * 2) {
            machine.say(&format!("warning: {warning}"));
        }
    }

    // Here and not by the way, because the commands below would try it only once.
    // Images that were built on this machine are nowhere else.
    let ours = env.get("AULORA_TOOLS_IMAGE").unwrap_or_default();
    if ours.contains("@sha256:") {
        let images = ["postgres", "minio", "operator"];
        download(
            machine,
            &[&["compose", "pull", "--quiet"][..], &images].concat(),
        )?;
    }
    let running = ["compose", "ps", "--status", "running", "-q", "server"];
    let running = !machine.docker(&running, None)?.is_empty();
    let mount = format!("{}:/export:ro", export.display());
    let user = owner_of(&manifest);
    let mut args = RUN.to_vec();
    if let Some(user) = &user {
        args.extend(["--user", user.as_str()]);
    }
    args.extend(["--volume", mount.as_str(), "operator", "import"]);
    match step {
        Step::Copy { digest, rehearsal } => {
            args.extend(["/export", "--digest", digest.as_str()]);
            if *rehearsal {
                args.push("--rehearsal");
            }
        }
        Step::Verify { accept_rejected } => {
            args.extend(["--verify", "/export"]);
            if let Some(number) = accept_rejected {
                args.extend(["--accept-rejected", number.as_str()]);
            }
        }
    }
    if json {
        args.push("--json");
    }
    let work = || {
        machine.docker(&[&RUN[..], &["operator", "setup-database"]].concat(), None)?;
        machine.show(&args)
    };
    machine.say("Stopping the server and the backups, so that nothing else writes");
    if running {
        // It serves people, so this is hardly a database to import into. Whatever comes of it,
        // the server has to run again.
        updater.without_a_server("an import", None, work)?;
    } else {
        machine.docker(&["compose", "stop", "server", "backup"], None)?;
        work()?;
    }
    machine.say(match step {
        Step::Copy { .. } => {
            "\nNow compare it with the export: auloractl import <folder> --verify\n\
             The server stays stopped until then, and the old server is still the real one"
        }
        Step::Verify { .. } => {
            "\nNow start the server with auloractl install, and look at it before you send \
             anyone there. The old server is still the real one until then"
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        env_file::EnvFile,
        host::fake::{Fake, Temporary},
    };

    fn place() -> (Temporary, Temporary) {
        let (place, export) = (Temporary::create(), Temporary::create());
        let mut env = EnvFile::default();
        env.set(push::PUBLIC, "synthetic");
        env.set(push::PRIVATE, "synthetic");
        env.save(&place.0.env()).unwrap();
        std::fs::write(place.0.compose(), "").unwrap();
        for name in ["manifest.json", "convex.zip"] {
            std::fs::write(export.0.path().join(name), "{}").unwrap();
        }
        (place, export)
    }

    fn copy() -> Step {
        Step::Copy {
            digest: "abc".into(),
            rehearsal: false,
        }
    }

    #[test]
    fn nothing_else_runs_while_the_export_comes_in() {
        let (place, export) = place();
        let fake = Fake::new(|_| Ok(String::new()));
        run(&fake, &place.0, export.0.path(), &copy(), false, None).unwrap();
        let order = [
            "stop server backup",
            "operator setup-database",
            ":/export:ro operator import /export --digest abc",
        ]
        .map(|part| fake.position(part));
        assert!(order.is_sorted(), "{order:?}");
        assert_eq!(fake.count("up -d"), 0, "no server may start yet");
        let verify = Step::Verify {
            accept_rejected: Some("2".into()),
        };
        run(&fake, &place.0, export.0.path(), &verify, true, None).unwrap();
        assert_eq!(
            fake.count("import --verify /export --accept-rejected 2 --json"),
            1
        );
    }

    #[test]
    fn a_failed_import_leaves_the_server_stopped_unless_it_served() {
        for (served, fails) in [
            (false, "operator import"),
            (true, "operator import"),
            // Before the import began.
            (true, "operator setup-database"),
            (true, "stop server"),
        ] {
            let (place, export) = place();
            let fake = Fake::new(move |call| {
                ensure!(!call.contains(fails), "it isn't empty");
                let running = served && call.contains("ps --status running");
                Ok(if running { "id" } else { "" }.into())
            });
            assert!(run(&fake, &place.0, export.0.path(), &copy(), false, None).is_err());
            assert_eq!(fake.count("up -d"), usize::from(served), "{fails}");
            assert!(!place.0.state().join("update.json").exists());
        }
    }

    #[test]
    fn after_an_import_no_server_starts_before_the_comparison() {
        let (place, export) = place();
        let fake = Fake::new(|call| {
            Ok(if call.contains("ps --status running") {
                "id"
            } else if call.contains("import --status") {
                "the import isn't verified"
            } else {
                ""
            }
            .into())
        });
        run(&fake, &place.0, export.0.path(), &copy(), false, None).unwrap();
        assert_eq!(fake.count("up -d"), 0);
        assert!(!place.0.state().join("update.json").exists());
    }

    #[test]
    fn without_an_export_nothing_stops() {
        let (place, export) = place();
        std::fs::remove_file(export.0.path().join("convex.zip")).unwrap();
        let fake = Fake::new(|_| Ok(String::new()));
        assert!(run(&fake, &place.0, export.0.path(), &copy(), false, None).is_err());
        assert_eq!(fake.calls.borrow().len(), 0);
    }

    #[test]
    fn without_the_push_keys_nothing_is_imported() {
        let (place, export) = place();
        EnvFile::default().save(&place.0.env()).unwrap();
        let fake = Fake::new(|_| Ok(String::new()));
        let error = run(&fake, &place.0, export.0.path(), &copy(), false, None).unwrap_err();
        assert!(error.to_string().contains("VAPID_PUBLIC_KEY"));
        assert_eq!(fake.calls.borrow().len(), 0);
    }

    #[test]
    fn the_old_settings_come_before_the_data() {
        let (place, export) = place();
        EnvFile::default().save(&place.0.env()).unwrap();
        let old = place.0.path().join("old.env");
        std::fs::write(
            &old,
            "SITE_URL=https://team.example.com\nVAPID_PUBLIC_KEY=a\n",
        )
        .unwrap();
        let fake = Fake::new(|_| Ok(String::new()));
        let no: Ask<'_> = &|_| false;
        let path = export.0.path();
        let result = run(
            &fake,
            &place.0,
            path,
            &copy(),
            false,
            Some((old.as_path(), no)),
        );
        assert!(result.is_err());
        let said = fake.said.borrow().join("\n");
        assert!(said.contains("missing here") && said.contains("VAPID_PUBLIC_KEY"));
        assert_eq!(fake.count("operator"), 0);
    }

    #[test]
    fn an_open_import_is_named() {
        let fake = Fake::new(|_| Ok("the import from 1.x isn't verified\n".into()));
        assert!(refusal(&fake).unwrap().contains("isn't verified"));
        let fake = Fake::new(|_| Ok(String::new()));
        assert_eq!(refusal(&fake), None);
        let fake = Fake::new(|_| anyhow::bail!("no database"));
        assert_eq!(refusal(&fake), None);
    }
}
