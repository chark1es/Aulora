//! Updates and the way back.
//!
//! Nothing that runs changes until the new images are here and checked. Then
//! the proxy turns visitors away, the server stops, and a backup is made, so
//! nobody can write between the backup and the moment the new version has
//! proven itself. Until then going back loses nothing.
//!
//! Whatever stops the server writes a [`Journal`] first: an update, a rollback, a restore. It
//! says how far the work came, so that after a power cut `auloractl resume` finishes or undoes
//! it. While it is there, nothing else begins.
use crate::{
    env_file::{self, EnvFile, write_private},
    files::{self, Files},
    host::{Folder, Machine, download, have},
    import,
    release::{self, Offer, Release, Signed},
    vault,
};
use anyhow::{Context, bail, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

/// How long a new version may take from its start to its first good answer,
/// not counting the migrations.
const PATIENCE_MS: i64 = 180_000;
/// How long the proxy may take. It only reads its configuration.
const PROXY_PATIENCE_MS: i64 = 60_000;
/// How often in a row a new version must say that it is well.
const STEADY: u32 = 5;
/// What [`Release::variables`] sets.
const VERSION_SETTINGS: [&str; 6] = [
    "AULORA_VERSION",
    "AULORA_PROXY_IMAGE",
    "AULORA_PUSH_IMAGE",
    "AULORA_SERVER_IMAGE",
    "AULORA_SPEECH_IMAGE",
    "AULORA_TOOLS_IMAGE",
];
const MAINTENANCE: &str = "/tmp/aulora/maintenance";

/// Which version is installed: the Compose file and the settings that name it. It holds no
/// secret, so a copy may lie around for as long as somebody may want to go back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Installed {
    compose: String,
    settings: BTreeMap<String, String>,
}

impl Installed {
    fn of(env: &EnvFile, compose: String) -> Self {
        let value = |name: &str| env.get(name).unwrap_or_default().to_owned();
        Self {
            compose,
            settings: VERSION_SETTINGS
                .map(|name| (name.to_owned(), value(name)))
                .into(),
        }
    }

    fn here(folder: &Folder) -> anyhow::Result<Self> {
        let compose = std::fs::read_to_string(folder.compose())?;
        Ok(Self::of(&folder.load()?, compose))
    }

    /// Only the version changes. Other settings may be newer than this.
    fn put(&self, folder: &Folder) -> anyhow::Result<()> {
        let mut env = folder.load()?;
        for (name, value) in &self.settings {
            env.set(name, value);
        }
        write_private(&folder.compose(), self.compose.as_bytes())?;
        env.save(&folder.env())
    }

    fn version(&self) -> &str {
        self.settings
            .get("AULORA_VERSION")
            .map_or("unknown", String::as_str)
    }
}

/// An update whose images are here, as it lies on the disk until somebody installs it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Download {
    /// With its signature, because the key can be replaced before somebody installs it.
    signed: Signed,
    files: Files,
    from: String,
    /// Where it was announced. Another channel can have another version, so then it doesn't
    /// count any more.
    source: String,
}

/// The same after everything about it was checked again.
#[derive(Clone, Debug)]
pub struct Waiting {
    release: Release,
    files: Files,
    from: String,
}

