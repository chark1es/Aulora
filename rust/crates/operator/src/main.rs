use anyhow::{Context, bail, ensure};
use aulora_operator::{
    check,
    env_file::{EnvFile, is_name},
    host::{Folder, Host, Machine, ask, ask_secret, is_yes},
    import::{self, Step},
    install::{self, Options, Unfinished},
    key, old_env, program, push, push_relay, release, service, settings, transcriber,
    update::{self, Updater},
    vault,
    watch::Watcher,
};
use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};

const USAGE: &str = "\
usage: auloractl <command> [--dir <folder>]

The installation is in ./aulora unless --dir says otherwise.

  install                  set up a server, or repair one
      --set NAME=VALUE     answer a question. SETTINGS.md lists every name
      --answers <file>     the same from a file of NAME=VALUE lines. An empty line changes nothing
      --cert, --key <file> let the bundled proxy use this certificate
      --calls              add LiveKit
      --relay              add LiveKit and a call relay
      --transcriber        add the program that writes transcripts of calls
      --new-push-keys      end everyone's browser notifications and begin anew
      --yes                ask nothing, and fail if something is missing
      --dry-run            show the plan and change nothing
      --no-start           write the files and stop
      --release <url>      take the version announced there
      --local-images <tag> use images that were built on this machine
  import <folder>          move the export of a 1.x server into an empty database
      --digest <sha256>    as `bridge export` printed it
      --old-env <file>     compare the settings with the .env of the 1.x server, and take over
                           what you allow. It works without a folder too
      --rehearsal          try it. This database can never become a real server
      --verify             afterwards: compare the database with the export
      --accept-rejected <number>  if the report names damaged rows, exactly so many
      --json               print the whole report
  check                    look for problems, on this machine and in the server
  test-mail <address>      send a test mail

  update [--yes]           back up, then install the newest version
  update --download        fetch it only
  resume                   finish or undo what was interrupted: an update, a rollback, a restore
  rollback                 go back to the version before the last update
      --restore-backup     even if that loses what was written since
  watch                    carry out the updates that owners ask for in the app
  service install|remove   keep `watch` running

  backup                   make a backup now
  backup list              list them
  backup fetch <name>      bring one back from off site
  restore <name>           try a backup without touching the server
  restore <name> --replace put it in place of the live data
      --force              even if the backup isn't whole, or files are lost. Without it you
                           see which. It works with --undo and rollback too
  restore --undo           go back to the data from before the last restore
  restore --forget         give that up. Until then deleted files stay in the storage
  go-live                  let a restored server send mail again

  transcriber on|off       the program that writes transcripts of calls
  push-relay on|off        the program that wakes phones, with your own keys of Apple and Google

  key status               every version of the root key, and what needs an older one
  key remove <version>     take one out of the settings that nothing needs any more
      --yes                don't ask. Backups from before still need it
  vault setup              move the root key into the bundled Vault
  vault unseal [--ask]     open it after a restart
  reload-certificate       after a renewal, also with --cert and --key

  push-keys                make a key pair for browser notifications and print it
  settings                 every setting, as Markdown
  release show             check the newest release and print its settings
  release new-key          make a key for releases of your own
  release sign <file>      sign one with AULORA_RELEASE_PRIVATE_KEY
  version";

/// What stands after the command, taken apart.
#[derive(Default)]
struct Args {
    words: Vec<String>,
    flags: Vec<String>,
    values: Vec<(String, String)>,
}

const WITH_VALUE: [&str; 11] = [
    "--old-env",
    "--digest",
    "--accept-rejected",
    "--dir",
    "--set",
    "--answers",
    "--cert",
    "--key",
    "--release",
    "--local-images",
    "--url",
];
const FLAGS: [&str; 18] = [
    "--transcriber",
    "--undo",
    "--forget",
    "--rehearsal",
    "--verify",
    "--json",
    "--calls",
    "--relay",
    "--yes",
    "--dry-run",
    "--no-start",
    "--new-push-keys",
    "--download",
    "--restore-backup",
    "--replace",
    "--force",
    "--ask",
    "--help",
];

