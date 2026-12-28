//! `aulora://` links for an AppImage, which no installer has told the system about. The entry
//! has the name and form of that of 1.x, so there is one and not two.
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const NAME: &str = "aulora-desktop-handler.desktop";
const SCHEME: &str = "x-scheme-handler/aulora";

/// A path as an argument in `Exec`. First come the rules for what stands in quotes, then those
/// for every text in such a file. Nothing for a path that no entry can hold.
fn quoted(path: &Path) -> Option<String> {
    let path = path.to_str().filter(|path| !path.contains(['\n', '\r']))?;
    let mut quoted = String::from("\"");
    for letter in path.chars() {
        match letter {
            '\\' => quoted.push_str("\\\\\\\\"),
            '"' | '`' | '$' => {
                quoted.push_str("\\\\");
                quoted.push(letter);
            }
            '%' => quoted.push_str("%%"),
            _ => quoted.push(letter),
        }
    }
    quoted.push('"');
    Some(quoted)
}

fn entry(image: &Path) -> Option<String> {
    let program = quoted(image)?;
    Some(format!(
        "[Desktop Entry]\nType=Application\nName=Aulora\nExec={program} %u\nTerminal=false\n\
         MimeType={SCHEME};\nNoDisplay=true\n"
    ))
}

/// Writes the entry for this AppImage into a folder. False if it is there already.
fn write(folder: &Path, image: &Path) -> io::Result<bool> {
    let entry = entry(image).ok_or(io::ErrorKind::InvalidFilename)?;
    let file = folder.join(NAME);
    if fs::read_to_string(&file).is_ok_and(|before| before == entry) {
        return Ok(false);
    }
    fs::create_dir_all(folder)?;
    let beside = folder.join(format!("{NAME}.new"));
    fs::write(&beside, entry)?;
    fs::rename(&beside, file)?;
    Ok(true)
}

/// Lets links open this AppImage. Only if it is new or has moved, so that it doesn't take them
/// back from an app that somebody chose since.
pub fn register(image: &Path) -> io::Result<()> {
    let absolute = |name: &str| {
        let path = std::env::var_os(name).map(PathBuf::from);
        path.filter(|path| path.is_absolute())
    };
    let data = absolute("XDG_DATA_HOME")
        .or_else(|| Some(absolute("HOME")?.join(".local/share")))
        .ok_or(io::ErrorKind::NotFound)?;
    let folder = data.join("applications");
    if !write(&folder, image)? {
        return Ok(());
    }
    let run = |program: &str, arguments: &[&std::ffi::OsStr]| {
        let mut command = Command::new(program);
        command.args(arguments).stdin(Stdio::null());
        command.stdout(Stdio::null()).stderr(Stdio::null()).status()
    };
    // Some desktops do without this one.
    let _ = run("update-desktop-database", &[folder.as_os_str()]);
    let made = run(
        "xdg-mime",
        &["default".as_ref(), NAME.as_ref(), SCHEME.as_ref()],
    )?;
    if made.success() {
        Ok(())
    } else {
        Err(io::Error::other("xdg-mime refused it"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_path_becomes_one_argument() {
        for (path, wanted) in [
            (
                "/home/eli/Aulora.AppImage",
                r#""/home/eli/Aulora.AppImage""#,
            ),
            ("/a b/100%", r#""/a b/100%%""#),
            (r#"/a"b"#, r#""/a\\"b""#),
            ("/a$b", r#""/a\\$b""#),
            (r"/a\b", r#""/a\\\\b""#),
        ] {
            assert_eq!(quoted(Path::new(path)).as_deref(), Some(wanted));
        }
        assert_eq!(quoted(Path::new("/a\nExec=b")), None);
    }

    #[test]
    fn the_entry_is_written_once_for_each_place() {
        let room = crate::room::Room::new("links");
        let folder = room.0.join("applications");
        let image = Path::new("/home/eli/Aulora_1.9.2_amd64.AppImage");
        assert!(write(&folder, image).unwrap());
        assert!(!write(&folder, image).unwrap());
        assert!(write(&folder, Path::new("/opt/Aulora.AppImage")).unwrap());
        let text = fs::read_to_string(folder.join(NAME)).unwrap();
        assert!(text.contains("Exec=\"/opt/Aulora.AppImage\" %u\n"));
        assert!(text.contains("MimeType=x-scheme-handler/aulora;\n"));
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    }
}
