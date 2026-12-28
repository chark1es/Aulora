//! Puts a package in the place of the app. If anything goes wrong, the old one stays.
//!
//! All of them are here on every system, so that each compiles and their parts can be tested
//! wherever they work.
use crate::{Problem, Way};
use std::{
    ffi::OsStr,
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

/// What the app has to do now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Done {
    /// The new one is in its place. Start this, or what the system knows as the app.
    Restart(Option<PathBuf>),
    /// The installer waits until the app has ended, and starts the new one itself.
    Quit,
}

/// `file` has just been checked. `room` is a folder for whatever is needed on the way.
pub fn install(way: &Way, file: &Path, room: &Path) -> Result<Done, Problem> {
    match way {
        Way::AppImage(image) => {
            let image = image.canonicalize()?;
            replace_file(file, &image)?;
            Ok(Done::Restart(Some(image)))
        }
        Way::Deb => debian(file).map(|()| Done::Restart(None)),
        Way::Mac(app) => mac(file, app, room).map(|()| Done::Restart(None)),
        Way::Windows => {
            // The same as 1.x says to its installer. The last one takes arguments for the app.
            let installer = ["/P", "/UPDATE", "/R", "/ARGS"];
            Command::new(file).args(installer).spawn().map_err(failed)?;
            Ok(Done::Quit)
        }
    }
}

fn failed(error: io::Error) -> Problem {
    Problem::Failed(error.to_string())
}

/// In one step: there is always a whole file under that name, the old one or the new one. An
/// AppImage that runs goes on with the old one, which stays until it ends.
fn replace_file(file: &Path, target: &Path) -> io::Result<()> {
    let name = target.file_name().ok_or(ErrorKind::InvalidInput)?;
    let mut beside = OsStr::new(".").to_owned();
    beside.push(name);
    beside.push(".new");
    let beside = target.with_file_name(beside);
    let replaced = (|| {
        let rights = fs::metadata(target)?.permissions();
        fs::copy(file, &beside)?;
        let written = fs::OpenOptions::new().write(true).open(&beside)?;
        written.sync_all()?;
        drop(written);
        fs::set_permissions(&beside, rights)?;
        fs::rename(&beside, target)
    })();
    if replaced.is_err() {
        let _ = fs::remove_file(&beside);
    }
    replaced
}

/// The last line that a program said, for people.
fn said(output: &Output) -> String {
    let text = String::from_utf8_lossy(&output.stderr);
    let last = text.lines().rev().find(|line| !line.trim().is_empty());
    match last {
        Some(line) => line.trim().chars().take(200).collect(),
        None => output.status.to_string(),
    }
}

fn is_root() -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        fs::metadata("/proc/self").is_ok_and(|this| this.uid() == 0)
    }
    #[cfg(not(unix))]
    false
}

/// `dpkg` needs an administrator. The system asks for the password in a window of its own, so
/// that this app never sees one.
fn debian(file: &Path) -> Result<(), Problem> {
    let root = is_root();
    let mut command = Command::new(if root { "dpkg" } else { "pkexec" });
    if !root {
        command.arg("dpkg");
    }
    let output = command.arg("-i").arg(file).stdin(Stdio::null()).output();
    let output = match output {
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Err(Problem::Failed(
                "this system can’t ask for a password. Install the package by hand".into(),
            ));
        }
        output => output.map_err(failed)?,
    };
    match output.status.code() {
        Some(0) => Ok(()),
        // What `pkexec` says if somebody closes its window, or may not do this.
        Some(126 | 127) if !root => Err(Problem::Declined),
        _ => Err(Problem::Failed(said(&output))),
    }
}

/// `$1` is the new app, `$2` the place, and `$3` and `$4` names beside it.
const EXCHANGE: &str = r#"
set -e
owner=$(stat -f %u:%g "$2")
rm -rf "$3" "$4"
trap 'rm -rf "$3"' EXIT
ditto "$1" "$3"
chown -R "$owner" "$3"
mv "$2" "$4"
if ! mv "$3" "$2"; then mv "$4" "$2"; exit 1; fi
rm -rf "$4"
"#;
/// The same, after the system has asked for the password of an administrator.
const AS_ADMINISTRATOR: &str = r#"on run argv
set command to "/bin/sh -c"
repeat with one in argv
set command to command & " " & quoted form of (one as text)
end repeat
do shell script command with administrator privileges
end run"#;

fn mac(file: &Path, app: &Path, room: &Path) -> Result<(), Problem> {
    let new = room.join("unpacked");
    if new.exists() {
        fs::remove_dir_all(&new)?;
    }
    fs::create_dir_all(&new)?;
    let run = |command: &mut Command| -> Result<Output, Problem> {
        command.stdin(Stdio::null()).output().map_err(failed)
    };
    let must = |output: Output| -> Result<(), Problem> {
        if output.status.success() {
            Ok(())
        } else {
            Err(Problem::Failed(said(&output)))
        }
    };
    must(run(Command::new("/usr/bin/tar")
        .arg("-xzf")
        .arg(file)
        .arg("-C")
        .arg(&new))?)?;
    let inside = new.join("Aulora.app");
    // It is signed by us already. This says whether all of it arrived on this disk.
    must(run(Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(&inside))?)?;
    let folder = app
        .parent()
        .ok_or_else(|| Problem::Failed("it has no folder".into()))?;
    let beside = |name: &str| folder.join(format!(".Aulora-{name}-{}.app", std::process::id()));
    let paths = [inside, app.to_owned(), beside("new"), beside("old")];
    let first = run(Command::new("/bin/sh")
        .args(["-c", EXCHANGE, "sh"])
        .args(&paths))?;
    if !first.status.success() && is_locked(folder, app) {
        let second = run(Command::new("/usr/bin/osascript")
            .args(["-e", AS_ADMINISTRATOR, EXCHANGE, "sh"])
            .args(&paths))?;
        // Somebody pressed Cancel.
        if String::from_utf8_lossy(&second.stderr).contains("-128") {
            return Err(Problem::Declined);
        }
        must(second)?;
    } else {
        must(first)?;
    }
    let _ = fs::remove_dir_all(&new);
    Ok(())
}

/// Whether only an administrator may write there.
fn is_locked(folder: &Path, app: &Path) -> bool {
    [folder, app].into_iter().any(|place| {
        let trial = place.join(format!(".aulora-{}", std::process::id()));
        let written = fs::write(&trial, "");
        let _ = fs::remove_file(&trial);
        written.is_err_and(|error| error.kind() == ErrorKind::PermissionDenied)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_replaced_in_one_step_and_keeps_its_name_and_rights() {
        let room = crate::room::Room::new("replace");
        let (new, old) = (room.0.join("new"), room.0.join("Aulora_1.9.2.AppImage"));
        fs::write(&new, "new").unwrap();
        fs::write(&old, "old").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&old, fs::Permissions::from_mode(0o750)).unwrap();
        }
        replace_file(&new, &old).unwrap();
        assert_eq!(fs::read_to_string(&old).unwrap(), "new");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&old).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o750);
        }
        // Without the new file nothing changes, and nothing is left beside it.
        fs::remove_file(&new).unwrap();
        assert!(replace_file(&new, &old).is_err());
        assert_eq!(fs::read_to_string(&old).unwrap(), "new");
        assert_eq!(fs::read_dir(&room.0).unwrap().count(), 1);
    }
}