impl Args {
    fn parse(all: impl Iterator<Item = String>) -> anyhow::Result<Self> {
        let mut args = Self::default();
        let mut all = all;
        while let Some(arg) = all.next() {
            let (name, inline) = match arg.split_once('=') {
                Some((name, value)) if name.starts_with("--") => (name, Some(value.to_owned())),
                _ => (arg.as_str(), None),
            };
            if WITH_VALUE.contains(&name) {
                let value = inline.or_else(|| all.next());
                let value = value.with_context(|| format!("{name} needs a value"))?;
                args.values.push((name.to_owned(), value));
            } else if FLAGS.contains(&arg.as_str()) {
                args.flags.push(arg);
            } else {
                ensure!(!arg.starts_with('-'), "there is no option {arg}\n\n{USAGE}");
                args.words.push(arg);
            }
        }
        Ok(args)
    }
    fn has(&self, flag: &str) -> bool {
        self.flags.iter().any(|given| given == flag)
    }
    fn value(&self, name: &str) -> Option<&str> {
        let found = self.values.iter().rev().find(|(given, _)| given == name);
        found.map(|(_, value)| value.as_str())
    }
    /// Fails for an option that the command doesn't know. Whoever writes `--dry-run` has to be
    /// told that nothing here is dry.
    fn fit(&self) -> anyhow::Result<()> {
        let words: Vec<&str> = self.words.iter().map(String::as_str).collect();
        // The program in the container knows words here that delete something at once.
        match words[..] {
            ["restore", name] => ensure!(
                is_backup(name),
                "{name} isn't the name of a backup, such as 20261228T030000Z, so nothing was done. \
                 auloractl backup list names them. Going back is `restore --undo`, and giving that \
                 up is `restore --forget`"
            ),
            ["backup", "fetch", name] => {
                let (place, name) = name.rsplit_once('/').unwrap_or(("-", name));
                let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-');
                ensure!(
                    is_backup(name) && !place.is_empty() && place.chars().all(plain),
                    "auloractl backup fetch takes a name as auloractl backup list prints it"
                );
            }
            _ => {}
        }
        let known: &[&str] = match words[..] {
            ["install"] => &[
                "--set",
                "--answers",
                "--cert",
                "--key",
                "--calls",
                "--relay",
                "--transcriber",
                "--new-push-keys",
                "--yes",
                "--dry-run",
                "--no-start",
                "--release",
                "--local-images",
            ],
            ["import", _] if self.has("--verify") => {
                &["--verify", "--accept-rejected", "--json", "--old-env"]
            }
            ["import", _] => &["--digest", "--rehearsal", "--json", "--old-env"],
            ["import"] => &["--old-env"],
            ["update"] if self.has("--download") => &["--download", "--yes"],
            ["update"] => &["--yes"],
            ["rollback"] => &["--restore-backup", "--force"],
            ["restore"] if self.has("--undo") => &["--undo", "--force"],
            ["restore"] => &["--forget"],
            ["restore", _] if self.has("--replace") => &["--replace", "--force"],
            ["key", "remove", _] => &["--yes"],
            ["vault", "unseal"] => &["--ask"],
            ["reload-certificate"] => &["--cert", "--key"],
            ["release", "show"] => &["--url"],
            _ => &[],
        };
        let given = self.values.iter().map(|(name, _)| name);
        for name in self.flags.iter().chain(given) {
            ensure!(
                name == "--dir" || known.contains(&name.as_str()),
                "{name} means nothing here, so nothing was done: auloractl {}. auloractl --help \
                 says what belongs together",
                words.join(" ")
            );
        }
        Ok(())
    }
    fn certificate(&self) -> anyhow::Result<Option<(PathBuf, PathBuf)>> {
        match (self.value("--cert"), self.value("--key")) {
            (Some(chain), Some(key)) => Ok(Some((chain.into(), key.into()))),
            (None, None) => Ok(None),
            _ => bail!("--cert and --key belong together"),
        }
    }

