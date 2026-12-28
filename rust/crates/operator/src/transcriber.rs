//! The transcriber: an optional program that turns the voices of a call into
//! text. Which program that is, only the Compose files know.
use crate::{
    env_file::EnvFile,
    host::{Folder, Machine, download},
    install, release, settings,
    update::Updater,
    vault::{add_profile, remove_profile},
};
use anyhow::ensure;

const PROFILE: &str = "transcriber";
/// Server and program share it. A server that has none offers no transcripts.
const TOKEN: &str = "TRANSCRIBER_TOKEN";
const URL: &str = "TRANSCRIBER_URL";
const CPUS: &str = "TRANSCRIBER_CPUS";
const GIB: u64 = 1024 * 1024 * 1024;

pub fn is_on(env: &EnvFile) -> bool {
    let profiles = env.get("COMPOSE_PROFILES").unwrap_or_default();
    profiles.split(',').any(|name| name.trim() == PROFILE)
}

/// Writes down that the bundled program runs.
pub fn add(machine: &dyn Machine, env: &mut EnvFile) -> anyhow::Result<()> {
    let own = settings::find(URL).map(|setting| setting.default);
    ensure!(
        env.get(URL).is_none_or(|url| Some(url) == own),
        "{URL} leads to a transcriber of your own. Remove it from .env to use the bundled one"
    );
    let facts = ["info", "--format", "{{.NCPU}} {{.MemTotal}}"];
    let facts = machine.docker(&facts, None)?;
    let mut facts = facts.split(' ').map(|text| text.parse::<u64>().ok());
    // Docker starts nothing that may use more processors than there are.
    if facts.next().flatten() == Some(1) && env.get(CPUS).is_none() {
        env.set(CPUS, "1");
    }
    if facts.next().flatten().is_some_and(|bytes| bytes < 4 * GIB) {
        machine.say(
            "warning: this machine has less than 4 GB of memory, and the transcriber's model takes \
             up to 1.5 GB of it",
        );
    }
    if env.get(TOKEN).is_none() {
        env.set(TOKEN, &install::password()?);
    }
    add_profile(env, PROFILE);
    Ok(())
}

/// Starts it. The caller holds the lock.
pub fn on(machine: &dyn Machine, folder: &Folder) -> anyhow::Result<()> {
    let mut env = folder.load()?;
    let updater = ready(machine, folder)?;
    add(machine, &mut env)?;
    machine.say("Downloading the transcriber");
    fetch(machine, &env, "speech", PROFILE)?;
    env.save(&folder.env())?;
    // The server starts again too, because it gets the token.
    let started = machine.show(&["compose", "up", "-d"]);
    started.map_err(|e| updater.explained(e))?;
    updater.gate()?;
    machine.say(
        "The transcriber runs. An owner now turns transcripts on in the app, and downloads the \
         model there. It has about 650 MB",
    );
    Ok(())
}

/// Stops it. Transcripts stay readable, and so does the model for another time.
pub fn off(machine: &dyn Machine, folder: &Folder) -> anyhow::Result<()> {
    let mut env = folder.load()?;
    let updater = ready(machine, folder)?;
    ensure!(is_on(&env), "the bundled transcriber isn't on");
    remove_profile(&mut env, PROFILE);
    env.set(TOKEN, "");
    env.save(&folder.env())?;
    let remove = [
        "compose",
        "--profile",
        PROFILE,
        "rm",
        "--stop",
        "--force",
        PROFILE,
    ];
    machine.docker(&remove, None)?;
    machine.docker(&["compose", "up", "-d", "server"], None)?;
    updater.gate()?;
    machine.say(
        "The transcriber is off, and transcripts can still be read. Its model stays in the volume \
         `transcriber`",
    );
    Ok(())
}

