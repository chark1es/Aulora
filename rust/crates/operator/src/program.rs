//! `auloractl` itself. An update brings new images and leaves this program as it is, so it says
//! when it has become older than the server.
use crate::host::Folder;
use semver::Version;
use std::path::Path;

/// The version of this build. None for one that no release made.
pub fn version() -> Option<&'static str> {
    option_env!("AULORA_VERSION")
}

/// What to do if this program is older than the server that it looks after.
pub fn behind(folder: &Folder) -> Option<String> {
    let env = folder.load().ok()?;
    let place = std::path::absolute(folder.path());
    let place = place.as_deref().unwrap_or(folder.path());
    advice(version()?, env.get("AULORA_VERSION")?, place, cfg!(windows))
}

fn advice(own: &str, server: &str, folder: &Path, windows: bool) -> Option<String> {
    let is_older = Version::parse(own).ok()? < Version::parse(server).ok()?;
    let page = format!("https://github.com/chark1es/Aulora/releases/tag/aulora-{server}");
    let folder = folder.display();
    let command = if windows {
        format!("pwsh ./install.ps1 --dir \"{folder}\"")
    } else {
        format!("sh install.sh --dir \"{folder}\"")
    };
    is_older.then(|| {
        format!(
            "auloractl on this machine is still version {own}, and the server is {server}. An \
             update doesn't replace auloractl, so repairs in it aren't here yet. Take the \
             installer from {page} and run: {command}. It keeps every setting and all data"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_older_program_says_what_to_do() {
        let folder = Path::new("/srv/team one/aulora");
        let said = |own: &str, server: &str| advice(own, server, folder, false);
        let text = said("2.0.0", "2.1.0-rc.1").unwrap();
        for part in [
            "still version 2.0.0",
            "/releases/tag/aulora-2.1.0-rc.1",
            "sh install.sh --dir \"/srv/team one/aulora\"",
        ] {
            assert!(text.contains(part), "{text}");
        }
        let windows = advice("2.0.0", "2.1.0", folder, true).unwrap();
        assert!(windows.contains("install.ps1") && !windows.contains("install.sh"));
        for (own, server) in [("2.1.0", "2.1.0"), ("2.2.0", "2.1.0"), ("2.0.0", "unknown")] {
            assert_eq!(said(own, server), None, "{own} {server}");
        }
    }
}