    fn options(&self) -> anyhow::Result<Options> {
        let mut answers = match self.value("--answers") {
            Some(path) => {
                ensure!(PathBuf::from(path).is_file(), "there is no file {path}");
                EnvFile::load(path.as_ref())?
            }
            None => EnvFile::default(),
        };
        let mut open: Vec<String> = answers.names().map(str::to_owned).collect();
        open.retain(|name| answers.exact(name).is_none());
        for (_, pair) in self.values.iter().filter(|(name, _)| name == "--set") {
            let (name, value) = pair
                .split_once('=')
                .filter(|(name, _)| is_name(name))
                .context("--set needs NAME=VALUE")?;
            answers.set(name, value);
            open.retain(|other| other != name);
        }
        Ok(Options {
            answers,
            open,
            unattended: self.has("--yes"),
            dry_run: self.has("--dry-run"),
            no_start: self.has("--no-start"),
            release: self.value("--release").map(str::to_owned),
            local_images: self.value("--local-images").map(str::to_owned),
            certificate: self.certificate()?,
            calls: self.has("--calls") || self.has("--relay"),
            relay: self.has("--relay"),
            transcriber: self.has("--transcriber"),
            new_push_keys: self.has("--new-push-keys"),
        })
    }
}

/// Whether it is written like `20261228T030000Z`.
fn is_backup(name: &str) -> bool {
    let is_right = |(at, byte): (usize, u8)| match at {
        8 => byte == b'T',
        15 => byte == b'Z',
        _ => byte.is_ascii_digit(),
    };
    name.len() == 16 && name.bytes().enumerate().all(is_right)
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("\nerror: {e:#}");
            // So that a script can tell a server without mail from no server.
            ExitCode::from(if e.is::<Unfinished>() { 3 } else { 1 })
        }
    }
}

