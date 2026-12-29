//! Tries the whole exchange with real packages on this computer: asks a feed, loads what it
//! names, checks the signature and puts it in the place of an app that is here already.
//!
//! ```text
//! exchange <feed> <key> <version that is here> appimage <file>
//! exchange <feed> <key> <version that is here> mac <Aulora.app>
//! exchange <feed> <key> <version that is here> deb|windows
//! ```
//!
//! It ends with 0 if the new one is in its place, with 3 if there is none, and with 1 if it
//! was refused. Only a build for a trial has this: it takes a feed without TLS from 127.0.0.1.
//!
//! With the name of a step in `AULORA_TRIAL_STOP` it ends right there with 9, as if the power
//! went out: `copied`, `written` or `exchanged`.
use aulora_client_update::{Problem, Setup, Version, Way, Web, exchange_only};
use rustls::{ClientConfig, RootCertStore};
use std::process::ExitCode;

fn usage() -> ! {
    eprintln!("exchange <feed> <key> <version> appimage|mac <path>, or deb|windows");
    std::process::exit(2)
}

async fn run(setup: Setup, web: Web) -> Result<bool, Problem> {
    let Some(offer) = setup.ask(&web).await? else {
        return Ok(false);
    };
    println!("found {}", offer.version);
    let moved = |far: Option<u8>| {
        if let Some(far) = far.filter(|far| far.is_multiple_of(25)) {
            println!("{far} %");
        }
    };
    setup.load(&web, &offer, moved).await?;
    println!("the signature is good");
    println!("{:?}", setup.install(&offer)?);
    Ok(true)
}

fn main() -> ExitCode {
    // As the app does.
    if let Some(worked) = exchange_only() {
        return ExitCode::from(u8::from(!worked));
    }
    let given: Vec<String> = std::env::args().skip(1).collect();
    let given: Vec<&str> = given.iter().map(String::as_str).collect();
    let (feed, key, version, way) = match given[..] {
        [feed, key, version, "appimage", file] => (feed, key, version, Way::AppImage(file.into())),
        [feed, key, version, "mac", app] => (feed, key, version, Way::Mac(app.into())),
        [feed, key, version, "deb"] => (feed, key, version, Way::Deb),
        [feed, key, version, "windows"] => (feed, key, version, Way::Windows),
        _ => usage(),
    };
    let Ok(version) = Version::parse(version) else {
        usage()
    };
    let room = std::env::temp_dir().join(format!("aulora-exchange-{}", std::process::id()));
    let setup = Setup {
        version,
        way,
        feed: feed.into(),
        key: key.into(),
        room,
    };
    // It trusts nobody, because it only speaks to this computer.
    let tls = ClientConfig::builder()
        .with_root_certificates(RootCertStore::empty())
        .with_no_client_auth();
    let web = Web::new(tls, "exchange").expect("a client");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    match runtime.block_on(run(setup, web)) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(3),
        Err(problem) => {
            eprintln!("{problem}");
            ExitCode::FAILURE
        }
    }
}
