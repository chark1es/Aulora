//! Tells the system that a file came from somebody else. Windows and macOS then ask before they
//! start a program, and open documents with care. A browser does the same for what it downloads.

use std::path::Path;

/// Marks a file that is written to its end, before it gets its name. If the disk can't hold such
/// a mark, as a stick with FAT can't, the file is saved without it.
#[cfg(target_os = "windows")]
pub fn mark(path: &Path) {
    // 3 is the internet. It stands in a second stream of the same file, which moves with it.
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let _ = std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n");
}

#[cfg(target_os = "macos")]
pub fn mark(path: &Path) {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let seconds = since.map_or(0, |since| since.as_secs());
    // As a browser writes it: downloaded, and nobody has agreed to open it yet.
    let value = format!("0081;{seconds:x};Aulora;");
    let mut tool = std::process::Command::new("/usr/bin/xattr");
    tool.args(["-w", "com.apple.quarantine", &value]).arg(path);
    let _ = tool.output();
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub fn mark(_: &Path) {}

#[cfg(all(test, any(target_os = "windows", target_os = "macos")))]
mod tests {
    use std::fs;

    use crate::{download, tests::Folder};

    #[cfg(target_os = "windows")]
    fn marked(path: &std::path::Path) -> bool {
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        fs::read_to_string(stream).is_ok_and(|text| text.contains("ZoneId=3"))
    }

    #[cfg(target_os = "macos")]
    fn marked(path: &std::path::Path) -> bool {
        let mut tool = std::process::Command::new("/usr/bin/xattr");
        let found = tool.args(["-p", "com.apple.quarantine"]).arg(path).output();
        found.is_ok_and(|found| String::from_utf8_lossy(&found.stdout).contains("Aulora"))
    }

    #[test]
    fn a_saved_file_says_that_it_came_from_somebody_else() {
        let folder = Folder::new("mark");
        let target = folder.0.join("setup.exe");
        let place = download::reserve(&target).unwrap();
        let none = download::Got::default();
        let done = download::write(&place, &target, none, b"MZ", true).unwrap();
        assert!(marked(&done.there.unwrap()));
        let chosen = folder.0.join("other.exe");
        let mut save = crate::disk::Save::begin(chosen.clone()).unwrap();
        save.write(b"MZ").unwrap();
        save.finish().unwrap();
        assert!(marked(&chosen));
        assert_eq!(fs::read(&chosen).unwrap(), b"MZ");
    }
}