impl Waiting {
    pub fn release(&self) -> &Release {
        &self.release
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Stage {
    /// The server is stopped. The old files are still in place.
    Stopped,
    /// The backup is made, and the new files are being put in place. The new version is
    /// on trial: it does no work and lets nobody in, so going back loses nothing.
    Switched,
    /// The new version wasn't well. From here on there is only the way back.
    GoingBack,
    /// The database fits the old version again, so the backup is done with. The old server may
    /// have been open since, and people may have written into it.
    Back,
    /// The new version has proven itself. People may have used it since, so
    /// from here on there is only forward.
    Accepted,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Update {
    stage: Stage,
    release: Release,
    files: Files,
    from: String,
    /// What was installed before. It is there from `Switched` on, like the next two.
    old: Option<Installed>,
    backup: Option<String>,
    /// The database's migrations before the update.
    schema: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Turn {
    /// The database is as the newer version left it.
    Begun,
    /// It fits the older version now, and may have been open to people since.
    Restored,
    /// The backup can't be had back whole, so the newer version goes on.
    Refused,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rollback {
    turn: Turn,
    last: Last,
    old: Installed,
    new: Installed,
    /// The migrations that the newer version left, if the backup has to come back. Others
    /// mean that it did.
    schema: Option<String>,
    force: bool,
}

/// What stopped the server and isn't done.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "work", rename_all = "camelCase")]
pub enum Journal {
    Update(Box<Update>),
    Rollback(Box<Rollback>),
    /// Something works on the database while no server is there. It does all of it or
    /// nothing, so afterwards the server only has to start again.
    Away {
        /// As in "a restore was interrupted".
        what: String,
        /// The backup that takes the place of the data.
        backup: Option<String>,
    },
}

impl Journal {
    fn name(&self) -> &str {
        match self {
            Self::Update(_) => "an update",
            Self::Rollback(_) => "a rollback",
            Self::Away { what, .. } => what,
        }
    }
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
    /// In the same file as the rest, so that one never belongs to another update.
    #[serde(default)]
    old: Option<Installed>,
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
    fn waiting_path(&self) -> PathBuf {
        self.folder.state().join("download.json")
    }
    fn last_path(&self) -> PathBuf {
        self.folder.state().join("last.json")
    }
    /// Where earlier versions kept the old files, with a copy of the whole `.env`.
    fn previous(&self) -> PathBuf {
        self.folder.state().join("previous")
    }

    pub fn journal(&self) -> anyhow::Result<Option<Journal>> {
        read(&self.journal_path())
    }
    /// The update that waits, unless another version came here since its download, or this
    /// server takes its versions from elsewhere now, or trusts another key.
    pub fn waiting(&self) -> anyhow::Result<Option<Waiting>> {
        // What can't be read was damaged, or comes from an earlier program without a signature.
        let Ok(Some(download)) = read::<Download>(&self.waiting_path()) else {
            return Ok(None);
        };
        let Download {
            signed,
            files,
            from,
            source,
        } = download;
        let env = self.folder.load()?;
        let keys = release::keys(env.get("AULORA_RELEASE_PUBLIC_KEY"));
        let release = signed.verify(&keys).ok();
        let release = release.filter(|_| source == address(&env));
        let current = self.current()?;
        Ok(release.filter(|_| from == current).map(|release| Waiting {
            release,
            files,
            from,
        }))
    }

    /// Forgets a download that isn't what is offered now. Otherwise somebody would read about
    /// one version and install the other.
    pub fn keep_only_offered(&self, offered: &Release) -> anyhow::Result<()> {
        let is_it = |waiting: Waiting| waiting.release == *offered;
        if self.waiting_path().exists() && !self.waiting()?.is_some_and(is_it) {
            env_file::remove(&self.waiting_path())?;
        }
        Ok(())
    }
    pub fn last(&self) -> anyhow::Result<Option<Last>> {
        read(&self.last_path())
    }

    /// Whether something stopped halfway and has to be resumed.
    pub fn interrupted(&self) -> anyhow::Result<bool> {
        Ok(self.journal()?.is_some())
    }

    /// Fails while something else is only half done.
    pub fn undisturbed(&self) -> anyhow::Result<()> {
        if let Some(journal) = self.journal()? {
            bail!(
                "{} was interrupted. Run auloractl resume first",
                journal.name()
            );
        }
        Ok(())
    }

    /// What it says has to survive a power cut before anything relies on it. So nothing begins on
    /// a disk that can't promise that, and nothing takes its next step there: the folder can have
    /// been moved since it began.
    fn write(&self, journal: &Journal) -> anyhow::Result<()> {
        self.machine.lasts(&self.folder.state())?;
        write_private(&self.journal_path(), &serde_json::to_vec_pretty(journal)?)
    }
    fn note(&self, update: &Update) -> anyhow::Result<()> {
        self.write(&Journal::Update(Box::new(update.clone())))
    }
    /// Only after the last step. On Windows the removal itself can get lost in a power cut. Then
    /// the journal is there once more, and says what was done last. Doing that again changes
    /// nothing: no stage from which a backup could still come back is ever the last one.
    fn done(&self) -> anyhow::Result<()> {
        env_file::remove(&self.journal_path())
    }
    fn remember(&self, last: &Last) -> anyhow::Result<()> {
        write_private(&self.last_path(), &serde_json::to_vec_pretty(last)?)
    }

    /// Takes what an earlier version kept into `last.json`, without the secrets that lay
    /// beside it.
    pub fn tidy(&self) -> anyhow::Result<()> {
        let previous = self.previous();
        if !previous.exists() {
            return Ok(());
        }
        let (env, compose) = (previous.join(".env"), previous.join("compose.yaml"));
        // Without one of them it is only the rest of a folder that was being removed.
        if let Some(mut last) = self.last()?
            && last.old.is_none()
            && env.exists()
            && compose.exists()
        {
            let compose = std::fs::read_to_string(compose)?;
            last.old = Some(Installed::of(&EnvFile::load(&env)?, compose));
            self.remember(&last)?;
        }
        Ok(std::fs::remove_dir_all(previous)?)
    }

    /// Tells the backups which one a way back needs, and that no other has to stay. An older
    /// version doesn't know the command, and then one stays too long.
    fn keep_only(&self, last: Option<&Last>) {
        let name = last.filter(|last| last.schema_changed);
        let name = name.map(|last| last.backup.as_str());
        let args = [&["backup", "pin"][..], name.as_slice()].concat();
        let _ = self.operator(&args);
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
    pub fn check(&self) -> anyhow::Result<Offer> {
        let env = self.folder.load()?;
        let key = env.get("AULORA_RELEASE_PUBLIC_KEY");
        fetch(self.machine, address(&env), key)
    }

    pub fn current(&self) -> anyhow::Result<String> {
        let env = self.folder.load()?;
        Ok(env.get("AULORA_VERSION").unwrap_or("unknown").to_owned())
    }

    /// Fetches the images of a newer release and checks their digests, which
    /// Docker does because they are part of the names.
    pub fn download(&self, offer: Offer) -> anyhow::Result<()> {
        let Offer { release, signed } = offer;
        let from = self.current()?;
        ensure!(
            release.is_newer_than(&from),
            "version {} isn't newer than {from}, which runs here",
            release.version
        );
        self.undisturbed()?;
        self.step(&format!("Downloading version {}", release.version));
        let env = self.folder.load()?;
        // The transcriber alone is as large as all the others together.
        let needed = release.images.iter();
        for (_, image) in needed.filter(|(name, _)| release::is_needed(name, &env)) {
            download(self.machine, &["pull", "--quiet", image])?;
        }
        let files = files::of_image(self.machine, &release.images["tools"])?;
        let waiting = Download {
            signed,
            files,
            from,
            source: address(&env).to_owned(),
        };
        write_private(&self.waiting_path(), &serde_json::to_vec_pretty(&waiting)?)
    }

    /// Installs what was downloaded. If the new version doesn't get well, the
    /// old one and its data come back, and this fails.
    pub fn install(&self) -> anyhow::Result<()> {
        self.undisturbed()?;
        let waiting = self
            .waiting()?
            .context("download an update first, with auloractl update")?;
        if let Some(why) = import::refusal(self.machine) {
            bail!("{why}");
        }
        let mut update = Update {
            stage: Stage::Stopped,
            release: waiting.release,
            files: waiting.files,
            from: waiting.from,
            old: None,
            backup: None,
            schema: None,
        };
        self.note(&update)?;
        env_file::remove(&self.waiting_path())?;
        if let Err(e) = self.prepare(&mut update) {
            self.step("Nothing was changed. Starting the server again");
            let e = e.context("the update was called off before it changed anything");
            return Err(match self.undo_stop() {
                Ok(()) => e,
                Err(up) => e.context(format!("run auloractl resume. {up:#}")),
            });
        }
        self.finish(update)
    }

    /// Stops the server, makes the backup and notes what is there now.
    fn prepare(&self, update: &mut Update) -> anyhow::Result<()> {
        self.step("Stopping the server");
        self.maintenance(true);
        self.compose(&["stop", "server", "backup"])?;
        self.step("Making a backup");
        update.schema = Some(self.operator(&["schema"])?);
        // It fails if the storage lost files since the backup before.
        let printed = self.operator(&["backup", "run", "--update"])?;
        let name = printed.lines().last().unwrap_or_default().trim();
        ensure!(!name.is_empty(), "the backup has no name");
        update.backup = Some(name.to_owned());
        update.old = Some(Installed::here(self.folder)?);
        // From here on the old files are safe, and both files change together
        // as far as a resumed update is concerned.
        update.stage = Stage::Switched;
        self.note(update)
    }

    /// From the switch to a server that is well. Running it again is safe.
    fn finish(&self, mut update: Update) -> anyhow::Result<()> {
        // Before every switch, because a database that came back from the backup
        // isn't on trial.
        let result = self
            .operator(&["trial", "begin"])
            .and_then(|_| self.switch(&update))
            .and_then(|()| self.wait(&["health"], STEADY))
            .and_then(|()| self.try_proxy());
        if let Err(e) = result {
            self.step("The new version doesn't work. Going back");
            self.rewind(&mut update)
                .context("going back failed too. Run auloractl resume to try it again")?;
            return Err(e.context(format!(
                "version {} didn't start, so {} runs again with all its data",
                update.release.version, update.from
            )));
        }
        update.stage = Stage::Accepted;
        // Nobody is let in before this is on the disk.
        self.note(&update)
            .context("the server is still on trial. Run auloractl resume to go on")?;
        self.accept(update)
            .context("the new version is accepted. Run auloractl resume to finish the update")
    }

    /// Opens the new version. Running it again is safe, and it never goes back.
    fn accept(&self, update: Update) -> anyhow::Result<()> {
        let schema = self.operator(&["schema"])?;
        let before = update.schema.as_deref();
        let schema_changed = before.is_none_or(|before| !is_same_schema(before, &schema));
        self.step("The new version is well. Starting everything else");
        self.end_trial()?;
        self.up(&["--remove-orphans"])?;
        self.gate()?;
        // A proxy whose image stayed the same is still the old container.
        self.maintenance(false);
        self.way_in()?;
        let last = Last {
            from: update.from,
            to: update.release.version.clone(),
            backup: update.backup.unwrap_or_default(),
            schema_changed,
            at: self.machine.now(),
            old: update.old,
        };
        self.remember(&last)?;
        // What is there of an earlier version belongs to an earlier update.
        self.tidy()?;
        self.keep_only(Some(&last));
        self.done()?;
        self.step(&format!("Version {} runs", update.release.version));
        Ok(())
    }

    fn switch(&self, update: &Update) -> anyhow::Result<()> {
        let mut env = self.folder.load()?;
        update.release.select(&mut env);
        files::write(&update.files, self.folder.path())?;
        env.save(&self.folder.env())?;
        self.step("Migrating the database and starting the new server");
        self.up(&["server"])
    }

    /// Starts the new proxy while the server is still on trial. A server that nobody can reach
    /// is no good version, and later there is no way back that loses nothing.
    fn try_proxy(&self) -> anyhow::Result<()> {
        if self.containers("proxy", &["--all"])?.is_empty() {
            return Ok(());
        }
        self.step("Trying the new proxy");
        self.up(&["proxy"])?;
        // The server itself still turns everybody away.
        self.maintenance(false);
        self.way_in()?;
        self.maintenance(true);
        self.wait(&["health"], 1)
    }

    /// Waits until the proxy gives out the page and passes on what is meant for the server.
    /// Without the bundled one somebody else has to look after that.
    fn way_in(&self) -> anyhow::Result<()> {
        if self.containers("proxy", &["--all"])?.is_empty() {
            return Ok(());
        }
        // As its own health check asks, see proxy/start.sh.
        let page = [
            "exec",
            "-T",
            "proxy",
            "curl",
            "-fsS",
            "-m",
            "4",
            "-o",
            "/dev/null",
            "-K",
            "/tmp/aulora/health",
        ];
        self.wait_for("proxy", &page, 1, PROXY_PATIENCE_MS)?;
        let server = [&page[..], &["--request-target", "/health/live"]].concat();
        self.wait_for("proxy", &server, 1, PROXY_PATIENCE_MS)
    }

    /// The containers of one service of this installation.
    fn containers(&self, service: &str, more: &[&str]) -> anyhow::Result<Vec<String>> {
        let env = self.folder.load()?;
        let project = env.get("COMPOSE_PROJECT_NAME").unwrap_or("aulora");
        let project = format!("label=com.docker.compose.project={project}");
        let service = format!("label=com.docker.compose.service={service}");
        let list = ["ps", "--quiet", "--filter", &project, "--filter", &service];
        let found = self.machine.docker(&[&list[..], more].concat(), None)?;
        Ok(found.split_whitespace().map(str::to_owned).collect())
    }

    /// Waits until the server is ready and lets people in.
    pub fn gate(&self) -> anyhow::Result<()> {
        vault::reopen(self.machine, self.folder);
        self.wait(&["health", "--open"], 1)
    }

    /// Asks the server until it has said yes this often in a row.
    fn wait(&self, question: &[&str], often: u32) -> anyhow::Result<()> {
        let ask = [&["exec", "-T", "server", "/aulora"][..], question].concat();
        self.wait_for("server", &ask, often, PATIENCE_MS)
    }

    fn wait_for(
        &self,
        service: &str,
        ask: &[&str],
        often: u32,
        patience: i64,
    ) -> anyhow::Result<()> {
        let until = self.machine.now() + patience;
        let mut well = 0;
        loop {
            if self.compose(ask).is_ok() {
                well += 1;
                if well >= often {
                    return Ok(());
                }
            } else {
                well = 0;
            }
            if self.machine.now() >= until {
                let log = self.compose(&["logs", "--no-color", "--tail=15", service]);
                bail!(
                    "the {service} isn't ready after {} seconds. Its last words:\n{}",
                    patience / 1000,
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

    /// Nothing changed but that the server stopped.
    fn undo_stop(&self) -> anyhow::Result<()> {
        self.up(&[])?;
        self.keep_last();
        self.maintenance(false);
        self.done()
    }

    /// The backup of an update that came to nothing doesn't have to stay.
    fn keep_last(&self) {
        // Whatever is wrong with that file, it is no reason to stop here.
        self.keep_only(self.last().ok().flatten().as_ref());
    }

    /// The end of [`Journal::Away`]. After an import that nobody compared yet, the server stays
    /// away.
    fn end_away(&self) -> anyhow::Result<()> {
        if let Some(why) = import::refusal(self.machine) {
            self.step(&format!("The server stays stopped, because {why}"));
            return self.done();
        }
        self.come_back(&[])
    }

    /// Starts everything that belongs here, lets people in, and closes the journal.
    fn come_back(&self, more: &[&str]) -> anyhow::Result<()> {
        self.up(more)?;
        self.gate()?;
        self.maintenance(false);
        self.done()
    }

    /// Puts the old files back, and the old data too if the new version
    /// changed the shape of the database. A version on trial does no work and
    /// lets nobody in, so nothing was written since the backup. Running it again is safe:
    /// before anybody gets in, the journal says that the backup must not come back again.
    fn rewind(&self, update: &mut Update) -> anyhow::Result<()> {
        if update.stage != Stage::Back {
            self.take_back(update)?;
            update.stage = Stage::Back;
            self.note(update)?;
        }
        self.keep_last();
        self.come_back(&["--remove-orphans"])
    }

    fn take_back(&self, update: &mut Update) -> anyhow::Result<()> {
        update.stage = Stage::GoingBack;
        self.note(update)?;
        // It may not exist, or not stop in time.
        let _ = self.compose(&["rm", "--stop", "--force", "server"]);
        let old = update.old.as_ref();
        old.context("the journal doesn't have the old version")?
            .put(self.folder)?;
        let backup = update.backup.as_deref();
        let backup = backup.context("the journal names no backup")?;
        // The old tools read the schema that the new version left. Without an answer nobody
        // knows, and then this stops: an earlier version of this program could have let people
        // in already, with the same words in the journal.
        let schema = self.operator(&["schema"])?;
        let before = update.schema.as_deref();
        if before.is_none_or(|before| !is_same_schema(before, &schema)) {
            self.step("Restoring the database");
            // It refuses data whose key can't be had, and the update can have replaced Vault.
            vault::reopen(self.machine, self.folder);
            self.operator(&["restore", backup, "--rewind"])?;
        }
        self.end_trial()
    }

    /// Finishes or undoes what was interrupted. Returns whether there was anything.
    pub fn resume(&self) -> anyhow::Result<bool> {
        let Some(journal) = self.journal()? else {
            return Ok(false);
        };
        // What still has to write down a step isn't taken up again on a disk that may forget it.
        // The others only start what is there, and can do that twice.
        let writes = match &journal {
            Journal::Update(update) => {
                matches!(update.stage, Stage::Switched | Stage::GoingBack)
            }
            Journal::Rollback(_) => true,
            Journal::Away { .. } => false,
        };
        if writes {
            self.machine.lasts(&self.folder.state())?;
        }
        self.end_leftovers()?;
        match journal {
            Journal::Update(mut update) => match update.stage {
                Stage::Stopped => {
                    self.step("The update was interrupted before it changed anything. Undoing it");
                    self.undo_stop()?;
                }
                Stage::Switched => {
                    self.step("The update was interrupted halfway. Finishing it");
                    self.maintenance(true);
                    self.finish(*update)?;
                }
                Stage::GoingBack | Stage::Back => {
                    self.step("The way back from an update was interrupted. Finishing it");
                    self.maintenance(true);
                    self.rewind(&mut update)?;
                }
                Stage::Accepted => {
                    self.step("The new version was accepted already. Finishing the update");
                    self.accept(*update)?;
                }
            },
            Journal::Rollback(rollback) => {
                self.step("A rollback was interrupted. Finishing it");
                self.go_back(*rollback)?;
            }
            Journal::Away { what, backup } => {
                self.step(&format!(
                    "Starting the server again with the data that is there, because {what} was \
                     interrupted"
                ));
                self.end_away()?;
                if let Some(backup) = backup {
                    self.say_which(&backup);
                }
            }
        }
        Ok(true)
    }

    /// Whether the backup took the place of the data before the interruption.
    fn say_which(&self, backup: &str) {
        let held = self.compose(&["exec", "-T", "server", "/aulora", "held"]);
        self.step(&if held.is_ok_and(|why| why.contains(backup)) {
            format!(
                "The backup {backup} is in place. The server sends nothing until auloractl go-live"
            )
        } else {
            format!("The backup {backup} isn't in place. If you still want it, restore it again")
        });
    }

    /// A command in a container outlives an `auloractl` that was killed. Two of them on one
    /// database would be in each other's way.
    fn end_leftovers(&self) -> anyhow::Result<()> {
        let single = ["--filter", "label=com.docker.compose.oneoff=True"];
        let left = self.containers("operator", &single)?;
        let left: Vec<&str> = left.iter().map(String::as_str).collect();
        if !left.is_empty() {
            let remove = [&["rm", "--force"][..], &left].concat();
            self.machine.docker(&remove, None)?;
        }
        Ok(())
    }

    /// Goes back after an update that was accepted. People have used the new
    /// version since, so this is only free of loss if the database kept its
    /// shape.
    /// `force` gives up stored files that can't be had back.
    pub fn rollback(&self, lose_writes: bool, force: bool) -> anyhow::Result<()> {
        self.undisturbed()?;
        self.tidy()?;
        let last = self
            .last()?
            .context("no update was made with auloractl here")?;
        let current = self.current()?;
        ensure!(
            current == last.to,
            "version {current} runs now, and only {} can go back to {}",
            last.to,
            last.from
        );
        let old = last.old.clone();
        let old = old.context("the files of the old version are gone")?;
        ensure!(
            old.version() == last.from,
            "the files that are kept belong to version {} and not to {}",
            old.version(),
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
        // The rest is looked at while everything still runs.
        let env = self.folder.load()?;
        for name in release::IMAGES {
            if !release::is_needed(name, &env) {
                continue;
            }
            let image = old.settings.get(&release::variable(name));
            let image = image.map_or("", String::as_str);
            if !image.is_empty() {
                have(self.machine, image)?;
            }
        }
        let mut schema = None;
        if last.schema_changed {
            // Without the store elsewhere, which may be away just now. An earlier version doesn't
            // know the word.
            let here = self
                .operator(&["backup", "list", "--here"])
                .or_else(|_| self.operator(&["backup", "list"]))?;
            ensure!(
                here.lines().any(|name| name.trim() == last.backup),
                "the backup {0} from before the update isn't on this machine any more, so nothing \
                 was changed. If there is a second copy, auloractl backup fetch {0} brings it back",
                last.backup
            );
            schema = Some(self.operator(&["schema"])?);
        }
        let new = Installed::here(self.folder)?;
        let done = self.go_back(Rollback {
            turn: Turn::Begun,
            last,
            old,
            new,
            schema,
            force,
        });
        done.map_err(|e| match self.interrupted() {
            Ok(false) => e,
            _ => e.context("the way back isn't finished. Run auloractl resume to go on"),
        })
    }

    /// Running it again is safe. The backup takes the place of the data only once, because
    /// people write again as soon as the old version runs.
    fn go_back(&self, mut rollback: Rollback) -> anyhow::Result<()> {
        let note = |rollback: &Rollback| self.write(&Journal::Rollback(Box::new(rollback.clone())));
        note(&rollback)?;
        let last = rollback.last.clone();
        if rollback.turn == Turn::Begun {
            self.maintenance(true);
            self.compose(&["rm", "--stop", "--force", "server", "backup"])?;
            rollback.old.put(self.folder)?;
            let mut refused = None;
            let as_before = |schema: &String| {
                let now = self.operator(&["schema"])?;
                Ok::<_, anyhow::Error>(is_same_schema(schema, &now))
            };
            // After a power cut it may be in place already.
            if let Some(schema) = &rollback.schema
                && as_before(schema)?
            {
                self.step(&format!("Restoring the backup {}", last.backup));
                let run = ["compose", "run", "--rm", "-T", "operator", "restore"];
                let args = [&run[..], &[last.backup.as_str(), "--replace", "--force"]].concat();
                let count = args.len() - usize::from(!rollback.force);
                // Its report says what was wrong, and which files would be lost.
                refused = self.machine.show(&args[..count]).err();
                // It can also fail after the backup took its place.
                if refused.is_some() && !as_before(schema)? {
                    refused = None;
                }
            }
            rollback.turn = match refused {
                None => Turn::Restored,
                Some(_) => Turn::Refused,
            };
            note(&rollback)?;
            if let Some(e) = refused {
                // The database is as it was, and only the new version can read it.
                self.stay(&rollback)?;
                return Err(e.context(format!(
                    "version {} still runs, with all of its data",
                    last.to
                )));
            }
        }
        if rollback.turn == Turn::Refused {
            self.stay(&rollback)?;
            bail!(
                "the backup {} wasn't put in place, so version {} still runs, with all of its data",
                last.backup,
                last.to
            );
        }
        self.up(&["--remove-orphans"])?;
        self.gate()?;
        // There is no second way back.
        if self.last_path().exists() {
            env_file::remove(&self.last_path())?;
        }
        self.keep_only(None);
        self.maintenance(false);
        self.done()?;
        self.step(&format!("Version {} runs again", last.from));
        if last.schema_changed {
            self.step(
                "It sends no mail or notifications yet, because it could repeat what was already \
                 sent. Look at it, then run auloractl go-live",
            );
        }
        Ok(())
    }

    fn stay(&self, rollback: &Rollback) -> anyhow::Result<()> {
        rollback.new.put(self.folder)?;
        self.come_back(&["--remove-orphans"])
    }
}

impl Updater<'_> {
    /// Puts a backup in place of the live data. The server stays away while
    /// that happens, and sends nothing afterwards until `go_live`.
    pub fn restore(&self, name: &str, force: bool) -> anyhow::Result<()> {
        // Before the server stops, because nothing is changed yet if it fails.
        vault::bring_back(self.machine, self.folder, name)?;
        self.step(
            "The database of now will be kept, so that `auloractl restore --undo` can go back to \
             it. As long as it is there, files that people delete stay in the storage, also after \
             30 days. `auloractl restore --forget` ends that",
        );
        let mut args = vec![name, "--replace"];
        if force {
            args.push("--force");
        }
        self.exchange(&args, &format!("Restoring the backup {name}"), Some(name))?;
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
            None,
        )?;
        self.step(
            "The old database is back, with everything that people had then. What they wrote since \
             the restore is kept in the other one, and auloractl restore --undo goes there again. \
             Until auloractl restore --forget, deleted files stay in the storage",
        );
        Ok(())
    }

    /// Runs a restore that exchanges the databases, while no server is there.
    fn exchange(&self, args: &[&str], what: &str, backup: Option<&str>) -> anyhow::Result<()> {
        // A restore may follow one that was interrupted, also if the server doesn't start with
        // what that one left.
        if let Some(Journal::Away { .. }) = self.journal()? {
            self.end_leftovers()?;
        } else {
            self.undisturbed()?;
        }
        let run = ["compose", "run", "--rm", "-T", "operator", "restore"];
        self.without_a_server("a restore", backup, || {
            self.step(what);
            // Its report says what was wrong. The old data is untouched if it fails.
            let done = self.machine.show(&[&run[..], args].concat());
            done.context("the server runs with the data that it had before")
        })
    }

    /// Does something with the database while no server uses it. Then the server runs again,
    /// whatever came of it, and also after a power cut and `auloractl resume`.
    pub(crate) fn without_a_server(
        &self,
        what: &str,
        backup: Option<&str>,
        work: impl FnOnce() -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        self.write(&Journal::Away {
            what: what.into(),
            backup: backup.map(str::to_owned),
        })?;
        self.maintenance(true);
        let stopped = self.compose(&["stop", "server", "backup"]);
        let done = stopped.and_then(|_| work());
        if let Err(e) = self.end_away() {
            let e = e.context("the server didn't start again. auloractl resume tries it once more");
            return Err(match done {
                Ok(()) => e,
                Err(first) => first.context(format!("{e:#}")),
            });
        }
        done
    }

    pub fn go_live(&self) -> anyhow::Result<()> {
        self.machine
            .show(&["compose", "exec", "-T", "server", "/aulora", "go-live"])?;
        self.compose(&["restart", "server"])?;
        self.gate()
    }
}

/// Whether two answers of `aulora schema` are about the same migrations. The two can be from
/// different versions, and a later one may say more at the end. What both say has to agree.
fn is_same_schema(one: &str, other: &str) -> bool {
    let mut parts = one.trim().split(':').zip(other.trim().split(':'));
    parts.all(|(one, other)| one == other)
}

/// Where a server with these settings looks for new versions.
fn address(env: &EnvFile) -> &str {
    let own = env.get("AULORA_UPDATE_MANIFEST_URL");
    release::address(own, env.get("AULORA_UPDATE_CHANNEL"))
}

/// Fetches a manifest with its signature and checks them.
pub fn fetch(machine: &dyn Machine, url: &str, key: Option<&str>) -> anyhow::Result<Offer> {
    // Twice, because a connection can break for once.
    let fetch = |url: &str| {
        machine.fetch(url).or_else(|_| {
            machine.pause(Duration::from_secs(3));
            machine.fetch(url)
        })
    };
    let manifest = fetch(url).context("the release page can't be reached")?;
    let signature = fetch(&format!("{url}.sig")).context("the release has no signature")?;
    let signed = Signed::new(manifest, signature)?;
    let release = signed.verify(&release::keys(key))?;
    Ok(Offer { release, signed })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::fake::{Fake, Temporary};
    use release::example_offer as offer;
    use std::{cell::RefCell, rc::Rc};

    const FIRST: &str = "20261228T030000Z";

    /// What the pretended containers do.
    #[derive(Default)]
    struct World {
        /// Versions that never become ready.
        broken: Vec<&'static str>,
        /// Versions that are well this often, and then never again.
        unwell: Option<(&'static str, u32)>,
        trial: bool,
        maintenance: bool,
        /// The version of the server that runs.
        running: Option<String>,
        schema: String,
        /// How often people wrote something.
        writes: u32,
        /// What the database was, by the name of the backup.
        backups: BTreeMap<String, (String, u32)>,
        pinned: String,
        migrates: bool,
        backup_fails: bool,
        restore_fails: bool,
        /// The store with the second copies.
        store_away: bool,
        /// Versions whose proxy reaches nothing.
        blocked: Vec<&'static str>,
        /// The version of the proxy that runs.
        proxy: String,
        /// So many of the next questions for the schema get no answer.
        silent: u32,
        /// A backup took the place of the data, and people wrote since.
        replaced: bool,
        written_since: bool,
        calls: usize,
        /// The power fails at this call, before it does something or after.
        cut: Option<(usize, bool)>,
    }

    struct PowerCut;

    impl World {
        /// People write whenever they are let in.
        fn live(&mut self) {
            if self.running.is_some() && !self.trial {
                self.writes += 1;
                self.written_since |= self.replaced;
            }
        }

        fn answer(&mut self, call: &str, version: &str) -> anyhow::Result<String> {
            if call.ends_with(" files") {
                return Ok(r#"{"compose.yaml":"new"}"#.into());
            }
            if call.ends_with("operator schema") {
                if self.silent > 0 {
                    self.silent -= 1;
                    bail!("the database doesn't answer");
                }
                return Ok(self.schema.clone());
            }
            if call.ends_with(MAINTENANCE) {
                self.maintenance = call.contains("touch");
            }
            if call.contains("compose stop server") || call.contains("--stop --force server") {
                self.running = None;
            }
            if call.contains("backup run --update") {
                assert_eq!(self.running, None, "nobody writes during the backup");
                ensure!(!self.backup_fails, "the disk is full");
                let name = format!("202612{}T030000Z", 28 + self.backups.len());
                let now = (self.schema.clone(), self.writes);
                self.backups.insert(name.clone(), now);
                return Ok(format!("noise\n{name}"));
            }
            if call.contains("backup list") {
                ensure!(
                    !self.store_away || call.ends_with("--here"),
                    "the store elsewhere doesn't answer"
                );
                let names: Vec<_> = self.backups.keys().cloned().collect();
                return Ok(names.join("\n"));
            }
            if let Some((_, name)) = call.split_once("backup pin") {
                self.pinned = name.trim().into();
            }
            if call.contains("operator restore ") {
                assert_eq!(self.running, None, "nobody writes during a restore");
                ensure!(!self.restore_fails, "stored files are missing");
                let backup = self.backups.iter().find(|(name, _)| call.contains(*name));
                let (_, (schema, writes)) = backup.context("no such backup")?;
                if call.contains("--rewind") {
                    assert_eq!(self.writes, *writes, "a failed update loses nothing");
                } else {
                    assert!(!self.written_since, "what people wrote since is lost");
                    self.replaced = true;
                }
                (self.schema, self.writes) = (schema.clone(), *writes);
                self.trial = false;
            }
            if let Some((_, word)) = call.split_once("operator trial ") {
                self.trial = word == "begin";
            }
            if call.contains("up -d server") {
                assert!(self.trial, "a new version always starts on trial");
            }
            if call.contains("compose up -d") && !call.ends_with("server") && self.proxy != version
            {
                // A new container knows nothing of the maintenance.
                (self.proxy, self.maintenance) = (version.into(), false);
            }
            if call.ends_with("up -d proxy") {
                assert!(self.trial, "it is tried before anybody is let in");
            }
            if call.contains("service=proxy") {
                return Ok("proxy-id".into());
            }
            if call.contains("exec -T proxy curl") {
                ensure!(!self.blocked.contains(&self.proxy.as_str()), "no answer");
                let through = call.ends_with("/health/live");
                ensure!(!(through && self.maintenance), "HTTP 503");
            }
            if call.contains("compose up -d") {
                if version != "2.0.0" && self.migrates {
                    self.schema = "1700:10".into();
                }
                let fits = version != "2.0.0" || self.schema == "1601:9";
                assert!(fits, "the old version can't read the new database");
                self.running = Some(version.into());
            }
            if call.contains("/aulora health") {
                ensure!(!self.broken.contains(&version), "not ready");
                ensure!(!(self.trial && call.ends_with("--open")), "on trial");
                if let Some((unwell, left)) = &mut self.unwell
                    && *unwell == version
                {
                    ensure!(*left > 0, "not ready any more");
                    *left -= 1;
                }
            }
            Ok(String::new())
        }
    }

    fn stage(world: Rc<RefCell<World>>) -> (Temporary, Fake) {
        let place = Temporary::create();
        let mut env = EnvFile::default();
        env.set("AULORA_VERSION", "2.0.0");
        env.set("S3_SECRET_KEY", "kept");
        env.set("AULORA_RELEASE_PUBLIC_KEY", &release::example_key().1);
        env.save(&place.0.env()).unwrap();
        std::fs::write(place.0.compose(), "old").unwrap();
        world.borrow_mut().schema = "1601:9".into();
        world.borrow_mut().running = Some("2.0.0".into());
        world.borrow_mut().proxy = "2.0.0".into();
        let folder = place.0.clone();
        let fake = Fake::new(move |call| {
            let mut world = world.borrow_mut();
            world.calls += 1;
            let cut = world.cut.filter(|(at, _)| *at == world.calls);
            // It doesn't print anything, unlike a real panic.
            let fail = || std::panic::resume_unwind(Box::new(PowerCut));
            if cut.is_some_and(|(_, after)| !after) {
                fail();
            }
            let env = EnvFile::load(&folder.env()).unwrap();
            let answer = world.answer(call, env.get("AULORA_VERSION").unwrap());
            world.live();
            if cut.is_some() {
                fail();
            }
            answer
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
        updater.download(offer("2.1.0")).unwrap();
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
            "up -d proxy",
            "/health/live",
            "trial end",
            "up -d --remove-orphans",
            "/aulora health --open",
        ]
        .map(|part| fake.position(part));
        assert!(order.is_sorted(), "{order:?}");
        assert_eq!(fake.count("/aulora health"), STEADY as usize + 2);
        // Through the proxy once on trial, and once when people are let in.
        assert_eq!(fake.count("/health/live"), 2);
        let env = place.0.load().unwrap();
        assert_eq!(env.get("AULORA_VERSION"), Some("2.1.0"));
        assert!(env.get("AULORA_SERVER_IMAGE").unwrap().contains("@sha256:"));
        assert_eq!(env.get("S3_SECRET_KEY"), Some("kept"));
        assert_eq!(compose(&place), "new");
        assert!(updater.journal().unwrap().is_none());
        assert!(!updater.last().unwrap().unwrap().schema_changed);
        assert!(updater.download(offer("2.1.0")).is_err());
        assert!(updater.download(offer("2.0.0")).is_err());
        // An optional program comes along once it is on.
        let mut env = place.0.load().unwrap();
        env.set("COMPOSE_PROFILES", "push-relay");
        env.save(&place.0.env()).unwrap();
        updater.download(offer("2.2.0")).unwrap();
        assert_eq!(fake.count("pull --quiet"), 3 + 4);
        assert_eq!(fake.count("aulora-push@"), 1);
        assert_eq!(fake.count("aulora-speech@"), 0);
    }

    #[test]
    fn a_failed_backup_calls_the_update_off() {
        let world = Rc::new(RefCell::new(World {
            backup_fails: true,
            ..World::default()
        }));
        let (place, fake) = stage(world);
        let updater = updater(&place, &fake);
        updater.download(offer("2.1.0")).unwrap();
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
            updater.download(offer("2.1.0")).unwrap();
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
    fn a_version_whose_proxy_answers_nobody_is_undone() {
        let world = Rc::new(RefCell::new(World {
            blocked: vec!["2.1.0"],
            migrates: true,
            ..World::default()
        }));
        let (place, fake) = stage(world.clone());
        let updater = updater(&place, &fake);
        updater.download(offer("2.1.0")).unwrap();
        let error = format!("{:#}", updater.install().unwrap_err());
        for part in ["the proxy isn't ready", "2.0.0 runs again"] {
            assert!(error.contains(part), "{part}: {error}");
        }
        assert_eq!(updater.current().unwrap(), "2.0.0");
        let world = world.borrow();
        assert_eq!(
            (world.proxy.as_str(), world.schema.as_str()),
            ("2.0.0", "1601:9")
        );
        assert!(!world.trial && !world.maintenance);
        assert!(updater.last().unwrap().is_none());
    }

    /// Somebody else can have the key that signed what lies here.
    #[test]
    fn a_download_counts_only_as_long_as_its_key_does() {
        let (place, fake) = stage(Rc::default());
        let updater = updater(&place, &fake);
        updater.download(offer("2.1.0")).unwrap();
        assert_eq!(
            updater.waiting().unwrap().unwrap().release().version,
            "2.1.0"
        );
        let trust = |key: &str| {
            let mut env = place.0.load().unwrap();
            env.set("AULORA_RELEASE_PUBLIC_KEY", key);
            env.save(&place.0.env()).unwrap();
        };
        trust(&release::new_key().unwrap().1);
        assert!(updater.waiting().unwrap().is_none());
        assert!(updater.install().is_err());
        assert_eq!(fake.count("stop server"), 0);
        assert_eq!(updater.current().unwrap(), "2.0.0");
        // With the old one beside it, as while a key is being replaced, it still does.
        let both = format!(
            "{},{}",
            release::new_key().unwrap().1,
            release::example_key().1
        );
        trust(&both);
        assert!(updater.waiting().unwrap().is_some());
        // Nor does one count that somebody changed here, or that has no signature.
        let path = updater.waiting_path();
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, text.replace("2.1.0", "2.1.1")).unwrap();
        assert!(updater.waiting().unwrap().is_none());
        std::fs::write(&path, r#"{"release":{},"files":{},"from":"2.0.0"}"#).unwrap();
        assert!(updater.waiting().unwrap().is_none());
        updater
            .keep_only_offered(&release::example("2.1.0"))
            .unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn a_migration_with_a_lower_number_is_another_schema() {
        assert!(is_same_schema("1751:120:aa", "1751:120:aa"));
        // One came between the others, or one took the place of another.
        assert!(!is_same_schema("1751:120:aa", "1751:121:bb"));
        assert!(!is_same_schema("1751:120:aa", "1751:120:bb"));
        // The version before didn't say as much. That alone is no change.
        assert!(is_same_schema("1751:120", "1751:120:aa"));
        assert!(!is_same_schema("1751:119", "1751:120:aa") && !is_same_schema("", "1751:120"));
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
            let result = updater(&place, &fake).download(offer("2.1.0"));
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
        updater.download(offer("2.1.0")).unwrap();
        assert!(updater.install().is_err());
        assert_eq!(updater.current().unwrap(), "2.0.0");
        assert!(!world.borrow().trial);
        assert!(updater.journal().unwrap().is_none());
    }

    #[test]
    fn an_accepted_version_never_goes_back() {
        // It is accepted, and breaks before the update is finished.
        let world = Rc::new(RefCell::new(World {
            unwell: Some(("2.1.0", STEADY + 1)),
            migrates: true,
            ..World::default()
        }));
        let (place, fake) = stage(world.clone());
        let updater = updater(&place, &fake);
        updater.download(offer("2.1.0")).unwrap();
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

    /// Something that stops the server.
    #[derive(Clone, Copy, Debug, Default)]
    struct Case {
        migrates: bool,
        broken: bool,
        backup_fails: bool,
        /// Going back after an update that people used already.
        back: bool,
        restore_fails: bool,
    }

    /// Does it, with a power cut at each of these calls, and resumes. Returns the calls.
    fn play(case: Case, cuts: &[(usize, bool)]) -> Vec<String> {
        let world = Rc::new(RefCell::new(World {
            migrates: case.migrates,
            ..World::default()
        }));
        let (place, fake) = stage(world.clone());
        let updater = updater(&place, &fake);
        updater.download(offer("2.1.0")).unwrap();
        if case.back {
            updater.install().unwrap();
        }
        {
            let mut world = world.borrow_mut();
            world.broken = if case.broken { vec!["2.1.0"] } else { vec![] };
            world.backup_fails = case.backup_fails;
            world.restore_fails = case.restore_fails;
        }
        let begin = fake.calls.borrow().len();
        for (round, cut) in cuts.iter().map(Some).chain([None]).enumerate() {
            (world.borrow_mut().calls, world.borrow_mut().cut) = (0, cut.copied());
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                // Whether it failed shows in what it left.
                let _ = match (round, case.back) {
                    (0, false) => updater.install(),
                    (0, true) => updater.rollback(true, false),
                    _ => updater.resume().map(drop),
                };
            }));
            if let Err(cause) = done
                && !cause.is::<PowerCut>()
            {
                std::panic::resume_unwind(cause);
            }
            // The server starts with the machine, if it ran.
            world.borrow_mut().live();
        }
        assert!(updater.journal().unwrap().is_none(), "nothing is left open");
        let world = world.borrow();
        let version = updater.current().unwrap();
        assert_eq!(world.running.as_deref(), Some(version.as_str()));
        assert!(!world.trial && !world.maintenance, "people get in");
        let new = version == "2.1.0";
        assert_eq!(compose(&place), if new { "new" } else { "old" });
        let schema = if new && case.migrates {
            "1700:10"
        } else {
            "1601:9"
        };
        assert_eq!(world.schema, schema);
        // The power can go before anything changed.
        let early = !cuts.is_empty();
        assert!(match case {
            Case {
                back: true,
                restore_fails: true,
                ..
            } => new,
            Case { back: true, .. } => !new || early,
            Case { broken: true, .. }
            | Case {
                backup_fails: true, ..
            } => !new,
            _ => new || early,
        });
        assert_eq!(updater.last().unwrap().is_some(), new, "the way back");
        fake.calls.borrow()[begin..].to_vec()
    }

    #[test]
    fn a_power_cut_at_any_step_loses_nothing() {
        for migrates in [true, false] {
            let plain = Case {
                migrates,
                ..Case::default()
            };
            let cases = [
                plain,
                Case {
                    broken: true,
                    ..plain
                },
                Case {
                    backup_fails: true,
                    ..plain
                },
                Case {
                    back: true,
                    ..plain
                },
                // Without a new schema nothing has to be restored.
                Case {
                    back: true,
                    restore_fails: migrates,
                    ..plain
                },
            ];
            for case in cases {
                let calls = play(case, &[]);
                for at in 1..=calls.len() {
                    // It asks a broken version for three minutes whether it is well.
                    if at > 2 && calls[at - 1] == calls[at - 2] && calls[at - 1] == calls[at - 3] {
                        continue;
                    }
                    let shown = format!("{case:?}, at {at}: {}", calls[at - 1]);
                    let hint = std::panic::AssertUnwindSafe(|| {
                        play(case, &[(at, false)]);
                        play(case, &[(at, true), (at % 9 + 1, at % 2 == 0)]);
                    });
                    if let Err(cause) = std::panic::catch_unwind(hint) {
                        eprintln!("{shown}");
                        std::panic::resume_unwind(cause);
                    }
                }
            }
        }
    }

    #[test]
    fn a_journal_that_comes_back_after_its_end_changes_nothing() {
        let migrates = Case {
            migrates: true,
            ..Case::default()
        };
        for case in [
            migrates,
            Case {
                broken: true,
                ..migrates
            },
            Case {
                backup_fails: true,
                ..migrates
            },
            Case {
                back: true,
                ..migrates
            },
        ] {
            let last = play(case, &[]).len();
            let world = Rc::new(RefCell::new(World {
                migrates: true,
                ..World::default()
            }));
            let (place, fake) = stage(world.clone());
            let updater = updater(&place, &fake);
            updater.download(offer("2.1.0")).unwrap();
            if case.back {
                updater.install().unwrap();
            }
            {
                let mut world = world.borrow_mut();
                world.broken = if case.broken { vec!["2.1.0"] } else { vec![] };
                world.backup_fails = case.backup_fails;
                (world.calls, world.cut) = (0, Some((last, true)));
            }
            // The power goes right before the journal would, so this is its last word.
            let cut = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = if case.back {
                    updater.rollback(true, false)
                } else {
                    updater.install()
                };
            }));
            assert!(cut.is_err_and(|cause| cause.is::<PowerCut>()), "{case:?}");
            let text = std::fs::read(updater.journal_path()).unwrap();
            world.borrow_mut().cut = None;
            assert!(updater.resume().unwrap());
            let version = updater.current().unwrap();
            let written = {
                let mut world = world.borrow_mut();
                world.live();
                world.writes
            };
            std::fs::write(updater.journal_path(), &text).unwrap();
            assert!(updater.resume().unwrap());
            assert!(updater.journal().unwrap().is_none());
            assert_eq!(updater.current().unwrap(), version, "{case:?}");
            let world = world.borrow();
            assert!(world.writes >= written, "{case:?}");
            assert!(!world.trial && !world.maintenance, "{case:?}");
            assert_eq!(world.running.as_deref(), Some(version.as_str()));
        }
    }

    /// The folder was moved to a disk that can't promise to keep a name, after the update began.
    #[test]
    fn what_was_interrupted_goes_no_further_on_a_disk_that_forgets() {
        let interrupted = |cut: Option<usize>, back: bool| {
            let world = Rc::new(RefCell::new(World {
                migrates: true,
                ..World::default()
            }));
            let (place, fake) = stage(world.clone());
            let updater = updater(&place, &fake);
            updater.download(offer("2.1.0")).unwrap();
            if back {
                updater.install().unwrap();
            }
            let begin = fake.calls.borrow().len();
            (world.borrow_mut().calls, world.borrow_mut().cut) = (0, cut.map(|at| (at, true)));
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = if back {
                    updater.rollback(true, false)
                } else {
                    updater.install()
                };
            }));
            world.borrow_mut().cut = None;
            let calls = fake.calls.borrow()[begin..].to_vec();
            if cut.is_none() {
                done.unwrap();
                return calls;
            }
            assert!(done.is_err_and(|cause| cause.is::<PowerCut>()));
            let journal = std::fs::read(updater.journal_path()).unwrap();
            let before = fake.calls.borrow().len();
            fake.forgets.set(true);
            let refused = updater.resume().unwrap_err();
            assert!(refused.to_string().contains("can't promise"), "{refused:#}");
            assert_eq!(fake.calls.borrow().len(), before, "it touched something");
            // The next word isn't written either, if the disk changes under a running update.
            let said = updater.journal().unwrap().unwrap();
            assert!(updater.write(&said).is_err());
            assert_eq!(std::fs::read(updater.journal_path()).unwrap(), journal);
            // On a disk that keeps it, everything goes on.
            fake.forgets.set(false);
            assert!(updater.resume().unwrap());
            assert!(updater.journal().unwrap().is_none());
            calls
        };
        for (back, call) in [
            (false, "up -d server"),
            (true, "rm --stop --force server backup"),
        ] {
            let calls = interrupted(None, back);
            let at = calls.iter().position(|said| said.contains(call));
            interrupted(Some(at.unwrap() + 1), back);
        }
    }

    /// The old server is back and people write, and only then something goes wrong twice.
    #[test]
    fn a_way_back_that_is_resumed_never_loses_what_people_wrote_since() {
        // Ends at this call, right after it. Returns the calls and how much was written.
        let end = |at: usize| {
            let world = Rc::new(RefCell::new(World {
                broken: vec!["2.1.0"],
                migrates: true,
                ..World::default()
            }));
            let (place, fake) = stage(world.clone());
            let updater = updater(&place, &fake);
            updater.download(offer("2.1.0")).unwrap();
            let begin = fake.calls.borrow().len();
            (world.borrow_mut().calls, world.borrow_mut().cut) = (0, Some((at, true)));
            let run = |work: &dyn Fn()| {
                let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
                if let Err(cause) = done
                    && !cause.is::<PowerCut>()
                {
                    std::panic::resume_unwind(cause);
                }
            };
            run(&|| drop(updater.install()));
            let calls = fake.calls.borrow()[begin..].to_vec();
            // Somebody writes before anybody resumes anything.
            world.borrow_mut().live();
            let written = world.borrow().writes;
            (world.borrow_mut().cut, world.borrow_mut().silent) = (None, 1);
            let was_open = world.borrow().running.as_deref() == Some("2.0.0");
            for _ in 0..3 {
                run(&|| drop(updater.resume()));
            }
            let world = world.borrow();
            assert!(updater.journal().unwrap().is_none());
            assert_eq!(world.running.as_deref(), Some("2.0.0"));
            assert_eq!(world.schema, "1601:9");
            assert!(!was_open || world.writes >= written, "it is lost, at {at}");
            assert!(fake.count("--rewind") <= 1 || !was_open, "at {at}");
            calls
        };
        let calls = end(usize::MAX);
        assert!(calls.last().unwrap().contains("rm -f"));
        for at in 1..=calls.len() {
            // It asks a broken version for three minutes whether it is well.
            if at > 2 && calls[at - 1] == calls[at - 2] && calls[at - 1] == calls[at - 3] {
                continue;
            }
            end(at);
        }
    }

    #[test]
    fn nothing_else_begins_before_an_interruption_is_resumed() {
        let (place, fake) = stage(Rc::default());
        let updater = updater(&place, &fake);
        assert!(!updater.resume().unwrap());
        updater.download(offer("2.1.0")).unwrap();
        // A download that waits for its owner isn't an interruption.
        assert!(!updater.resume().unwrap());
        updater
            .write(&Journal::Away {
                what: "a restore".into(),
                backup: Some(FIRST.into()),
            })
            .unwrap();
        let before = fake.calls.borrow().len();
        for refused in [
            updater.install(),
            updater.rollback(true, true),
            updater.download(offer("2.2.0")),
        ] {
            let error = refused.unwrap_err().to_string();
            assert!(error.contains("a restore was interrupted"), "{error}");
        }
        assert_eq!(fake.calls.borrow().len(), before);
        assert!(updater.resume().unwrap());
        assert!(
            fake.said
                .borrow()
                .last()
                .unwrap()
                .contains("isn't in place")
        );
        updater.install().unwrap();
        assert_eq!(updater.current().unwrap(), "2.1.0");
    }

    #[test]
    fn a_second_update_that_fails_keeps_the_way_back_of_the_first() {
        let world = Rc::new(RefCell::new(World {
            migrates: true,
            broken: vec!["2.2.0"],
            ..World::default()
        }));
        let (place, fake) = stage(world.clone());
        let updater = updater(&place, &fake);
        updater.download(offer("2.1.0")).unwrap();
        updater.install().unwrap();
        assert_eq!(world.borrow().pinned, FIRST);
        updater.download(offer("2.2.0")).unwrap();
        assert!(updater.install().is_err());
        assert_eq!(updater.current().unwrap(), "2.1.0");
        assert_eq!(world.borrow().pinned, FIRST);
        updater.rollback(true, false).unwrap();
        assert_eq!(updater.current().unwrap(), "2.0.0");
        assert_eq!(compose(&place), "old");
        assert_eq!(
            world.borrow().pinned,
            "",
            "it doesn't have to stay any more"
        );
    }

    #[test]
    fn a_way_back_does_not_wait_for_the_store_elsewhere() {
        let world = Rc::new(RefCell::new(World {
            migrates: true,
            store_away: true,
            ..World::default()
        }));
        let (place, fake) = stage(world.clone());
        let updater = updater(&place, &fake);
        updater.download(offer("2.1.0")).unwrap();
        updater.install().unwrap();
        updater.rollback(true, false).unwrap();
        assert_eq!(updater.current().unwrap(), "2.0.0");
        assert_eq!(world.borrow().schema, "1601:9");
    }

    #[test]
    fn a_way_back_without_its_backup_stops_nothing() {
        let world = Rc::new(RefCell::new(World {
            migrates: true,
            ..World::default()
        }));
        let (place, fake) = stage(world.clone());
        let updater = updater(&place, &fake);
        updater.download(offer("2.1.0")).unwrap();
        updater.install().unwrap();
        world.borrow_mut().backups.clear();
        let error = updater.rollback(true, true).unwrap_err().to_string();
        assert!(error.contains("isn't on this machine"), "{error}");
        assert_eq!(fake.count("rm --stop"), 0);
        assert!(!updater.interrupted().unwrap());
        assert_eq!(updater.current().unwrap(), "2.1.0");
    }

    #[test]
    fn what_an_earlier_version_kept_loses_its_secrets_and_still_leads_back() {
        let (place, fake) = stage(Rc::default());
        let updater = updater(&place, &fake);
        let previous = updater.previous();
        std::fs::create_dir_all(&previous).unwrap();
        std::fs::copy(place.0.env(), previous.join(".env")).unwrap();
        std::fs::copy(place.0.compose(), previous.join("compose.yaml")).unwrap();
        let last = r#"{"from":"2.0.0","to":"2.1.0","backup":"x","schemaChanged":false,"at":1}"#;
        std::fs::write(updater.last_path(), last).unwrap();
        std::fs::write(place.0.compose(), "new").unwrap();
        let mut env = place.0.load().unwrap();
        env.set("AULORA_VERSION", "2.1.0");
        env.save(&place.0.env()).unwrap();
        updater.tidy().unwrap();
        assert!(!previous.exists());
        let text = std::fs::read_to_string(updater.last_path()).unwrap();
        assert!(!text.contains("kept") && !text.contains("S3_SECRET_KEY"));
        updater.rollback(false, false).unwrap();
        assert_eq!(updater.current().unwrap(), "2.0.0");
        assert_eq!(compose(&place), "old");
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
            updater.download(offer("2.1.0")).unwrap();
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
        good.download(offer("2.1.0")).unwrap();
        good.install().unwrap();
        let (files, env) = (compose(&place), place.0.load().unwrap());
        let refusing = Fake::new(|call| {
            ensure!(!call.contains(" restore "), "stored files are missing");
            Ok(if call.contains("backup list") {
                FIRST
            } else {
                ""
            }
            .into())
        });
        let stuck = updater(&place, &refusing);
        let error = format!("{:#}", stuck.rollback(true, false).unwrap_err());
        assert!(error.contains("2.1.0 still runs"), "{error}");
        assert_eq!((compose(&place), place.0.load().unwrap()), (files, env));
        assert!(!stuck.interrupted().unwrap());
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
        assert!(!updater.interrupted().unwrap());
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
        assert_eq!(updater.check().unwrap().release.version, "2.1.0");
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
        assert_eq!(updater.check().unwrap().release.version, "2.2.0-rc.1");
        assert_eq!(fake.calls.borrow().len(), 0);
    }
}