fn run() -> anyhow::Result<()> {
    let args = Args::parse(std::env::args().skip(1))?;
    let words: Vec<&str> = args.words.iter().map(String::as_str).collect();
    if args.has("--help") || words.is_empty() {
        println!("{USAGE}");
        return Ok(());
    }
    args.fit()?;
    let folder = Folder::new(args.value("--dir").unwrap_or("aulora"));
    let host = Host::new(folder.path());
    let updater = Updater {
        machine: &host,
        folder: &folder,
        progress: &|_| {},
    };
    let operator = |more: &[&str]| -> anyhow::Result<()> {
        folder.load()?;
        let run = ["compose", "run", "--rm", "-T", "operator"];
        host.show(&[&run[..], more].concat())
    };
    match words[..] {
        ["install"] => {
            let options = args.options()?;
            install::run(&host, &folder, &options)?;
            if options.dry_run || options.no_start {
                return Ok(());
            }
            service::refresh(folder.path())
        }
        ["push-keys"] => {
            let (public, private) = push::new_keys()?;
            println!("{}={public}\n{}={private}", push::PUBLIC, push::PRIVATE);
            Ok(())
        }
        ["import", export] => {
            let step = match (args.value("--digest"), args.has("--verify")) {
                (Some(digest), false) => Step::Copy {
                    digest: digest.to_owned(),
                    rehearsal: args.has("--rehearsal"),
                },
                (None, true) => Step::Verify {
                    accept_rejected: args.value("--accept-rejected").map(str::to_owned),
                },
                _ => bail!("import needs either --digest <sha256> or --verify"),
            };
            let ask: old_env::Ask<'_> = &yes;
            let old = args.value("--old-env");
            let old = old.map(|file| (Path::new(file), ask));
            import::run(
                &host,
                &folder,
                export.as_ref(),
                &step,
                args.has("--json"),
                old,
            )
        }
        ["import"] => {
            let file = args.value("--old-env");
            let file = file.context("import needs the folder of an export, or --old-env <file>")?;
            folder.load()?;
            let _lock = folder.lock()?;
            old_env::run(&host, &folder, file.as_ref(), &yes)
        }
        ["check"] => {
            ensure!(
                check::all(&host, &folder)?,
                "something is broken, see above"
            );
            Ok(())
        }
        ["test-mail", to] => {
            folder.load()?;
            host.show(&[
                "compose",
                "exec",
                "-T",
                "server",
                "/aulora",
                "test-mail",
                to,
            ])
        }
        ["update"] => update_now(&updater, &folder, &args),
        ["resume"] => {
            let _lock = folder.lock()?;
            if !updater.resume()? {
                println!("nothing was interrupted");
            }
            Ok(())
        }
        ["rollback"] => {
            let _lock = folder.lock()?;
            updater.rollback(args.has("--restore-backup"), args.has("--force"))
        }
        ["watch"] => {
            folder.load()?;
            Watcher::new(&host, &folder).run()
        }
        ["service", "install"] => {
            folder.load()?;
            service::install(folder.path())
        }
        ["service", "remove"] => service::remove(folder.path()),
        ["backup"] => operator(&["backup", "run"]),
        ["backup", "list"] => operator(&["backup", "list"]),
        ["backup", "fetch", name] => operator(&["backup", "fetch", name]),
        ["restore"] if args.has("--undo") => {
            let _lock = folder.lock()?;
            folder.load()?;
            updater.undo_restore(args.has("--force"))
        }
        ["restore"] if args.has("--forget") => {
            let _lock = folder.lock()?;
            // What was interrupted may still need them.
            updater.undisturbed()?;
            operator(&["restore", "forget"])
        }
        ["restore", name] if args.has("--replace") => {
            let _lock = folder.lock()?;
            folder.load()?;
            updater.restore(name, args.has("--force"))
        }
        ["restore", name] => operator(&["restore", name]),
        ["go-live"] => {
            folder.load()?;
            updater.go_live()
        }
        ["transcriber", "on"] => {
            let _lock = folder.lock()?;
            transcriber::on(&host, &folder)
        }
        ["transcriber", "off"] => {
            let _lock = folder.lock()?;
            transcriber::off(&host, &folder)
        }
        ["push-relay", "on"] => {
            let _lock = folder.lock()?;
            push_relay::on(&host, &folder)
        }
        ["push-relay", "off"] => {
            let _lock = folder.lock()?;
            push_relay::off(&host, &folder)
        }
        ["key", "status"] => key::status(&host, &folder),
        ["key", "remove", version] => {
            let _lock = folder.lock()?;
            let agreed = || {
                let question = "Remove it now? yes or no";
                Ok(args.has("--yes") || is_yes(&ask(question, Some("no"))?))
            };
            key::remove(&host, &folder, version, &agreed)
        }
        ["vault", "setup"] => {
            let _lock = folder.lock()?;
            vault::setup(&host, &folder)
        }
        ["vault", "unseal"] => {
            folder.load()?;
            let key = args.has("--ask").then(|| ask_secret("The unseal key"));
            vault::unseal(&host, &folder, key.transpose()?)
        }
        ["reload-certificate"] => {
            let _lock = folder.lock()?;
            install::renew_certificate(&host, &folder, args.certificate()?.as_ref())
        }
        ["settings"] => {
            print!("{}", settings::markdown());
            Ok(())
        }
        ["release", "show"] => {
            let url = args.value("--url").unwrap_or(release::MANIFEST_URL);
            let key = std::env::var("AULORA_RELEASE_PUBLIC_KEY").ok();
            let release = update::fetch(&host, url, key.as_deref())?.release;
            for (name, value) in release.variables() {
                println!("{name}={value}");
            }
            Ok(())
        }
        ["release", "new-key"] => {
            let (private, public) = release::new_key()?;
            println!("AULORA_RELEASE_PRIVATE_KEY={private}\nAULORA_RELEASE_PUBLIC_KEY={public}");
            Ok(())
        }
        ["release", "sign", file] => {
            let key = std::env::var("AULORA_RELEASE_PRIVATE_KEY")
                .context("set AULORA_RELEASE_PRIVATE_KEY")?;
            let manifest = std::fs::read(file).with_context(|| format!("no file {file}"))?;
            let signature = release::sign(&manifest, &key)?;
            std::fs::write(format!("{file}.sig"), signature + "\n")?;
            println!("wrote {file}.sig");
            Ok(())
        }
        ["version"] => {
            println!("{}", program::version().unwrap_or("development"));
            Ok(())
        }
        _ => bail!("{USAGE}"),
    }
}

/// Nobody there to answer is a no.
fn yes(question: &str) -> bool {
    ask(question, Some("no")).is_ok_and(|answer| is_yes(&answer))
}

