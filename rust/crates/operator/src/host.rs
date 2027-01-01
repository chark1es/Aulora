//! The machine: Docker, the network and the folder of an installation. Tests
//! replace all of it with [`Machine`].
use crate::{env_file::EnvFile, settings::SETTINGS};
use anyhow::{Context, anyhow, bail, ensure};
use std::{
    io::Write,
    net::{IpAddr, Ipv4Addr, ToSocketAddrs, UdpSocket},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, SystemTime},
};

const MAX_DOWNLOAD: usize = 4 * 1024 * 1024;

pub trait Machine {
    /// Runs Docker in the installation's folder and returns what it printed.
    /// `input` goes to its standard input, so that it is in no process list.
    fn docker(&self, args: &[&str], input: Option<&str>) -> anyhow::Result<String>;
    /// The same, with its output on the screen.
    fn show(&self, args: &[&str]) -> anyhow::Result<()>;
    /// Follows redirects over HTTPS only.
    fn fetch(&self, url: &str) -> anyhow::Result<Vec<u8>>;
    /// Asks as an app would: it follows no redirect, and every answer counts.
    /// The error says in plain words why none came.
    fn ask(&self, url: &str) -> anyhow::Result<Reply>;
    /// Where a name leads, and nothing if it leads nowhere.
    fn addresses(&self, host: &str) -> Vec<IpAddr>;
    /// The address with which this machine would go to the Internet. Nobody is asked.
    fn own_address(&self) -> Option<Ipv4Addr>;
    /// Whether it is one of this machine's.
    fn owns(&self, address: Ipv4Addr) -> bool;
    /// Free bytes on the disk of this folder, where the system can tell.
    fn free(&self, folder: &Path) -> Option<u64>;
    /// Fails if the disk of this folder can't promise that what is written survives a power cut.
    fn lasts(&self, folder: &Path) -> anyhow::Result<()> {
        crate::env_file::lasts(folder)
    }
    fn say(&self, text: &str);
    fn pause(&self, time: Duration);
    /// Milliseconds since 1970.
    fn now(&self) -> i64;
}

/// What an address answered.
#[derive(Clone, Debug, Default)]
pub struct Reply {
    pub status: u16,
    /// Where a redirect points.
    pub location: Option<String>,
    pub body: Vec<u8>,
}

/// Fetches images. One lost connection among gigabytes is no reason to give up,
/// and Docker keeps the layers that it has already.
pub fn download(machine: &dyn Machine, args: &[&str]) -> anyhow::Result<()> {
    for seconds in [5, 20] {
        if machine.show(args).is_ok() {
            return Ok(());
        }
        machine.say(&format!(
            "The download failed. Trying again in {seconds} seconds"
        ));
        machine.pause(Duration::from_secs(seconds));
    }
    machine.show(args)
}

/// Makes sure that an image is on this machine, also without a network if it is already.
pub fn have(machine: &dyn Machine, image: &str) -> anyhow::Result<()> {
    let here = ["image", "inspect", "--format", "{{.Id}}", image];
    if machine.docker(&here, None).is_ok() {
        return Ok(());
    }
    download(machine, &["pull", "--quiet", image])
}

pub struct Host {
    folder: PathBuf,
}

impl Host {
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new("docker");
        command.args(args);
        // Compose prefers a variable of this shell to the one in `.env`. An
        // exported AWS_REGION would then decide for the server, and only until
        // someone starts it from elsewhere.
        for setting in SETTINGS {
            command.env_remove(setting.name);
        }
        if self.folder.is_dir() {
            command.current_dir(&self.folder);
        }
        command
    }
}

fn on_a_runtime<T>(work: impl Future<Output = anyhow::Result<T>>) -> anyhow::Result<T> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?
        .block_on(work)
}

/// The body, if it isn't too large.
async fn body_of(mut reply: reqwest::Response, url: &str) -> anyhow::Result<Vec<u8>> {
    let mut body = Vec::new();
    while let Some(chunk) = reply.chunk().await? {
        body.extend_from_slice(&chunk);
        ensure!(body.len() <= MAX_DOWNLOAD, "the file at {url} is too large");
    }
    Ok(body)
}

