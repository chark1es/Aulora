//! M0e: a call between two real clients on a real LiveKit server, and what it
//! costs to run one. See the README.

mod bench;
mod control;
mod logging;
mod party;
mod smoke;
mod usage;

use std::{collections::HashMap, process::ExitCode, str::FromStr};

use bench::{Bench, Case, Rates, Seat};

const USAGE: &str = "\
aulora-m0e smoke [--path direct|relay] [--container NAME]
aulora-m0e turn
aulora-m0e bench --participants N --media audio|video --path direct|relay --seconds N
                 [--sfu-pid PID] [--sfu-cores N] [--interface NAME] --out DIR
                 [--call NAME --first N --here N]
aulora-m0e join --call NAME --name NAME --media audio|video --seconds N --out DIR
                [--devices real|synthetic] [--path direct|relay] [--index N] [--participants N]
aulora-m0e worksheet --out DIR --server-per-hour N --egress-per-gib N
                     [--ingress-per-gib N] [--currency NAME]
The server is LIVEKIT_URL with LIVEKIT_API_KEY and LIVEKIT_API_SECRET, and the relay
is TURN_URLS with TURN_USERNAME and TURN_CREDENTIAL.
M0E_LOG_FILE names a file for what the SDK logs.";

struct Options(HashMap<String, String>);

impl Options {
    fn parse(arguments: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut options = HashMap::new();
        let mut arguments = arguments.peekable();
        while let Some(name) = arguments.next() {
            let name = name
                .strip_prefix("--")
                .ok_or_else(|| format!("unexpected {name}"))?;
            let value = arguments
                .next()
                .ok_or_else(|| format!("--{name} needs a value"))?;
            options.insert(name.to_owned(), value);
        }
        Ok(Self(options))
    }

    fn text(&self, name: &str) -> Result<String, String> {
        self.0
            .get(name)
            .cloned()
            .ok_or_else(|| format!("--{name} is missing"))
    }

    fn get<T: FromStr>(&self, name: &str, fallback: Option<T>) -> Result<T, String> {
        match (self.0.get(name), fallback) {
            (Some(value), _) => value
                .parse()
                .map_err(|_| format!("--{name} can't be {value}")),
            (None, Some(fallback)) => Ok(fallback),
            (None, None) => Err(format!("--{name} is missing")),
        }
    }

    fn choice(&self, name: &str, no: &str, yes: &str) -> Result<bool, String> {
        match self.0.get(name).map_or(no, String::as_str) {
            value if value == yes => Ok(true),
            value if value == no => Ok(false),
            value => Err(format!("--{name} can't be {value}")),
        }
    }

    /// Whether the call goes through the relay, which then has to be named.
    fn relayed(&self) -> Result<bool, String> {
        let relayed = self.choice("path", "direct", "relay")?;
        if relayed && std::env::var_os("TURN_URLS").is_none() {
            return Err("--path relay needs TURN_URLS".into());
        }
        Ok(relayed)
    }

    fn case(&self) -> Result<Case, String> {
        Ok(Case {
            participants: self.get("participants", Some(2))?,
            video: self.choice("media", "audio", "video")?,
            relay: self.relayed()?,
            seconds: self.get("seconds", None)?,
        })
    }
}

async fn run() -> Result<(), String> {
    // Only the documented commands are accepted, for a test tool that its
    // operator starts.
    // nosemgrep: rust.lang.security.args.args
    let mut arguments = std::env::args().skip(1);
    let command = arguments.next().unwrap_or_default();
    let options = Options::parse(arguments)?;
    match command.as_str() {
        "smoke" => smoke::run(options.relayed()?, options.0.get("container").cloned()).await,
        "turn" => smoke::turn().await,
        "bench" => {
            let case = options.case()?;
            let first = options.get("first", Some(0))?;
            bench::run(Bench {
                call: options.0.get("call").cloned(),
                first,
                here: options.get("here", Some(case.participants.saturating_sub(first)))?,
                case,
                sfu_pid: options
                    .0
                    .contains_key("sfu-pid")
                    .then(|| options.get("sfu-pid", None))
                    .transpose()?,
                sfu_cores: options.get("sfu-cores", Some(1.0))?,
                interface: options.get("interface", Some("lo".into()))?,
                out: options.text("out")?.into(),
            })
            .await
        }
        "join" => {
            bench::join(Seat {
                call: options.text("call")?,
                name: options.text("name")?,
                index: options.get("index", Some(0))?,
                real_devices: options.choice("devices", "synthetic", "real")?,
                case: options.case()?,
                out: options.text("out")?.into(),
            })
            .await
        }
        "worksheet" => {
            let rates = Rates {
                currency: options.get("currency", Some("EUR".into()))?,
                server_per_hour: options.get("server-per-hour", None)?,
                egress_per_gib: options.get("egress-per-gib", None)?,
                ingress_per_gib: options.get("ingress-per-gib", Some(0.0))?,
            };
            let text = bench::worksheet(options.text("out")?.as_ref(), &rates)?;
            println!("{text}");
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let result = match logging::start() {
        Ok(()) => run().await,
        Err(error) => Err(error),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
