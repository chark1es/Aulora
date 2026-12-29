//! Carries out what an owner asks for in the app: check, download, install.
//! It listens on nothing. It asks the server inside its container.
use crate::{
    host::{Folder, Machine},
    program,
    release::Release,
    update::Updater,
};
use anyhow::{Context, ensure};
use serde::{Deserialize, Serialize};
use std::time::Duration;

const POLL: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Idle,
    Checking,
    Downloading,
    Ready,
    Installing,
}

impl Phase {
    /// As the database stores it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Checking => "checking",
            Self::Downloading => "downloading",
            Self::Ready => "ready",
            Self::Installing => "installing",
        }
    }
}

/// What the server shows its owners.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub phase: Phase,
    pub step: Option<String>,
    pub latest_version: Option<String>,
    pub notes: Option<String>,
    pub error: Option<String>,
    pub automatic: bool,
    pub checked_at: Option<i64>,
}

pub struct Watcher<'a> {
    machine: &'a dyn Machine,
    folder: &'a Folder,
    report: std::cell::RefCell<Report>,
    checked: std::cell::Cell<i64>,
}

impl<'a> Watcher<'a> {
    pub fn new(machine: &'a dyn Machine, folder: &'a Folder) -> Self {
        Self {
            machine,
            folder,
            report: std::cell::RefCell::new(Report {
                phase: Phase::Idle,
                step: None,
                latest_version: None,
                notes: None,
                error: None,
                automatic: false,
                checked_at: None,
            }),
            checked: std::cell::Cell::new(0),
        }
    }

    fn server(&self, args: &[&str], input: Option<&str>) -> anyhow::Result<String> {
        let exec = ["compose", "exec", "-T", "server", "/aulora", "updates"];
        self.machine.docker(&[&exec[..], args].concat(), input)
    }

    /// While the server is down nobody can read a report, so a failure to
    /// deliver one is no reason to stop.
    fn tell(&self, change: impl FnOnce(&mut Report)) {
        change(&mut self.report.borrow_mut());
        let text = serde_json::to_string(&*self.report.borrow()).expect("a report is JSON");
        let _ = self.server(&["report"], Some(&text));
    }

    fn act(&self, request: &str) -> anyhow::Result<()> {
        let progress = |step: &str| {
            let step = step.to_owned();
            self.tell(|report| report.step = Some(step));
        };
        let updater = Updater {
            machine: self.machine,
            folder: self.folder,
            progress: &progress,
        };
        let _lock = self.folder.lock()?;
        match request {
            "check" => {
                self.tell(|report| report.phase = Phase::Checking);
                self.checked.set(self.machine.now());
                let release = updater.check()?.release;
                // What is shown next has to be what "Install" takes.
                updater.keep_only_offered(&release)?;
                let newer = release.is_newer_than(&updater.current()?);
                self.tell(|report| {
                    report.latest_version = newer.then(|| release.version.clone());
                    report.notes = newer.then_some(release.notes);
                    report.checked_at = Some(self.machine.now());
                });
            }
            "download" => {
                self.tell(|report| report.phase = Phase::Downloading);
                updater.download(updater.check()?)?;
            }
            "install" => {
                self.tell(|report| report.phase = Phase::Installing);
                // Not what this program shows now: it can have found another one since, or somebody
                // has downloaded one at the machine.
                let approved = self.server(&["approved"], None).context(
                    "the server doesn't say which version was approved, so nothing was changed. \
                     On the machine, auloractl update installs one",
                )?;
                if let Some(waiting) = self.waiting() {
                    ensure!(
                        waiting.version == approved,
                        "version {} is downloaded now, and that isn't the one that was approved. \
                         Read what is new in it, and install it then",
                        waiting.version
                    );
                }
                updater.install()?;
                self.tell(|report| {
                    report.latest_version = None;
                    report.notes = None;
                });
            }
            other => anyhow::bail!("the server asked for {other}, which this version can't do"),
        }
        Ok(())
    }