/// Why no answer came. The libraries say it only in the text of a cause.
fn silence(error: &reqwest::Error) -> String {
    let mut causes = Vec::new();
    let mut next = std::error::Error::source(error);
    while let Some(cause) = next {
        causes.push(cause.to_string());
        next = cause.source();
    }
    why_silent(error.is_timeout(), &causes)
}

fn why_silent(late: bool, causes: &[String]) -> String {
    let all = causes.join(": ").to_lowercase();
    let last = causes.last().map_or("", String::as_str);
    if all.contains("dns error") || all.contains("failed to lookup") {
        "its name isn't in DNS, or not yet everywhere".into()
    } else if all.contains("certificate") {
        format!("its certificate isn't accepted: {last}")
    } else if all.contains("tls") || all.contains("handshake") || all.contains("corrupt message") {
        format!("no encrypted connection comes about: {last}. Does the port speak HTTPS?")
    } else if late {
        "nothing answers in time. A firewall may drop the connection".into()
    } else if all.contains("refused") {
        "the connection is refused, so nothing listens there. Is the proxy running, and does the \
         port lead to it?"
            .into()
    } else {
        format!("no connection comes about: {last}")
    }
}

fn no_docker(e: std::io::Error) -> anyhow::Error {
    if e.kind() == std::io::ErrorKind::NotFound {
        anyhow!("Docker isn't installed. See https://docs.docker.com/engine/install/")
    } else {
        anyhow!("Docker can't be started: {e}")
    }
}

impl Machine for Host {
    fn docker(&self, args: &[&str], input: Option<&str>) -> anyhow::Result<String> {
        let mut child = self
            .command(args)
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(no_docker)?;
        if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
            stdin.write_all(input.as_bytes())?;
        }
        let output = child.wait_with_output()?;
        if !output.status.success() {
            let problem = String::from_utf8_lossy(&output.stderr);
            let lines: Vec<&str> = problem.trim().lines().collect();
            let last = lines[lines.len().saturating_sub(8)..].join("\n");
            bail!("docker {} failed:\n{last}", args.first().unwrap_or(&""));
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    fn show(&self, args: &[&str]) -> anyhow::Result<()> {
        let status = self
            .command(args)
            .stdin(Stdio::null())
            .status()
            .map_err(no_docker)?;
        ensure!(
            status.success(),
            "docker {} failed, see above",
            args.iter().take(2).copied().collect::<Vec<_>>().join(" ")
        );
        Ok(())
    }

    fn fetch(&self, url: &str) -> anyhow::Result<Vec<u8>> {
        if let Some(path) = url.strip_prefix("file://") {
            return std::fs::read(path).with_context(|| format!("{path} can't be read"));
        }
        ensure!(
            url.starts_with("https://"),
            "{url} must start with https://"
        );
        on_a_runtime(async {
            let client = reqwest::Client::builder()
                .https_only(true)
                .timeout(Duration::from_secs(30))
                .user_agent("Aulora")
                .build()?;
            let reply = client.get(url).send().await?.error_for_status()?;
            body_of(reply, url).await
        })
    }

    fn ask(&self, url: &str) -> anyhow::Result<Reply> {
        on_a_runtime(async {
            let client = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(20))
                .user_agent("Aulora")
                .build()?;
            let reply = client.get(url).send().await;
            let reply = reply.map_err(|e| anyhow!(silence(&e)))?;
            let location = reply.headers().get(reqwest::header::LOCATION);
            Ok(Reply {
                status: reply.status().as_u16(),
                location: location.and_then(|to| to.to_str().ok()).map(str::to_owned),
                body: body_of(reply, url).await?,
            })
        })
    }

    fn addresses(&self, host: &str) -> Vec<IpAddr> {
        let found = (host, 443).to_socket_addrs();
        found.map_or_else(|_| Vec::new(), |all| all.map(|one| one.ip()).collect())
    }

    fn own_address(&self) -> Option<Ipv4Addr> {
        let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
        // This sends nothing. The system only looks up the way, here to an address that
        // is reserved for examples.
        socket.connect("192.0.2.1:9").ok()?;
        match socket.local_addr().ok()?.ip() {
            IpAddr::V4(address) => Some(address),
            IpAddr::V6(_) => None,
        }
    }

