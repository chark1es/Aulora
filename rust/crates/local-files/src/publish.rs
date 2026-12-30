//! Gives a finished file its name, without ever taking the place of another one. Two downloads can
//! be done at the same moment, and an empty file is somebody's file too.

use std::{
    fs::{self, Metadata},
    io::{self, ErrorKind},
    path::Path,
    time::UNIX_EPOCH,
};

/// Moves `from` to `to`, in the same folder. False if something is there already. It stays as it is
/// then, and so does `from`.
///
/// # Errors
///
/// [`ErrorKind::Unsupported`] if the disk has no way to do that in one step. `from` stays then, whole.
/// To hold the name with an empty file first would leave that behind if the app ends just then, and
/// everybody would take it for the finished one.
pub fn publish(from: &Path, to: &Path) -> io::Result<bool> {
    match exchange(from, to) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(false),
        Err(error) if error.kind() == ErrorKind::NotFound => Err(error),
        // Some disks don't know how, such as those of a network, and each system says so in another
        // way. If something else is wrong, the next way says that too.
        Err(_) => beside(from, to, second_name),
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

/// The same in two steps. If the app ends between them, the whole file is there twice. Neither a part of
/// it nor an empty one ever has that name.
fn beside(
    from: &Path,
    to: &Path,
    second_name: fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<bool> {
    match second_name(from, to) {
        Ok(()) => {
            // At worst an unfinished name stays, and says so.
            let _ = fs::remove_file(from);
            Ok(true)
        }
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(false),
        Err(error) if error.kind() == ErrorKind::NotFound => Err(error),
        // Not every disk has second names either.
        Err(_) => Err(ErrorKind::Unsupported.into()),
    }
}

/// Fails if there is something with that name.
#[cfg(unix)]
fn second_name(from: &Path, to: &Path) -> io::Result<()> {
    fs::hard_link(from, to)
}

/// Windows moves without replacing on every disk, so this is only for odd ones.
#[cfg(not(unix))]
fn second_name(_: &Path, _: &Path) -> io::Result<()> {
    Err(ErrorKind::Unsupported.into())
}

/// Says which file it is, whatever its name: its number on the disk, and when it was made. Another
/// file at the same place has another one. Some disks for cameras and sticks give a file another
/// number each time, so the same file can have another one too.
pub fn owner(about: &Metadata) -> String {
    #[cfg(unix)]
    let number = std::os::unix::fs::MetadataExt::ino(about);
    #[cfg(not(unix))]
    let number = 0_u64;
    let made = about.created().ok();
    let made = made.and_then(|at| at.duration_since(UNIX_EPOCH).ok());
    format!("{number:x}-{:x}", made.map_or(0, |at| at.as_nanos()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Folder;

    #[test]
    fn a_file_that_is_there_stays_also_an_empty_one() {
        let folder = Folder::new("publish");
        let path = |name: &str| folder.0.join(name);
        // The way of most disks, and the one for the others.
        type Way = fn(&Path, &Path) -> io::Result<bool>;
        #[cfg(unix)]
        let ways: [Way; 2] = [publish, |from, to| beside(from, to, second_name)];
        #[cfg(not(unix))]
        let ways: [Way; 1] = [publish];
        for way in ways {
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
    }

    /// To hold the name for it could leave an empty file with that name.
    #[test]
    fn a_disk_without_a_way_leaves_the_unfinished_name_and_nothing_else() {
        let folder = Folder::new("unnamed");
        let (from, to) = (folder.0.join("new"), folder.0.join("plan"));
        fs::write(&from, "tiles").unwrap();
        let done = beside(&from, &to, |_, _| Err(ErrorKind::PermissionDenied.into()));
        assert_eq!(done.unwrap_err().kind(), ErrorKind::Unsupported);
        assert_eq!(folder.names(), ["new"]);
        assert_eq!(fs::read(&from).unwrap(), b"tiles");
    }

    /// Somebody can look at any moment, and the app can end at any. Windows can refuse to move a file
    /// while another thread looks at it.
    #[cfg(unix)]
    #[test]
    fn a_part_of_a_file_never_has_its_name() {
        let folder = Folder::new("whole");
        let (from, to) = (folder.0.join("new"), folder.0.join("plan"));
        let whole = vec![7; 4 * 1024 * 1024];
        for _ in 0..20 {
            fs::write(&from, &whole).unwrap();
            let done = std::sync::atomic::AtomicBool::new(false);
            std::thread::scope(|scope| {
                let looks = scope.spawn(|| {
                    let mut seen = std::collections::BTreeSet::new();
                    while !done.load(std::sync::atomic::Ordering::SeqCst) {
                        seen.extend(fs::metadata(&to).ok().map(|about| about.len()));
                    }
                    seen
                });
                assert!(beside(&from, &to, second_name).unwrap());
                done.store(true, std::sync::atomic::Ordering::SeqCst);
                let seen = looks.join().unwrap();
                let fine = |size: &u64| *size == whole.len() as u64;
                assert!(seen.iter().all(fine), "{seen:?}");
            });
            assert!(!from.exists());
            fs::remove_file(&to).unwrap();
        }
        // What can't be moved leaves nothing behind.
        assert!(beside(&from, &to, second_name).is_err() && !to.exists());
    }
}
