//! Gives a finished file its name, without ever taking the place of another one. Two downloads can
//! be done at the same moment, and an empty file is somebody's file too.

use std::{
    fs::{self, File},
    io::{self, ErrorKind},
    path::Path,
};

use crate::outside;

/// Moves `from` to `to`, in the same folder. False if something is there already. It stays as it is
/// then, and so does `from`.
pub fn publish(from: &Path, to: &Path) -> io::Result<bool> {
    match exchange(from, to) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(false),
        Err(error) if error.kind() == ErrorKind::NotFound => Err(error),
        // Some disks don't know how, such as those of a network, and each system says so in another
        // way. If something else is wrong, the next way says that too.
        Err(_) => beside(from, to),
    }
}

/// In one step that fails if there is a file with the new name.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn exchange(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    Ok(renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE)?)
}

#[cfg(target_os = "windows")]
fn exchange(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
    // Its long form, because this call takes no more than 260 letters of any other one. The new
    // name isn't there yet, so only its folder has one.
    let folder = from.parent().ok_or(ErrorKind::InvalidInput)?;
    let folder = fs::canonicalize(folder)?;
    let wide = |path: &Path| -> io::Result<Vec<u16>> {
        let name = path.file_name().ok_or(ErrorKind::InvalidInput)?;
        let path = folder.join(name);
        Ok(path.as_os_str().encode_wide().chain([0]).collect())
    };
    let (from, to) = (wide(from)?, wide(to)?);
    // SAFETY: both end with a zero and live until it is done. Without MOVEFILE_REPLACE_EXISTING it
    // fails if there is something with the new name.
    let moved = unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) };
    if moved == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn exchange(_: &Path, _: &Path) -> io::Result<()> {
    Err(ErrorKind::Unsupported.into())
}

/// The same in two steps: a second name for the same file, or else a copy. Neither is made if there
/// is something with that name.
fn beside(from: &Path, to: &Path) -> io::Result<bool> {
    let made = fs::hard_link(from, to).or_else(|error| match error.kind() {
        ErrorKind::AlreadyExists => Err(error),
        // Not every disk has second names either.
        _ => copy(from, to),
    });
    match made {
        Ok(()) => {
            // At worst an unfinished name stays, and says so.
            let _ = fs::remove_file(from);
            Ok(true)
        }
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error),
    }
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let mut source = File::open(from)?;
    // From here on the file with that name is this one, and nobody else's.
    let mut file = File::create_new(to)?;
    let copied = io::copy(&mut source, &mut file).and_then(|_| file.sync_all());
    drop(file);
    match copied {
        Ok(()) => outside::mark(to),
        // A part of it must not pass for the whole.
        Err(_) => {
            let _ = fs::remove_file(to);
        }
    }
    copied
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Folder;

    #[test]
    fn a_file_that_is_there_stays_also_an_empty_one() {
        let folder = Folder::new("publish");
        let path = |name: &str| folder.0.join(name);
        // The way of most disks, and those for the others.
        for way in [publish, beside] {
            for theirs in ["", "theirs"] {
                fs::write(path("new"), "tiles").unwrap();
                fs::write(path("plan"), theirs).unwrap();
                assert!(!way(&path("new"), &path("plan")).unwrap());
                assert_eq!(fs::read(path("plan")).unwrap(), theirs.as_bytes());
                assert_eq!(fs::read(path("new")).unwrap(), b"tiles");
                assert!(way(&path("new"), &path("free")).unwrap());
                assert_eq!(fs::read(path("free")).unwrap(), b"tiles");
                assert!(!path("new").exists());
                fs::remove_file(path("free")).unwrap();
            }
            assert!(way(&path("new"), &path("free")).is_err(), "it is gone");
            assert!(!path("free").exists());
        }
        // A folder is no place for it either.
        fs::write(path("new"), "tiles").unwrap();
        fs::create_dir(path("trip")).unwrap();
        assert!(!publish(&path("new"), &path("trip")).unwrap());
        fs::write(path("plan"), "theirs").unwrap();
        let refused = copy(&path("new"), &path("plan")).unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::AlreadyExists);
        copy(&path("new"), &path("copy")).unwrap();
        assert_eq!(fs::read(path("copy")).unwrap(), b"tiles");
    }
}