    fn owns(&self, address: Ipv4Addr) -> bool {
        UdpSocket::bind((address, 0)).is_ok()
    }

    fn free(&self, folder: &Path) -> Option<u64> {
        #[cfg(unix)]
        {
            let disk = rustix::fs::statvfs(folder).ok()?;
            Some(disk.f_bavail.saturating_mul(disk.f_frsize))
        }
        #[cfg(not(unix))]
        {
            let _ = folder;
            None
        }
    }

    fn say(&self, text: &str) {
        println!("{text}");
    }

    fn pause(&self, time: Duration) {
        std::thread::sleep(time);
    }

    fn now(&self) -> i64 {
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |time| time.as_millis() as i64)
    }
}

/// The folder with `.env`, `compose.yaml` and what an update remembers.
#[derive(Clone, Debug)]
pub struct Folder(PathBuf);

impl Folder {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self(path.into())
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
    pub fn env(&self) -> PathBuf {
        self.0.join(".env")
    }
    pub fn compose(&self) -> PathBuf {
        self.0.join("compose.yaml")
    }
    pub fn state(&self) -> PathBuf {
        self.0.join("state")
    }
    /// Whether this is the same folder, however either of them is written. One that isn't there
    /// is another one.
    pub fn is_at(&self, path: &str) -> bool {
        let real = |path: &Path| std::fs::canonicalize(path).ok();
        let (here, there) = (real(&self.0), real(Path::new(path)));
        here.is_some() && here == there
    }
    /// The settings. Fails where nothing is installed.
    pub fn load(&self) -> anyhow::Result<EnvFile> {
        ensure!(
            self.env().is_file() && self.compose().is_file(),
            "there is no installation in {}. Run this where the folder `aulora` is, or name that \
             folder with --dir. auloractl install makes a new one",
            std::path::absolute(&self.0)
                .as_deref()
                .unwrap_or(&self.0)
                .display()
        );
        EnvFile::load(&self.env())
    }
    pub fn create(&self) -> anyhow::Result<()> {
        for folder in [self.0.clone(), self.state()] {
            std::fs::create_dir_all(&folder)
                .with_context(|| format!("{} can't be created", folder.display()))?;
            #[cfg(unix)]
            std::fs::set_permissions(&folder, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        }
        Ok(())
    }

    /// One `auloractl` at a time changes an installation. The operating system
    /// lets go of the lock if the process dies.
    ///
    /// Fails where nothing is installed, and makes nothing there. In the wrong folder a
    /// command would otherwise find that all is well.
    pub fn lock(&self) -> anyhow::Result<Lock> {
        self.load()?;
        self.lock_new()
    }

    /// The same for whoever installs something here.
    pub fn lock_new(&self) -> anyhow::Result<Lock> {
        self.create()?;
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.state().join("lock"))?;
        file.try_lock()
            .map_err(|_| anyhow!("another auloractl is changing this installation"))?;
        Ok(Lock(file))
    }
}

/// Held until it is dropped. Closing the file alone would not do: a process that
/// is just being started has a copy of it until its own program runs, and the
/// lock would last as long.
pub struct Lock(std::fs::File);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Reads one answer from the terminal, without spaces around it.
pub fn ask(question: &str, default: Option<&str>) -> anyhow::Result<String> {
    let question = match default {
        Some(default) if !default.is_empty() => format!("{question} [{default}]"),
        _ => question.to_owned(),
    };
    let line = read_line(&question)?;
    let line = line.trim();
    Ok(if line.is_empty() {
        default.unwrap_or_default().to_owned()
    } else {
        line.to_owned()
    })
}

fn read_line(question: &str) -> anyhow::Result<String> {
    let mut out = std::io::stdout();
    write!(out, "{question}: ")?;
    out.flush()?;
    let mut line = String::new();
    ensure!(
        std::io::stdin().read_line(&mut line)? > 0,
        "nobody answered. Run this in a terminal, or give every answer with it: auloractl --help \
         says how"
    );
    Ok(line.trim_end_matches(['\r', '\n']).to_owned())
}

/// Whether an answer to "yes or no" is a yes.
pub fn is_yes(answer: &str) -> bool {
    ["y", "yes"].contains(&answer.trim().to_ascii_lowercase().as_str())
}

