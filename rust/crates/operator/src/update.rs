//! Updates and the way back.
//!
//! Nothing that runs changes until the new images are here and checked. Then
//! the proxy turns visitors away, the server stops, and a backup is made, so
//! nobody can write between the backup and the moment the new version has
//! proven itself. Until then going back loses nothing. The journal says how far
//! an update came, so that one that was interrupted can be finished or undone.
use crate::{
    env_file::{EnvFile, write_private},
    files::{self, Files},
    host::{Folder, Machine, download},
    import,
    release::{self, Release},
    vault,
};
use anyhow::{Context, bail, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// How long a new version may take from its start to its first good answer,
/// not counting the migrations.
const PATIENCE_MS: i64 = 180_000;
/// How often in a row a new version must say that it is well.
const STEADY: u32 = 5;
/// What [`Release::variables`] sets.
const VERSION_SETTINGS: [&str; 4] = [
    "AULORA_VERSION",
    "AULORA_PROXY_IMAGE",
    "AULORA_SERVER_IMAGE",
    "AULORA_TOOLS_IMAGE",
];
const MAINTENANCE: &str = "/tmp/aulora/maintenance";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Stage {
    /// The images are here.
    Ready,
    /// The server is stopped. The old files are still in place.
    Stopped,
    /// The new files are in place, and the backup is made. The new version is
    /// on trial: it does no work and lets nobody in, so going back loses nothing.
    Switched,
    /// The new version has proven itself. People may have used it since, so
    /// from here on there is only forward.
    Accepted,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Journal {
    pub stage: Stage,
    pub release: Release,
    pub files: Files,
    pub from: String,
    pub backup: Option<String>,
    /// The database's migrations before the update.
    pub schema: Option<String>,
}

/// The last update that succeeded, for `auloractl rollback`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Last {
    pub from: String,
    pub to: String,
    pub backup: String,
    pub schema_changed: bool,
    pub at: i64,
}

pub struct Updater<'a> {
    pub machine: &'a dyn Machine,
    pub folder: &'a Folder,
    /// Hears about each step, for the owner's page.
    pub progress: &'a dyn Fn(&str),
}