/// Fetches the image of an optional service. One that somebody built or brought here is nowhere
/// else.
pub(crate) fn fetch(
    machine: &dyn Machine,
    env: &EnvFile,
    image: &str,
    profile: &str,
) -> anyhow::Result<()> {
    let own = env.get(&release::variable(image));
    if own.is_some_and(|own| !own.contains("@sha256:")) {
        return Ok(());
    }
    let pull = ["compose", "--profile", profile, "pull", "--quiet", profile];
    download(machine, &pull)
}

/// Not in the middle of an update, which replaces the Compose file.
pub(crate) fn ready<'a>(
    machine: &'a dyn Machine,
    folder: &'a Folder,
) -> anyhow::Result<Updater<'a>> {
    let updater = Updater {
        machine,
        folder,
        progress: &|_| {},
    };
    updater.undisturbed()?;
    Ok(updater)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::fake::{Fake, Temporary};

    fn place(values: &[(&str, &str)]) -> Temporary {
        let place = Temporary::create();
        let mut env = EnvFile::default();
        env.set("COMPOSE_PROFILES", "calls");
        for (name, value) in values {
            env.set(name, value);
        }
        env.save(&place.0.env()).unwrap();
        std::fs::write(place.0.compose(), "").unwrap();
        place
    }

    fn machine(facts: &'static str) -> Fake {
        Fake::new(move |call| {
            let asked = call.starts_with("info");
            Ok(if asked { facts } else { "" }.into())
        })
    }

    #[test]
    fn on_and_off_again() {
        let (place, fake) = (place(&[]), machine("8 16000000000"));
        on(&fake, &place.0).unwrap();
        let env = place.0.load().unwrap();
        assert_eq!(env.get("COMPOSE_PROFILES"), Some("calls,transcriber"));
        assert_eq!(env.get(CPUS), None);
        let token = env.get(TOKEN).unwrap().to_owned();
        assert!(token.len() >= 43);
        assert!(!fake.said.borrow().join("\n").contains(&token));
        assert!(fake.position("pull") < fake.position("compose up -d"));
        // Once more changes nothing.
        on(&fake, &place.0).unwrap();
        assert_eq!(place.0.load().unwrap(), env);

        off(&fake, &place.0).unwrap();
        let env = place.0.load().unwrap();
        assert_eq!(env.get("COMPOSE_PROFILES"), Some("calls"));
        assert_eq!(env.get(TOKEN), None);
        assert_eq!(fake.count("rm --stop --force transcriber"), 1);
        assert_eq!(fake.count("volume"), 0, "the model stays");
        assert!(off(&fake, &place.0).is_err());
    }

    #[test]
    fn an_image_that_was_built_here_isn_t_downloaded() {
        let place = place(&[("AULORA_SPEECH_IMAGE", "aulora-speech:trial")]);
        let fake = machine("8 16000000000");
        on(&fake, &place.0).unwrap();
        assert_eq!(fake.count("pull"), 0);
        assert_eq!(fake.count("compose up -d"), 1);
    }

    #[test]
    fn a_failed_download_changes_nothing() {
        let place = place(&[]);
        let fake = Fake::new(|call| {
            ensure!(!call.contains("pull"), "no network");
            Ok(String::new())
        });
        let before = place.0.load().unwrap();
        assert!(on(&fake, &place.0).is_err());
        assert_eq!(place.0.load().unwrap(), before);
        assert_eq!(fake.count("up -d"), 0);
    }

    #[test]
    fn it_fits_the_machine_and_leaves_another_transcriber_alone() {
        let (small, fake) = (place(&[]), machine("1 2000000000"));
        on(&fake, &small.0).unwrap();
        assert_eq!(small.0.load().unwrap().get(CPUS), Some("1"));
        assert!(fake.said.borrow().join("\n").contains("less than 4 GB"));
        let own = place(&[(URL, "http://speech.example:8787")]);
        assert!(on(&fake, &own.0).is_err());
        assert_eq!(own.0.load().unwrap().get(TOKEN), None);
    }
}