/// Ctrl-C at a hidden question would leave a terminal that shows nothing any more. From now on
/// it brings that back first, and then ends the program as before.
fn show_again_when_stopped() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        std::thread::spawn(|| {
            let stopped = on_a_runtime(async { Ok(tokio::signal::ctrl_c().await?) });
            if stopped.is_ok() {
                let _ = Command::new("stty")
                    .arg("echo")
                    .stdin(Stdio::inherit())
                    .status();
                println!();
                std::process::exit(130);
            }
        });
    });
}

/// Reads a password without showing it, where the terminal can do that. Spaces
/// around it stay, because they can belong to it.
pub fn ask_secret(question: &str) -> anyhow::Result<String> {
    let quiet = |on: bool| {
        cfg!(unix)
            && Command::new("stty")
                .arg(if on { "-echo" } else { "echo" })
                .stdin(Stdio::inherit())
                .status()
                .is_ok_and(|status| status.success())
    };
    if cfg!(unix) {
        show_again_when_stopped();
    }
    let hidden = quiet(true);
    let label = if hidden {
        question.to_owned()
    } else {
        format!("{question} (it will be visible)")
    };
    let answer = read_line(&label);
    if hidden {
        quiet(false);
        println!();
    }
    answer
}

/// Records what was asked and answers from a script.
#[cfg(test)]
pub mod fake {
    use super::*;
    use std::cell::{Cell, RefCell};

    type Answer = Box<dyn Fn(&str) -> anyhow::Result<String>>;

    pub struct Fake {
        pub calls: RefCell<Vec<String>>,
        /// What calls were given to read.
        pub told: RefCell<Vec<String>>,
        pub said: RefCell<Vec<String>>,
        pub clock: Cell<i64>,
        answer: Answer,
        pub pages: RefCell<std::collections::BTreeMap<String, Vec<u8>>>,
        pub replies: RefCell<std::collections::BTreeMap<String, Reply>>,
        pub names: RefCell<std::collections::BTreeMap<String, Vec<IpAddr>>>,
        pub own: Cell<Option<Ipv4Addr>>,
        pub free: Cell<Option<u64>>,
        /// The disk promises nothing.
        pub forgets: Cell<bool>,
    }

    impl Fake {
        /// `answer` gets the arguments of each call, joined by spaces.
        pub fn new(answer: impl Fn(&str) -> anyhow::Result<String> + 'static) -> Self {
            Self {
                calls: RefCell::default(),
                told: RefCell::default(),
                said: RefCell::default(),
                clock: Cell::new(1_800_000_000_000),
                answer: Box::new(answer),
                pages: RefCell::default(),
                replies: RefCell::default(),
                names: RefCell::default(),
                own: Cell::new(Some(Ipv4Addr::new(203, 0, 113, 7))),
                free: Cell::new(None),
                forgets: Cell::new(false),
            }
        }
        pub fn count(&self, part: &str) -> usize {
            self.calls
                .borrow()
                .iter()
                .filter(|call| call.contains(part))
                .count()
        }
        /// Where the first call with this part is in the order.
        pub fn position(&self, part: &str) -> usize {
            self.calls
                .borrow()
                .iter()
                .position(|call| call.contains(part))
                .unwrap_or_else(|| panic!("{part} was never called: {:#?}", self.calls.borrow()))
        }
    }