fn read<T: DeserializeOwned>(path: &Path) -> anyhow::Result<Option<T>> {
    match std::fs::read(path) {
        Ok(text) => serde_json::from_slice(&text)
            .map(Some)
            .with_context(|| format!("{} is damaged", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

impl Updater<'_> {
    fn journal_path(&self) -> PathBuf {
        self.folder.state().join("update.json")
    }
    fn last_path(&self) -> PathBuf {
        self.folder.state().join("last.json")
    }
    fn previous(&self) -> PathBuf {
        self.folder.state().join("previous")
    }

    pub fn journal(&self) -> anyhow::Result<Option<Journal>> {
        read(&self.journal_path())
    }
    pub fn last(&self) -> anyhow::Result<Option<Last>> {
        read(&self.last_path())
    }

    /// Whether an update stopped halfway and has to be resumed.
    pub fn interrupted(&self) -> anyhow::Result<bool> {
        Ok(self.journal()?.is_some_and(|j| j.stage != Stage::Ready))
    }

    fn write(&self, journal: &Journal) -> anyhow::Result<()> {
        write_private(&self.journal_path(), &serde_json::to_vec_pretty(journal)?)
    }
    fn step(&self, text: &str) {
        self.machine.say(text);
        (self.progress)(text);
    }
    fn compose(&self, args: &[&str]) -> anyhow::Result<String> {
        self.machine
            .docker(&[&["compose"][..], args].concat(), None)
    }
    /// Starts services, and quotes the log if one doesn't start.
    fn up(&self, more: &[&str]) -> anyhow::Result<()> {
        let result = self.compose(&[&["up", "-d"][..], more].concat());
        result.map(drop).map_err(|e| self.explained(e))
    }
    /// Compose says only that a job "didn't complete successfully". Why, is in
    /// the log of the jobs that run once before the others, or of the server.
    pub fn explained(&self, error: anyhow::Error) -> anyhow::Error {
        let mut said = String::new();
        for name in ["setup", "certificate", "server"] {
            let log = ["logs", "--no-color", "--no-log-prefix", "--tail=15", name];
            let log = self.compose(&log).unwrap_or_default();
            if !log.trim().is_empty() {
                said.push_str(&format!("\n{name}:\n{}", log.trim()));
            }
        }
        error.context(format!("not everything started. The last words:{said}\n"))
    }
    fn operator(&self, args: &[&str]) -> anyhow::Result<String> {
        self.compose(&[&["run", "--rm", "-T", "operator"][..], args].concat())
    }
    /// Lets the server do its work and people in. Harmless without a trial.
    fn end_trial(&self) -> anyhow::Result<()> {
        self.operator(&["trial", "end"]).map(drop)
    }

    /// The newest release, if its signature is good.
    pub fn check(&self) -> anyhow::Result<Release> {
        let env = self.folder.load()?;
        let own = env.get("AULORA_UPDATE_MANIFEST_URL");
        fetch(
            self.machine,
            release::address(own, env.get("AULORA_UPDATE_CHANNEL")),
            env.get("AULORA_RELEASE_PUBLIC_KEY"),
        )
    }

    pub fn current(&self) -> anyhow::Result<String> {
        let env = self.folder.load()?;
        Ok(env.get("AULORA_VERSION").unwrap_or("unknown").to_owned())
    }

    /// Fetches the images of a newer release and checks their digests, which
    /// Docker does because they are part of the names.
    pub fn download(&self, release: Release) -> anyhow::Result<()> {
        let from = self.current()?;
        ensure!(
            release.is_newer_than(&from),
            "version {} isn't newer than {from}, which runs here",
            release.version
        );
        if let Some(journal) = self.journal()? {
            ensure!(
                journal.stage == Stage::Ready,
                "an earlier update was interrupted. Run auloractl resume first"
            );
        }
        self.step(&format!("Downloading version {}", release.version));
        for image in release.images.values() {
            download(self.machine, &["pull", "--quiet", image])?;
        }
        let tools = &release.images["tools"];
        // Nothing of ours reaches this container, and it reaches nothing.
        let run = ["run", "--rm", "--network", "none", "--read-only"];
        let files = self
            .machine
            .docker(&[&run[..], &[tools.as_str(), "files"]].concat(), None)?;
        let files = files::parse(&files)?;
        self.write(&Journal {
            stage: Stage::Ready,
            release,
            files,
            from,
            backup: None,
            schema: None,
        })
    }

    /// Installs what was downloaded. If the new version doesn't get well, the
    /// old one and its data come back, and this fails.
    pub fn install(&self) -> anyhow::Result<()> {
        let mut journal = self
            .journal()?
            .context("download an update first, with auloractl update")?;
        ensure!(
            journal.stage == Stage::Ready,
            "an earlier update was interrupted. Run auloractl resume first"
        );
        if let Some(why) = import::refusal(self.machine) {
            bail!("{why}");
        }
        journal.stage = Stage::Stopped;
        self.write(&journal)?;
        if let Err(e) = self.prepare(&mut journal) {
            self.step("Nothing was changed. Starting the server again");
            self.undo_stop()?;
            return Err(e.context("the update was called off before it changed anything"));
        }
        self.finish(journal)
    }

    /// Stops the server, makes the backup and puts the new files in place.
    fn prepare(&self, journal: &mut Journal) -> anyhow::Result<()> {
        self.step("Stopping the server");
        self.maintenance(true);
        self.compose(&["stop", "server", "backup"])?;
        self.step("Making a backup");
        journal.schema = Some(self.operator(&["schema"])?);
        let printed = self.operator(&["backup", "run", "--update"])?;
        let name = printed.lines().last().unwrap_or_default().trim();
        ensure!(!name.is_empty(), "the backup has no name");
        journal.backup = Some(name.to_owned());
        let previous = self.previous();
        std::fs::create_dir_all(&previous)?;
        for (from, to) in [
            (self.folder.env(), ".env"),
            (self.folder.compose(), "compose.yaml"),
        ] {
            write_private(&previous.join(to), &std::fs::read(from)?)?;
        }
        // From here on the old files are safe, and both files change together
        // as far as a resumed update is concerned.
        journal.stage = Stage::Switched;
        self.write(journal)
    }

    /// From the switch to a server that is well. Running it again is safe.
    fn finish(&self, mut journal: Journal) -> anyhow::Result<()> {
        // Before every switch, because a database that came back from the backup
        // isn't on trial.
        let result = self
            .operator(&["trial", "begin"])
            .and_then(|_| self.switch(&journal))
            .and_then(|()| self.wait(&["health"], STEADY));
        if let Err(e) = result {
            self.step("The new version doesn't work. Going back");
            self.rewind(&journal)
                .context("going back failed too. Run auloractl resume to try it again")?;
            return Err(e.context(format!(
                "version {} didn't start, so {} runs again with all its data",
                journal.release.version, journal.from
            )));
        }
        journal.stage = Stage::Accepted;
        self.write(&journal)?;
        self.accept(journal)
            .context("the new version is accepted. Run auloractl resume to finish the update")
    }

    /// Opens the new version. Running it again is safe, and it never goes back.
    fn accept(&self, journal: Journal) -> anyhow::Result<()> {
        let schema_changed = Some(self.operator(&["schema"])?) != journal.schema;
        self.step("The new version is well. Starting everything else");
        self.end_trial()?;
        self.up(&["--remove-orphans"])?;
        self.gate()?;
        let last = Last {
            from: journal.from,
            to: journal.release.version.clone(),
            backup: journal.backup.unwrap_or_default(),
            schema_changed,
            at: self.machine.now(),
        };
        write_private(&self.last_path(), &serde_json::to_vec_pretty(&last)?)?;
        std::fs::remove_file(self.journal_path())?;
        // A proxy whose image stayed the same is still the old container.
        self.maintenance(false);
        self.step(&format!("Version {} runs", journal.release.version));
        Ok(())
    }

    fn switch(&self, journal: &Journal) -> anyhow::Result<()> {
        let mut env = self.folder.load()?;
        for (name, value) in journal.release.variables() {
            env.set(&name, &value);
        }
        files::write(&journal.files, self.folder.path())?;
        env.save(&self.folder.env())?;
        self.step("Migrating the database and starting the new server");
        self.up(&["server"])
    }

    /// Waits until the server is ready and lets people in.
    pub fn gate(&self) -> anyhow::Result<()> {
        vault::reopen(self.machine, self.folder);
        self.wait(&["health", "--open"], 1)
    }

    /// Asks the server until it has said yes this often in a row.
    fn wait(&self, question: &[&str], often: u32) -> anyhow::Result<()> {
        let until = self.machine.now() + PATIENCE_MS;
        let ask = [&["exec", "-T", "server", "/aulora"][..], question].concat();
        let mut well = 0;
        loop {
            if self.compose(&ask).is_ok() {
                well += 1;
                if well >= often {
                    return Ok(());
                }
            } else {
                well = 0;
            }
            if self.machine.now() >= until {
                let log = self.compose(&["logs", "--no-color", "--tail=15", "server"]);
                bail!(
                    "the server isn't ready after three minutes. Its last words:\n{}",
                    log.unwrap_or_default()
                );
            }
            self.machine.pause(Duration::from_secs(2));
        }
    }

    /// Visitors learn that the server is away and will be back. Without a
    /// proxy there are no visitors, so a failure doesn't matter.
    fn maintenance(&self, on: bool) {
        let command = if on { "touch" } else { "rm" };
        let args: &[&str] = if on {
            &["exec", "-T", "proxy", command, MAINTENANCE]
        } else {
            &["exec", "-T", "proxy", command, "-f", MAINTENANCE]
        };
        let _ = self.compose(args);
    }

    fn undo_stop(&self) -> anyhow::Result<()> {
        self.up(&[])?;
        self.maintenance(false);
        std::fs::remove_file(self.journal_path())?;
        Ok(())
    }

    /// Puts the old files back, and the old data too if the new version
    /// changed the shape of the database. A version on trial does no work and
    /// lets nobody in, so nothing was written since the backup.
    fn rewind(&self, journal: &Journal) -> anyhow::Result<()> {
        // It may not exist, or not stop in time.
        let _ = self.compose(&["rm", "--stop", "--force", "server"]);
        self.old_files()?;
        let backup = journal.backup.as_deref();
        let backup = backup.context("the journal names no backup")?;
        // The old tools read the schema that the new version left.
        if self.operator(&["schema"]).ok() != journal.schema {
            self.step("Restoring the database");
            self.operator(&["restore", backup, "--rewind"])?;
        }
        self.up(&["--remove-orphans"])?;
        self.end_trial()?;
        self.gate()?;
        self.maintenance(false);
        std::fs::remove_file(self.journal_path())?;
        Ok(())
    }

    fn old_files(&self) -> anyhow::Result<()> {
        let previous = self.previous();
        let compose = std::fs::read(previous.join("compose.yaml"))
            .context("the files of the old version are gone")?;
        write_private(&self.folder.compose(), &compose)?;
        // Only the version goes back. Other settings may have changed since.
        let old = EnvFile::load(&previous.join(".env"))?;
        let mut env = self.folder.load()?;
        for name in VERSION_SETTINGS {
            env.set(name, old.get(name).unwrap_or_default());
        }
        env.save(&self.folder.env())
    }

    /// Finishes or undoes an update that was interrupted. Returns whether
    /// there was one.
    pub fn resume(&self) -> anyhow::Result<bool> {
        let Some(journal) = self.journal()? else {
            return Ok(false);
        };
        match journal.stage {
            Stage::Ready => return Ok(false),
            Stage::Stopped => {
                self.step("The update was interrupted before it changed anything. Undoing it");
                self.undo_stop()?;
            }
            Stage::Switched => {
                self.step("The update was interrupted halfway. Finishing it");
                self.maintenance(true);
                self.finish(journal)?;
            }
            Stage::Accepted => {
                self.step("The new version was accepted already. Finishing the update");
                self.accept(journal)?;
            }
        }
        Ok(true)
    }

    /// Goes back after an update that was accepted. People have used the new
    /// version since, so this is only free of loss if the database kept its
    /// shape.
    /// `force` gives up stored files that can't be had back.
    pub fn rollback(&self, lose_writes: bool, force: bool) -> anyhow::Result<()> {
        ensure!(
            self.journal()?.is_none_or(|j| j.stage == Stage::Ready),
            "an update was interrupted. Run auloractl resume first"
        );
        let last = self
            .last()?
            .context("no update was made with auloractl here")?;
        ensure!(
            self.current()? == last.to,
            "version {} runs now, and only {} can go back to {}",
            self.current()?,
            last.to,
            last.from
        );
        if last.schema_changed && !lose_writes {
            bail!(
                "version {} changed the database, and {} can't read it. Going back means the \
                 backup {} from before the update. Everything that people wrote since then is \
                 lost to them. If you want that, add --restore-backup",
                last.to,
                last.from,
                last.backup
            );
        }
        self.maintenance(true);
        self.compose(&["rm", "--stop", "--force", "server", "backup"])?;
        let files = std::fs::read(self.folder.compose())?;
        let env = self.folder.load()?;
        self.old_files()?;
        if last.schema_changed {
            self.step(&format!("Restoring the backup {}", last.backup));
            let run = ["compose", "run", "--rm", "-T", "operator", "restore"];
            let mut args = [&run[..], &[last.backup.as_str(), "--replace"]].concat();
            if force {
                args.push("--force");
            }
            // Its report says what was wrong, and which files would be lost.
            if let Err(e) = self.machine.show(&args) {
                // The database is as it was, and only the new version can read it.
                write_private(&self.folder.compose(), &files)?;
                env.save(&self.folder.env())?;
                self.up(&["--remove-orphans"])?;
                self.gate()?;
                self.maintenance(false);
                return Err(e.context(format!(
                    "version {} still runs, with all of its data",
                    last.to
                )));
            }
        }
        self.up(&["--remove-orphans"])?;
        self.gate()?;
        self.maintenance(false);
        std::fs::remove_file(self.last_path())?;
        self.step(&format!("Version {} runs again", last.from));
        if last.schema_changed {
            self.step(
                "It sends no mail or notifications yet, because it could repeat what was already \
                 sent. Look at it, then run auloractl go-live",
            );
        }
        Ok(())
    }
}

impl Updater<'_> {
    /// Puts a backup in place of the live data. The server stays away while
    /// that happens, and sends nothing afterwards until `go_live`.
    pub fn restore(&self, name: &str, force: bool) -> anyhow::Result<()> {
        self.step(
            "The database of now will be kept, so that `auloractl restore --undo` can go back to \
             it. As long as it is there, files that people delete stay in the storage, also after \
             30 days. `auloractl restore --forget` ends that",
        );
        let mut args = vec![name, "--replace"];
        if force {
            args.push("--force");
        }
        self.exchange(&args, &format!("Restoring the backup {name}"))?;
        self.step(
            "The backup is in place. The server sends no mail or notifications yet, and everyone \
             has to sign in again. Look at it, then run auloractl go-live, and auloractl restore \
             --forget once nobody needs the way back. Until then deleted files stay in the storage",
        );
        Ok(())
    }

    /// Goes back to the database from before the last restore.
    pub fn undo_restore(&self, force: bool) -> anyhow::Result<()> {
        let args = ["undo", "--force"];
        self.exchange(
            &args[..if force { 2 } else { 1 }],
            "Going back to the database from before the restore",
        )?;
        self.step(
            "The old database is back, with everything that people had then. What they wrote since \
             the restore is kept in the other one, and auloractl restore --undo goes there again. \
             Until auloractl restore --forget, deleted files stay in the storage",
        );
        Ok(())
    }

    /// Runs a restore that exchanges the databases, while no server is there.
    fn exchange(&self, args: &[&str], what: &str) -> anyhow::Result<()> {
        ensure!(
            self.journal()?.is_none_or(|j| j.stage == Stage::Ready),
            "an update was interrupted. Run auloractl resume first"
        );
        self.maintenance(true);
        self.compose(&["stop", "server", "backup"])?;
        self.step(what);
        let run = ["compose", "run", "--rm", "-T", "operator", "restore"];
        // Its report says what was wrong. The old data is untouched if it fails.
        let done = self.machine.show(&[&run[..], args].concat());
        self.up(&[])?;
        self.gate()?;
        self.maintenance(false);
        done.context("the server runs with the data that it had before")
    }

    pub fn go_live(&self) -> anyhow::Result<()> {
        self.machine
            .show(&["compose", "exec", "-T", "server", "/aulora", "go-live"])?;
        self.compose(&["restart", "server"])?;
        self.gate()
    }
}

/// Fetches a manifest with its signature and checks them.
pub fn fetch(machine: &dyn Machine, url: &str, key: Option<&str>) -> anyhow::Result<Release> {
    // Twice, because a connection can break for once.
    let fetch = |url: &str| {
        machine.fetch(url).or_else(|_| {
            machine.pause(Duration::from_secs(3));
            machine.fetch(url)
        })
    };
    let manifest = fetch(url).context("the release page can't be reached")?;
    let signature = fetch(&format!("{url}.sig")).context("the release has no signature")?;
    Ok(release::verify(&manifest, &signature, &release::keys(key))?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::fake::{Fake, Temporary};
    use std::{cell::RefCell, rc::Rc};

    /// What the pretended containers do.
    #[derive(Default)]
    struct World {
        /// Versions that never become ready.
        broken: Vec<&'static str>,
        /// Versions that are well this often, and then never again.
        unwell: Option<(&'static str, u32)>,
        trial: bool,
        /// The version whose files are in place when `up` runs.
        schema: String,
        migrates: bool,
        backup_fails: bool,
    }

    fn stage(world: Rc<RefCell<World>>) -> (Temporary, Fake) {
        let place = Temporary::create();
        let mut env = EnvFile::default();
        env.set("AULORA_VERSION", "2.0.0");
        env.set("S3_SECRET_KEY", "kept");
        env.save(&place.0.env()).unwrap();
        std::fs::write(place.0.compose(), "old").unwrap();
        world.borrow_mut().schema = "1601:9".into();
        let folder = place.0.clone();
        let running = move || {
            let env = EnvFile::load(&folder.env()).unwrap();
            env.get("AULORA_VERSION").unwrap().to_owned()
        };
        let fake = Fake::new(move |call| {
            let mut world = world.borrow_mut();
            if call.ends_with(" files") {
                return Ok(r#"{"compose.yaml":"new"}"#.into());
            }
            if call.ends_with("operator schema") {
                return Ok(world.schema.clone());
            }
            if call.contains("backup run") {
                ensure!(!world.backup_fails, "the disk is full");
                return Ok("noise\n20261228T030000Z".into());
            }
            if call.contains("restore ") {
                world.schema = "1601:9".into();
                world.trial = false;
            }
            if let Some((_, word)) = call.split_once("operator trial ") {
                world.trial = word == "begin";
            }
            if call.contains("up -d server") {
                assert!(world.trial, "a new version always starts on trial");
            }
            if call.contains("up -d server") && running() == "2.1.0" && world.migrates {
                world.schema = "1700:10".into();
            }
            if call.contains("/aulora health") {
                let version = running();
                ensure!(!world.broken.contains(&version.as_str()), "not ready");
                ensure!(!(world.trial && call.ends_with("--open")), "on trial");
                if let Some((unwell, left)) = &mut world.unwell
                    && *unwell == version
                {
                    ensure!(*left > 0, "not ready any more");
                    *left -= 1;
                }
            }
            Ok(String::new())
        });
        (place, fake)
    }

    fn updater<'a>(place: &'a Temporary, fake: &'a Fake) -> Updater<'a> {
        Updater {
            machine: fake,
            folder: &place.0,
            progress: &|_| {},
        }
    }

    fn compose(place: &Temporary) -> String {
        std::fs::read_to_string(place.0.compose()).unwrap()
    }

    #[test]
    fn a_good_update_stops_backs_up_and_only_then_switches() {
        let (place, fake) = stage(Rc::default());
        let updater = updater(&place, &fake);
        updater.download(release::example("2.1.0")).unwrap();
        assert_eq!(fake.count("compose"), 0, "a download touches nothing");
        assert_eq!(fake.count("pull --quiet"), 3);
        updater.install().unwrap();
        let order = [
            "touch /tmp/aulora/maintenance",
            "stop server backup",
            "backup run --update",
            "trial begin",
            "up -d server",
            "/aulora health",
            "trial end",
            "up -d --remove-orphans",
            "/aulora health --open",
            "rm -f /tmp/aulora/maintenance",
        ]
        .map(|part| fake.position(part));
        assert!(order.is_sorted(), "{order:?}");
        assert_eq!(fake.count("/aulora health"), STEADY as usize + 1);
        let env = place.0.load().unwrap();
        assert_eq!(env.get("AULORA_VERSION"), Some("2.1.0"));
        assert!(env.get("AULORA_SERVER_IMAGE").unwrap().contains("@sha256:"));
        assert_eq!(env.get("S3_SECRET_KEY"), Some("kept"));
        assert_eq!(compose(&place), "new");
        assert!(updater.journal().unwrap().is_none());
        assert!(!updater.last().unwrap().unwrap().schema_changed);
        assert!(updater.download(release::example("2.1.0")).is_err());
        assert!(updater.download(release::example("2.0.0")).is_err());
    }

    #[test]
    fn a_failed_backup_calls_the_update_off() {
        let world = Rc::new(RefCell::new(World {
            backup_fails: true,
            ..World::default()
        }));
        let (place, fake) = stage(world);
        let updater = updater(&place, &fake);
        updater.download(release::example("2.1.0")).unwrap();
        let error = updater.install().unwrap_err();
        assert!(format!("{error:#}").contains("the disk is full"));
        assert_eq!(updater.current().unwrap(), "2.0.0");
        assert_eq!(compose(&place), "old");
        assert_eq!(fake.count("up -d server"), 0);
        assert!(fake.position("up -d") > fake.position("backup run"));
        assert!(updater.journal().unwrap().is_none());
    }

    #[test]
    fn a_version_that_never_answers_is_undone_with_its_migrations() {
        for migrates in [true, false] {
            let world = Rc::new(RefCell::new(World {
                broken: vec!["2.1.0"],
                migrates,
                ..World::default()
            }));
            let (place, fake) = stage(world.clone());
            let updater = updater(&place, &fake);
            updater.download(release::example("2.1.0")).unwrap();
            let error = updater.install().unwrap_err();
            assert!(
                format!("{error:#}").contains("2.0.0 runs again"),
                "{error:#}"
            );
            assert_eq!(updater.current().unwrap(), "2.0.0");
            assert_eq!(compose(&place), "old");
            assert_eq!(world.borrow().schema, "1601:9");
            assert!(!world.borrow().trial, "the old version does its work");
            let restored = fake.count("restore 20261228T030000Z --rewind");
            assert_eq!(restored, usize::from(migrates));
            assert!(updater.journal().unwrap().is_none());
            assert!(updater.last().unwrap().is_none());
        }
    }

    #[test]
    fn a_job_that_fails_is_quoted() {
        let place = Temporary::create();
        let fake = Fake::new(|call| {
            ensure!(
                !call.contains("up -d"),
                "setup didn't complete successfully"
            );
            Ok(if call.contains("logs") && call.ends_with("setup") {
                "Error: the disk is full\n"
            } else {
                ""
            }
            .into())
        });
        let error = format!("{:#}", updater(&place, &fake).up(&["server"]).unwrap_err());
        assert!(error.contains("the disk is full"), "{error}");
        assert!(error.contains("didn't complete"), "{error}");
        assert!(!error.contains("certificate"), "{error}");
    }

    #[test]
    fn a_download_is_tried_again_and_not_forever() {
        let place = Temporary::create();
        for (failures, fetched) in [(1, true), (2, true), (9, false)] {
            let left = Rc::new(std::cell::Cell::new(failures));
            let fake = Fake::new(move |call| {
                if call.starts_with("pull") && left.get() > 0 {
                    left.set(left.get() - 1);
                    bail!("connection reset by peer");
                }
                Ok(if call.ends_with(" files") {
                    r#"{"compose.yaml":"new"}"#
                } else {
                    ""
                }
                .into())
            });
            std::fs::write(place.0.compose(), "old").unwrap();
            EnvFile::default().save(&place.0.env()).unwrap();
            let result = updater(&place, &fake).download(release::example("2.1.0"));
            assert_eq!(result.is_ok(), fetched, "{failures} failures");
        }
    }

    #[test]
    fn a_version_must_stay_well_to_be_accepted() {
        let world = Rc::new(RefCell::new(World {
            unwell: Some(("2.1.0", STEADY - 1)),
            ..World::default()
        }));
        let (place, fake) = stage(world.clone());
        let updater = updater(&place, &fake);
        updater.download(release::example("2.1.0")).unwrap();
        assert!(updater.install().is_err());
        assert_eq!(updater.current().unwrap(), "2.0.0");
        assert!(!world.borrow().trial);
        assert!(updater.journal().unwrap().is_none());
    }

    #[test]
    fn an_accepted_version_never_goes_back() {
        // It is accepted, and breaks before the update is finished.
        let world = Rc::new(RefCell::new(World {
            unwell: Some(("2.1.0", STEADY)),
            migrates: true,
            ..World::default()
        }));
        let (place, fake) = stage(world.clone());
        let updater = updater(&place, &fake);
        updater.download(release::example("2.1.0")).unwrap();
        let error = format!("{:#}", updater.install().unwrap_err());
        assert!(error.contains("auloractl resume"), "{error}");
        assert!(updater.resume().is_err());
        assert_eq!(updater.current().unwrap(), "2.1.0");
        assert_eq!(fake.count("restore "), 0);
        assert!(updater.interrupted().unwrap());

        world.borrow_mut().unwell = None;
        assert!(updater.resume().unwrap());
        assert!(updater.journal().unwrap().is_none());
        assert!(updater.last().unwrap().unwrap().schema_changed);
    }

    #[test]
    fn an_interrupted_update_is_undone_or_finished() {
        let world = Rc::<RefCell<World>>::default();
        let (place, fake) = stage(world.clone());
        let updater = updater(&place, &fake);
        assert!(!updater.resume().unwrap());
        updater.download(release::example("2.1.0")).unwrap();
        // A download that waits for its owner isn't an interruption.
        assert!(!updater.resume().unwrap());
        let mut journal = updater.journal().unwrap().unwrap();
        journal.stage = Stage::Stopped;
        updater.write(&journal).unwrap();
        assert!(updater.install().is_err());
        assert!(updater.resume().unwrap());
        assert_eq!(updater.current().unwrap(), "2.0.0");
        assert!(updater.journal().unwrap().is_none());

        // The power went after the switch began.
        updater.download(release::example("2.1.0")).unwrap();
        let mut journal = updater.journal().unwrap().unwrap();
        updater.prepare(&mut journal).unwrap();
        std::fs::write(place.0.compose(), "new").unwrap();
        assert!(updater.download(release::example("2.2.0")).is_err());
        assert!(updater.rollback(false, false).is_err());
        // Also if it went while the update was undone, and the database is back.
        world.borrow_mut().trial = false;
        assert!(updater.resume().unwrap());
        assert_eq!(updater.current().unwrap(), "2.1.0");
        assert!(updater.journal().unwrap().is_none());
    }

    #[test]
    fn going_back_later_says_what_it_costs() {
        for migrates in [false, true] {
            let world = Rc::new(RefCell::new(World {
                migrates,
                ..World::default()
            }));
            let (place, fake) = stage(world);
            let updater = updater(&place, &fake);
            assert!(updater.rollback(false, false).is_err());
            updater.download(release::example("2.1.0")).unwrap();
            updater.install().unwrap();
            let mut env = place.0.load().unwrap();
            env.set("SMTP_HOST", "changed.since");
            env.save(&place.0.env()).unwrap();
            if migrates {
                let error = updater.rollback(false, false).unwrap_err().to_string();
                assert!(error.contains("is lost") && error.contains("--restore-backup"));
                assert_eq!(updater.current().unwrap(), "2.1.0");
            }
            updater.rollback(migrates, false).unwrap();
            assert_eq!(updater.current().unwrap(), "2.0.0");
            assert_eq!(fake.count("--replace"), usize::from(migrates));
            let env = place.0.load().unwrap();
            assert_eq!(env.get("SMTP_HOST"), Some("changed.since"));
            let names: Vec<_> = release::example("1.0.0").variables();
            assert!(
                names
                    .iter()
                    .all(|(name, _)| VERSION_SETTINGS.contains(&name.as_str()))
            );
            assert!(updater.rollback(true, false).is_err());
        }
    }

    #[test]
    fn a_way_back_that_is_refused_leaves_the_new_version_running() {
        let (place, fake) = stage(Rc::new(RefCell::new(World {
            migrates: true,
            ..World::default()
        })));
        let good = updater(&place, &fake);
        good.download(release::example("2.1.0")).unwrap();
        good.install().unwrap();
        let (files, env) = (compose(&place), place.0.load().unwrap());
        let refusing = Fake::new(|call| {
            ensure!(!call.contains(" restore "), "stored files are missing");
            Ok(String::new())
        });
        let stuck = updater(&place, &refusing);
        let error = format!("{:#}", stuck.rollback(true, false).unwrap_err());
        assert!(error.contains("2.1.0 still runs"), "{error}");
        assert_eq!((compose(&place), place.0.load().unwrap()), (files, env));
        assert!(refusing.position(" restore ") < refusing.position("up -d"));
        // So it can be tried again, and forced.
        good.rollback(true, true).unwrap();
        assert_eq!(fake.count("--replace --force"), 1);
        assert_eq!(good.current().unwrap(), "2.0.0");
    }

    #[test]
    fn a_restore_that_fails_leaves_the_server_running() {
        let place = Temporary::create();
        std::fs::write(place.0.compose(), "").unwrap();
        EnvFile::default().save(&place.0.env()).unwrap();
        let fake = Fake::new(|call| {
            ensure!(!call.contains(" restore "), "the backup isn't whole");
            Ok(String::new())
        });
        let updater = updater(&place, &fake);
        let error = updater.restore("20261228T030000Z", false).unwrap_err();
        assert!(format!("{error:#}").contains("the data that it had before"));
        assert!(fake.position("stop server backup") < fake.position(" restore "));
        assert!(fake.position(" restore ") < fake.position("up -d"));
        assert_eq!(fake.count("--force"), 0);
    }

    #[test]
    fn a_restore_says_what_it_keeps_and_can_be_undone() {
        let place = Temporary::create();
        std::fs::write(place.0.compose(), "").unwrap();
        EnvFile::default().save(&place.0.env()).unwrap();
        let fake = Fake::new(|_| Ok(String::new()));
        let updater = updater(&place, &fake);
        updater.restore("20261228T030000Z", true).unwrap();
        let said = fake.said.borrow().clone();
        for text in [said.first().unwrap(), said.last().unwrap()] {
            assert!(text.contains("stay in the storage"), "{text}");
            assert!(text.contains("--forget"), "{text}");
        }
        assert_eq!(fake.count("20261228T030000Z --replace --force"), 1);
        updater.undo_restore(false).unwrap();
        assert!(fake.position("stop server backup") < fake.position("operator restore undo"));
        assert_eq!(fake.count("up -d"), 2);
    }

    #[test]
    fn a_release_must_be_signed() {
        let (place, fake) = stage(Rc::default());
        let (private, public) = release::new_key().unwrap();
        let bytes = serde_json::to_vec(&release::example("2.1.0")).unwrap();
        let signature = release::sign(&bytes, &private).unwrap();
        let mut env = place.0.load().unwrap();
        env.set(
            "AULORA_UPDATE_MANIFEST_URL",
            "https://releases.example/a.json",
        );
        env.set("AULORA_RELEASE_PUBLIC_KEY", &public);
        env.save(&place.0.env()).unwrap();
        let page = |name: &str, bytes: Vec<u8>| {
            let url = format!("https://releases.example/{name}");
            fake.pages.borrow_mut().insert(url, bytes);
        };
        let updater = updater(&place, &fake);
        page("a.json", bytes.clone());
        assert!(updater.check().is_err(), "no signature");
        page("a.json.sig", signature.into_bytes());
        assert_eq!(updater.check().unwrap().version, "2.1.0");
        let mut changed = bytes;
        let at = changed.windows(5).position(|w| w == b"2.1.0").unwrap();
        changed[at] = b'3';
        page("a.json", changed);
        assert!(updater.check().is_err(), "changed bytes");

        // The other channel has a page of its own.
        let mut env = place.0.load().unwrap();
        env.set("AULORA_UPDATE_MANIFEST_URL", "");
        env.save(&place.0.env()).unwrap();
        let bytes = serde_json::to_vec(&release::example("2.2.0-rc.1")).unwrap();
        let signature = release::sign(&bytes, &private).unwrap();
        for (url, bytes) in [
            (release::BETA_URL.to_owned(), bytes),
            (format!("{}.sig", release::BETA_URL), signature.into_bytes()),
        ] {
            fake.pages.borrow_mut().insert(url, bytes);
        }
        assert!(updater.check().is_err(), "nothing finished is out");
        env.set("AULORA_UPDATE_CHANNEL", "beta");
        env.save(&place.0.env()).unwrap();
        assert_eq!(updater.check().unwrap().version, "2.2.0-rc.1");
        assert_eq!(fake.calls.borrow().len(), 0);
    }
}
