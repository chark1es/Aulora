//! Puts a package in the place of the app. If anything goes wrong, the old one stays. At every
//! moment there is an app that starts: the old one, or a new one that has been checked. So each
//! new one is put together beside the old one, waits until the disk has it, and takes its
//! place in one step. On Windows our installer does that, and `dpkg` does it with each file.
//!
//! All of them are here on every system, so that each compiles and their parts can be tested
//! wherever they work.
use crate::{Problem, Way, sign};
use std::{
    ffi::OsString,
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

/// `file` has just been checked with `signature`, and `digest` is what [`check`](crate::check) said
/// of it. `room` is a folder for whatever is needed on the way.
pub fn install(
    way: &Way,
    file: &Path,
    digest: &str,
    signature: &str,
    room: &Path,
) -> Result<Done, Problem> {
    match way {
        Way::AppImage(image) => {
            let image = image.canonicalize()?;
            replace_file(file, &image)?;
            Ok(Done::Restart(Some(image)))
        }
        Way::Deb => debian(file, digest, signature).map(|()| Done::Restart(None)),
        Way::Mac(app) => mac(file, digest, app, room).map(|()| Done::Restart(None)),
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

/// Only a trial ends here, as if the power went out. The step has just been done.
fn passed(step: &str) {
    if cfg!(feature = "trial") && std::env::var("AULORA_TRIAL_STOP").is_ok_and(|at| at == step) {
        std::process::exit(9);
    }
}

/// How the name of a new one begins that isn't in its place yet. The number of the program
/// that makes it follows, and the name that it gets.
const BESIDE: &str = ".aulora-new-";

/// Where to put a new one together: beside the old one, because only there it can take its
/// place in one step. What earlier updates left there goes, if they were interrupted.
fn beside(target: &Path) -> io::Result<PathBuf> {
    let name = target.file_name().ok_or(ErrorKind::InvalidInput)?;
    let folder = target.parent().ok_or(ErrorKind::InvalidInput)?;
    for entry in fs::read_dir(folder)?.flatten() {
        let left = entry.file_name();
        let left = left.to_string_lossy();
        let maker = left
            .strip_prefix(BESIDE)
            .and_then(|rest| rest.split_once('-'))
            .filter(|(_, of)| *of == name.to_string_lossy())
            .and_then(|(maker, _)| maker.parse().ok());
        if maker.is_some_and(|maker| !is_running(maker)) {
            remove(&entry.path());
        }
    }
    let mut new = OsString::from(format!("{BESIDE}{}-", std::process::id()));
    new.push(name);
    Ok(folder.join(new))
}

/// Of a file or a folder, if it is there.
fn remove(path: &Path) {
    let folder = fs::symlink_metadata(path).is_ok_and(|it| it.is_dir());
    let _ = if folder {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn is_running(process: i32) -> bool {
    use rustix::{
        io::Errno,
        process::{Pid, test_kill_process},
    };
    let process = Some(process).filter(|it| *it > 0).and_then(Pid::from_raw);
    // One of somebody else runs too, although nobody may send it anything.
    process.is_some_and(|it| test_kill_process(it) != Err(Errno::SRCH))
}
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn is_running(_: i32) -> bool {
    true
}

/// Lets two names change places. At every moment there is a whole one under both.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn swap(one: &Path, other: &Path) -> Result<(), Problem> {
    use rustix::{
        fs::{CWD, RenameFlags, renameat_with},
        io::Errno,
    };
    let swapped = renameat_with(CWD, one, CWD, other, RenameFlags::EXCHANGE);
    swapped.map_err(|error| match error {
        // Only old kinds of disks for a Mac, and those of other systems.
        Errno::NOTSUP | Errno::INVAL => Problem::Failed(
            "this disk can’t exchange the app in one step. Install the new version by hand".into(),
        ),
        error => io::Error::from(error).into(),
    })
}
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn swap(_: &Path, _: &Path) -> Result<(), Problem> {
    Err(Problem::Failed("this system can’t do that".into()))
}

/// Waits until all of it is on the disk. Otherwise the new name could be there after a power
/// cut, and what is in it not.
fn settle(path: &Path) -> io::Result<()> {
    let kind = fs::symlink_metadata(path)?.file_type();
    if kind.is_dir() {
        for entry in fs::read_dir(path)? {
            settle(&entry?.path())?;
        }
        // Not every disk can do that with a folder.
        let _ = fs::File::open(path).and_then(|folder| folder.sync_all());
    } else if kind.is_file() {
        fs::File::open(path)?.sync_all()?;
    }
    Ok(())
}

/// In one step: there is always a whole file under that name, the old one or the new one. An
/// AppImage that runs goes on with the old one, which stays until it ends.
fn replace_file(file: &Path, target: &Path) -> io::Result<()> {
    let beside = beside(target)?;
    let replaced = (|| -> io::Result<()> {
        let rights = fs::metadata(target)?.permissions();
        fs::copy(file, &beside)?;
        passed("copied");
        let written = fs::OpenOptions::new().write(true).open(&beside)?;
        written.sync_all()?;
        drop(written);
        fs::set_permissions(&beside, rights)?;
        passed("written");
        fs::rename(&beside, target)?;
        passed("exchanged");
        Ok(())
    })();
    if replaced.is_err() {
        remove(&beside);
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

/// What the shell of an administrator says if it got something else than we have checked.
const ANOTHER: &str = "this isn't the update that was checked";
/// The tools that say the SHA-256 of what they read, with the digest first.
const DIGEST: &str = "sha256sum";
const DIGEST_OF_MAC: &str = "/usr/bin/openssl dgst -sha256 -r";

/// What the shell of an administrator does with a package. The package lies in a folder of the
/// person, and nobody knows how long the system waits for the password. Meanwhile any program
/// of theirs could put another file there. So the administrator makes a copy that nobody else
/// can change, and uses only that, and only if it has the digest of what we have checked.
///
/// `$1` is the package, `$2` its digest, and what follows is for `then`, which finds the copy
/// in `$safe/update.deb`, whatever it is. `/var/tmp` is on the disk, and has room for it.
fn as_administrator(digest: &str, then: &str) -> String {
    format!(
        r#"set -e
safe=$(mktemp -d /var/tmp/aulora.XXXXXXXXXX)
trap 'rm -rf "$safe"' EXIT
cp "$1" "$safe/update.deb"
if [ "$({digest} < "$safe/update.deb" | cut -c1-64)" != "$2" ]; then
echo "{ANOTHER}" >&2
exit 1
fi
{then}"#
    )
}

/// Whether the script above or our helper has refused the package. Then it goes, as a forged one
/// does.
fn is_another(output: &Output, file: &Path) -> bool {
    let another = String::from_utf8_lossy(&output.stderr).contains(ANOTHER);
    if another {
        remove(file);
    }
    another
}

/// Only in a trial, another program changes the package while the system asks for a password.
fn wait_for_password(file: &Path) {
    if cfg!(feature = "trial")
        && let Some(other) = std::env::var_os("AULORA_TRIAL_SWAP")
    {
        let _ = fs::copy(other, file);
    }
}

/// Our own program for the administrator, which the `.deb` brings along: `install-update.sh` in
/// the packaging of the desktop. The system knows it by name, so its question names Aulora.
const HELPER: &str = "/usr/lib/aulora/install-update";

/// `dpkg` needs an administrator. The system asks for the password in a window of its own, so
/// that this app never sees one.
fn debian(file: &Path, digest: &str, signature: &str) -> Result<(), Problem> {
    let root = is_root();
    // It can be missing after an update that was interrupted, and that has to be repaired. Then
    // the system asks whether a shell may run.
    let helped = Path::new(HELPER).is_file();
    let program = if helped { HELPER } else { "/bin/sh" };
    let mut command = if root {
        Command::new(program)
    } else {
        let mut command = Command::new("pkexec");
        command.arg(program);
        command
    };
    if helped {
        command.arg(file).args([digest, signature]);
    } else {
        let script = as_administrator(DIGEST, r#"dpkg -i "$safe/update.deb""#);
        command.args(["-c", script.as_str(), "sh"]);
        command.arg(file).arg(digest);
    }
    wait_for_password(file);
    let output = command.stdin(Stdio::null()).output();
    let output = match output {
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Err(Problem::Failed(
                "this system can’t ask for a password. Install the package by hand".into(),
            ));
        }
        output => output.map_err(failed)?,
    };
    if is_another(&output, file) {
        return Err(Problem::Forged);
    }
    match output.status.code() {
        Some(0) => Ok(()),
        // What `pkexec` says if somebody closes its window, or may not do this.
        Some(126 | 127) if !root => Err(Problem::Declined),
        _ => {
            let asked = asked_for(file).unwrap_or_default();
            let packages = lacking(&asked, is_installed, is_offered);
            Err(if packages.is_empty() {
                Problem::Failed(said(&output))
            } else {
                Problem::Lacks { packages }
            })
        }
    }
}

/// What the package has to find on the system before it is unpacked.
fn asked_for(file: &Path) -> Option<String> {
    let mut command = Command::new("dpkg-deb");
    let output = command.arg("-f").arg(file).arg("Pre-Depends").output();
    let output = output.ok().filter(|output| output.status.success())?;
    String::from_utf8(output.stdout).ok()
}

fn is_installed(package: &str) -> bool {
    let mut command = Command::new("dpkg-query");
    let output = command.args(["-W", "-f", "${db:Status-Status}", package]);
    // Twice if it is there for two processors.
    output
        .stdin(Stdio::null())
        .output()
        .is_ok_and(|output| output.stdout.starts_with(b"installed"))
}

/// Whether `apt` can fetch a package of this name. A name that only stands for others has no
/// text of its own, and `apt install` refuses it.
fn is_offered(package: &str) -> bool {
    let mut command = Command::new("apt-cache");
    let output = command.args(["show", "--no-all-versions", package]);
    output
        .stdin(Stdio::null())
        .output()
        .is_ok_and(|output| !output.stdout.is_empty())
}

/// All that isn't there at once, and not only what `dpkg` stumbled over first. Of several names for
/// the same it takes the one that this system offers. If it offers none, it takes the last, which
/// is the oldest and has no ending that says nothing.
fn lacking(
    asked: &str,
    is_installed: impl Fn(&str) -> bool,
    is_offered: impl Fn(&str) -> bool,
) -> Vec<String> {
    let name = |one: &str| {
        let name = one.split(['(', ':']).next().unwrap_or_default().trim();
        // Somebody will type these into a terminal, so nothing else than a name gets there.
        let is_name = name.starts_with(|c: char| c.is_ascii_alphanumeric())
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b));
        is_name.then(|| name.to_owned())
    };
    let mut lacking = vec![];
    for each in asked.split(',') {
        let names: Vec<String> = each.split('|').filter_map(name).collect();
        if !names.iter().any(|name| is_installed(name)) {
            let offered = names.iter().find(|name| is_offered(name));
            lacking.extend(offered.or(names.last()).cloned());
        }
    }
    lacking
}

/// Runs one of the system's own tools.
fn tool(command: &mut Command) -> Result<(), Problem> {
    let output = command.stdin(Stdio::null()).output().map_err(failed)?;
    if output.status.success() {
        Ok(())
    } else {
        Err(Problem::Failed(said(&output)))
    }
}

/// Whether all of an app is there. It is signed by us, and its package was checked already.
fn whole(app: &Path) -> Result<(), Problem> {
    tool(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(app),
    )
}

/// Puts the bundle `new` in the place of `app`. Until the one step that exchanges them, the
/// old one is untouched. After it, the new one has been checked in full.
fn replace_app(new: &Path, app: &Path) -> Result<(), Problem> {
    let beside = beside(app)?;
    let replaced = (|| -> Result<(), Problem> {
        tool(Command::new("/usr/bin/ditto").arg(new).arg(&beside))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            let old = fs::metadata(app)?;
            let owner = format!("{}:{}", old.uid(), old.gid());
            tool(
                Command::new("/usr/sbin/chown")
                    .args(["-R", owner.as_str()])
                    .arg(&beside),
            )?;
        }
        passed("copied");
        whole(&beside)?;
        settle(&beside)?;
        passed("written");
        swap(&beside, app)?;
        passed("exchanged");
        Ok(())
    })();
    // The old one now, or what there is of the new one if it failed.
    remove(&beside);
    replaced
}

/// How our own program is called to exchange the app and nothing else. The app that is installed
/// calls the one in the package like this, so older versions rely on it: it has to stay.
const EXCHANGE_ONLY: &str = "--exchange-app";
/// How our helper for Debian asks whether a package is from us. Both come in the same package, and
/// `dpkg` replaces the program first, so the program has to know this for as long as one of them
/// does.
const CHECK_ONLY: &str = "--check-package";
/// Runs what it is given, after the system has asked for the password of an administrator.
const AS_ADMINISTRATOR: &str = r#"on run argv
set command to "exec"
repeat with one in argv
set command to command & " " & quoted form of (one as text)
end repeat
do shell script command with prompt "Aulora wants to install its update." with administrator privileges
end run"#;

/// Whether this package is the one for Debian, of the version that its signature names.
fn check_package(file: &Path, signature: &str, key: &str) -> Result<(), Problem> {
    let version = sign::claimed(signature)?;
    let name = Way::Deb.package(&version);
    sign::check(fs::File::open(file)?, signature, &version, &name, key).map(|_| ())
}

/// Call it first of all. While an administrator installs an update, this program is started once
/// more for a single step of that. It gives back whether the step worked, and nothing if this is
/// an ordinary start. Whoever calls it by hand can do no more than they may do anyway.
///
/// - If only an administrator may write to the folder of a Mac app, it is the program of the new
///   version, because none of the system's own tools can let two apps change places.
/// - On Debian our helper asks whether we have signed a package.
pub fn only_a_step() -> Option<bool> {
    // nosemgrep: rust.lang.security.args-os.args-os
    let given: Vec<OsString> = std::env::args_os().skip(1).collect();
    let (step, given) = given.split_first()?;
    let done = match (step.to_str()?, given) {
        (EXCHANGE_ONLY, [new, app]) => replace_app(Path::new(new), Path::new(app)),
        (CHECK_ONLY, [file, signature, key]) => check_package(
            Path::new(file),
            &signature.to_string_lossy(),
            &key.to_string_lossy(),
        ),
        (EXCHANGE_ONLY | CHECK_ONLY, _) => return Some(false),
        _ => return None,
    };
    if let Err(problem) = &done {
        // The app that waits for this puts it into a sentence.
        match problem {
            Problem::Failed(why) | Problem::Unwritable(why) => eprintln!("{why}"),
            other => eprintln!("{other}"),
        }
    }
    Some(done.is_ok())
}

fn mac(file: &Path, digest: &str, app: &Path, room: &Path) -> Result<(), Problem> {
    let unpacked = room.join("unpacked");
    if unpacked.exists() {
        fs::remove_dir_all(&unpacked)?;
    }
    fs::create_dir_all(&unpacked)?;
    tool(
        Command::new("/usr/bin/tar")
            .arg("-xzf")
            .arg(file)
            .arg("-C")
            .arg(&unpacked),
    )?;
    let new = unpacked.join("Aulora.app");
    // Before anybody is asked for a password.
    whole(&new)?;
    let folder = app
        .parent()
        .ok_or_else(|| Problem::Failed("it has no folder".into()))?;
    match replace_app(&new, app) {
        Err(_) if is_locked(folder, app) => replace_as_administrator(file, digest, app)?,
        replaced => replaced?,
    }
    let _ = fs::remove_dir_all(&unpacked);
    Ok(())
}

/// It unpacks the package once more, out of the administrator's own copy. What we have unpacked is
/// in a folder of the person, and so is maybe the app that runs.
fn replace_as_administrator(file: &Path, digest: &str, app: &Path) -> Result<(), Problem> {
    let then = format!(
        r#"tar -xzf "$safe/update.deb" -C "$safe"
"$safe/Aulora.app/Contents/MacOS/aulora-desktop" {EXCHANGE_ONLY} "$safe/Aulora.app" "$3""#
    );
    let script = as_administrator(DIGEST_OF_MAC, &then);
    // In a trial nobody can enter a password.
    let mut command = if cfg!(feature = "trial") {
        Command::new("sudo")
    } else {
        let mut command = Command::new("/usr/bin/osascript");
        command.args(["-e", AS_ADMINISTRATOR]);
        command
    };
    command.args(["/bin/sh", "-c", script.as_str(), "sh"]);
    wait_for_password(file);
    let output = command
        .arg(file)
        .arg(digest)
        .arg(app)
        .stdin(Stdio::null())
        .output()
        .map_err(failed)?;
    if is_another(&output, file) {
        return Err(Problem::Forged);
    }
    if output.status.success() {
        Ok(())
    } else if String::from_utf8_lossy(&output.stderr).contains("-128") {
        // Somebody pressed Cancel.
        Err(Problem::Declined)
    } else {
        Err(Problem::Failed(said(&output)))
    }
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
    fn an_update_that_the_system_refuses_says_what_to_install() {
        let asked = "libc6 (>= 2.35), libgcc-s1, libasound2t64 | libasound2, libpulse0, \
                     libglib2.0-0t64 | libglib2.0-0\n";
        // An older system, whose GLib still has its old name.
        let here = ["libc6", "libgcc-s1", "libglib2.0-0"];
        let old = lacking(
            asked,
            |name| here.contains(&name),
            |name| !name.contains("t64"),
        );
        assert_eq!(old, ["libasound2", "libpulse0"]);
        // A newer one, where the old name only stands for another package.
        let new = lacking(
            asked,
            |name| here.contains(&name),
            |name| name != "libasound2",
        );
        assert_eq!(new, ["libasound2t64", "libpulse0"]);
        // One that has never asked what there is.
        let unknown = lacking(asked, |name| here.contains(&name), |_| false);
        assert_eq!(unknown, ["libasound2", "libpulse0"]);
        assert!(lacking(asked, |_| true, |_| true).is_empty());
        assert!(lacking("", |_| false, |_| true).is_empty());
        let words = Problem::Lacks { packages: old }.to_string();
        assert!(words.contains("needs libasound2, libpulse0 from your system"));
        assert!(words.ends_with(": sudo apt install libasound2 libpulse0"));
    }

    #[test]
    fn the_helper_and_the_question_of_the_system_fit_together() {
        let helper = include_str!("../../../apps/desktop/packaging/install-update.sh");
        assert!(helper.contains(ANOTHER));
        assert!(helper.contains(&format!("/usr/bin/aulora-desktop {CHECK_ONLY} ")));
        let key = include_str!("../../../apps/desktop/packaging/update-key");
        assert_eq!(key.trim_end(), crate::KEY);
        let policy = include_str!("../../../apps/desktop/packaging/dev.spwnd.aulora.policy");
        assert!(policy.contains(&format!("policykit.exec.path\">{HELPER}</annotate>")));
        // The password of an administrator, each time.
        let allows = policy.lines().filter(|line| line.contains("<allow_"));
        let allows: Vec<bool> = allows.map(|it| it.contains(">auth_admin</")).collect();
        assert_eq!(allows, [true; 3]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_question_of_a_mac_is_a_script_that_it_understands() {
        let room = crate::room::Room::new("question");
        let made = Command::new("/usr/bin/osacompile")
            .args(["-e", AS_ADMINISTRATOR, "-o"])
            .arg(room.0.join("question.scpt"))
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }

    #[test]
    fn only_names_of_packages_get_into_a_command() {
        let asked = "a; reboot, $(reboot), -o, `b`, good-1.0+x (>= 1), c\nd, /tmp/e.deb | f";
        let packages = lacking(asked, |_| false, |_| false);
        assert_eq!(packages, ["good-1.0+x", "f"]);
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn an_administrator_uses_only_what_was_checked() {
        use sha2::{Digest as _, Sha256};
        let room = crate::room::Room::new("administrator");
        let file = room.0.join("update");
        fs::write(&file, "checked").unwrap();
        let digest = format!("{:x}", Sha256::digest("checked"));
        let tool = if cfg!(target_os = "macos") {
            DIGEST_OF_MAC
        } else {
            DIGEST
        };
        // This says what it would have used, and where that was.
        let script = as_administrator(tool, r#"cat "$safe/update.deb"; echo " $safe $3""#);
        let run = || {
            let mut command = Command::new("/bin/sh");
            command.args(["-c", script.as_str(), "sh"]).arg(&file);
            command.args([digest.as_str(), "more"]).output().unwrap()
        };
        let good = run();
        assert!(good.status.success(), "{good:?}");
        assert!(!is_another(&good, &file));
        let words = String::from_utf8_lossy(&good.stdout);
        let words: Vec<&str> = words.split_whitespace().collect();
        assert_eq!((words.len(), words[0], words[2]), (3, "checked", "more"));
        assert!(!Path::new(words[1]).exists(), "its copy is still there");
        // Another program was faster than the password.
        fs::write(&file, "swapped").unwrap();
        let bad = run();
        assert!(!bad.status.success() && bad.stdout.is_empty(), "{bad:?}");
        assert!(is_another(&bad, &file) && !file.exists());
    }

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

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn only_what_an_interrupted_update_left_is_cleared_away() {
        let room = crate::room::Room::new("left");
        let app = room.0.join("Aulora.app");
        let own = std::process::id();
        // No system gives a program so high a number.
        let gone = i32::MAX;
        let names = [
            format!(".aulora-new-{gone}-Aulora.app"),
            format!(".aulora-new-{own}-Aulora.app"),
            format!(".aulora-new-{gone}-Other.app"),
            ".aulora-new-x-Aulora.app".into(),
            "Aulora.app".into(),
        ];
        for name in &names {
            fs::create_dir_all(room.0.join(name).join("Contents")).unwrap();
        }
        let new = beside(&app).unwrap();
        assert_eq!(new, room.0.join(&names[1]));
        let there = |name: &String| room.0.join(name).exists();
        assert!(!there(&names[0]));
        assert!(names[1..].iter().all(there));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn two_folders_change_places_and_neither_is_ever_missing() {
        let room = crate::room::Room::new("swap");
        let (old, new) = (room.0.join("Aulora.app"), room.0.join("new"));
        for (folder, text) in [(&old, "old"), (&new, "new")] {
            fs::create_dir(folder).unwrap();
            fs::write(folder.join("which"), text).unwrap();
        }
        let which = |folder: &Path| fs::read_to_string(folder.join("which")).unwrap();
        settle(&new).unwrap();
        swap(&new, &old).unwrap();
        assert_eq!((which(&old), which(&new)), ("new".into(), "old".into()));
        // Without a new one the old one stays.
        fs::remove_dir_all(&new).unwrap();
        assert!(matches!(swap(&new, &old), Err(Problem::Unwritable(_))));
        assert_eq!(which(&old), "new");
    }
}