    impl Machine for Fake {
        fn docker(&self, args: &[&str], input: Option<&str>) -> anyhow::Result<String> {
            let call = args.join(" ");
            self.calls.borrow_mut().push(call.clone());
            self.told.borrow_mut().extend(input.map(str::to_owned));
            (self.answer)(&call)
        }
        fn show(&self, args: &[&str]) -> anyhow::Result<()> {
            self.docker(args, None).map(drop)
        }
        fn fetch(&self, url: &str) -> anyhow::Result<Vec<u8>> {
            let pages = self.pages.borrow();
            pages.get(url).cloned().context("no such page")
        }
        fn ask(&self, url: &str) -> anyhow::Result<Reply> {
            let replies = self.replies.borrow();
            replies.get(url).cloned().context("nothing answers in time")
        }
        fn addresses(&self, host: &str) -> Vec<IpAddr> {
            self.names.borrow().get(host).cloned().unwrap_or_default()
        }
        fn own_address(&self) -> Option<Ipv4Addr> {
            self.own.get()
        }
        fn owns(&self, address: Ipv4Addr) -> bool {
            self.own.get() == Some(address)
        }
        fn free(&self, _: &Path) -> Option<u64> {
            self.free.get()
        }
        fn lasts(&self, _: &Path) -> anyhow::Result<()> {
            anyhow::ensure!(!self.forgets.get(), "the disk can't promise anything");
            Ok(())
        }
        fn say(&self, text: &str) {
            self.said.borrow_mut().push(text.into());
        }
        fn pause(&self, time: Duration) {
            self.clock.set(self.clock.get() + time.as_millis() as i64);
        }
        fn now(&self) -> i64 {
            self.clock.get()
        }
    }

    /// An empty folder of its own, removed at the end.
    pub struct Temporary(pub Folder);
    impl Temporary {
        pub fn create() -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let name = format!(
                "auloractl-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            let folder = Folder::new(std::env::temp_dir().join(name));
            folder.create().unwrap();
            Self(folder)
        }
    }
    impl Drop for Temporary {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Folder, Host, fake::Temporary, why_silent};

    #[test]
    fn settings_come_from_the_file_and_not_from_the_shell() {
        let command = Host::new(".").command(&["info"]);
        let removed: Vec<_> = command
            .get_envs()
            .filter(|(_, value)| value.is_none())
            .filter_map(|(name, _)| name.to_str())
            .collect();
        for name in ["SMTP_PASSWORD", "AWS_REGION", "COMPOSE_PROFILES"] {
            assert!(removed.contains(&name), "{name}");
        }
        assert!(!removed.contains(&"DOCKER_HOST") && !removed.contains(&"PATH"));
    }

    #[test]
    fn a_short_yes_is_a_yes() {
        assert!(
            ["y", "Y", "yes", "Yes ", "YES"]
                .into_iter()
                .all(super::is_yes)
        );
        assert!(
            ["", "n", "no", "yess", "j"]
                .iter()
                .all(|no| !super::is_yes(no))
        );
    }

    #[test]
    fn silence_has_a_reason() {
        let why = |late, causes: &[&str]| {
            let causes: Vec<String> = causes.iter().map(|&cause| cause.into()).collect();
            why_silent(late, &causes)
        };
        let lookup = [
            "client error (Connect)",
            "dns error",
            "Name or service not known",
        ];
        assert!(why(false, &lookup).contains("DNS"));
        let expired = [
            "client error (Connect)",
            "invalid peer certificate: Expired",
        ];
        assert!(why(false, &expired).contains("Expired"));
        let plain = [
            "client error (Connect)",
            "received corrupt message of type InvalidContentType",
        ];
        assert!(why(false, &plain).contains("speak HTTPS"));
        let refused = ["tcp connect error", "Connection refused (os error 111)"];
        assert!(why(false, &refused).contains("nothing listens"));
        assert!(why(true, &["operation timed out"]).contains("firewall"));
    }

    #[test]
    fn a_lock_ends_even_if_a_starting_process_has_a_copy_of_it() {
        let place = Temporary::create();
        let lock = place.0.lock_new().unwrap();
        assert!(place.0.lock_new().is_err());
        // What a child has between its start and its own program.
        let copy = lock.0.try_clone().unwrap();
        drop(lock);
        place.0.lock_new().unwrap();
        drop(copy);
    }

    #[test]
    fn a_folder_without_an_installation_stays_as_it_is() {
        let place = Temporary::create();
        let wrong = Folder::new(place.0.path().join("aulora"));
        let error = wrong.lock().err().unwrap().to_string();
        assert!(error.contains("there is no installation"), "{error}");
        assert!(!wrong.path().exists());
        // Half of one is none either.
        std::fs::create_dir(wrong.path()).unwrap();
        std::fs::write(wrong.compose(), "").unwrap();
        assert!(wrong.lock().is_err() && !wrong.state().exists());
        std::fs::write(wrong.env(), "").unwrap();
        wrong.lock().unwrap();
    }
}