    /// The downloaded update that waits to be installed.
    fn waiting(&self) -> Option<Release> {
        let updater = Updater {
            machine: self.machine,
            folder: self.folder,
            progress: &|_| {},
        };
        let waiting = updater.waiting().ok().flatten()?;
        Some(waiting.release().clone())
    }

    /// Shows what is downloaded, and nothing that isn't there any more, such as after somebody
    /// has changed the channel or the key.
    fn show_what_waits(&self) {
        let waiting = self.waiting();
        let (phase, shown) = {
            let report = self.report.borrow();
            (report.phase, report.latest_version.clone())
        };
        match waiting {
            Some(release) => {
                if phase != Phase::Ready || shown.as_ref() != Some(&release.version) {
                    self.tell(|report| {
                        report.phase = Phase::Ready;
                        report.latest_version = Some(release.version);
                        report.notes = Some(release.notes);
                    });
                }
            }
            None => {
                if phase == Phase::Ready {
                    self.tell(|report| {
                        report.phase = Phase::Idle;
                        report.latest_version = None;
                        report.notes = None;
                    });
                    // It isn't known what is offered now, so this looks at once.
                    self.checked.set(0);
                }
            }
        }
    }

    fn handle(&self, request: &str) {
        self.tell(|report| {
            report.error = None;
            // From the first word on, because the page stops asking once nothing goes on.
            report.phase = match request {
                "check" => Phase::Checking,
                "download" => Phase::Downloading,
                "install" => Phase::Installing,
                _ => report.phase,
            };
        });
        let result = self.act(request);
        let waiting = self.waiting();
        // Whoever updates from the app never sees what the program says at the machine.
        let old = (request == "install" && result.is_ok()).then(|| program::behind(self.folder));
        self.tell(|report| {
            report.phase = Phase::Idle;
            report.step = None;
            if let Some(release) = waiting {
                report.phase = Phase::Ready;
                report.latest_version = Some(release.version);
                report.notes = Some(release.notes);
            }
            report.error = match &result {
                Err(e) => Some(format!("{e:#}")),
                Ok(()) => old.flatten(),
            };
        });
        if let Err(e) = result {
            self.machine.say(&format!("{request}: {e:#}"));
        }
    }

    /// One look at the server, and at the clock.
    pub fn turn(&self) {
        let Ok(request) = self.server(&["poll"], None) else {
            // It is starting, stopped or being updated by hand.
            return;
        };
        if !request.is_empty() {
            return self.handle(&request);
        }
        self.show_what_waits();
        let Ok(env) = self.folder.load() else { return };
        let every = env.get("AULORA_UPDATE_INTERVAL_SECONDS");
        let every = every.and_then(|text| text.parse::<i64>().ok());
        let every = every.unwrap_or(21_600).max(60) * 1000;
        // Also while something waits, because it may have been called back, or a newer one is out.
        if self.machine.now() - self.checked.get() < every {
            return;
        }
        let automatic = env.get("AULORA_AUTO_UPDATE") == Some("true");
        self.report.borrow_mut().automatic = automatic;
        self.handle("check");
        let found = self.report.borrow().latest_version.is_some();
        if automatic && found && self.waiting().is_none() {
            self.handle("download");
        }
    }

    /// Docker may still be starting, so this tries it a few times. Somebody who works on it by
    /// hand holds the lock.
    fn resume(&self, updater: &Updater) {
        for left in (0..5).rev() {
            let resumed = self.folder.lock().and_then(|_lock| updater.resume());
            let Err(e) = resumed else { return };
            self.machine.say(&format!("resume: {e:#}"));
            if left == 0 || !updater.interrupted().unwrap_or(true) {
                return;
            }
            self.machine.pause(Duration::from_secs(60));
        }
    }

