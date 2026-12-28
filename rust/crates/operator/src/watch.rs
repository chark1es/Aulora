//! Carries out what an owner asks for in the app: check, download, install.
//! It listens on nothing. It asks the server inside its container.
use crate::{
    host::{Folder, Machine},
    update::Updater,
};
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
                let release = updater.check()?;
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

    /// Whether a downloaded update waits to be installed.
    fn waiting(&self) -> bool {
        let updater = Updater {
            machine: self.machine,
            folder: self.folder,
            progress: &|_| {},
        };
        matches!(updater.waiting(), Ok(Some(_)))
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
        let phase = if self.waiting() {
            Phase::Ready
        } else {
            Phase::Idle
        };
        self.tell(|report| {
            report.phase = phase;
            report.step = None;
            if let Err(e) = &result {
                report.error = Some(format!("{e:#}"));
            }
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
        let Ok(env) = self.folder.load() else { return };
        let every = env.get("AULORA_UPDATE_INTERVAL_SECONDS");
        let every = every.and_then(|text| text.parse::<i64>().ok());
        let every = every.unwrap_or(21_600).max(60) * 1000;
        if self.waiting() || self.machine.now() - self.checked.get() < every {
            return;
        }
        let automatic = env.get("AULORA_AUTO_UPDATE") == Some("true");
        self.report.borrow_mut().automatic = automatic;
        self.handle("check");
        let found = self.report.borrow().latest_version.is_some();
        if automatic && found {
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
        if self.waiting() {
            self.tell(|report| report.phase = Phase::Ready);
        }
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
        let (private, public) = release::new_key().unwrap();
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
        let bytes = serde_json::to_vec(&release::example("2.1.0")).unwrap();
        let signature = release::sign(&bytes, private).unwrap();
        let mut pages = fake.pages.borrow_mut();
        pages.insert("https://r.example/a.json".into(), bytes);
        pages.insert(
            "https://r.example/a.json.sig".into(),
            signature.into_bytes(),
        );
    }

    fn world(requests: Rc<RefCell<Vec<&'static str>>>) -> Fake {
        Fake::new(move |call| {
            Ok(if call.ends_with("updates poll") {
                requests.borrow_mut().pop().unwrap_or_default().into()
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