fn update_now(updater: &Updater, folder: &Folder, args: &Args) -> anyhow::Result<()> {
    let _lock = folder.lock()?;
    updater.undisturbed()?;
    let offer = updater.check()?;
    let release = &offer.release;
    let current = updater.current()?;
    if !release.is_newer_than(&current) {
        println!("version {current} is the newest");
        return Ok(());
    }
    println!("Version {}\n\n{}\n", release.version, release.notes);
    if !args.has("--download") && !args.has("--yes") {
        println!("The server will be away for a few minutes while it is backed up and updated.");
        let answer = ask("Install it now? yes or no", Some("no"))?;
        ensure!(is_yes(&answer), "nothing was changed");
    }
    updater.download(offer)?;
    if args.has("--download") {
        println!("It is ready. Run auloractl update again, or install it from the app");
        return Ok(());
    }
    updater.install()?;
    if let Some(advice) = program::behind(folder) {
        println!("\n{advice}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(words: &[&str]) -> anyhow::Result<Args> {
        Args::parse(words.iter().map(|word| (*word).to_owned()))
    }

    #[test]
    fn an_option_that_means_nothing_stops_the_command() {
        for fits in [
            &[
                "install",
                "--yes",
                "--dry-run",
                "--set",
                "A=b",
                "--dir",
                "x",
            ][..],
            &["update", "--yes"],
            &["update", "--download"],
            &["rollback", "--restore-backup", "--force"],
            &["restore", "--undo", "--force"],
            &["restore", "--forget"],
            &["restore", "20261228T030000Z"],
            &["restore", "20261228T030000Z", "--replace", "--force"],
            &["backup", "fetch", "20261228T030000Z"],
            &[
                "backup",
                "fetch",
                "team.example.com-0123456789abcdef/20261228T030000Z",
            ],
            &["import", "x", "--verify", "--json"],
            &["import", "x", "--digest", "y", "--rehearsal"],
            &["key", "remove", "1", "--yes"],
        ] {
            parse(fits).unwrap().fit().unwrap();
        }
        for unfit in [
            &["update", "--yes", "--dry-run"][..],
            &["rollback", "--dry-run"],
            &["restore", "--forget", "--dry-run"],
            &["restore", "--undo", "--forget"],
            // Without the dashes these would delete at once, or work beside a running server.
            &["restore", "forget"],
            &["restore", "undo"],
            &["restore", "undo", "--replace"],
            &["restore", "20261228T030000", "--replace"],
            &["backup", "fetch", "pin"],
            &["backup", "fetch", "../../20261228T030000Z"],
            &["restore", "20261228T030000Z", "--force"],
            &["restore", "20261228T030000Z", "--undo"],
            &["import", "x", "--digest", "y", "--dry-run"],
            &["import", "x", "--digest", "y", "--accept-rejected", "1"],
            &["key", "remove", "1", "--dry-run"],
            &["backup", "--dry-run"],
            &["vault", "setup", "--yes"],
        ] {
            assert!(parse(unfit).unwrap().fit().is_err(), "{unfit:?}");
        }
    }

    #[test]
    fn an_empty_line_in_a_file_is_an_open_question_and_an_empty_option_is_an_answer() {
        let name = format!("auloractl-answers-{}", std::process::id());
        let file = std::env::temp_dir().join(name);
        std::fs::write(
            &file,
            "SMTP_USER=\nSMTP_PASSWORD=''\nOWNER_NAME=\nSMTP_HOST=mail\n",
        )
        .unwrap();
        let path = file.to_str().unwrap();
        let given = parse(&["install", "--answers", path, "--set", "OWNER_NAME="]).unwrap();
        let options = given.options().unwrap();
        std::fs::remove_file(&file).unwrap();
        assert_eq!(options.open, ["SMTP_USER", "SMTP_PASSWORD"]);
        assert_eq!(options.answers.names().count(), 4);
    }

    #[test]
    fn a_value_that_looks_like_an_option_stays_a_value() {
        let given = parse(&[
            "install",
            "--set",
            "SMTP_PASSWORD=--synthetic",
            "--set=TURN_SECRET=--yes",
            "--local-images",
            "--synthetic",
        ])
        .unwrap();
        let options = given.options().unwrap();
        assert_eq!(options.answers.get("SMTP_PASSWORD"), Some("--synthetic"));
        assert_eq!(options.answers.get("TURN_SECRET"), Some("--yes"));
        assert_eq!(options.local_images.as_deref(), Some("--synthetic"));
        assert!(!options.unattended);
        // These words go on to a program in a container, which would read an option.
        for command in [
            &["test-mail"][..],
            &["restore"],
            &["backup", "fetch"],
            &["import"],
        ] {
            for word in ["--synthetic", "-x", "-"] {
                assert!(parse(&[command, &[word]].concat()).is_err(), "{word}");
            }
        }
    }
}
