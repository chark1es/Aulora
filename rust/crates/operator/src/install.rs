//! The installer: asks what it must, makes up the secrets, shows its plan,
//! starts everything and doesn't call it done before a test mail went out.
use crate::{
    check,
    env_file::EnvFile,
    files,
    host::{Folder, Machine, ask, ask_secret, download, have},
    import, push,
    release::{self, Release},
    settings, transcriber,
    update::{self, Updater},
    vault::{self, add_profile},
};
use anyhow::{Context, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::rand::{SecureRandom, SystemRandom};
use std::{
    net::{TcpListener, TcpStream},
    path::PathBuf,
    time::Duration,
};

/// What the server prints once it has made the account of `OWNER_EMAIL`.
const OWNER_MADE: &str = "the owner's account was created";

/// Where the bundled proxy listens if it has the certificate, for everybody.
const OPEN: [(&str, &str); 2] = [
    ("AULORA_HTTP_BIND", "0.0.0.0:80"),
    ("AULORA_HTTPS_BIND", "0.0.0.0:443"),
];

/// They say which root key opens the stored data. No answer changes them once there is one.
const ROOT: [&str; 6] = [
    "AULORA_EKM_PROVIDER",
    "AULORA_ENCRYPTION_KEY",
    "INSTANCE_SECRET",
    "AULORA_KEK_WRAPPED",
    "AULORA_ENCRYPTION_KEY_VERSION",
    "AULORA_RETIRED_KEYS",
];

/// The setup ran and the server isn't open yet.
#[derive(Debug)]
pub struct Unfinished(pub String);
impl std::fmt::Display for Unfinished {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Unfinished {}

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// From `--set` and `--answers`. They win over what `.env` says.
    pub answers: EnvFile,
    /// The names that the file of `--answers` leaves empty. That is a question left open, and
    /// `--set NAME=` is the answer that there shall be nothing.
    pub open: Vec<String>,
    /// Never ask. Fail if something is missing.
    pub unattended: bool,
    pub dry_run: bool,
    pub no_start: bool,
    /// Where the release is announced, if not in the usual place.
    pub release: Option<String>,
    /// Images that were built here, by their tag.
    pub local_images: Option<String>,
    /// A certificate chain and its key.
    pub certificate: Option<(PathBuf, PathBuf)>,
    pub calls: bool,
    pub relay: bool,
    pub transcriber: bool,
    /// Another key pair for browser notifications, although there is one or
    /// should be one.
    pub new_push_keys: bool,
}

/// Letters and digits only, so that it fits into an address unchanged.
pub fn password() -> anyhow::Result<String> {
    let mut bytes = [0; 32];
    fill(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

pub fn random_key() -> anyhow::Result<String> {
    let mut bytes = [0; 32];
    fill(&mut bytes)?;
    Ok(STANDARD.encode(bytes))
}

fn fill(bytes: &mut [u8]) -> anyhow::Result<()> {
    SystemRandom::new()
        .fill(bytes)
        .map_err(|_| anyhow::anyhow!("the system has no randomness"))
}

/// Settings that an installation can't live without and that nobody types.
fn make_secrets(env: &mut EnvFile) -> anyhow::Result<()> {
    for name in [
        "POSTGRES_PASSWORD",
        "AULORA_DB_OWNER_PASSWORD",
        "AULORA_DB_SERVER_PASSWORD",
        "AULORA_DB_BACKUP_PASSWORD",
        "S3_SECRET_KEY",
    ] {
        if env.get(name).is_none() {
            env.set(name, &password()?);
        }
    }
    let local = env.get("AULORA_EKM_PROVIDER").is_none_or(|p| p == "local");
    if local && check::root_key(env).is_none() {
        env.set("AULORA_ENCRYPTION_KEY", &random_key()?);
    }
    Ok(())
}

/// How Compose calls this installation.
fn project(env: &EnvFile) -> &str {
    env.get("COMPOSE_PROJECT_NAME").unwrap_or("aulora")
}

fn host_of(site: &str) -> &str {
    let host = site.split_once("://").map_or(site, |(_, host)| host);
    host.split(':').next().unwrap_or(host)
}

/// Where apps find the bundled relay. TLS gets through where nothing else does.
fn relay_addresses(host: &str, tls: bool) -> String {
    let plain = format!("turn:{host}:3478?transport=udp,turn:{host}:3478?transport=tcp");
    if tls {
        format!("{plain},turns:{host}:5349?transport=tcp")
    } else {
        plain
    }
}

/// A server that gets its certificate later also gets a relay over TLS, unless
/// somebody chose the addresses.
fn offer_tls(env: &mut EnvFile) {
    let host = host_of(env.get("AULORA_SITE_URL").unwrap_or_default()).to_owned();
    if env.get("TURN_URLS") == Some(&relay_addresses(&host, false)) {
        env.set("TURN_URLS", &relay_addresses(&host, true));
    }
}

/// Calls need the address that apps send media to. LiveKit would ask a server of
/// somebody else for it, so this finds it here or asks the operator.
fn find_address(env: &mut EnvFile, unattended: bool, machine: &dyn Machine) -> anyhow::Result<()> {
    let known = ["NODE_IP", "LIVEKIT_STUN_SERVERS"];
    let known = known.iter().any(|name| env.get(name).is_some());
    if known || !check::has_profile(env, "calls") {
        return Ok(());
    }
    if let Some(own) = check::own_address(machine, env) {
        env.set("NODE_IP", &own.to_string());
        machine.say(&format!(
            "Apps will send the sound and pictures of calls to {own} (NODE_IP)"
        ));
    } else if !unattended {
        let answer = ask(
            "This machine is behind a router or the NAT of a cloud, so its public address can't be \
             seen from here. Which IPv4 address do apps reach it at, for calls?",
            None,
        )?;
        env.set("NODE_IP", &answer);
    }
    Ok(())
}

/// Turns on calls, and a relay on this machine if one is wanted.
fn make_calls(env: &mut EnvFile, relay: bool) -> anyhow::Result<()> {
    let site = env.get("AULORA_SITE_URL").unwrap_or_default().to_owned();
    let tls = env.get("AULORA_TLS") == Some("on");
    add_profile(env, "calls");
    let mut default = |name: &str, value: String| {
        if env.get(name).is_none() {
            env.set(name, &value);
        }
    };
    default("LIVEKIT_API_KEY", "aulora".into());
    default("LIVEKIT_API_SECRET", password()?);
    default("LIVEKIT_API_URL", "http://livekit:7880".into());
    let socket = site.replacen("http", "ws", 1);
    default("LIVEKIT_URL", format!("{socket}/livekit"));
    if relay {
        let host = host_of(&site);
        default("TURN_SECRET", password()?);
        default("TURN_URLS", relay_addresses(host, tls));
        add_profile(env, "turn");
    }
    Ok(())
}

struct Question {
    name: &'static str,
    text: &'static str,
    default: &'static str,
    check: fn(&str) -> anyhow::Result<String>,
}

fn anything(text: &str) -> anyhow::Result<String> {
    ensure!(!text.trim().is_empty(), "this can't be empty");
    Ok(text.trim().to_owned())
}
fn encryption(text: &str) -> anyhow::Result<String> {
    ensure!(
        ["starttls", "implicit", "none"].contains(&text.trim()),
        "type starttls, implicit or none"
    );
    Ok(text.trim().to_owned())
}

const QUESTIONS: [Question; 5] = [
    Question {
        name: "AULORA_SITE_URL",
        text: "The public address, such as https://team.example.com, or http://localhost:8080 to \
               try it on this machine alone",
        default: "",
        check: check::site_url,
    },
    Question {
        name: "OWNER_EMAIL",
        text: "Your email address, for the first owner and the test mail",
        default: "",
        check: check::email,
    },
    Question {
        name: "AULORA_EMAIL_FROM",
        text: "Aulora sends invitations and new passwords by mail, through an account at any mail \
               provider.\nThe sender, such as Aulora <aulora@example.com>",
        default: "",
        check: check::sender,
    },
    Question {
        name: "SMTP_HOST",
        text: "The provider's server for outgoing mail (SMTP), such as smtp.example.com. Add its \
               port like :2525 if it isn't the usual one",
        default: "",
        check: |text| check::mail_server(text).map(|_| text.trim().to_owned()),
    },
    Question {
        name: "SMTP_TLS",
        text: "Its encryption: starttls, implicit or none",
        default: "starttls",
        check: encryption,
    },
];

/// Whoever opens the server in the app names the workspace and themselves there,
/// so without a password both would be asked for nothing.
const OWNER: [Question; 2] = [
    Question {
        name: "OWNER_NAME",
        text: "Your name, as others see it",
        default: "",
        check: anything,
    },
    Question {
        name: "WORKSPACE_NAME",
        text: "The workspace's name",
        default: "Aulora",
        check: anything,
    },
];

/// Asks until the answer is a good one.
fn answered(question: &Question, machine: &dyn Machine) -> anyhow::Result<String> {
    loop {
        let answer = ask(question.text, Some(question.default))?;
        match (question.check)(&answer) {
            Ok(value) => return Ok(value),
            Err(e) => machine.say(&format!("{e:#}")),
        }
    }
}

/// The first owner's account, for whoever wants it now and not in the app.
fn ask_owner(env: &mut EnvFile, machine: &dyn Machine) -> anyhow::Result<()> {
    let password = loop {
        let text = "A password for your account, or nothing to make the account in the app";
        let password = ask_secret(text)?;
        if password.trim().is_empty() {
            return Ok(());
        }
        if let Err(e) = check::owner_password(&password) {
            machine.say(&format!("{e:#}"));
        } else if ask_secret("The same password again")? == password {
            break password;
        } else {
            machine.say("these two aren't the same");
        }
    };
    env.set("OWNER_PASSWORD", &password);
    for question in &OWNER {
        if env.get(question.name).is_none() {
            env.set(question.name, &answered(question, machine)?);
        }
    }
    Ok(())
}

/// Fills in what is missing, from the terminal if there may be questions.
fn complete(env: &mut EnvFile, unattended: bool, machine: &dyn Machine) -> anyhow::Result<()> {
    let resend = env.get("RESEND_API_KEY").is_some();
    // Only at the first time. Later there is an account already.
    let first = env.get("OWNER_EMAIL").is_none() && env.get("OWNER_PASSWORD").is_none();
    for question in QUESTIONS {
        if env.get(question.name).is_some() || (resend && question.name.starts_with("SMTP")) {
            continue;
        }
        if unattended {
            // The check of all settings names what is missing, all at once.
            if !question.default.is_empty() {
                env.set(question.name, question.default);
            }
            continue;
        }
        env.set(question.name, &answered(&question, machine)?);
        if first && question.name == "OWNER_EMAIL" {
            ask_owner(env, machine)?;
        }
    }
    if env.get("WORKSPACE_NAME").is_none() {
        env.set("WORKSPACE_NAME", "Aulora");
    }
    let plain = env.get("SMTP_TLS") == Some("none");
    if !unattended && !resend && !plain && env.get("SMTP_USER").is_none() {
        let user = ask("The relay's user name, or nothing if it needs none", None)?;
        if !user.is_empty() {
            env.set("SMTP_USER", &user);
            env.set("SMTP_PASSWORD", &ask_secret("Its password")?);
        }
    }
    // What is wrong is named with all other problems.
    if let Some(Ok(site)) = env.get("AULORA_SITE_URL").map(check::site_url) {
        env.set("AULORA_SITE_URL", &site);
    }
    split_port(env);
    // What can't be read is named with all other problems.
    let codecs = env.get("LIVEKIT_VIDEO_CODECS").map(check::video_codecs);
    if let Some(Ok(form)) = codecs {
        env.set("LIVEKIT_VIDEO_CODECS", &form);
    }
    Ok(())
}

/// `SMTP_HOST` with a port behind it becomes two settings. If there is another port already,
/// the check of the settings says so.
fn split_port(env: &mut EnvFile) {
    let host = env.get("SMTP_HOST").map(check::mail_server);
    let Some(Ok((name, Some(port)))) = host else {
        return;
    };
    let port = port.to_string();
    if env.get("SMTP_PORT").is_none_or(|known| known == port) {
        env.set("SMTP_HOST", &name);
        env.set("SMTP_PORT", &port);
    }
}

/// Whether something else already listens there. `None` if this program can't tell.
fn is_taken(bind: &str) -> Option<bool> {
    match TcpListener::bind(bind) {
        Ok(_) => Some(false),
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => Some(true),
        // Docker may open a low port, and this program may not. Then only an answer tells.
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            let to = bind.replacen("0.0.0.0", "127.0.0.1", 1).parse().ok()?;
            Some(TcpStream::connect_timeout(&to, Duration::from_secs(1)).is_ok())
        }
        Err(_) => None,
    }
}

/// Copies a renewed certificate and makes the proxy read it.
pub fn renew_certificate(
    machine: &dyn Machine,
    folder: &Folder,
    certificate: Option<&(PathBuf, PathBuf)>,
) -> anyhow::Result<()> {
    let mut env = folder.load()?;
    ensure!(
        env.get("AULORA_TLS") == Some("on"),
        "the bundled proxy has no certificate here. The one in front of it has"
    );
    let place = folder.path().join("tls");
    let old = ["tls.crt", "tls.key"].map(|name| (name, std::fs::read(place.join(name)).ok()));
    if let Some(certificate) = certificate {
        take_certificate(&mut env, folder, certificate, true)?;
        env.save(&folder.env())?;
    }
    // The copies for the proxy and the relay.
    let spread = || machine.docker(&["compose", "run", "--rm", "-T", "certificate"], None);
    let nginx = ["compose", "exec", "-T", "proxy", "nginx"];
    let tried = spread().and_then(|_| machine.docker(&[&nginx[..], &["-t", "-q"]].concat(), None));
    if let Err(e) = tried {
        // Otherwise the next start of the proxy would fail.
        for (name, text) in old {
            if let Some(text) = text {
                crate::env_file::write_private(&place.join(name), &text)?;
            }
        }
        spread()?;
        return Err(e.context("the proxy refuses this certificate, so the old one stays"));
    }
    machine.docker(&[&nginx[..], &["-s", "reload"]].concat(), None)?;
    machine.say("The proxy uses the certificate");
    let profiles = env.get("COMPOSE_PROFILES").unwrap_or_default();
    if profiles.split(',').any(|profile| profile.trim() == "turn") {
        // coturn reads its certificate again, and calls go on.
        machine.docker(&["compose", "kill", "--signal", "SIGUSR2", "coturn"], None)?;
        machine.say("The call relay uses it too");
    }
    Ok(())
}

/// Copies the certificate next to the settings. The `certificate` service gives
/// the proxy and the relay copies of their own.
fn take_certificate(
    env: &mut EnvFile,
    folder: &Folder,
    (chain, key): &(PathBuf, PathBuf),
    write: bool,
) -> anyhow::Result<()> {
    let to = folder.path().join("tls");
    let read = |path: &PathBuf| {
        let text =
            std::fs::read(path).with_context(|| format!("{} can't be read", path.display()))?;
        ensure!(
            text.starts_with(b"-----BEGIN "),
            "{} isn't a PEM file",
            path.display()
        );
        anyhow::Ok(text)
    };
    let (chain, key) = (read(chain)?, read(key)?);
    if write {
        std::fs::create_dir_all(&to)?;
        crate::env_file::write_private(&to.join("tls.crt"), &chain)?;
        crate::env_file::write_private(&to.join("tls.key"), &key)?;
    }
    let to = std::path::absolute(&to)?;
    env.set("AULORA_TLS", "on");
    env.set("AULORA_TLS_DIR", &to.to_string_lossy());
    for (name, value) in OPEN {
        if env.get(name).is_none() {
            env.set(name, value);
        }
    }
    Ok(())
}

/// Every setting of the new file. Secrets are only said to exist.
fn describe(env: &EnvFile, old: &EnvFile) -> Vec<String> {
    let mut lines = Vec::new();
    for name in env.names() {
        let value = env.get(name).unwrap_or_default();
        let secret = settings::find(name).is_none_or(|setting| setting.secret);
        let shown = if secret && !value.is_empty() {
            "(secret)"
        } else {
            value
        };
        let new = if old.get(name) == env.get(name) {
            "keep"
        } else {
            "set "
        };
        lines.push(format!("  {new} {name}={shown}"));
    }
    lines
}

struct Installer<'a> {
    machine: &'a dyn Machine,
    folder: &'a Folder,
    options: &'a Options,
}

pub fn run(machine: &dyn Machine, folder: &Folder, options: &Options) -> anyhow::Result<()> {
    Installer {
        machine,
        folder,
        options,
    }
    .run()
}

impl Installer<'_> {
    fn run(&self) -> anyhow::Result<()> {
        let (machine, options) = (self.machine, self.options);
        let _lock = if options.dry_run {
            None
        } else {
            Some(self.folder.lock_new()?)
        };
        check::docker(machine)?;
        let old = EnvFile::load(&self.folder.env())?;
        if !old.is_empty() {
            machine.say("Using the settings that are already here");
            self.must_be_whole(&old)?;
            // Starting what is half changed would let people in too early.
            self.updater().undisturbed()?;
        }
        let mut env = old.clone();
        for name in options.answers.names() {
            self.answer(&mut env, &old, name)?;
        }
        if !old.is_empty() {
            self.same_installation(&env, &old)?;
        }
        if vault::keep(&mut env) {
            machine.say(
                "The bundled Vault stays in COMPOSE_PROFILES, because a root key of this server is \
                 in it. Without it no backup would have that key",
            );
        }
        // Nobody shall answer everything and then hear that it can't work here.
        if !options.unattended {
            self.look_around(&mut env, &old)?;
        }
        complete(&mut env, options.unattended, machine)?;
        if let Some(certificate) = &options.certificate {
            // The proxy that runs has read the old one, and nothing would start it
            // again for a file that changed.
            let starts = !options.dry_run && !options.no_start;
            if starts && old.get("AULORA_TLS") == Some("on") && self.runs("proxy") {
                renew_certificate(machine, self.folder, Some(certificate))?;
            }
            take_certificate(&mut env, self.folder, certificate, !options.dry_run)?;
            offer_tls(&mut env);
        }
        if options.calls || options.relay {
            make_calls(&mut env, options.relay)?;
        }
        find_address(&mut env, options.unattended, machine)?;
        if options.transcriber {
            transcriber::add(machine, &mut env)?;
        }
        make_secrets(&mut env)?;
        push::fill_in(&mut env, options.new_push_keys)?;
        if let Some(warning) = push::changed(&old, &env) {
            machine.say(warning);
        }
        let mut problems = check::problems(&env);
        if env.get("OWNER_EMAIL").is_none() {
            problems.push(
                "OWNER_EMAIL is missing. The first owner and the test mail need an address".into(),
            );
        }
        if !problems.is_empty() {
            bail!("the settings aren't complete:\n- {}", problems.join("\n- "));
        }
        if options.unattended {
            self.look_around(&mut env, &old)?;
        }
        if let Some(why) = check::wrong_address(machine, &env) {
            machine.say(&format!("warning: {why}"));
        }
        if options.dry_run {
            return self.plan(&env, &old);
        }
        if old.is_empty() {
            let mut header = EnvFile::default();
            header
                .note("# Every secret of this Aulora server. Keep it private, and keep a copy of");
            header.note(&format!(
                "# {} on another machine: no backup can be read without it.",
                check::root_key(&env).unwrap_or("it")
            ));
            for name in env.names() {
                header.set(name, env.exact(name).unwrap_or_default());
            }
            env = header;
        }
        files::write(&self.files(&env)?, self.folder.path())?;
        env.save(&self.folder.env())?;
        machine.say(&format!("Wrote {}", self.folder.env().display()));
        if options.no_start {
            machine.say("Not started, as you asked. Run auloractl install again to go on");
            return Ok(());
        }
        // A new installation can't have an import yet.
        if !old.is_empty()
            && let Some(why) = import::refusal(machine)
        {
            bail!("{why}");
        }
        if !old.is_empty() {
            self.pass_on_the_password()?;
        }
        self.start()?;
        self.open(env)
    }

    /// Takes over what was answered. Somebody repairs an installation with the answers that made
    /// it, and by then `.env` has more than those. So what the file leaves open changes nothing.
    /// No empty answer takes away a secret, because that can be in no other place, and none puts
    /// another root key in the place of the one that opens the stored data.
    fn answer(&self, env: &mut EnvFile, old: &EnvFile, name: &str) -> anyhow::Result<()> {
        let setting = settings::find(name);
        let setting = setting.with_context(|| format!("there is no setting called {name}"))?;
        let Some(value) = self.options.answers.exact(name) else {
            // Also nothing empty is written for it, because Compose takes that for an answer. An
            // empty AULORA_ADMIN_DATABASE_URL turns off the one of the bundled Postgres.
            if self.options.open.iter().any(|open| open == name) {
                return Ok(());
            }
            let is_key = setting.secret || setting.group == settings::ENCRYPTION;
            let stays = is_key || setting.default.starts_with(settings::MADE);
            if !stays || old.get(name).is_none() {
                env.set(name, "");
            }
            return Ok(());
        };
        let before = old.get(name).unwrap_or(setting.default);
        ensure!(
            old.is_empty() || !ROOT.contains(&name) || before == value.trim(),
            "the answers have another {name} than {}, and that says which key opens what is \
             already stored. Nothing was changed. Take it out of the answers. If you want a new \
             key, follow \"Changing the root key\" in the guide for deployments",
            self.folder.env().display()
        );
        env.set(name, value);
        Ok(())
    }

    /// What can stand in the way on this machine, and the release.
    fn look_around(&self, env: &mut EnvFile, old: &EnvFile) -> anyhow::Result<()> {
        // On a second run, names, volumes and ports are taken by this very installation.
        if old.is_empty() {
            self.alone(env)?;
            self.ports(env)?;
            for warning in check::scarce(self.machine, 0) {
                self.machine.say(&format!("warning: {warning}"));
            }
        }
        self.choose_images(env)
    }

    fn runs(&self, service: &str) -> bool {
        let running = ["compose", "ps", "--status", "running", "-q", service];
        let running = self.machine.docker(&running, None);
        running.is_ok_and(|id| !id.is_empty())
    }

    /// Postgres takes its administrator's password from the settings only for an
    /// empty volume. Afterwards somebody has to tell it, and inside its container it
    /// asks for none. The other roles get theirs from `setup`.
    fn pass_on_the_password(&self) -> anyhow::Result<()> {
        let machine = self.machine;
        machine.docker(&["compose", "up", "-d", "--wait", "postgres"], None)?;
        // Its container has the setting, so the password is in no argument.
        let sql = "SET log_min_error_statement = panic; SET log_statement = 'none';\n\
                   \\getenv new POSTGRES_PASSWORD\n\
                   ALTER ROLE postgres PASSWORD :'new';\n";
        let psql = [
            "compose",
            "exec",
            "-T",
            "postgres",
            "psql",
            "-U",
            "postgres",
            "-qX",
            "-v",
            "ON_ERROR_STOP=1",
        ];
        machine
            .docker(&psql, Some(sql))
            .context("Postgres didn't take POSTGRES_PASSWORD")?;
        Ok(())
    }

    /// The folders of all containers that have this name.
    fn folders_of(&self, name: &str) -> anyhow::Result<Vec<String>> {
        let filter = format!("label=com.docker.compose.project={name}");
        let format = "{{.Label \"com.docker.compose.project.working_dir\"}}";
        let list = ["ps", "--all", "--filter", &filter, "--format", format];
        let there = self.machine.docker(&list, None)?;
        Ok(there.lines().map(str::to_owned).collect())
    }

    /// A repair gives Postgres the password of this `.env`, and starts containers by their name.
    /// With the name of another installation all of that would happen to that one, and nobody
    /// there knows the new password.
    fn same_installation(&self, env: &EnvFile, old: &EnvFile) -> anyhow::Result<()> {
        let (before, name) = (project(old), project(env));
        let here = self.folder.env();
        ensure!(
            name == before,
            "the answers call this installation {name}, and {} calls it {before}. Another name is \
             another installation, with other containers and other data. Nothing was changed. Take \
             COMPOSE_PROJECT_NAME out of the answers",
            here.display()
        );
        // After a move to another machine there are none, and that is fine.
        let folders = self.folders_of(name)?;
        let other = folders.iter().find(|folder| !self.folder.is_at(folder));
        if let Some(other) = other {
            bail!(
                "the containers called {name} on this machine belong to the installation in \
                 {other}, and {} has the same name. Nothing was changed. If that is another \
                 installation, this one can't run beside it under this name. If it is this one, \
                 and only its folder has moved, run this first, which keeps all data:\n    \
                 docker compose --project-name {name} --profile '*' down",
                here.display()
            );
        }
        Ok(())
    }

    /// Compose knows an installation by its name. Under one name two of them, such as
    /// 1.x and 2.0, take each other's containers for leftovers and remove them.
    fn alone(&self, env: &EnvFile) -> anyhow::Result<()> {
        let name = project(env);
        let filter = format!("label=com.docker.compose.project={name}");
        if let Some(folder) = self.folders_of(name)?.first() {
            bail!(
                "this machine already has an installation called {name}, in {folder}. If it is \
                 another one, such as Aulora 1, add --set COMPOSE_PROJECT_NAME=aulora2. If it is \
                 this one, use its folder with --dir, because its .env has the passwords of its data"
            );
        }
        // Without containers its data can still be there, and new passwords don't open it.
        let volumes = ["volume", "ls", "--quiet", "--filter", &filter];
        let volumes = self.machine.docker(&volumes, None)?;
        if let Some(volume) = volumes.lines().next() {
            bail!(
                "the data of an earlier installation called {name} is still on this machine, for \
                 example in the Docker volume {volume}. A new one would have other passwords and \
                 couldn't open it. If you want it back, put its .env and compose.yaml into {}. If \
                 it is another installation, add --set COMPOSE_PROJECT_NAME=aulora2. If nobody \
                 needs it, look at `docker volume ls --filter {filter}` and remove those",
                self.folder.path().display()
            );
        }
        Ok(())
    }

    /// New secrets for old volumes would lock the server out of its own data.
    fn must_be_whole(&self, old: &EnvFile) -> anyhow::Result<()> {
        let local = old.get("AULORA_EKM_PROVIDER").is_none_or(|p| p == "local");
        ensure!(
            !local || check::root_key(old).is_some(),
            "{} has no AULORA_ENCRYPTION_KEY. Put the old one back. A new one couldn't read what \
             is already stored",
            self.folder.env().display()
        );
        Ok(())
    }

    fn choose_images(&self, env: &mut EnvFile) -> anyhow::Result<()> {
        if let Some(tag) = &self.options.local_images {
            for name in release::IMAGES {
                env.set(&release::variable(name), &format!("aulora-{name}:{tag}"));
            }
            env.set("AULORA_VERSION", tag);
            return Ok(());
        }
        // A second run repairs an installation and doesn't update it.
        if env.get("AULORA_SERVER_IMAGE").is_some() {
            return Ok(());
        }
        self.release(env)?.select(env);
        Ok(())
    }

    /// They have to fit the images, and this program can be older or newer than those.
    fn files(&self, env: &EnvFile) -> anyhow::Result<files::Files> {
        let tools = env.get("AULORA_TOOLS_IMAGE");
        let (None, Some(tools)) = (&self.options.local_images, tools) else {
            return Ok(files::bundled());
        };
        have(self.machine, tools)?;
        files::of_image(self.machine, tools)
    }

    fn release(&self, env: &EnvFile) -> anyhow::Result<Release> {
        let own = env.get("AULORA_UPDATE_MANIFEST_URL");
        let own = self.options.release.as_deref().or(own);
        let offer = update::fetch(
            self.machine,
            release::address(own, env.get("AULORA_UPDATE_CHANNEL")),
            env.get("AULORA_RELEASE_PUBLIC_KEY"),
        );
        Ok(offer?.release)
    }

    fn ports(&self, env: &EnvFile) -> anyhow::Result<()> {
        let options = self.options;
        for (name, public) in OPEN {
            let default = settings::find(name).map_or("", |setting| setting.default);
            let default = if options.certificate.is_some() {
                public
            } else {
                default
            };
            let bind = env.get(name).unwrap_or(default);
            let (address, port) = bind.rsplit_once(':').unwrap_or(("127.0.0.1", bind));
            let port: u16 = port.parse().unwrap_or(8070);
            let more = if port < 1024 { 8000 } else { 10 };
            let another = format!("{address}:{}", port.checked_add(more).unwrap_or(8080));
            let why = match is_taken(bind) {
                Some(false) => continue,
                Some(true) => format!(
                    "another program listens at {bind}. Stop it, or let the server use another port, \
                     for example with --set {name}={another}. A proxy in front has to \
                     lead there then"
                ),
                None => format!(
                    "this machine can't listen at {bind}. Set {name} to an address of its own and \
                     a port, such as 127.0.0.1:8080"
                ),
            };
            // Later it can be free.
            ensure!(options.dry_run || options.no_start, "{why}");
            self.machine.say(&format!("warning: {why}"));
        }
        Ok(())
    }

    fn plan(&self, env: &EnvFile, old: &EnvFile) -> anyhow::Result<()> {
        let say = |text: &str| self.machine.say(text);
        say("This is only a plan. Nothing was changed.");
        say(&format!("In {}:", self.folder.path().display()));
        say(&describe(env, old).join("\n"));
        for command in [
            "docker compose pull",
            "docker compose up -d",
            "docker compose exec server /aulora test-mail",
        ] {
            say(&format!("  run  {command}"));
        }
        Ok(())
    }

    fn start(&self) -> anyhow::Result<()> {
        // Images that somebody built or brought here are nowhere else, also at the next run.
        // Compose fetches those of others by itself.
        let env = self.folder.load()?;
        let ours = env.get("AULORA_SERVER_IMAGE").unwrap_or_default();
        if ours.contains("@sha256:") {
            self.machine.say("Downloading the images");
            download(self.machine, &["compose", "pull", "--quiet"])?;
        }
        self.machine.say("Starting. The first time takes a minute");
        let updater = self.updater();
        if vault::is_lost(self.machine, &env)? {
            // A server without its key would keep the proxy waiting, and say nothing.
            let some = ["compose", "up", "-d", "backup", "vault", "vault-copy"];
            let started = self.machine.show(&some);
            started.map_err(|e| updater.explained(e))?;
            return Err(Unfinished(format!(
                "The root key of this server is in the bundled Vault, and the one on this machine \
                 is empty. If this is a new machine, bring everything back:\n\
                 1. Put vault-unseal.json into {}\n\
                 2. auloractl backup list\n\
                 3. auloractl backup fetch <the newest one>\n\
                 4. auloractl restore <the same one> --replace\n\
                 5. auloractl go-live, once you have looked at it",
                self.folder.path().display()
            ))
            .into());
        }
        let started = self.machine.show(&["compose", "up", "-d"]);
        started.map_err(|e| updater.explained(e))?;
        updater.gate()
    }

    fn server(&self, args: &[&str]) -> anyhow::Result<String> {
        let exec = ["compose", "exec", "-T", "server", "/aulora"];
        self.machine.docker(&[&exec[..], args].concat(), None)
    }

    /// The first owner and the test mail.
    fn open(&self, mut env: EnvFile) -> anyhow::Result<()> {
        let machine = self.machine;
        if env.get("OWNER_PASSWORD").is_some() {
            // The server says so once, when it makes the account.
            let log = ["compose", "logs", "--no-color", "server"];
            let made = machine.docker(&log, None)?.contains(OWNER_MADE);
            // The account exists now, so nothing needs its password here.
            env.set("OWNER_PASSWORD", "");
            env.save(&self.folder.env())?;
            machine.docker(&["compose", "up", "-d", "server"], None)?;
            self.gate()?;
            machine.say(if made {
                "The first owner can sign in with that password"
            } else {
                "This server had an owner already, so OWNER_PASSWORD changed nothing. Sign in as \
                 before"
            });
        } else {
            let token = self.server(&["setup-token"])?;
            if !token.is_empty() {
                machine.say(&format!(
                    "Your setup token, which works for a day:\n\n    {token}\n\nOpen {} in a \
                     browser, or add this server in the app, and enter it there.",
                    env.get("AULORA_SITE_URL").unwrap_or_default()
                ));
            } else {
                machine.say(
                    "No new setup token: the server has an owner, or an earlier token still works. \
                     For another one: docker compose exec server /aulora setup-token --rotate",
                );
            }
        }
        let to = env.get("OWNER_EMAIL").context("OWNER_EMAIL is missing")?;
        // An older server doesn't know the question, and then the letter shows it.
        let held = self.server(&["held"]).unwrap_or_default();
        if let Some((what, why)) = held.trim().split_once('\n') {
            let site = env.get("AULORA_SITE_URL").unwrap_or_default();
            self.say_held(what, why, site, to);
            return Ok(());
        }
        machine.say(&format!("Sending a test mail to {to}"));
        if let Err(e) = self.server(&["test-mail", to]) {
            return Err(Unfinished(format!(
                "The server runs, but its setup isn't complete, because it can't send mail:\n\
                 {e:#}\nNobody else can join until it can. Correct {} in {} and run auloractl \
                 install again.",
                if env.get("RESEND_API_KEY").is_some() {
                    "RESEND_API_KEY or AULORA_EMAIL_FROM"
                } else {
                    "SMTP_HOST, SMTP_PORT, SMTP_TLS, SMTP_USER, SMTP_PASSWORD or AULORA_EMAIL_FROM"
                },
                self.folder.env().display()
            ))
            .into());
        }
        let site = env.get("AULORA_SITE_URL").unwrap_or_default();
        machine.say("\nThe relay accepted the mail. Check that it arrived.");
        machine.say(&match self.leads_here(&env) {
            None => format!("Aulora runs at {site}"),
            Some(why) => format!(
                "The server runs, and nobody gets to it yet: {why}\n\
                 {site} has to lead to this machine. If another proxy has the certificate, it passes \
                 everything on to {}. If none has, run auloractl install with --cert and --key.\n\
                 During a move from Aulora 1 this is right until you turn the address over.",
                check::bound(&env)
            ),
        });
        machine.say(&format!(
            "\nNow:\n\
             - Keep a copy of {} from {} on another machine.\n\
             - Run auloractl check to see whether everything can be reached.\n\
             - Run auloractl service install, so that owners can update from the app.",
            check::root_key(&env).unwrap_or("the settings"),
            self.folder.env().display()
        ));
        if env.get("BACKUP_S3_ENDPOINT_URL").is_none() {
            machine.say(
                "- Backups are made every night, but onto this machine only. Set \
                 BACKUP_S3_ENDPOINT_URL for a second copy.",
            );
        }
        Ok(())
    }

    /// Why the public address doesn't lead to this server. A proxy may need a moment after its
    /// start.
    fn leads_here(&self, env: &EnvFile) -> Option<String> {
        let until = self.machine.now() + 20_000;
        loop {
            match check::reached(self.machine, env) {
                Ok(_) => return None,
                Err(e) if self.machine.now() >= until => return Some(format!("{e:#}")),
                Err(_) => self.machine.pause(Duration::from_secs(4)),
            }
        }
    }

    /// A copy and a rehearsal send nothing on purpose, so a letter that doesn't leave
    /// is no fault, and there is something else to do next.
    fn say_held(&self, what: &str, why: &str, site: &str, to: &str) {
        let next = if what == "rehearsal" {
            format!(
                "It can never become the real server. Look at it as long as you like. For the real \
                 move, first remove its data, in {}:\n\n    \
                 docker compose --profile '*' down --volumes\n\n\
                 Take AULORA_OPEN_REHEARSAL out of .env, and import the final export without \
                 --rehearsal.",
                self.folder.path().display()
            )
        } else {
            format!(
                "Look at it as long as you like. To make it the real server, turn off the other one, \
                 if it still runs, and then:\n\n    \
                 auloractl go-live\n    auloractl test-mail {to}"
            )
        };
        self.machine.say(&format!(
            "\nAulora runs at {site}\n\n\
             It sends no mail, notifications or webhooks, because {why}. That is on purpose, so \
             no test mail was sent.\n{next}"
        ));
    }

    fn updater(&self) -> Updater<'_> {
        Updater {
            machine: self.machine,
            folder: self.folder,
            progress: &|_| {},
        }
    }

    fn gate(&self) -> anyhow::Result<()> {
        self.updater().gate()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::fake::{Fake, Temporary};
    use std::{cell::Cell, rc::Rc};

    fn answers(more: &[(&str, &str)]) -> Options {
        let mut answers = EnvFile::default();
        for (name, value) in [
            ("AULORA_SITE_URL", "https://team.example.com/"),
            ("OWNER_EMAIL", "mira@example.com"),
            ("AULORA_EMAIL_FROM", "Aulora <aulora@example.com>"),
            ("SMTP_HOST", "smtp.example.com"),
            ("AULORA_HTTP_BIND", "127.0.0.1:0"),
            ("AULORA_HTTPS_BIND", "127.0.0.1:0"),
        ] {
            answers.set(name, value);
        }
        for (name, value) in more {
            answers.set(name, value);
        }
        Options {
            answers,
            unattended: true,
            local_images: Some("test".into()),
            ..Options::default()
        }
    }

    fn docker(mail: Rc<Cell<bool>>) -> Fake {
        Fake::new(move |call| {
            Ok(if call.starts_with("compose version") {
                "2.30.1".into()
            } else if call.ends_with("setup-token") {
                "the-token".into()
            } else if call.contains("test-mail") {
                ensure!(
                    mail.get(),
                    "The mail relay refused the username or password."
                );
                String::new()
            } else {
                String::new()
            })
        })
    }

    /// Everyone on a machine can read arguments, and a program takes one that begins
    /// with a dash for an option. So secrets go only through `.env`.
    #[test]
    fn no_secret_is_an_argument_whatever_it_begins_with() {
        let names = [
            "POSTGRES_PASSWORD",
            "AULORA_DB_OWNER_PASSWORD",
            "AULORA_DB_SERVER_PASSWORD",
            "AULORA_DB_BACKUP_PASSWORD",
            "S3_SECRET_KEY",
            "AULORA_ENCRYPTION_KEY",
            "SMTP_PASSWORD",
            "LIVEKIT_API_SECRET",
            "TURN_SECRET",
            "OWNER_PASSWORD",
        ];
        let secret = |name: &str| format!("--synthetic-{name}");
        let values = names.map(secret);
        let given: Vec<_> = names
            .into_iter()
            .zip(values.iter().map(String::as_str))
            .chain([("SMTP_USER", "mira"), ("LIVEKIT_VIDEO_CODECS", "vp8,av1")])
            .collect();
        let options = Options {
            calls: true,
            relay: true,
            ..answers(&given)
        };
        let fake = docker(Rc::new(Cell::new(true)));
        let place = Temporary::create();
        run(&fake, &place.0, &options).unwrap();
        let env = place.0.load().unwrap();
        for name in names.iter().filter(|name| **name != "OWNER_PASSWORD") {
            assert_eq!(env.exact(name), Some(secret(name).as_str()));
        }
        let codecs = Some("mime: video/vp8, mime: video/av1");
        assert_eq!(env.get("LIVEKIT_VIDEO_CODECS"), codecs);
        // Again, because then Postgres is told its password.
        run(&fake, &place.0, &options).unwrap();
        for text in fake.calls.borrow().iter().chain(fake.said.borrow().iter()) {
            assert!(!text.contains("--synthetic"), "{text}");
        }
    }

    #[test]
    fn calls_get_an_address_or_nothing_is_written() {
        let with_calls = |more: &[(&str, &str)]| Options {
            calls: true,
            ..answers(more)
        };
        let fake = docker(Rc::new(Cell::new(true)));
        let place = Temporary::create();
        run(&fake, &place.0, &with_calls(&[])).unwrap();
        let env = place.0.load().unwrap();
        assert_eq!(env.get("NODE_IP"), Some("203.0.113.7"));
        // Behind a router.
        fake.own.set("192.168.1.20".parse().ok());
        let place = Temporary::create();
        let error = run(&fake, &place.0, &with_calls(&[])).unwrap_err();
        assert!(
            error.to_string().contains("nobody knows the address"),
            "{error}"
        );
        assert!(!place.0.env().exists());
        for (name, value) in [
            ("NODE_IP", "198.51.100.1"),
            ("LIVEKIT_STUN_SERVERS", "stun.example.com:3478"),
        ] {
            let place = Temporary::create();
            run(&fake, &place.0, &with_calls(&[(name, value)])).unwrap();
            assert_eq!(place.0.load().unwrap().get(name), Some(value));
        }
    }

    #[test]
    fn a_new_installation_gets_its_own_secrets_and_a_token() {
        let fake = docker(Rc::new(Cell::new(true)));
        let place = Temporary::create();
        run(&fake, &place.0, &answers(&[])).unwrap();
        let env = place.0.load().unwrap();
        assert_eq!(env.get("AULORA_SITE_URL"), Some("https://team.example.com"));
        assert_eq!(env.get("SMTP_TLS"), Some("starttls"));
        assert_eq!(env.get("AULORA_SERVER_IMAGE"), Some("aulora-server:test"));
        let secrets: std::collections::BTreeSet<_> = [
            "POSTGRES_PASSWORD",
            "AULORA_DB_OWNER_PASSWORD",
            "AULORA_DB_SERVER_PASSWORD",
            "AULORA_DB_BACKUP_PASSWORD",
            "S3_SECRET_KEY",
            "AULORA_ENCRYPTION_KEY",
            "VAPID_PRIVATE_KEY",
        ]
        .map(|name| env.get(name).unwrap())
        .into();
        assert_eq!(secrets.len(), 7, "two secrets are the same");
        assert!(secrets.iter().all(|secret| secret.len() >= 43));
        assert_eq!(env.get("VAPID_SUBJECT"), Some("https://team.example.com"));
        let said = fake.said.borrow().join("\n");
        assert!(said.contains("the-token"));
        assert!(!secrets.iter().any(|secret| said.contains(secret)));
        crate::env_file::check_private(&place.0.env()).unwrap();
        assert!(fake.position("up -d") < fake.position("test-mail mira@example.com"));
    }

    #[test]
    fn a_server_from_1x_keeps_its_oldest_root_key() {
        let fake = docker(Rc::new(Cell::new(true)));
        let place = Temporary::create();
        let (public, private) = push::new_keys().unwrap();
        let options = answers(&[
            ("INSTANCE_SECRET", "a synthetic old secret"),
            (push::PUBLIC, &public),
            (push::PRIVATE, &private),
        ]);
        run(&fake, &place.0, &options).unwrap();
        let env = place.0.load().unwrap();
        assert_eq!(env.get("AULORA_ENCRYPTION_KEY"), None);
        assert_eq!(env.get("INSTANCE_SECRET"), Some("a synthetic old secret"));
        let said = fake.said.borrow().join("\n");
        assert!(said.contains("a copy of INSTANCE_SECRET"));
        // Repairing it asks for no other key either, and makes none.
        let empty = [("INSTANCE_SECRET", ""), ("AULORA_ENCRYPTION_KEY", "")];
        for again in [answers(&[]), answers(&empty)] {
            run(&fake, &place.0, &again).unwrap();
            let env = place.0.load().unwrap();
            assert_eq!(env.get("AULORA_ENCRYPTION_KEY"), None);
            assert_eq!(env.get("INSTANCE_SECRET"), Some("a synthetic old secret"));
        }
        // With both, the server would take the newer one.
        let other = answers(&[("AULORA_ENCRYPTION_KEY", "another")]);
        assert!(run(&fake, &place.0, &other).is_err());
        let env = place.0.load().unwrap();
        assert_eq!(env.get("AULORA_ENCRYPTION_KEY"), None);
    }

    #[test]
    fn no_answer_replaces_a_key_that_is_there() {
        let fake = docker(Rc::new(Cell::new(true)));
        let place = Temporary::create();
        // Left empty, so that the installer makes them.
        let made = [
            "POSTGRES_PASSWORD",
            "AULORA_DB_OWNER_PASSWORD",
            "AULORA_DB_SERVER_PASSWORD",
            "AULORA_DB_BACKUP_PASSWORD",
            "S3_SECRET_KEY",
            "AULORA_ENCRYPTION_KEY",
            "LIVEKIT_API_SECRET",
            "TURN_SECRET",
            push::PUBLIC,
            push::PRIVATE,
        ];
        let same = Options {
            calls: true,
            relay: true,
            ..answers(&made.map(|name| (name, "")))
        };
        run(&fake, &place.0, &same).unwrap();
        let first = place.0.load().unwrap();
        for name in made {
            assert!(first.get(name).is_some(), "{name}");
        }
        run(&fake, &place.0, &same).unwrap();
        assert_eq!(place.0.load().unwrap(), first);

        for (name, value) in [
            ("AULORA_ENCRYPTION_KEY", "another"),
            ("INSTANCE_SECRET", "another"),
            ("AULORA_ENCRYPTION_KEY_VERSION", "2"),
            ("AULORA_EKM_PROVIDER", "vault"),
            ("AULORA_RETIRED_KEYS", "{}"),
        ] {
            let error = run(&fake, &place.0, &answers(&[(name, value)])).unwrap_err();
            let error = error.to_string();
            assert!(
                error.contains(name) && error.contains("Nothing was changed"),
                "{error}"
            );
            assert_eq!(place.0.load().unwrap(), first);
        }
        // What is there already is no other key.
        let key = first.get("AULORA_ENCRYPTION_KEY").unwrap();
        let known = answers(&[
            ("AULORA_ENCRYPTION_KEY", key),
            ("AULORA_ENCRYPTION_KEY_VERSION", "1"),
            ("AULORA_EKM_PROVIDER", "local"),
        ]);
        run(&fake, &place.0, &known).unwrap();
        let env = place.0.load().unwrap();
        assert_eq!(env.get("AULORA_ENCRYPTION_KEY"), Some(key));

        // Older keys and the one in Vault can't be made up again at all.
        let mut env = first.clone();
        for (name, value) in [
            ("AULORA_EKM_PROVIDER", "vault"),
            ("AULORA_KEK_WRAPPED", "vault:v1:synthetic"),
            (
                "AULORA_RETIRED_KEYS",
                r#"{"1":{"AULORA_EKM_PROVIDER":"local"}}"#,
            ),
            ("VAULT_TOKEN", "synthetic"),
        ] {
            env.set(name, value);
        }
        env.save(&place.0.env()).unwrap();
        let empty = answers(&[
            ("AULORA_EKM_PROVIDER", ""),
            ("AULORA_KEK_WRAPPED", ""),
            ("AULORA_RETIRED_KEYS", ""),
            ("VAULT_TOKEN", ""),
        ]);
        run(&fake, &place.0, &empty).unwrap();
        assert_eq!(place.0.load().unwrap(), env);
    }

    #[test]
    fn an_empty_answer_takes_away_no_secret_and_an_open_one_nothing() {
        let fake = docker(Rc::new(Cell::new(true)));
        let place = Temporary::create();
        let mut old = EnvFile::default();
        for setting in settings::SETTINGS {
            old.set(setting.name, "here");
        }
        let after = |options: &Options| {
            let installer = Installer {
                machine: &fake,
                folder: &place.0,
                options,
            };
            let mut env = old.clone();
            for name in options.answers.names() {
                installer.answer(&mut env, &old, name).unwrap();
            }
            env
        };
        let mut options = Options::default();
        for setting in settings::SETTINGS {
            options.answers.set(setting.name, "");
        }
        let env = after(&options);
        for setting in settings::SETTINGS.iter().filter(|setting| setting.secret) {
            assert_eq!(env.get(setting.name), Some("here"), "{}", setting.name);
        }
        // This is how somebody turns a thing off.
        for name in ["SMTP_USER", "COMPOSE_PROFILES", "LIVEKIT_API_URL"] {
            assert_eq!(env.get(name), None, "{name}");
        }
        // The same from a file.
        options.open = options.answers.names().map(str::to_owned).collect();
        assert_eq!(after(&options), old);
    }

    #[test]
    fn the_mail_account_from_env_survives_the_first_answers() {
        let fake = docker(Rc::new(Cell::new(true)));
        let place = Temporary::create();
        let account = [("SMTP_USER", ""), ("SMTP_PASSWORD", "")];
        let mut first = answers(&account);
        first.open = account.map(|(name, _)| name.to_owned()).to_vec();
        run(&fake, &place.0, &first).unwrap();
        // As the installer says when the relay refuses.
        let mut env = place.0.load().unwrap();
        env.set("SMTP_USER", "me");
        env.set("SMTP_PASSWORD", "hunter2");
        env.save(&place.0.env()).unwrap();
        run(&fake, &place.0, &first).unwrap();
        assert_eq!(place.0.load().unwrap(), env);
    }

    #[test]
    fn two_installations_never_share_a_name() {
        let fake = Fake::new(|call| {
            Ok(if call.starts_with("compose version") {
                "2.30.1".into()
            } else if call.contains("compose.project=aulora ") {
                "/srv/aulora/infra/docker\n/srv/aulora/infra/docker".into()
            } else {
                String::new()
            })
        });
        let place = Temporary::create();
        let mut options = answers(&[]);
        options.no_start = true;
        let error = run(&fake, &place.0, &options).unwrap_err().to_string();
        assert!(
            error.contains("infra/docker") && error.contains("aulora2"),
            "{error}"
        );
        assert!(!place.0.env().exists());
        let mut options = answers(&[("COMPOSE_PROJECT_NAME", "aulora2")]);
        options.no_start = true;
        run(&fake, &place.0, &options).unwrap();
        // Afterwards no answer makes it the other one.
        let before = place.0.load().unwrap();
        let options = answers(&[
            ("COMPOSE_PROJECT_NAME", "aulora"),
            ("POSTGRES_PASSWORD", "another"),
        ]);
        let error = run(&fake, &place.0, &options).unwrap_err().to_string();
        assert!(
            error.contains("calls it aulora2") && error.contains("Nothing was changed"),
            "{error}"
        );
        assert_eq!(place.0.load().unwrap(), before);
        assert_eq!(fake.count("psql") + fake.count("up -d"), 0);
    }

    #[test]
    fn a_repair_touches_no_containers_of_another_folder() {
        let first = docker(Rc::new(Cell::new(true)));
        let place = Temporary::create();
        run(&first, &place.0, &answers(&[])).unwrap();
        let before = place.0.load().unwrap();
        // Of a machine where the name is taken, and of this very installation.
        let on = |folder: PathBuf| {
            Fake::new(move |call| {
                Ok(if call.starts_with("compose version") {
                    "2.30.1".into()
                } else if call.contains("project.working_dir") {
                    format!("{0}\n{0}", folder.display())
                } else {
                    String::new()
                })
            })
        };
        let other = Temporary::create();
        for folder in [other.0.path().to_owned(), "/srv/gone".into()] {
            let fake = on(folder.clone());
            let options = answers(&[("POSTGRES_PASSWORD", "another")]);
            let error = run(&fake, &place.0, &options).unwrap_err().to_string();
            assert!(
                error.contains(&*folder.to_string_lossy()) && error.contains("Nothing was changed"),
                "{error}"
            );
            assert_eq!(place.0.load().unwrap(), before);
            assert_eq!(fake.count("psql") + fake.count("up -d"), 0);
        }
        // Written in another way, it is still the same folder.
        let same = place.0.path().join("state").join("..");
        for folder in [place.0.path().to_owned(), same] {
            let fake = on(folder);
            run(&fake, &place.0, &answers(&[])).unwrap();
            assert_eq!(fake.count("psql"), 1);
        }
        assert_eq!(place.0.load().unwrap(), before);
    }

    #[test]
    fn the_first_answers_dont_take_the_vault_out_of_the_backups() {
        let fake = docker(Rc::new(Cell::new(true)));
        let place = Temporary::create();
        let mut first = answers(&[
            ("COMPOSE_PROFILES", "calls"),
            ("NODE_IP", "198.51.100.1"),
            ("LIVEKIT_API_KEY", "aulora"),
            ("LIVEKIT_API_SECRET", "synthetic"),
            ("LIVEKIT_API_URL", "http://livekit:7880"),
            ("LIVEKIT_URL", "wss://team.example.com/livekit"),
        ]);
        first.no_start = true;
        run(&fake, &place.0, &first).unwrap();
        // As `auloractl vault setup` leaves it.
        let mut env = place.0.load().unwrap();
        for (name, value) in [
            ("AULORA_EKM_PROVIDER", "vault"),
            ("AULORA_KEK_WRAPPED", "vault:v1:synthetic"),
            ("AULORA_ENCRYPTION_KEY_VERSION", "2"),
            (
                "AULORA_RETIRED_KEYS",
                r#"{"1":{"AULORA_EKM_PROVIDER":"local"}}"#,
            ),
            ("VAULT_ADDR", "http://vault:8200"),
            ("VAULT_TOKEN", "synthetic"),
            ("COMPOSE_PROFILES", "calls,vault"),
        ] {
            env.set(name, value);
        }
        env.save(&place.0.env()).unwrap();
        run(&fake, &place.0, &first).unwrap();
        assert_eq!(place.0.load().unwrap(), env);
        assert!(fake.said.borrow().join("\n").contains("Vault stays"));
        // Nor does somebody who turns everything off.
        let mut nothing = Options {
            unattended: true,
            local_images: Some("test".into()),
            no_start: true,
            ..Options::default()
        };
        nothing.answers.set("COMPOSE_PROFILES", "");
        nothing.answers.set("LIVEKIT_API_URL", "");
        run(&fake, &place.0, &nothing).unwrap();
        let profiles = place.0.load().unwrap();
        assert_eq!(profiles.get("COMPOSE_PROFILES"), Some("vault"));
    }

    /// Compose tells an empty setting from one that isn't there.
    #[test]
    fn an_open_answer_leaves_the_administrator_of_the_bundled_postgres() {
        const ADMIN: &str = "AULORA_ADMIN_DATABASE_URL";
        assert!(files::bundled()["compose.yaml"].contains("${AULORA_ADMIN_DATABASE_URL-postgres:"));
        let fake = docker(Rc::new(Cell::new(true)));
        let place = Temporary::create();
        let written = || {
            let env = place.0.load().unwrap();
            env.names().any(|name| name == ADMIN)
        };
        let mut template = answers(&[(ADMIN, "")]);
        template.open = vec![ADMIN.to_owned()];
        // A new installation, and then its repair.
        for _ in 0..2 {
            run(&fake, &place.0, &template).unwrap();
            assert!(!written(), "the restore has nobody who may make a database");
        }
        // With `--set` somebody says that there is none.
        template.open.clear();
        run(&fake, &place.0, &template).unwrap();
        assert!(written() && place.0.load().unwrap().get(ADMIN).is_none());
    }

    #[test]
    fn a_taken_port_stops_the_installation_before_the_download() {
        let other = TcpListener::bind("127.0.0.1:0").unwrap();
        let bind = other.local_addr().unwrap().to_string();
        let mut options = answers(&[("AULORA_HTTP_BIND", &bind)]);
        let place = Temporary::create();
        let fake = docker(Rc::new(Cell::new(true)));
        let error = run(&fake, &place.0, &options).unwrap_err().to_string();
        assert!(
            error.contains(&bind) && error.contains("--set AULORA_HTTP_BIND="),
            "{error}"
        );
        assert!(!place.0.env().exists());
        assert_eq!(fake.count("up -d"), 0);
        // Before a move the old server can still have it.
        options.no_start = true;
        run(&fake, &place.0, &options).unwrap();
        assert!(
            fake.said
                .borrow()
                .join("\n")
                .contains("another program listens")
        );
        assert_eq!(is_taken("192.0.2.1:8080"), None);
    }

    #[test]
    fn the_data_of_an_earlier_installation_isnt_locked_out() {
        let fake = Fake::new(|call| {
            Ok(if call.starts_with("compose version") {
                "2.30.1"
            } else if call.starts_with("volume ls") {
                "aulora_postgres\naulora_minio"
            } else {
                ""
            }
            .into())
        });
        let place = Temporary::create();
        let error = run(&fake, &place.0, &answers(&[])).unwrap_err().to_string();
        assert!(
            error.contains("aulora_postgres") && error.contains(".env"),
            "{error}"
        );
        assert!(!place.0.env().exists());
    }

    #[test]
    fn the_end_says_whether_the_address_leads_here() {
        let said = |leads: bool| {
            let fake = docker(Rc::new(Cell::new(true)));
            if leads {
                let reply = crate::host::Reply {
                    status: 200,
                    location: None,
                    body: br#"{"apiVersion": 2}"#.to_vec(),
                };
                let address = "https://team.example.com/v2/config".to_owned();
                fake.replies.borrow_mut().insert(address, reply);
            }
            run(&fake, &Temporary::create().0, &answers(&[])).unwrap();
            fake.said.take().join("\n")
        };
        assert!(said(true).contains("Aulora runs at https://team.example.com"));
        let nowhere = said(false);
        assert!(!nowhere.contains("Aulora runs at"));
        assert!(nowhere.contains("nothing answers in time") && nowhere.contains("127.0.0.1:0"));
        assert!(nowhere.contains("Keep a copy of AULORA_ENCRYPTION_KEY"));
    }

    #[test]
    fn a_mail_server_with_a_port_becomes_two_settings() {
        let place = Temporary::create();
        let mut options = answers(&[("SMTP_HOST", "smtp.example.com:2525")]);
        options.no_start = true;
        let fake = docker(Rc::new(Cell::new(true)));
        run(&fake, &place.0, &options).unwrap();
        let env = place.0.load().unwrap();
        assert_eq!(env.get("SMTP_HOST"), Some("smtp.example.com"));
        assert_eq!(env.get("SMTP_PORT"), Some("2525"));
        for (name, value, says) in [
            ("SMTP_PORT", "465", "SMTP_PORT"),
            ("SMTP_HOST", "https://smtp.example.com", "SMTP_HOST"),
            ("AULORA_EMAIL_FROM", "Aulora", "AULORA_EMAIL_FROM"),
            ("OWNER_EMAIL", "", "OWNER_EMAIL is missing"),
        ] {
            let mut given = options.clone();
            given.answers.set(name, value);
            let error = run(&fake, &Temporary::create().0, &given).unwrap_err();
            assert!(error.to_string().contains(says), "{error:#}");
        }
    }

    #[test]
    fn a_repair_writes_the_files_of_the_version_that_runs() {
        let place = Temporary::create();
        let mut options = answers(&[]);
        options.no_start = true;
        run(&docker(Rc::new(Cell::new(true))), &place.0, &options).unwrap();
        assert_eq!(
            std::fs::read_to_string(place.0.compose()).unwrap(),
            files::bundled()["compose.yaml"]
        );
        // Since then another version came, as after an update from the app.
        let mut env = place.0.load().unwrap();
        env.set(
            "AULORA_TOOLS_IMAGE",
            "registry.example/tools@sha256:synthetic",
        );
        env.save(&place.0.env()).unwrap();
        options.local_images = None;
        for (has, pulls) in [(true, 0), (false, 1)] {
            let fake = Fake::new(move |call| {
                ensure!(has || !call.contains("image inspect"), "no such image");
                Ok(if call.starts_with("compose version") {
                    "2.30.1"
                } else if call.ends_with("registry.example/tools@sha256:synthetic files") {
                    r#"{"compose.yaml":"of that version"}"#
                } else {
                    ""
                }
                .into())
            });
            run(&fake, &place.0, &options).unwrap();
            let written = std::fs::read_to_string(place.0.compose()).unwrap();
            assert_eq!(written, "of that version");
            assert_eq!(fake.count("pull --quiet"), pulls);
        }
    }

    #[test]
    fn images_that_were_brought_here_are_never_looked_for_elsewhere() {
        let place = Temporary::create();
        let first = docker(Rc::new(Cell::new(true)));
        let mut options = answers(&[]);
        run(&first, &place.0, &options).unwrap();
        // Later nobody remembers that option.
        options.local_images = None;
        let fake = Fake::new(|call| {
            Ok(if call.starts_with("compose version") {
                "2.30.1"
            } else if call.ends_with("aulora-tools:test files") {
                r#"{"compose.yaml":"of that version"}"#
            } else {
                ""
            }
            .into())
        });
        run(&fake, &place.0, &options).unwrap();
        assert_eq!(first.count("pull") + fake.count("pull"), 0);
        assert!(fake.count("compose up -d") > 0);
        let env = place.0.load().unwrap();
        assert_eq!(env.get("AULORA_SERVER_IMAGE"), Some("aulora-server:test"));
    }

    #[test]
    fn an_open_import_is_named_before_anything_starts() {
        let place = Temporary::create();
        let first = docker(Rc::new(Cell::new(true)));
        let mut options = answers(&[]);
        options.no_start = true;
        run(&first, &place.0, &options).unwrap();
        let fake = Fake::new(|call| {
            Ok(if call.starts_with("compose version") {
                "2.30.1".into()
            } else if call.ends_with("import --status") {
                "the import from 1.x isn't verified".into()
            } else {
                String::new()
            })
        });
        let error = run(&fake, &place.0, &answers(&[])).unwrap_err();
        assert!(error.to_string().contains("isn't verified"), "{error:#}");
        assert_eq!(fake.count("up -d"), 0);
    }

    #[test]
    fn a_second_run_keeps_everything() {
        let fake = docker(Rc::new(Cell::new(true)));
        let place = Temporary::create();
        run(&fake, &place.0, &answers(&[])).unwrap();
        let first = place.0.load().unwrap();
        let again = Options {
            unattended: true,
            local_images: Some("test".into()),
            ..Options::default()
        };
        run(&fake, &place.0, &again).unwrap();
        assert_eq!(place.0.load().unwrap(), first);
        // Without the key the stored data is lost, so a new one is refused.
        let mut env = first.clone();
        env.set("AULORA_ENCRYPTION_KEY", "");
        env.save(&place.0.env()).unwrap();
        let error = run(&fake, &place.0, &again).unwrap_err().to_string();
        assert!(error.contains("Put the old one back"), "{error}");
    }

    #[test]
    fn it_isnt_done_without_mail() {
        let works = Rc::new(Cell::new(false));
        let fake = docker(works.clone());
        let place = Temporary::create();
        let error = run(&fake, &place.0, &answers(&[])).unwrap_err();
        assert!(error.is::<Unfinished>());
        assert!(error.to_string().contains("refused the username"));
        works.set(true);
        run(&fake, &place.0, &answers(&[])).unwrap();
    }

    #[test]
    fn a_server_that_is_held_gets_no_test_mail_and_is_no_failure() {
        for (held, says, never) in [
            (
                "copy\nit was restored from the backup one",
                "auloractl go-live\n    auloractl test-mail mira@example.com",
                "--volumes",
            ),
            (
                "rehearsal\nit is a rehearsal of the move from 1.x",
                "down --volumes",
                "go-live",
            ),
        ] {
            let fake = Fake::new(move |call| {
                ensure!(!call.contains("test-mail"), "no letter may be tried");
                Ok(if call.starts_with("compose version") {
                    "2.30.1".into()
                } else if call.ends_with("/aulora held") {
                    held.into()
                } else {
                    String::new()
                })
            });
            let place = Temporary::create();
            run(&fake, &place.0, &answers(&[])).unwrap();
            let said = fake.said.borrow().join("\n");
            let why = held.split_once('\n').unwrap().1;
            assert!(said.contains(why) && said.contains(says), "{said}");
            assert!(
                !said.contains(never) && !said.contains("isn't complete"),
                "{said}"
            );
        }
        // A server from before the question gets its letter.
        let fake = Fake::new(|call| {
            ensure!(!call.ends_with("/aulora held"), "usage: aulora [command]");
            Ok(if call.starts_with("compose version") {
                "2.30.1".into()
            } else {
                String::new()
            })
        });
        let place = Temporary::create();
        run(&fake, &place.0, &answers(&[])).unwrap();
        assert_eq!(fake.count("test-mail"), 1);
    }

    #[test]
    fn an_owners_password_doesnt_stay() {
        let fake = docker(Rc::new(Cell::new(true)));
        let place = Temporary::create();
        let options = answers(&[("OWNER_PASSWORD", "correct horse battery staple")]);
        run(&fake, &place.0, &options).unwrap();
        assert_eq!(place.0.load().unwrap().get("OWNER_PASSWORD"), None);
        assert_eq!(fake.count("setup-token"), 0);
        assert!(fake.position("up -d server") < fake.position("test-mail"));
        // Nobody may believe in a password that nobody took.
        assert!(
            fake.said
                .borrow()
                .join("\n")
                .contains("had an owner already")
        );
        let takes = Fake::new(|call| {
            Ok(if call.starts_with("compose version") {
                "2.30.1".into()
            } else if call.contains("logs") {
                format!("server-1  | {OWNER_MADE}\n")
            } else {
                String::new()
            })
        });
        run(&takes, &Temporary::create().0, &options).unwrap();
        assert!(takes.said.borrow().join("\n").contains("can sign in with"));
    }

    #[test]
    fn what_was_given_is_written_as_it_was_given() {
        const PASSWORD: &str = r#" it's $HOME #1 "quoted" `id` \"#;
        let fake = docker(Rc::new(Cell::new(true)));
        let place = Temporary::create();
        let mut options = answers(&[
            ("OWNER_PASSWORD", PASSWORD),
            ("OWNER_NAME", "Zoë O'Neil"),
            ("SMTP_USER", "me"),
            ("SMTP_PASSWORD", PASSWORD),
        ]);
        options.no_start = true;
        run(&fake, &place.0, &options).unwrap();
        let env = place.0.load().unwrap();
        assert_eq!(env.exact("OWNER_PASSWORD"), Some(PASSWORD));
        assert_eq!(env.exact("SMTP_PASSWORD"), Some(PASSWORD));
        assert_eq!(env.exact("OWNER_NAME"), Some("Zoë O'Neil"));
        // One that the server would refuse stops the installer before it starts.
        let weak = answers(&[("OWNER_PASSWORD", "short")]);
        let error = run(&fake, &Temporary::create().0, &weak).unwrap_err();
        assert!(error.to_string().contains("OWNER_PASSWORD"), "{error}");
        assert!(!error.to_string().contains("short"), "{error}");
    }

    #[test]
    fn a_dry_run_changes_nothing_and_shows_no_secret() {
        let fake = docker(Rc::new(Cell::new(true)));
        let place = Temporary::create();
        let mut options = answers(&[("SMTP_USER", "me"), ("SMTP_PASSWORD", "hunter2")]);
        options.dry_run = true;
        options.calls = true;
        options.relay = true;
        run(&fake, &place.0, &options).unwrap();
        assert!(!place.0.env().exists() && !place.0.compose().exists());
        assert_eq!(fake.count("up -d"), 0);
        let said = fake.said.borrow().join("\n");
        assert!(said.contains("SMTP_PASSWORD=(secret)") && !said.contains("hunter2"));
        assert!(said.contains("COMPOSE_PROFILES=calls,turn"));
        assert!(said.contains("LIVEKIT_URL=wss://team.example.com/livekit"));
        assert!(said.contains("turn:team.example.com:3478?transport=udp"));
    }

    #[test]
    fn missing_and_misspelt_settings_are_named() {
        let fake = docker(Rc::new(Cell::new(true)));
        let place = Temporary::create();
        let nothing = Options {
            unattended: true,
            ..Options::default()
        };
        let error = run(&fake, &place.0, &nothing).unwrap_err().to_string();
        for name in ["AULORA_SITE_URL", "AULORA_EMAIL_FROM", "SMTP_HOST"] {
            assert!(error.contains(name), "{error}");
        }
        let error = run(&fake, &place.0, &answers(&[("SMPT_PORT", "1")])).unwrap_err();
        assert!(error.to_string().contains("SMPT_PORT"));
        assert_eq!(fake.count("up -d"), 0);
    }

    #[test]
    fn a_certificate_turns_on_tls() {
        let fake = docker(Rc::new(Cell::new(true)));
        let place = Temporary::create();
        let source = Temporary::create();
        let (chain, key) = (source.0.path().join("c.pem"), source.0.path().join("k.pem"));
        std::fs::write(&chain, "-----BEGIN CERTIFICATE-----\n").unwrap();
        std::fs::write(&key, "not a key").unwrap();
        let mut options = answers(&[]);
        options.certificate = Some((chain.clone(), key.clone()));
        assert!(run(&fake, &place.0, &options).is_err());
        std::fs::write(&key, "-----BEGIN PRIVATE KEY-----\n").unwrap();
        run(&fake, &place.0, &options).unwrap();
        let env = place.0.load().unwrap();
        assert_eq!(env.get("AULORA_TLS"), Some("on"));
        assert_eq!(env.get("TURN_URLS"), None);
        let folder = PathBuf::from(env.get("AULORA_TLS_DIR").unwrap());
        assert!(folder.is_absolute());
        crate::env_file::check_private(&folder.join("tls.key")).unwrap();
    }

    #[test]
    fn a_second_run_reaches_what_reads_a_value_only_once() {
        let fake = docker(Rc::new(Cell::new(true)));
        let place = Temporary::create();
        let source = Temporary::create();
        let (chain, key) = (source.0.path().join("c.pem"), source.0.path().join("k.pem"));
        std::fs::write(&chain, "-----BEGIN CERTIFICATE-----\n").unwrap();
        std::fs::write(&key, "-----BEGIN PRIVATE KEY-----\n").unwrap();
        let mut options = answers(&[]);
        options.certificate = Some((chain, key));
        run(&fake, &place.0, &options).unwrap();
        assert_eq!(fake.count("psql"), 0, "it is new");
        assert_eq!(fake.count("-s reload"), 0);

        let runs = Fake::new(|call| {
            Ok(if call.starts_with("compose version") {
                "2.30.1".into()
            } else if call.contains("ps --status running -q proxy") {
                "id".into()
            } else {
                String::new()
            })
        });
        run(&runs, &place.0, &options).unwrap();
        assert_eq!(runs.count("-s reload"), 1);
        let whole = |call: &String| call == "compose up -d";
        let start = runs.calls.borrow().iter().position(whole).unwrap();
        assert!(runs.position("psql") < start);
        let password = place.0.load().unwrap();
        let password = password.get("POSTGRES_PASSWORD").unwrap();
        assert!(!runs.calls.borrow().join(" ").contains(password));
    }

    #[test]
    fn a_relay_offers_tls_only_with_a_certificate() {
        let place = Temporary::create();
        let source = Temporary::create();
        let (chain, key) = (source.0.path().join("c.pem"), source.0.path().join("k.pem"));
        std::fs::write(&chain, "-----BEGIN CERTIFICATE-----\n").unwrap();
        std::fs::write(&key, "-----BEGIN PRIVATE KEY-----\n").unwrap();
        let fake = docker(Rc::new(Cell::new(true)));
        let mut options = answers(&[]);
        options.relay = true;
        run(&fake, &place.0, &options).unwrap();
        let urls = || {
            let env = place.0.load().unwrap();
            env.get("TURN_URLS").unwrap().to_owned()
        };
        assert!(!urls().contains("turns:"));
        // The certificate comes later.
        options.certificate = Some((chain, key));
        run(&fake, &place.0, &options).unwrap();
        assert!(urls().ends_with(",turns:team.example.com:5349?transport=tcp"));
        // Chosen addresses stay.
        let mut env = place.0.load().unwrap();
        env.set("TURN_URLS", "turn:other.example:3478");
        env.save(&place.0.env()).unwrap();
        run(&fake, &place.0, &options).unwrap();
        assert_eq!(urls(), "turn:other.example:3478");
    }

    #[test]
    fn a_renewal_reaches_the_relay_and_a_bad_one_changes_nothing() {
        let bad = Rc::new(Cell::new(false));
        let refuse = bad.clone();
        let fake = Fake::new(move |call| {
            ensure!(!(call.ends_with("nginx -t -q") && refuse.get()), "no match");
            Ok(String::new())
        });
        let place = Temporary::create();
        let mut env = EnvFile::default();
        env.set("AULORA_TLS", "on");
        env.set("COMPOSE_PROFILES", "calls,turn");
        env.save(&place.0.env()).unwrap();
        std::fs::write(place.0.compose(), "").unwrap();
        let tls = place.0.path().join("tls");
        std::fs::create_dir_all(&tls).unwrap();
        for name in ["tls.crt", "tls.key"] {
            std::fs::write(tls.join(name), "old").unwrap();
        }
        let new = (place.0.path().join("c.pem"), place.0.path().join("k.pem"));
        std::fs::write(&new.0, "-----BEGIN CERTIFICATE-----\n").unwrap();
        std::fs::write(&new.1, "-----BEGIN PRIVATE KEY-----\n").unwrap();
        let key = || std::fs::read_to_string(tls.join("tls.key")).unwrap();

        bad.set(true);
        assert!(renew_certificate(&fake, &place.0, Some(&new)).is_err());
        assert_eq!(key(), "old");
        assert_eq!(
            fake.count("run --rm -T certificate"),
            2,
            "the old one goes back"
        );
        assert_eq!(fake.count("SIGUSR2") + fake.count("reload"), 0);

        bad.set(false);
        renew_certificate(&fake, &place.0, Some(&new)).unwrap();
        assert_ne!(key(), "old");
        assert!(fake.position("-s reload") < fake.position("--signal SIGUSR2 coturn"));
    }
}