    pub fn run(&self) -> ! {
        self.machine
            .say("Waiting for requests from the server's owners");
        // An update that a restart of this machine interrupted comes first.
        let updater = Updater {
            machine: self.machine,
            folder: self.folder,
            progress: &|_| {},
        };
        self.resume(&updater);
        self.show_what_waits();
        loop {
            self.turn();
            self.machine.pause(POLL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        env_file::EnvFile,
        host::fake::{Fake, Temporary},
        release,
    };
    use std::{cell::RefCell, rc::Rc};

    fn installed(automatic: bool) -> (Temporary, String) {
        let place = Temporary::create();
        let (private, public) = release::example_key().clone();
        let mut env = EnvFile::default();
        env.set("AULORA_VERSION", "2.0.0");
        env.set("AULORA_UPDATE_MANIFEST_URL", "https://r.example/a.json");
        env.set("AULORA_RELEASE_PUBLIC_KEY", &public);
        env.set(
            "AULORA_AUTO_UPDATE",
            if automatic { "true" } else { "false" },
        );
        env.save(&place.0.env()).unwrap();
        std::fs::write(place.0.compose(), "old").unwrap();
        (place, private)
    }

    fn publish(fake: &Fake, private: &str) {
        publish_at(fake, private, "https://r.example/a.json", "2.1.0");
    }

    fn publish_at(fake: &Fake, private: &str, page: &str, version: &str) {
        let mut release = release::example(version);
        release.notes = format!("What is new in {version}");
        let bytes = serde_json::to_vec(&release).unwrap();
        let signature = release::sign(&bytes, private).unwrap();
        let mut pages = fake.pages.borrow_mut();
        pages.insert(page.into(), bytes);
        pages.insert(format!("{page}.sig"), signature.into_bytes());
    }

    fn world(requests: Rc<RefCell<Vec<&'static str>>>) -> Fake {
        world_with(requests, Rc::new(RefCell::new("2.1.0".into())))
    }

    /// The server also knows which version an owner has approved.
    fn world_with(requests: Rc<RefCell<Vec<&'static str>>>, approved: Rc<RefCell<String>>) -> Fake {
        Fake::new(move |call| {
            Ok(if call.ends_with("updates poll") {
                requests.borrow_mut().pop().unwrap_or_default().into()
            } else if call.ends_with("updates approved") {
                approved.borrow().clone()
            } else if call.ends_with(" files") {
                r#"{"compose.yaml":"new"}"#.into()
            } else if call.contains("backup run") {
                "20261228T030000Z".into()
            } else {
                String::new()
            })
        })
    }

    #[test]
    fn requests_are_carried_out_one_by_one() {
        let requests = Rc::new(RefCell::new(vec!["install", "download", "check"]));
        let fake = world(requests);
        let (place, private) = installed(false);
        publish(&fake, &private);
        let watcher = Watcher::new(&fake, &place.0);
        watcher.turn();
        assert_eq!(
            watcher.report.borrow().latest_version.as_deref(),
            Some("2.1.0")
        );
        assert_eq!(fake.count("pull"), 0);
        watcher.turn();
        let report = watcher.report.borrow().clone();
        assert_eq!((report.phase, report.error), (Phase::Ready, None));
        watcher.turn();
        let report = watcher.report.borrow().clone();
        assert_eq!((report.phase, report.error), (Phase::Idle, None));
        assert_eq!(place.0.load().unwrap().get("AULORA_VERSION"), Some("2.1.0"));
    }

    #[test]
    fn what_is_installed_is_what_was_shown() {
        const PAGE: &str = "https://r.example/a.json";
        let requests: Rc<RefCell<Vec<&'static str>>> = Rc::default();
        let approved: Rc<RefCell<String>> = Rc::default();
        let fake = world_with(requests.clone(), approved.clone());
        let (place, private) = installed(false);
        let watcher = Watcher::new(&fake, &place.0);
        let ask = |watcher: &Watcher, request| {
            // An owner approves of what is on the screen.
            let shown = watcher.report.borrow().latest_version.clone();
            *approved.borrow_mut() = shown.unwrap_or_default();
            requests.borrow_mut().push(request);
            watcher.turn();
        };
        let shown = |watcher: &Watcher| {
            let report = watcher.report.borrow().clone();
            if let Some(version) = &report.latest_version {
                assert_eq!(report.notes, Some(format!("What is new in {version}")));
            }
            (report.phase, report.latest_version.unwrap_or_default())
        };
        let ready = |version: &str| (Phase::Ready, version.to_owned());
        publish_at(&fake, &private, PAGE, "2.1.0-rc.2");
        ask(&watcher, "check");
        assert_eq!(shown(&watcher), (Phase::Idle, "2.1.0-rc.2".into()));
        ask(&watcher, "download");
        assert_eq!(shown(&watcher), ready("2.1.0-rc.2"));
        // The same offer again changes nothing.
        ask(&watcher, "check");
        assert_eq!(shown(&watcher), ready("2.1.0-rc.2"));

        // Another one voids the download, and nothing is installed without the right one.
        publish_at(&fake, &private, PAGE, "2.1.0-rc.3");
        ask(&watcher, "check");
        assert_eq!(shown(&watcher), (Phase::Idle, "2.1.0-rc.3".into()));
        ask(&watcher, "install");
        assert!(watcher.report.borrow().error.is_some());
        assert_eq!(fake.count("stop server"), 0);
        ask(&watcher, "download");
        assert_eq!(shown(&watcher), ready("2.1.0-rc.3"));

        // The watcher starts again, and still says what is there.
        let watcher = Watcher::new(&fake, &place.0);
        watcher.show_what_waits();
        assert_eq!(shown(&watcher), ready("2.1.0-rc.3"));

        // Another channel, and then there is nothing to install.
        const OTHER: &str = "https://r.example/other.json";
        publish_at(&fake, &private, OTHER, "2.0.1");
        let mut env = place.0.load().unwrap();
        env.set("AULORA_UPDATE_MANIFEST_URL", OTHER);
        env.save(&place.0.env()).unwrap();
        watcher.turn();
        assert_eq!(shown(&watcher), (Phase::Idle, "2.0.1".into()));
        ask(&watcher, "install");
        assert_eq!(fake.count("stop server"), 0);
        ask(&watcher, "download");
        assert_eq!(shown(&watcher), ready("2.0.1"));

        // Somebody downloads another one at the machine, right before the owner's click.
        let updater = Updater {
            machine: &fake,
            folder: &place.0,
            progress: &|_| {},
        };
        updater.download(release::example_offer("2.0.2")).unwrap();
        ask(&watcher, "install");
        let error = watcher.report.borrow().error.clone().unwrap();
        assert!(error.contains("isn't the one that was approved"), "{error}");
        assert_eq!(fake.count("stop server"), 0);
        assert_eq!(
            watcher.report.borrow().latest_version.as_deref(),
            Some("2.0.2")
        );
        ask(&watcher, "install");
        assert_eq!(place.0.load().unwrap().get("AULORA_VERSION"), Some("2.0.2"));
    }

    /// The owner says yes between two looks at the server, and a newer one comes out just then.
    #[test]
    fn a_version_that_was_found_after_the_approval_is_not_installed() {
        let requests: Rc<RefCell<Vec<&'static str>>> = Rc::default();
        let approved = Rc::new(RefCell::new("2.1.0".to_owned()));
        let fake = world_with(requests.clone(), approved.clone());
        let (place, private) = installed(true);
        publish(&fake, &private);
        let watcher = Watcher::new(&fake, &place.0);
        watcher.turn();
        assert_eq!(watcher.waiting().unwrap().version, "2.1.0");

        // This look finds no request yet, and it is time to look for a version.
        publish_at(&fake, &private, "https://r.example/a.json", "2.2.0");
        fake.clock.set(fake.clock.get() + 21_600_000);
        watcher.turn();
        let shown = watcher.report.borrow().latest_version.clone();
        assert_eq!(shown.as_deref(), Some("2.2.0"));
        assert_eq!(watcher.waiting().unwrap().version, "2.2.0");
        requests.borrow_mut().push("install");
        watcher.turn();
        let report = watcher.report.borrow().clone();
        assert!(
            report
                .error
                .unwrap()
                .contains("isn't the one that was approved")
        );
        assert_eq!(report.phase, Phase::Ready);
        assert_eq!(fake.count("stop server"), 0);
        assert_eq!(place.0.load().unwrap().get("AULORA_VERSION"), Some("2.0.0"));

        *approved.borrow_mut() = "2.2.0".into();
        requests.borrow_mut().push("install");
        watcher.turn();
        assert_eq!(place.0.load().unwrap().get("AULORA_VERSION"), Some("2.2.0"));
    }

    #[test]
    fn the_first_word_about_a_request_says_that_it_is_under_way() {
        for (request, phase) in [
            ("check", "checking"),
            ("download", "downloading"),
            ("install", "installing"),
        ] {
            let fake = world(Rc::new(RefCell::new(vec![request])));
            let (place, private) = installed(false);
            publish(&fake, &private);
            Watcher::new(&fake, &place.0).turn();
            let told = fake.told.borrow();
            let first: Report = serde_json::from_str(&told[0]).unwrap();
            assert_eq!(first.phase.name(), phase);
        }
    }

    #[test]
    fn what_was_interrupted_is_tried_again_after_a_start() {
        let (place, _) = installed(false);
        let path = place.0.state().join("update.json");
        std::fs::create_dir_all(place.0.state()).unwrap();
        for (failures, left) in [(2, false), (99, true)] {
            std::fs::write(&path, r#"{"work":"away","what":"a restore","backup":null}"#).unwrap();
            let still = std::cell::Cell::new(failures);
            let fake = Fake::new(move |call| {
                if call.contains("up -d") && still.get() > 0 {
                    still.set(still.get() - 1);
                    anyhow::bail!("Docker isn't running");
                }
                Ok(String::new())
            });
            let updater = Updater {
                machine: &fake,
                folder: &place.0,
                progress: &|_| {},
            };
            Watcher::new(&fake, &place.0).resume(&updater);
            assert_eq!(path.exists(), left);
            assert_eq!(fake.count("up -d"), if left { 5 } else { 3 });
        }
    }

    #[test]
    fn automatic_means_download_and_never_install() {
        let fake = world(Rc::default());
        let (place, private) = installed(true);
        publish(&fake, &private);
        let watcher = Watcher::new(&fake, &place.0);
        for _ in 0..3 {
            watcher.turn();
        }
        assert_eq!(watcher.report.borrow().phase, Phase::Ready);
        assert_eq!(fake.count("stop server"), 0);
        assert_eq!(place.0.load().unwrap().get("AULORA_VERSION"), Some("2.0.0"));
        assert_eq!(fake.count("pull --quiet"), 3);

        // It goes on looking, and doesn't fetch the same one again.
        let later = || fake.clock.set(fake.clock.get() + 21_600_000);
        later();
        watcher.turn();
        assert_eq!(fake.count("pull --quiet"), 3);
        publish_at(&fake, &private, "https://r.example/a.json", "2.1.1");
        watcher.turn();
        assert_eq!(watcher.waiting().unwrap().version, "2.1.0");
        later();
        watcher.turn();
        assert_eq!(watcher.waiting().unwrap().version, "2.1.1");

        // With another key nothing of the old one waits any more.
        let mut env = place.0.load().unwrap();
        env.set("AULORA_RELEASE_PUBLIC_KEY", &release::new_key().unwrap().1);
        env.save(&place.0.env()).unwrap();
        watcher.turn();
        let report = watcher.report.borrow().clone();
        assert_eq!((report.phase, report.latest_version), (Phase::Idle, None));
        assert!(report.error.unwrap().contains("isn't signed"));
        assert_eq!(fake.count("stop server"), 0);
    }

    #[test]
    fn a_failure_is_told_and_unknown_requests_do_nothing() {
        let requests = Rc::new(RefCell::new(vec!["rm -rf /", "check"]));
        let fake = world(requests);
        let (place, _) = installed(false);
        let watcher = Watcher::new(&fake, &place.0);
        for _ in 0..2 {
            watcher.turn();
            let report = watcher.report.borrow().clone();
            assert_eq!(report.phase, Phase::Idle);
            assert!(report.error.is_some());
        }
        assert_eq!(fake.count("compose stop"), 0);
    }
}
